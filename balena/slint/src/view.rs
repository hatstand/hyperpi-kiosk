//! The latest readings and how each page shows them: the formatting rules of
//! browser/src/tiles/{bus,tube,taycan,weather,energy}.ts, ported. Pure functions
//! of the readings and the time, so they're tested without a screen.

use chrono::{DateTime, Utc};

use crate::sources::{Forecast, HomeAssistant, Porsche, TflLine};

pub const BUS_LINE: &str = "153";

pub struct Stop {
    pub id: &'static str,
}

pub struct Direction {
    pub short: &'static str,
    /// In order of preference; a stop with an active TfL closure is skipped.
    pub stops: &'static [Stop],
}

pub const DIRECTIONS: [Direction; 2] = [
    Direction {
        short: "Finsbury Pk",
        stops: &[Stop { id: "490004316N" }, Stop { id: "490010518N" }],
    },
    Direction {
        short: "Liverpool St",
        stops: &[Stop { id: "490003403S" }, Stop { id: "490010518S" }],
    },
];

pub const BUS_STALE_SECS: i64 = 120;

/// Everything the worker has read. `None` until the first answer.
#[derive(Default)]
pub struct Readings {
    /// Per direction: arrival times at the stop in use.
    pub bus: [Option<Vec<DateTime<Utc>>>; 2],
    pub bus_ok_at: Option<DateTime<Utc>>,
    pub tube: Option<Vec<TflLine>>,
    pub tube_error: bool,
    pub weather: Option<Forecast>,
    pub weather_ok_at: Option<DateTime<Utc>>,
    /// Err(()) when the sidecar is unreachable.
    pub porsche: Option<Result<Porsche, ()>>,
    pub home_assistant: Option<Result<HomeAssistant, ()>>,
}

/// Tones, as kiosk.slint's tone-color() reads them.
pub const NORMAL: i32 = 0;
pub const GOOD: i32 = 1;
pub const WARN: i32 = 2;
pub const MUTED: i32 = 3;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct BusDir {
    pub to: String,
    pub sub: String,
    pub sub_warn: bool,
    pub first: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cell {
    pub label: String,
    pub label_tone: i32,
    pub value: String,
    pub unit: String,
    pub tone: i32,
    /// 0xRRGGBB, or None for no bar.
    pub bar: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Weather {
    pub icon: &'static str,
    pub temp: String,
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    pub weather: Weather,
    pub bus: [BusDir; 2],
    pub tube: Cell,
    pub taycan: Cell,
    pub power: Cell,
    pub today: Cell,
    pub cost: Cell,
}

pub fn view(r: &Readings, tube_lines: &[String], now: DateTime<Utc>) -> View {
    View {
        weather: weather(r, now),
        bus: [bus(r, 0, now), bus(r, 1, now)],
        tube: tube(r, tube_lines),
        taycan: taycan(r),
        power: energy(r, Energy::Power, now),
        today: energy(r, Energy::Today, now),
        cost: energy(r, Energy::Cost, now),
    }
}

// --- 153 bus (bus.ts heroHome) -----------------------------------------------------

fn bus(r: &Readings, i: usize, now: DateTime<Utc>) -> BusDir {
    let to = DIRECTIONS[i].short.to_owned();
    let stale = r
        .bus_ok_at
        .map(|t| (now - t).num_seconds())
        .filter(|s| *s > BUS_STALE_SECS);
    let mins: Option<Vec<i64>> = r.bus[i].as_ref().map(|times| {
        times
            .iter()
            .map(|t| (*t - now).num_seconds())
            .filter(|s| *s > -30)
            .take(3)
            .map(|s| (s / 60).max(0))
            .collect()
    });
    let first = mins.as_ref().and_then(|m| m.first().copied());
    let sub = match (&stale, &mins) {
        (Some(s), _) => format!("{} min old", (s + 30) / 60),
        (None, None) => "loading…".into(),
        (None, Some(m)) if m.is_empty() => "no buses due".into(),
        (None, Some(m)) if m.len() > 1 => {
            let later: Vec<String> = m[1..].iter().map(i64::to_string).collect();
            format!("then {} min", later.join(", "))
        }
        _ => String::new(),
    };
    BusDir {
        to,
        sub,
        sub_warn: stale.is_some(),
        first: match first {
            None => String::new(),
            Some(0) => "due".into(),
            Some(m) => m.to_string(),
        },
    }
}

// --- Tube (tube.ts summary) ------------------------------------------------------------

/// 0 good, 1 closed (overnight), 2 minor, 3 severe.
fn level(severity: i32) -> u8 {
    match severity {
        10 | 18 | 19 => 0,
        20 => 1,
        1 | 2 | 4 | 6 | 16 => 3,
        _ => 2,
    }
}

fn short_status(text: &str) -> String {
    let t = text.to_lowercase();
    let word = if t.starts_with("good") {
        "Good"
    } else if t.contains("part") {
        "Partial"
    } else if t.contains("suspend") {
        "Stopped"
    } else if t.contains("closed") || t.contains("closure") || t.contains("not running") {
        "Closed"
    } else if t.contains("severe") {
        "Severe"
    } else if t.contains("minor") || t.contains("delay") {
        "Delays"
    } else {
        return text.to_owned();
    };
    word.to_owned()
}

/// The line bar colours from tokens.css.
fn line_colour(id: &str) -> u32 {
    match id {
        "bakerloo" => 0xb36305,
        "central" => 0xe32017,
        "circle" => 0xffd300,
        "district" => 0x00782a,
        "hammersmith-city" => 0xf3a9bb,
        "jubilee" => 0xa0a5a9,
        "metropolitan" => 0x9b0056,
        "northern" => 0x000000,
        "piccadilly" => 0x003688,
        "victoria" => 0x0098d4,
        "waterloo-city" => 0x95cdba,
        "elizabeth" => 0x6950a1,
        "dlr" => 0x00a4a7,
        "liberty" => 0x676767,
        "lioness" => 0xf1b41c,
        "mildmay" => 0x437ec1,
        "suffragette" => 0x39b97a,
        "weaver" => 0x893b67,
        "windrush" => 0xdc241f,
        _ => 0xb4bec8,
    }
}

struct LineState {
    id: String,
    name: String,
    level: u8,
    text: String,
}

fn tube(r: &Readings, lines: &[String]) -> Cell {
    let Some(data) = &r.tube else {
        let value = if r.tube_error { "No data" } else { "…" };
        return Cell {
            label: "Tube".into(),
            value: value.into(),
            tone: MUTED,
            ..Cell::default()
        };
    };
    let states: Vec<LineState> = lines
        .iter()
        .filter_map(|id| data.iter().find(|l| &l.id == id))
        .map(|l| {
            let worst = l
                .line_statuses
                .iter()
                .max_by_key(|s| level(s.status_severity));
            LineState {
                id: l.id.clone(),
                name: l.name.clone(),
                level: worst.map_or(0, |s| level(s.status_severity)),
                text: match worst {
                    Some(s) if level(s.status_severity) != 0 => {
                        s.status_severity_description.clone()
                    }
                    _ => "Good service".into(),
                },
            }
        })
        .collect();
    let worst = states
        .iter()
        .filter(|s| s.level >= 2)
        .max_by_key(|s| s.level);
    let Some(shown) = worst.or(states.first()) else {
        return Cell {
            label: "Tube".into(),
            value: "No data".into(),
            tone: MUTED,
            ..Cell::default()
        };
    };
    let n_bad = states.iter().filter(|s| s.level >= 2).count();
    let all_closed = states.iter().all(|s| s.level == 1);
    let (text, tone) = match worst {
        Some(w) => (short_status(&w.text), WARN),
        None if all_closed => ("Closed".into(), MUTED),
        None => ("Good".into(), GOOD),
    };
    let more = if n_bad > 1 {
        format!(" +{}", n_bad - 1)
    } else {
        String::new()
    };
    Cell {
        label: format!("{}{more}", shown.name),
        label_tone: NORMAL,
        value: text,
        unit: String::new(),
        tone,
        bar: Some(line_colour(&shown.id)),
    }
}

// --- Taycan (taycan.ts pair) -------------------------------------------------------------

const LOW_PERCENT: f64 = 20.0;

fn taycan(r: &Readings) -> Cell {
    let problem = |label: &str, text: &str| Cell {
        label: label.into(),
        value: text.into(),
        tone: MUTED,
        ..Cell::default()
    };
    match &r.porsche {
        None => problem("Taycan", "…"),
        Some(Err(())) => problem("Taycan", "Offline"),
        Some(Ok(p)) => match (p.status.as_str(), p.battery_percent) {
            ("ok", Some(pct)) => Cell {
                label: if p.charging {
                    "Charging".into()
                } else {
                    p.name.clone().unwrap_or_else(|| "Taycan".into())
                },
                label_tone: if p.charging { GOOD } else { NORMAL },
                value: format!("{pct:.0}"),
                unit: "%".into(),
                tone: if pct <= LOW_PERCENT { WARN } else { NORMAL },
                bar: None,
            },
            ("starting", _) => problem("Taycan", "…"),
            ("login_needed", _) => problem("Taycan", "Login"),
            _ => problem("Taycan", "No data"),
        },
    }
}

// --- Energy (energy.ts) -------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Energy {
    Power,
    Today,
    Cost,
}

const POWER_STALE_SECS: i64 = 5 * 60;

fn energy(r: &Readings, which: Energy, now: DateTime<Utc>) -> Cell {
    let label = match which {
        Energy::Power => "Using now",
        Energy::Today => "Today",
        Energy::Cost => "Cost",
    };
    let state = match &r.home_assistant {
        Some(Ok(s)) => Some(s),
        _ => None,
    };
    let value: Option<(String, String)> = state.and_then(|s| match which {
        Energy::Power => s.power_w.map(|w| {
            if w < 1000.0 {
                (format!("{w:.0}"), "W".into())
            } else {
                (format!("{:.1}", w / 1000.0), "kW".into())
            }
        }),
        Energy::Today => s.energy_kwh.map(|k| (format!("{k:.1}"), "kWh".into())),
        Energy::Cost => s.cost.map(|c| match s.currency.as_deref() {
            Some("GBP") => (format!("£{c:.2}"), String::new()),
            Some("EUR") => (format!("€{c:.2}"), String::new()),
            Some("USD") => (format!("${c:.2}"), String::new()),
            Some(other) => (format!("{c:.2}"), other.to_owned()),
            None => (format!("{c:.2}"), String::new()),
        }),
    });
    match (state, value) {
        (Some(s), Some((value, unit))) => {
            let stale = s.error.is_some()
                || (which == Energy::Power
                    && s.power_at
                        .is_some_and(|t| (now - t).num_seconds() > POWER_STALE_SECS));
            Cell {
                label: label.into(),
                value,
                unit,
                tone: if stale { WARN } else { NORMAL },
                ..Cell::default()
            }
        }
        _ if which != Energy::Power => Cell {
            label: label.into(),
            value: "--".into(),
            tone: MUTED,
            ..Cell::default()
        },
        _ => {
            let msg = match &r.home_assistant {
                None => "Loading…",
                Some(Err(())) => "Data service offline",
                Some(Ok(s)) => match s.status.as_str() {
                    "starting" => "Loading…",
                    "login_needed" => "Home Assistant login needed",
                    "entity_missing" => "Sensor missing",
                    _ => "No data",
                },
            };
            // An empty unit tells kiosk.slint to show the value as a message.
            Cell {
                label: String::new(),
                value: msg.into(),
                tone: MUTED,
                ..Cell::default()
            }
        }
    }
}

// --- Weather (weather.ts cap) ---------------------------------------------------------------

pub const WEATHER_STALE_SECS: i64 = 60 * 60;

/// weather.ts's stroke icons on a 24px grid, with each <circle> as two arcs.
pub mod icons {
    pub const SUN: &str = "M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0 M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
    pub const MOON: &str = "M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z";
    pub const PART_SUN: &str = "M5 8a3 3 0 1 0 6 0a3 3 0 1 0 -6 0 M8 2v1.5M2 8h1.5M3.8 3.8l1 1M12.2 3.8l-1 1 M9 20a3.5 3.5 0 0 1-.5-6.96A4.8 4.8 0 0 1 17.5 13.5a3.25 3.25 0 0 1 0 6.5z";
    pub const PART_MOON: &str = "M13 8.5A5 5 0 0 1 6.5 2a5 5 0 1 0 6.5 6.5z M9 20a3.5 3.5 0 0 1-.5-6.96A4.8 4.8 0 0 1 17.5 13.5a3.25 3.25 0 0 1 0 6.5z";
    pub const CLOUD: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z";
    pub const FOG: &str =
        "M7 13a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 6a3.5 3.5 0 0 1 0 7z M5 17h14M7 21h10";
    pub const RAIN: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M9 19l-1 2M13 19l-1 2M17 19l-1 2";
    pub const SLEET: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M9 19l-1 2M17 19l-1 2 M11.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0";
    pub const SNOW: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M7.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0 M11.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0 M15.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0";
    pub const STORM: &str =
        "M7 13a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 6a3.5 3.5 0 0 1 0 7z M13 13l-3 4h4l-3 4";
}

/// WMO weather code -> icon, as weather.ts describe() picks it.
pub fn weather_icon(code: i32, is_day: bool) -> &'static str {
    use icons::*;
    match code {
        0 | 1 => {
            if is_day {
                SUN
            } else {
                MOON
            }
        }
        2 => {
            if is_day {
                PART_SUN
            } else {
                PART_MOON
            }
        }
        45 | 48 => FOG,
        51..=55 | 61 | 63 | 65 | 80..=82 => RAIN,
        56 | 57 | 66 | 67 => SLEET,
        71..=77 | 85 | 86 => SNOW,
        95.. => STORM,
        _ => CLOUD,
    }
}

fn weather(r: &Readings, now: DateTime<Utc>) -> Weather {
    let Some(f) = &r.weather else {
        return Weather::default();
    };
    let c = &f.current;
    Weather {
        icon: weather_icon(c.weather_code, c.is_day == 1),
        // KIOSK_UNITS isn't ported: °C only.
        temp: c.temperature_2m.map_or("–".into(), |t| format!("{t:.0}°")),
        stale: r
            .weather_ok_at
            .is_some_and(|t| (now - t).num_seconds() > WEATHER_STALE_SECS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::{Current, TflLineStatus};
    use chrono::TimeDelta;

    fn line(id: &str, name: &str, severity: i32, text: &str) -> TflLine {
        TflLine {
            id: id.into(),
            name: name.into(),
            line_statuses: vec![TflLineStatus {
                status_severity: severity,
                status_severity_description: text.into(),
            }],
        }
    }

    #[test]
    fn bus_counts_down_and_says_due() {
        let now = Utc::now();
        let r = Readings {
            bus: [
                Some(vec![
                    now + TimeDelta::seconds(20),
                    now + TimeDelta::seconds(9 * 60 + 5),
                    now + TimeDelta::minutes(16),
                ]),
                Some(vec![]),
            ],
            bus_ok_at: Some(now),
            ..Readings::default()
        };
        let v = view(&r, &[], now);
        assert_eq!(v.bus[0].first, "due");
        assert_eq!(v.bus[0].sub, "then 9, 16 min");
        assert_eq!(v.bus[1].first, "");
        assert_eq!(v.bus[1].sub, "no buses due");
    }

    #[test]
    fn bus_goes_stale() {
        let now = Utc::now();
        let r = Readings {
            bus: [Some(vec![now + TimeDelta::minutes(5)]), None],
            bus_ok_at: Some(now - TimeDelta::minutes(4)),
            ..Readings::default()
        };
        let v = view(&r, &[], now);
        assert_eq!(v.bus[0].sub, "4 min old");
        assert!(v.bus[0].sub_warn);
    }

    #[test]
    fn tube_shows_worst_line() {
        let lines: Vec<String> = ["victoria", "mildmay", "windrush"]
            .map(String::from)
            .to_vec();
        let r = Readings {
            tube: Some(vec![
                line("victoria", "Victoria", 10, "Good Service"),
                line("mildmay", "Mildmay", 9, "Minor Delays"),
                line("windrush", "Windrush", 6, "Severe Delays"),
            ]),
            ..Readings::default()
        };
        let c = view(&r, &lines, Utc::now()).tube;
        assert_eq!(
            (c.label.as_str(), c.value.as_str(), c.tone),
            ("Windrush +1", "Severe", WARN)
        );
        assert_eq!(c.bar, Some(0xdc241f));
    }

    #[test]
    fn tube_all_good_shows_first_line() {
        let lines = vec!["victoria".to_owned()];
        let r = Readings {
            tube: Some(vec![line("victoria", "Victoria", 10, "Good Service")]),
            ..Readings::default()
        };
        let c = view(&r, &lines, Utc::now()).tube;
        assert_eq!(
            (c.label.as_str(), c.value.as_str(), c.tone),
            ("Victoria", "Good", GOOD)
        );
    }

    #[test]
    fn taycan_low_and_charging() {
        let p = Porsche {
            status: "ok".into(),
            name: None,
            battery_percent: Some(18.0),
            charging: true,
        };
        let r = Readings {
            porsche: Some(Ok(p)),
            ..Readings::default()
        };
        let c = view(&r, &[], Utc::now()).taycan;
        assert_eq!(
            (c.label.as_str(), c.label_tone, c.value.as_str(), c.tone),
            ("Charging", GOOD, "18", WARN)
        );
    }

    #[test]
    fn energy_formats_power_and_cost() {
        let now = Utc::now();
        let ha = HomeAssistant {
            status: "ok".into(),
            power_w: Some(1432.0),
            power_at: Some(now - TimeDelta::minutes(6)),
            energy_kwh: Some(7.31),
            cost: Some(2.1),
            currency: Some("GBP".into()),
            ..HomeAssistant::default()
        };
        let v = view(
            &Readings {
                home_assistant: Some(Ok(ha)),
                ..Readings::default()
            },
            &[],
            now,
        );
        assert_eq!(
            (v.power.value.as_str(), v.power.unit.as_str(), v.power.tone),
            ("1.4", "kW", WARN)
        );
        assert_eq!(v.today.value, "7.3");
        assert_eq!(v.cost.value, "£2.10");
    }

    #[test]
    fn weather_picks_night_icon() {
        let f = Forecast {
            current: Current {
                temperature_2m: Some(6.4),
                weather_code: 2,
                is_day: 0,
            },
        };
        let now = Utc::now();
        let w = view(
            &Readings {
                weather: Some(f),
                weather_ok_at: Some(now),
                ..Readings::default()
            },
            &[],
            now,
        )
        .weather;
        assert_eq!(
            (w.icon, w.temp.as_str(), w.stale),
            (icons::PART_MOON, "6°", false)
        );
    }
}
