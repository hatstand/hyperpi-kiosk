//! One worker thread polls every source the shown pages need, each on its own
//! interval, and hands the formatted view to the UI thread whenever it changes.
//! Only this thread touches the readings, so there is nothing to lock.

use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::config::{Config, Page};
use crate::sources::Sources;
use crate::sources::weather::LONDON;
use crate::view::{self, Readings, View, bus};

const BUS_EVERY: Duration = Duration::from_secs(30);
const CLOSURES_EVERY: Duration = Duration::from_secs(10 * 60);
const TUBE_STATUS_EVERY: Duration = Duration::from_secs(2 * 60);
const DEPARTURES_EVERY: Duration = Duration::from_secs(30);
const WEATHER_EVERY: Duration = Duration::from_secs(10 * 60);
const WEATHER_RETRY: Duration = Duration::from_secs(60);
const PORSCHE_EVERY: Duration = Duration::from_secs(60);
/// The Taycan picture changes about monthly; after a failure, try again this much later.
const PICTURE_RETRY: Duration = Duration::from_secs(3600);
/// OEVM detail files change once a day.
const OEVM_DETAIL_EVERY: Duration = Duration::from_secs(6 * 3600);
const HOME_ASSISTANT_EVERY: Duration = Duration::from_secs(30);
/// Minutes count down, and data goes stale, between fetches.
const REDRAW_EVERY: Duration = Duration::from_secs(15);

fn log(msg: &str) {
    eprintln!("slint: {msg}");
}

/// A source's next due time, or None when no shown page needs it.
struct Task {
    due: Option<Instant>,
}

impl Task {
    fn new(needed: bool) -> Self {
        Self {
            due: needed.then(Instant::now),
        }
    }

    fn ready(&self, now: Instant) -> bool {
        self.due.is_some_and(|d| now >= d)
    }

    fn again(&mut self, now: Instant, after: Duration) {
        self.due = Some(now + after);
    }
}

struct Tasks {
    closures: Task,
    bus: Task,
    tube_status: Task,
    departures: Task,
    weather: Task,
    porsche: Task,
    chargers: Task,
    home_assistant: Task,
}

impl Tasks {
    fn new(c: &Config) -> Self {
        let any = |pages: &[Page]| pages.iter().any(|p| c.shows(*p));
        Self {
            closures: Task::new(any(&[Page::Home, Page::Travel])),
            bus: Task::new(any(&[Page::Home, Page::Travel])),
            tube_status: Task::new(any(&[Page::Home, Page::Travel])),
            departures: Task::new(any(&[Page::Tube])),
            weather: Task::new(any(&[Page::Home, Page::Weather])),
            porsche: Task::new(any(&[Page::Home, Page::Garage])),
            chargers: Task::new(any(&[Page::Garage]) && c.ev_sites.is_some()),
            home_assistant: Task::new(any(&[Page::Energy, Page::Heating])),
        }
    }

    fn next(&self) -> Instant {
        [
            &self.closures,
            &self.bus,
            &self.tube_status,
            &self.departures,
            &self.weather,
            &self.porsche,
            &self.chargers,
            &self.home_assistant,
        ]
        .into_iter()
        .filter_map(|t| t.due)
        .chain([Instant::now() + REDRAW_EVERY])
        .min()
        .unwrap_or_else(Instant::now)
    }
}

/// Polls forever, calling `show` with each new view; stops when `show` returns false.
pub fn run(config: &Config, show: impl Fn(View) -> bool) {
    let sources = Sources::new(config);
    let mut r = Readings::default();
    let mut tasks = Tasks::new(config);
    let mut place: Option<(f64, f64)> = config.weather_place.is_none().then_some(LONDON);
    let mut shown: Option<View> = None;
    let mut picture_failed: Option<(String, Instant)> = None;
    let mut oevm = Oevm::default();
    let (sites, _) = view::chargers::parse_sites(config.ev_sites.as_deref());
    r.chargers.results = vec![None; sites.len()];
    r.chargers.sites = sites;

    loop {
        let t = Instant::now();
        if tasks.closures.ready(t) {
            poll_closures(&sources, &mut r.bus);
            tasks.closures.again(t, CLOSURES_EVERY);
        }
        if tasks.bus.ready(t) {
            poll_bus(&sources, &mut r.bus);
            tasks.bus.again(t, BUS_EVERY);
        }
        if tasks.tube_status.ready(t) {
            match sources.line_status(&config.tube_lines) {
                Ok(lines) => {
                    r.tube.lines = Some(lines);
                    r.tube.lines_error = false;
                }
                Err(e) => {
                    log(&format!("tube status: {e}"));
                    r.tube.lines_error = true;
                }
            }
            tasks.tube_status.again(t, TUBE_STATUS_EVERY);
        }
        if tasks.departures.ready(t) {
            poll_departures(&sources, config, &mut r);
            tasks.departures.again(t, DEPARTURES_EVERY);
        }
        if tasks.weather.ready(t) {
            let ok = poll_weather(&sources, config, &mut place, &mut r);
            tasks
                .weather
                .again(t, if ok { WEATHER_EVERY } else { WEATHER_RETRY });
        }
        if tasks.porsche.ready(t) {
            r.porsche = Some(sources.porsche().map_err(|e| log(&format!("porsche: {e}"))));
            if config.shows(Page::Garage) {
                poll_picture(&sources, &mut r, &mut picture_failed);
            }
            tasks.porsche.again(t, PORSCHE_EVERY);
        }
        if tasks.chargers.ready(t) {
            oevm.poll(&sources, config, &mut r.chargers);
            tasks.chargers.again(t, config.ev_every);
        }
        if tasks.home_assistant.ready(t) {
            r.home_assistant = Some(
                sources
                    .home_assistant()
                    .map_err(|e| log(&format!("homeassistant: {e}"))),
            );
            tasks.home_assistant.again(t, HOME_ASSISTANT_EVERY);
        }

        let v = view::view(&r, config, Utc::now());
        if shown.as_ref() != Some(&v) {
            shown = Some(v.clone());
            if !show(v) {
                return;
            }
        }
        thread::sleep(tasks.next().saturating_duration_since(Instant::now()));
    }
}

fn poll_closures(sources: &Sources, b: &mut bus::Bus) {
    let now = Utc::now();
    for dir in &bus::DIRECTIONS {
        for stop in dir.stops {
            // A failed check keeps the previous answer.
            match sources.stop_closed_until(stop.id, now) {
                Ok(Some(until)) => {
                    b.closed.insert(stop.id, until);
                }
                Ok(None) => {
                    b.closed.remove(stop.id);
                }
                Err(e) => log(&format!("bus: closure check {} failed: {e}", stop.id)),
            }
        }
    }
}

fn poll_bus(sources: &Sources, b: &mut bus::Bus) {
    let mut ok = true;
    for (i, dir) in bus::DIRECTIONS.iter().enumerate() {
        let (stop, skipped) = b.choose(i);
        match sources.arrivals(dir.stops[stop].id) {
            Ok(list) => {
                let mut times: Vec<_> = list
                    .into_iter()
                    .filter(|a| a.line_name == bus::LINE)
                    .filter_map(|a| a.expected_arrival)
                    .collect();
                times.sort();
                b.arrivals[i] = Some(bus::Arrivals {
                    stop,
                    skipped,
                    times,
                });
            }
            Err(e) => {
                log(&format!("bus: arrivals {} failed: {e}", dir.stops[stop].id));
                ok = false;
                if b.arrivals[i].as_ref().is_none_or(|a| a.stop != stop) {
                    b.arrivals[i] = Some(bus::Arrivals {
                        stop,
                        skipped,
                        times: vec![],
                    });
                }
            }
        }
    }
    if ok {
        b.ok_at = Some(Utc::now());
    }
}

fn poll_departures(sources: &Sources, config: &Config, r: &mut Readings) {
    let results: Vec<_> = config
        .tube_stops
        .iter()
        .map(|s| {
            sources
                .arrivals(s)
                .inspect_err(|e| log(&format!("tube departures {s}: {e}")))
                .ok()
        })
        .collect();
    if results.iter().all(Option::is_none) {
        r.tube.departures_error = true; // keep the previous list
        return;
    }
    r.tube.departures = Some(results);
    r.tube.departures_error = false;
    r.tube.departures_ok_at = Some(Utc::now());
}

/// Geocodes KIOSK_WEATHER_PLACE once, then fetches the forecast. True when it worked.
fn poll_weather(
    sources: &Sources,
    config: &Config,
    place: &mut Option<(f64, f64)>,
    r: &mut Readings,
) -> bool {
    if place.is_none()
        && let Some(query) = &config.weather_place
    {
        match sources.geocode(query) {
            Ok(found) => *place = Some((found.lat, found.lon)),
            Err(e) => {
                log(&format!("weather: geocoding failed: {e}"));
                r.weather.failing = true;
                return false;
            }
        }
    }
    let (lat, lon) = place.unwrap_or(LONDON);
    match sources.forecast(lat, lon) {
        Ok(f) => {
            r.weather.forecast = Some(f);
            r.weather.ok_at = Some(Utc::now());
            r.weather.failing = false;
            true
        }
        Err(e) => {
            log(&format!("weather: {e}"));
            r.weather.failing = true;
            false
        }
    }
}

/// Fetches the Taycan's picture when /porsche names a version we don't have.
fn poll_picture(sources: &Sources, r: &mut Readings, failed: &mut Option<(String, Instant)>) {
    let Some(Ok(car)) = &r.porsche else { return };
    let Some(path) = car.picture.clone() else {
        return;
    };
    if r.picture.as_ref().is_some_and(|p| p.path == path)
        || failed
            .as_ref()
            .is_some_and(|(p, at)| *p == path && at.elapsed() < PICTURE_RETRY)
    {
        return;
    }
    match sources
        .sidecar_file(&path)
        .and_then(|bytes| view::taycan::decode_png(&path, &bytes))
    {
        Ok(pic) => {
            r.picture = Some(pic);
            *failed = None;
        }
        Err(e) => {
            log(&format!("porsche: picture failed: {e}"));
            *failed = Some((path, Instant::now()));
        }
    }
}

/// OEVM detail files, kept between polls (they change daily).
#[derive(Default)]
struct Oevm {
    details: std::collections::HashMap<String, (Instant, crate::sources::oevm::Detail)>,
}

impl Oevm {
    /// Every site; sites in the same shard share one status file per round.
    fn poll(&mut self, sources: &Sources, config: &Config, c: &mut view::chargers::Chargers) {
        let base = &config.ev_base;
        let mut shards: std::collections::HashMap<String, Option<crate::sources::oevm::Live>> =
            std::collections::HashMap::new();
        let mut prefixes: Vec<&str> = c
            .sites
            .iter()
            .flat_map(|s| s.oevm.iter().map(|k| &k[..2]))
            .collect();
        prefixes.sort_unstable();
        prefixes.dedup();
        for prefix in prefixes {
            let keys: Vec<&str> = c
                .sites
                .iter()
                .flat_map(|s| s.oevm.iter().map(String::as_str))
                .filter(|k| k.starts_with(prefix))
                .collect();
            // A failed status file falls back to the detail file.
            let live = sources
                .oevm_live(base, prefix, &keys)
                .inspect_err(|e| log(&format!("chargers: status {prefix}: {e}")))
                .ok();
            shards.insert(prefix.to_owned(), live);
        }
        for (i, site) in c.sites.iter().enumerate() {
            let mut parts = vec![];
            let mut failed = false;
            for key in &site.oevm {
                let fresh = self
                    .details
                    .get(key)
                    .is_some_and(|(at, _)| at.elapsed() < OEVM_DETAIL_EVERY);
                if !fresh {
                    match sources.oevm_detail(base, key) {
                        Ok(d) => {
                            self.details.insert(key.clone(), (Instant::now(), d));
                        }
                        Err(e) => {
                            log(&format!("chargers: {key}: {e}"));
                            failed = true;
                            break;
                        }
                    }
                }
                let detail = &self.details[key].1;
                let live = shards.get(&key[..2]).and_then(Option::as_ref);
                parts.push(view::chargers::summarise(site, key, detail, live));
            }
            if !failed {
                c.results[i] = Some(view::chargers::merge(&parts)); // else keep the previous answer
            }
        }
    }
}
