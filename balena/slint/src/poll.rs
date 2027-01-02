//! One worker thread polls every source the shown pages need, each on its own
//! interval, and hands the formatted view to the UI thread whenever it changes.
//! Only this thread touches the readings, so there is nothing to lock.

use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::config::{Config, Page};
use crate::health::{Health, Issue, Severity, Source};
use crate::sources::Sources;
use crate::sources::sidecar::Bindicator;
use crate::sources::weather::{LONDON, PlaceProblem};
use crate::view::{self, Readings, View, bus, tube};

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
/// Local and cheap; the sidecar asks the council twice a day.
const BINDICATOR_EVERY: Duration = Duration::from_secs(5 * 60);
/// Until the first answer, as at startup.
const BINDICATOR_RETRY: Duration = Duration::from_secs(30);
const HOME_ASSISTANT_EVERY: Duration = Duration::from_secs(30);
/// The sidecar's /health; also tells us when the sidecar itself is down.
const HEALTH_EVERY: Duration = Duration::from_secs(30);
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
    bindicator: Task,
    chargers: Task,
    home_assistant: Task,
    health: Task,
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
            bindicator: Task::new(any(&[Page::Home, Page::Bindicator])),
            chargers: Task::new(any(&[Page::Garage]) && c.ev_sites.is_some()),
            home_assistant: Task::new(any(&[Page::Energy, Page::Heating])),
            health: Task::new(c.shows(Page::Warnings)),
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
            &self.bindicator,
            &self.chargers,
            &self.home_assistant,
            &self.health,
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
    let (sites, listed) = view::chargers::parse_sites(config.ev_sites.as_deref());
    let charger_config = view::chargers::config_issues(config.ev_sites.as_deref(), &sites, listed);
    r.chargers.results = vec![None; sites.len()];
    r.chargers.sites = sites;
    let mut health = start_health(config, &tasks, charger_config.clone());

    loop {
        let t = Instant::now();
        if tasks.closures.ready(t) {
            poll_closures(&sources, &mut r.bus);
            tasks.closures.again(t, CLOSURES_EVERY);
        }
        if tasks.bus.ready(t) {
            poll_bus(&sources, &mut r.bus, &mut health);
            tasks.bus.again(t, BUS_EVERY);
        }
        if tasks.tube_status.ready(t) {
            let got = sources.line_status(&tube::status_lines(&config.tube_lines));
            tfl_health(&mut health, config, got.as_ref().err());
            match got {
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
            poll_departures(&sources, config, &mut r, &mut health);
            tasks.departures.again(t, DEPARTURES_EVERY);
        }
        if tasks.weather.ready(t) {
            let ok = poll_weather(&sources, config, &mut place, &mut r, &mut health);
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
        if tasks.bindicator.ready(t) {
            let b = sources.bindicator().unwrap_or_else(|e| {
                // The sidecar has no such provider until the address is set.
                let status = if e == "HTTP 404" {
                    "not_set_up"
                } else {
                    log(&format!("bindicator: {e}"));
                    "offline"
                };
                Bindicator {
                    status: status.into(),
                    ..Bindicator::default()
                }
            });
            let has_dates = |b: &Bindicator| !b.collections.is_empty();
            if has_dates(&b) || !r.bindicator.as_ref().is_some_and(has_dates) {
                r.bindicator = Some(b);
            }
            let wait = if r.bindicator.as_ref().is_some_and(has_dates) {
                BINDICATOR_EVERY
            } else {
                BINDICATOR_RETRY
            };
            tasks.bindicator.again(t, wait);
        }
        if tasks.chargers.ready(t) {
            let failed = oevm.poll(&sources, config, &mut r.chargers);
            match failed {
                Some(why) => health.failed(Source::Chargers, &why),
                None => health.ok(Source::Chargers, Utc::now()),
            }
            let mut issues = charger_config.clone();
            issues.extend(view::chargers::gone_issues(&r.chargers));
            issues.extend(view::chargers::stale_issues(&r.chargers, Utc::now()));
            health.issues(Source::Chargers, issues);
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
        if tasks.health.ready(t) {
            match sources.health() {
                Ok(report) => health.sidecar_ok(report, Utc::now()),
                Err(e) => {
                    log(&format!("health: sidecar unreachable: {e}"));
                    health.sidecar_failed();
                }
            }
            tasks.health.again(t, HEALTH_EVERY);
        }
        if config.shows(Page::Warnings) {
            r.health = health.report(Utc::now());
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

/// Tracks the sources the shown pages use, with the browser's stale times.
fn start_health(config: &Config, tasks: &Tasks, chargers: Vec<Issue>) -> Health {
    let mut h = Health::new(Utc::now());
    if tasks.bus.due.is_some() {
        h.track(Source::Bus, Duration::from_secs(bus::STALE_SECS as u64));
    }
    if tasks.tube_status.due.is_some() || tasks.departures.due.is_some() {
        h.track(Source::Tfl, 3 * TUBE_STATUS_EVERY);
    }
    if tasks.weather.due.is_some() {
        h.track(Source::Weather, 3 * WEATHER_EVERY);
    }
    if config.shows(Page::Garage) {
        h.track(Source::Chargers, 3 * config.ev_every);
        h.issues(Source::Chargers, chargers);
    }
    if let Some(raw) = &config.units_unknown {
        h.track(Source::Units, Duration::from_secs(86_400));
        h.ok(Source::Units, Utc::now());
        h.issues(
            Source::Units,
            vec![
                Issue::new("unknown_units", Severity::NeedsYou, "Unknown KIOSK_UNITS")
                    .detail(format!(
                        "KIOSK_UNITS \"{raw}\" isn't a unit system, so the kiosk shows UK units."
                    ))
                    .fix_text(
                        "Set KIOSK_UNITS in balena to uk, metric or us, or delete it for uk.",
                    ),
            ],
        );
    }
    h
}

/// One TfL request's result; a rejected app key needs you.
fn tfl_health(h: &mut Health, config: &Config, err: Option<&String>) {
    match err {
        None => {
            h.ok(Source::Tfl, Utc::now());
            h.issues(Source::Tfl, vec![]);
        }
        Some(e) => {
            h.failed(Source::Tfl, e);
            if config.tfl_key.is_some() && (e == "HTTP 401" || e == "HTTP 403") {
                h.issues(
                    Source::Tfl,
                    vec![
                        Issue::new(
                            "app_key_rejected",
                            Severity::NeedsYou,
                            "TfL app key rejected",
                        )
                        .fix_text("Check KIOSK_TFL_APP_KEY in balena device variables"),
                    ],
                );
            }
        }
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

fn poll_bus(sources: &Sources, b: &mut bus::Bus, health: &mut Health) {
    let mut failure = None;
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
                failure = Some(e);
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
    match failure {
        None => {
            b.ok_at = Some(Utc::now());
            health.ok(Source::Bus, Utc::now());
        }
        Some(e) => health.failed(Source::Bus, &e),
    }
}

fn poll_departures(sources: &Sources, config: &Config, r: &mut Readings, health: &mut Health) {
    let mut failed = None;
    let results: Vec<_> = config
        .tube_stops
        .iter()
        .map(|s| {
            sources
                .arrivals(s)
                .inspect_err(|e| {
                    log(&format!("tube departures {s}: {e}"));
                    failed.get_or_insert_with(|| e.clone());
                })
                .ok()
        })
        .collect();
    // One health result per poll: ok only if every stop answered.
    tfl_health(health, config, failed.as_ref());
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
    health: &mut Health,
) -> bool {
    if place.is_none()
        && let Some(query) = &config.weather_place
    {
        match sources.geocode(query) {
            Ok(found) => {
                *place = Some((found.lat, found.lon));
                health.issues(Source::Weather, place_issue(query, found.problem));
            }
            Err(e) => {
                log(&format!("weather: geocoding failed: {e}"));
                r.weather.failing = true;
                health.failed(Source::Weather, "geocoding failed");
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
            health.ok(Source::Weather, Utc::now());
            true
        }
        Err(e) => {
            log(&format!("weather: {e}"));
            r.weather.failing = true;
            health.failed(Source::Weather, "Open-Meteo unreachable");
            false
        }
    }
}

fn place_issue(query: &str, problem: Option<PlaceProblem>) -> Vec<Issue> {
    const FIX: &str = "Set KIOSK_WEATHER_PLACE in balena to a town or district, adding the country or region if the name is common, e.g. \"Islington, GB\" or \"Richmond, England\".";
    match problem {
        None => vec![],
        Some(PlaceProblem::NotFound) => vec![
            Issue::new(
                "unknown_place",
                Severity::NeedsYou,
                "Weather place not found",
            )
            .detail(format!(
                "No place matches KIOSK_WEATHER_PLACE \"{query}\", so the tile shows London."
            ))
            .fix_text(FIX),
        ],
        Some(PlaceProblem::Ambiguous(options)) => vec![
            Issue::new(
                "ambiguous_place",
                Severity::NeedsYou,
                "Weather place is ambiguous",
            )
            .detail(format!(
                "KIOSK_WEATHER_PLACE \"{query}\" matches several places ({}). Showing {}.",
                options.join("; "),
                options.first().map_or("the first", String::as_str)
            ))
            .fix_text(FIX),
        ],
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
    /// Returns why, when some sites failed.
    fn poll(
        &mut self,
        sources: &Sources,
        config: &Config,
        c: &mut view::chargers::Chargers,
    ) -> Option<String> {
        let mut failures = vec![];
        let mut gone = vec![];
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
                        Ok(Some(d)) => {
                            self.details.insert(key.clone(), (Instant::now(), d));
                        }
                        // Count the site's other locations without it.
                        Ok(None) => {
                            log(&format!("chargers: {key}: not in OEVM"));
                            self.details.remove(key);
                            gone.push(key.clone());
                            continue;
                        }
                        Err(e) => {
                            log(&format!("chargers: {key}: {e}"));
                            failures.push(e);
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
                // else keep the previous answer
                c.results[i] = (!parts.is_empty()).then(|| view::chargers::merge(&parts));
            }
        }
        c.gone = gone;
        (!failures.is_empty()).then(|| {
            format!(
                "{} of {} sites: {}",
                failures.len(),
                c.sites.len(),
                failures[0]
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    const LISTED: &str = "aa00000000000001";
    const MOVED: &str = "bb00000000000002";

    /// Serves LISTED's detail file and 404s everything else.
    fn oevm_server() -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let (status, body) = if request.contains(LISTED) {
                    let body = r#"{"fetched_at":"2027-01-01T04:18:02Z","location":
                        {"evses":[{"uid":"1","status":"available"}]}}"#;
                    ("200 OK", body)
                } else {
                    ("404 Not Found", "")
                };
                let n = body.len();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n{body}"
                );
            }
        });
        base
    }

    #[test]
    fn a_moved_location_does_not_blank_its_site() {
        let sites = format!(r#"[{{"oevm":["{MOVED}","{LISTED}"]}},{{"oevm":"{MOVED}"}}]"#);
        let base = oevm_server();
        let config = Config::from_vars(|name| match name {
            "KIOSK_EV_SITES" => Some(sites.clone()),
            "KIOSK_EV_OEVM_URL" => Some(base.clone()),
            _ => None,
        });
        let (sites, _) = view::chargers::parse_sites(config.ev_sites.as_deref());
        let mut c = view::chargers::Chargers {
            results: vec![None; sites.len()],
            sites,
            gone: vec![],
        };
        let failed = Oevm::default().poll(&Sources::new(&config), &config, &mut c);
        assert_eq!(failed, None);
        assert_eq!(
            c.results[0].as_ref().map(|s| (s.free, s.total)),
            Some((1, 1))
        );
        assert_eq!(c.results[1], None);
        assert_eq!(c.gone, [MOVED, MOVED]);
    }
}
