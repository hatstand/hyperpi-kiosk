//! Mill panel heaters (Gen 3/4), read over their local HTTP API.
//!
//! Newer Mill heaters answer plain HTTP on the LAN with no login. This provider
//! only reads `GET /control-status` from each heater; it never sends the POSTs
//! that change a heater's settings.
//!
//! Each heater advertises itself over mDNS, but that may not resolve inside the
//! container, so addresses are a setting. Give each heater a DHCP reservation.
//!
//! Settings (balena variables on the `browser` service):
//!
//! ```text
//! MILL_HOST   comma-separated heaters, in display order, each `Name=address`
//!             or just `address` (named "Heater", "Heater 2"...). Required.
//!             For example `Living room=192.168.86.37,Bedroom=192.168.86.40`
//! ```
//!
//! State on /mill: `{"heaters": [{"name", "host", "ok", "updated_at", "temp_c",
//! "set_temp_c", "power_w", "control_pct", "mode", "open_window", "locked"}]}`.
//!
//! Heaters are polled together and one that doesn't answer doesn't hold up the
//! others: it keeps its last good reading with `ok` false (values are null if it
//! has never answered). `temp_c` is the heater's own sensor after its
//! calibration offset, to one decimal. `power_w` is what it draws right now.
//!
//! Health: each heater gets its own issue (`heater_offline:<name>`) once it has
//! missed `FAILURES_BEFORE_WARNING` polls in a row. When none of them answers,
//! the poll fails as a whole (`unreachable`) and the common checks report it.

use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use chrono::{DateTime, SubsecRound, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::provider::{
    Fix, Issue, PollError, PollRecord, Provider, ProviderError, Severity, State, int, iso, num,
    round1,
};

const TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_NAME: &str = "Heater";
/// A minute apart: one missed poll is usually Wi-Fi noise.
const FAILURES_BEFORE_WARNING: u32 = 3;

fn no_lock() -> String {
    "No lock".to_owned()
}

fn ok_status() -> String {
    "ok".to_owned()
}

/// The fields of GET /control-status this uses. Others are ignored.
#[derive(Debug, Deserialize)]
struct ControlStatus {
    ambient_temperature: f64,
    set_temperature: f64,
    current_power: f64,
    control_signal: f64,
    operation_mode: String,
    #[serde(default = "no_lock")]
    lock_active: String,
    #[serde(default)]
    open_window_active_now: String,
    #[serde(default = "ok_status")]
    status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub temp_c: f64,
    pub set_temp_c: f64,
    pub power_w: f64,
    pub control_pct: f64,
    pub mode: String,
    pub open_window: bool,
    pub locked: bool,
}

pub fn parse_status(raw: Value) -> Result<Reading, String> {
    let s: ControlStatus = serde_json::from_value(raw).map_err(|_| "BadReply".to_owned())?;
    if s.status != "ok" {
        return Err("heater reported an error".to_owned());
    }
    // "Enabled not active now" / "Disabled" / "Enabled active now"
    let window = s.open_window_active_now.to_lowercase();
    Ok(Reading {
        temp_c: round1(s.ambient_temperature),
        set_temp_c: round1(s.set_temperature),
        power_w: s.current_power,
        control_pct: s.control_signal,
        mode: s.operation_mode,
        open_window: window.contains("active now") && !window.contains("not active"),
        locked: s.lock_active.to_lowercase() != "no lock",
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heater {
    pub name: String,
    pub host: String,
}

impl Heater {
    pub fn url(&self) -> String {
        let base = if self.host.starts_with("http") {
            self.host.clone()
        } else {
            format!("http://{}", self.host)
        };
        format!("{}/control-status", base.trim_end_matches('/'))
    }
}

/// `"Living room=192.168.86.37, 192.168.86.40"` -> named heaters, in order.
pub fn parse_hosts(value: &str) -> Vec<Heater> {
    let entries: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    let mut heaters = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let (name, host) = entry.split_once('=').unwrap_or(("", entry));
        let name = match name.trim() {
            "" if entries.len() == 1 => DEFAULT_NAME.to_owned(),
            "" => format!("{DEFAULT_NAME} {}", i + 1),
            n => n.to_owned(),
        };
        if !host.trim().is_empty() {
            heaters.push(Heater {
                name,
                host: host.trim().to_owned(),
            });
        }
    }
    heaters
}

/// A heater's latest good reading and how many polls it has missed since.
#[derive(Debug, Clone, Default)]
pub struct Tracked {
    pub reading: Option<Reading>,
    pub updated_at: Option<DateTime<Utc>>,
    pub failures: u32,
}

fn heater_json(h: &Heater, t: &Tracked) -> Value {
    let r = t.reading.as_ref();
    json!({
        "name": h.name,
        "host": h.host,
        "ok": t.failures == 0,
        "updated_at": t.updated_at.map(iso),
        "temp_c": r.map(|r| num(r.temp_c)),
        "set_temp_c": r.map(|r| num(r.set_temp_c)),
        "power_w": r.map(|r| int(r.power_w)),
        "control_pct": r.map(|r| int(r.control_pct)),
        "mode": r.map(|r| r.mode.clone()),
        "open_window": r.map(|r| r.open_window),
        "locked": r.map(|r| r.locked),
    })
}

pub fn heater_issues(heaters: &[Heater], tracked: &[Tracked]) -> Vec<Issue> {
    heaters
        .iter()
        .zip(tracked)
        .filter(|(_, t)| t.failures >= FAILURES_BEFORE_WARNING)
        .map(|(h, t)| Issue {
            code: format!("heater_offline:{}", h.name),
            severity: Severity::Soon,
            title: format!("{}: Mill heater not answering", h.name),
            detail: Some(format!("{} polls in a row failed ({})", t.failures, h.host)),
            fix: Some(Fix::text(format!(
                "Check the {} heater is on and on Wi-Fi, at {}.",
                h.name, h.host
            ))),
        })
        .collect()
}

pub struct Mill {
    heaters: Vec<Heater>,
    tracked: Mutex<Vec<Tracked>>,
}

fn read(heater: &Heater) -> Result<Reading, String> {
    let mut resp = crate::http::agent(TIMEOUT)
        .get(&heater.url())
        .call()
        .map_err(|e| crate::provider::http_failure(&e))?;
    let code = resp.status().as_u16();
    if code >= 400 {
        return Err(format!("Http{code}"));
    }
    let raw: Value = resp
        .body_mut()
        .read_json()
        .map_err(|_| "BadJson".to_owned())?;
    parse_status(raw)
}

impl Provider for Mill {
    fn name(&self) -> &'static str {
        "mill"
    }
    fn label(&self) -> &'static str {
        "Mill heaters"
    }
    fn interval(&self) -> u64 {
        60
    }

    fn poll(&self) -> Result<State, PollError> {
        let results: Vec<Result<Reading, String>> = thread::scope(|s| {
            let handles: Vec<_> = self
                .heaters
                .iter()
                .map(|h| {
                    thread::Builder::new()
                        .stack_size(256 * 1024)
                        .spawn_scoped(s, move || read(h))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| match h {
                    Ok(h) => h.join().unwrap_or_else(|_| Err("Panic".to_owned())),
                    Err(e) => Err(format!("Spawn({:?})", e.kind())),
                })
                .collect()
        });
        let now = Utc::now().trunc_subsecs(0);
        let mut tracked = self
            .tracked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (t, result) in tracked.iter_mut().zip(&results) {
            match result {
                Ok(r) => {
                    t.reading = Some(r.clone());
                    t.updated_at = Some(now);
                    t.failures = 0;
                }
                Err(_) => t.failures += 1,
            }
        }
        if !results.iter().any(Result::is_ok) {
            return Err(ProviderError::new(
                "unreachable",
                "No Mill heater is answering on the LAN",
            )
            .severity(Severity::Soon)
            .fix(Fix::text(
                "Check the heaters are on and on Wi-Fi, and that MILL_HOST has their addresses.",
            ))
            .into());
        }
        let heaters = self
            .heaters
            .iter()
            .zip(tracked.iter())
            .map(|(h, t)| heater_json(h, t))
            .collect();
        let mut state = State::new();
        state.insert("heaters".to_owned(), Value::Array(heaters));
        Ok(state)
    }

    fn health(&self, record: &PollRecord) -> Vec<Issue> {
        if record.last_error.is_some() {
            return Vec::new(); // none answering: the common check already says so
        }
        let tracked = self
            .tracked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        heater_issues(&self.heaters, &tracked)
    }
}

pub fn create() -> Option<Mill> {
    let heaters = parse_hosts(&std::env::var("MILL_HOST").unwrap_or_default());
    if heaters.is_empty() {
        return None;
    }
    let tracked = Mutex::new(vec![Tracked::default(); heaters.len()]);
    Some(Mill { heaters, tracked })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real reply from a Mill Gen4 panel heater (firmware 0x261023).
    fn reply() -> Value {
        json!({
            "ambient_temperature": 19.02393913269043,
            "current_power": 293,
            "control_signal": 20,
            "lock_active": "No lock",
            "open_window_active_now": "Enabled not active now",
            "raw_ambient_temperature": 19.02393913269043,
            "set_temperature": 19,
            "switched_on": false,
            "connected_to_cloud": true,
            "operation_mode": "Weekly program",
            "status": "ok",
        })
    }

    fn with(changes: Value) -> Value {
        let mut r = reply();
        for (k, v) in changes.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    }

    #[test]
    fn parse_status_reads_the_reply() {
        let h = Heater {
            name: "Lounge".to_owned(),
            host: "10.0.0.1".to_owned(),
        };
        let t = Tracked {
            reading: Some(parse_status(reply()).unwrap()),
            updated_at: None,
            failures: 0,
        };
        assert_eq!(
            heater_json(&h, &t),
            json!({
                "name": "Lounge", "host": "10.0.0.1", "ok": true, "updated_at": null,
                "temp_c": 19.0, "set_temp_c": 19.0, "power_w": 293, "control_pct": 20,
                "mode": "Weekly program", "open_window": false, "locked": false,
            })
        );
    }

    #[test]
    fn parse_status_open_window_and_lock() {
        let s = parse_status(with(json!({
            "open_window_active_now": "Enabled active now",
            "lock_active": "Child lock",
        })))
        .unwrap();
        assert!(s.open_window);
        assert!(s.locked);
    }

    #[test]
    fn parse_status_rejects_error_and_bad_replies() {
        assert!(parse_status(with(json!({"status": "Failed"}))).is_err());
        assert!(parse_status(json!({"status": "ok"})).is_err());
    }

    #[test]
    fn never_answered_heater_has_null_values() {
        let h = Heater {
            name: "x".to_owned(),
            host: "h".to_owned(),
        };
        let j = heater_json(
            &h,
            &Tracked {
                failures: 2,
                ..Tracked::default()
            },
        );
        assert_eq!(j["ok"], false);
        assert_eq!(j["temp_c"], Value::Null);
        assert_eq!(j["mode"], Value::Null);
    }

    #[test]
    fn parses_hosts() {
        let h = |n: &str, a: &str| Heater {
            name: n.to_owned(),
            host: a.to_owned(),
        };
        assert_eq!(parse_hosts("192.168.86.37"), [h("Heater", "192.168.86.37")]);
        assert_eq!(
            parse_hosts(" Living room = 192.168.86.37 , 192.168.86.40,, "),
            [
                h("Living room", "192.168.86.37"),
                h("Heater 2", "192.168.86.40")
            ]
        );
        assert!(parse_hosts("").is_empty());
        assert_eq!(h("x", "10.0.0.1").url(), "http://10.0.0.1/control-status");
    }

    #[test]
    fn warns_per_heater_after_three_misses() {
        let heaters = parse_hosts("A=1,B=2");
        let tracked = [
            Tracked {
                failures: 2,
                ..Tracked::default()
            },
            Tracked {
                failures: 3,
                ..Tracked::default()
            },
        ];
        let issues = heater_issues(&heaters, &tracked);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "heater_offline:B");
        assert_eq!(
            issues[0].detail.as_deref(),
            Some("3 polls in a row failed (2)")
        );
    }
}
