//! Prototype of the kiosk's Home and Energy pages as a native Slint UI, to
//! compare its memory and CPU with Cog/WPE WebKit on the Pi Zero 2 W.
//!
//! One worker thread polls every source in turn (TfL, Open-Meteo, the data
//! sidecar) and hands the formatted view to the UI thread whenever it changes;
//! the UI thread only lays it out. A one-second timer drives the clock.
//!
//! ```text
//! kiosk-slint                          # run on the screen (linuxkms on the Pi)
//! kiosk-slint --screenshot home.png    # render demo data to a PNG and exit
//! kiosk-slint --screenshot energy.png --page 1
//! ```

mod shot;
mod sources;
mod view;

use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeDelta, Utc};
use slint::{ComponentHandle, Weak};

use crate::sources::{Settings, Sources};
use crate::view::{BUS_LINE, DIRECTIONS, Readings, View};

mod ui {
    slint::include_modules!();
}

const BUS_EVERY: Duration = Duration::from_secs(30);
const CLOSURES_EVERY: Duration = Duration::from_secs(10 * 60);
const TUBE_EVERY: Duration = Duration::from_secs(2 * 60);
const WEATHER_EVERY: Duration = Duration::from_secs(10 * 60);
const SIDECAR_EVERY: Duration = Duration::from_secs(30);
/// Minutes count down between fetches.
const REDRAW_EVERY: Duration = Duration::from_secs(15);
/// London, when KIOSK_WEATHER_PLACE is unset (as weather.ts).
const LONDON: (f64, f64) = (51.50853, -0.12574);

fn log(msg: &str) {
    eprintln!("slint: {msg}");
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--screenshot") {
        let out = args.get(i + 1).map_or("kiosk.png", String::as_str);
        let page = args
            .iter()
            .position(|a| a == "--page")
            .and_then(|j| args.get(j + 1))
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        return shot::screenshot(out, page);
    }

    let ui = ui::Kiosk::new()?;
    let settings = Settings::from_env();

    let clock_ui = ui.as_weak();
    let clock = slint::Timer::default();
    let tick = move || {
        let now = Local::now().format("%H:%M").to_string();
        if let Some(ui) = clock_ui.upgrade()
            && ui.get_clock() != now.as_str()
        {
            ui.set_clock(now.into());
        }
    };
    tick();
    clock.start(slint::TimerMode::Repeated, Duration::from_secs(1), tick);

    let weak = ui.as_weak();
    thread::Builder::new()
        .name("poll".into())
        .spawn(move || poll(&settings, &weak))
        .expect("spawn poller");

    ui.run()
}

/// When each source is next due.
struct Due {
    closures: Instant,
    bus: Instant,
    tube: Instant,
    weather: Instant,
    sidecar: Instant,
}

fn poll(settings: &Settings, ui: &Weak<ui::Kiosk>) {
    let sources = Sources::new(settings);
    let mut r = Readings::default();
    let mut closed: [Vec<bool>; 2] = [vec![], vec![]];
    let mut place: Option<(f64, f64)> = settings.weather_place.is_none().then_some(LONDON);
    let start = Instant::now();
    let mut due = Due {
        closures: start,
        bus: start,
        tube: start,
        weather: start,
        sidecar: start,
    };
    let mut shown: Option<View> = None;

    loop {
        let t = Instant::now();
        let now = Utc::now();
        if t >= due.closures {
            for (i, dir) in DIRECTIONS.iter().enumerate() {
                closed[i] = dir
                    .stops
                    .iter()
                    .map(|s| match sources.stop_closed_until(s.id, now) {
                        Ok(until) => until.is_some(),
                        Err(e) => {
                            log(&format!("bus: closure check {} failed: {e}", s.id));
                            false
                        }
                    })
                    .collect();
            }
            due.closures = t + CLOSURES_EVERY;
        }
        if t >= due.bus {
            poll_bus(&sources, &closed, &mut r, now);
            due.bus = t + BUS_EVERY;
        }
        if t >= due.tube {
            match sources.line_status(&settings.tube_lines) {
                Ok(lines) => {
                    r.tube = Some(lines);
                    r.tube_error = false;
                }
                Err(e) => {
                    log(&format!("tube: {e}"));
                    r.tube_error = true;
                }
            }
            due.tube = t + TUBE_EVERY;
        }
        if t >= due.weather {
            if place.is_none()
                && let Some(query) = &settings.weather_place
            {
                place = sources
                    .geocode(query)
                    .inspect_err(|e| log(&format!("geocode: {e}")))
                    .ok();
            }
            let (lat, lon) = place.unwrap_or(LONDON);
            match sources.weather(lat, lon) {
                Ok(f) => {
                    r.weather = Some(f);
                    r.weather_ok_at = Some(now);
                }
                Err(e) => log(&format!("weather: {e}")),
            }
            due.weather = t + WEATHER_EVERY;
        }
        if t >= due.sidecar {
            r.porsche = Some(sources.porsche().map_err(|e| log(&format!("porsche: {e}"))));
            r.home_assistant = Some(
                sources
                    .home_assistant()
                    .map_err(|e| log(&format!("homeassistant: {e}"))),
            );
            due.sidecar = t + SIDECAR_EVERY;
        }

        let v = view::view(&r, &settings.tube_lines, Utc::now());
        if shown.as_ref() != Some(&v) {
            shown = Some(v.clone());
            let ui = ui.clone();
            if slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui.upgrade() {
                    apply(&ui, &v);
                }
            })
            .is_err()
            {
                return; // the event loop has quit
            }
        }

        let next = [
            due.closures,
            due.bus,
            due.tube,
            due.weather,
            due.sidecar,
            Instant::now() + REDRAW_EVERY,
        ]
        .into_iter()
        .min()
        .unwrap_or_else(Instant::now);
        thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

/// Both directions' arrivals, each from its first stop that isn't closed (else its last).
fn poll_bus(sources: &Sources, closed: &[Vec<bool>; 2], r: &mut Readings, now: DateTime<Utc>) {
    let mut ok = true;
    for (i, dir) in DIRECTIONS.iter().enumerate() {
        let open = dir
            .stops
            .iter()
            .enumerate()
            .find(|(j, _)| !closed[i].get(*j).copied().unwrap_or(false));
        let stop = open.map_or(&dir.stops[dir.stops.len() - 1], |(_, s)| s);
        match sources.arrivals(stop.id, BUS_LINE) {
            Ok(times) => r.bus[i] = Some(times),
            Err(e) => {
                log(&format!("bus: arrivals {} failed: {e}", stop.id));
                ok = false;
            }
        }
    }
    if ok {
        r.bus_ok_at = Some(now);
    }
}

fn cell(c: &view::Cell) -> ui::Cell {
    ui::Cell {
        label: c.label.as_str().into(),
        label_tone: c.label_tone,
        value: c.value.as_str().into(),
        unit: c.unit.as_str().into(),
        tone: c.tone,
        bar: c.bar.map_or(slint::Color::from_argb_u8(0, 0, 0, 0), |rgb| {
            let [_, r, g, b] = rgb.to_be_bytes();
            slint::Color::from_rgb_u8(r, g, b)
        }),
    }
}

fn bus(d: &view::BusDir) -> ui::BusDir {
    ui::BusDir {
        to: d.to.as_str().into(),
        sub: d.sub.as_str().into(),
        sub_warn: d.sub_warn,
        first: d.first.as_str().into(),
    }
}

/// Copies a view into the UI. Slint redraws only what changed.
pub(crate) fn apply(ui: &ui::Kiosk, v: &View) {
    ui.set_weather(ui::Weather {
        icon: v.weather.icon.into(),
        temp: v.weather.temp.as_str().into(),
        stale: v.weather.stale,
    });
    ui.set_bus_a(bus(&v.bus[0]));
    ui.set_bus_b(bus(&v.bus[1]));
    ui.set_tube(cell(&v.tube));
    ui.set_taycan(cell(&v.taycan));
    ui.set_power(cell(&v.power));
    ui.set_today(cell(&v.today));
    ui.set_cost(cell(&v.cost));
}

/// Readings for --screenshot: a weekday evening with one line delayed.
pub(crate) fn demo_readings(now: DateTime<Utc>) -> Readings {
    use crate::sources::{Current, Forecast, HomeAssistant, Porsche, TflLine, TflLineStatus};
    let line = |id: &str, name: &str, severity: i32, text: &str| TflLine {
        id: id.into(),
        name: name.into(),
        line_statuses: vec![TflLineStatus {
            status_severity: severity,
            status_severity_description: text.into(),
        }],
    };
    let at = |secs: i64| now + TimeDelta::seconds(secs);
    Readings {
        bus: [
            Some(vec![at(200), at(560), at(920)]),
            Some(vec![at(20), at(740)]),
        ],
        bus_ok_at: Some(now),
        tube: Some(vec![
            line("victoria", "Victoria", 10, "Good Service"),
            line("mildmay", "Mildmay", 9, "Minor Delays"),
            line("windrush", "Windrush", 10, "Good Service"),
        ]),
        tube_error: false,
        weather: Some(Forecast {
            current: Current {
                temperature_2m: Some(7.4),
                weather_code: 2,
                is_day: 1,
            },
        }),
        weather_ok_at: Some(now),
        porsche: Some(Ok(Porsche {
            status: "ok".into(),
            name: Some("Taycan".into()),
            battery_percent: Some(78.0),
            charging: false,
        })),
        home_assistant: Some(Ok(HomeAssistant {
            status: "ok".into(),
            power_w: Some(1432.0),
            power_at: Some(now),
            energy_kwh: Some(9.4),
            cost: Some(2.61),
            currency: Some("GBP".into()),
            ..HomeAssistant::default()
        })),
    }
}
