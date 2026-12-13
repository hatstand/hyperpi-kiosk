//! Source health for the Warnings page: the data sidecar's /health merged with
//! the sources this binary polls itself (TfL, buses, weather, chargers, units).
//! Same rules as the browser's src/health.ts and the sidecar's health.rs: each
//! source gets at most one common issue (failing, stale or no data) plus its own,
//! and every issue keeps the time it was first seen until it clears.
//!
//! Owned by the poll thread, like the rest of the readings.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;

/// Two failed updates in a row before a source warns.
const FAILURES_BEFORE_WARNING: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    NeedsYou,
    Soon,
}

/// What to do: `kind` "cli" means run `kiosk-creds login <service>` on the laptop.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Fix {
    pub kind: String,
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

impl Fix {
    /// The command to run, for a "cli" fix.
    pub fn command(&self) -> Option<String> {
        (self.kind == "cli")
            .then_some(self.service.as_ref())
            .flatten()
            .map(|s| format!("kiosk-creds login {s}"))
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Issue {
    pub code: String,
    pub severity: Severity,
    pub title: String,
    /// First seen; the sidecar sends it, page sources get it from `Health`.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub fix: Option<Fix>,
}

impl Issue {
    pub fn new(code: &str, severity: Severity, title: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity,
            title: title.into(),
            since: None,
            detail: None,
            fix: None,
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn fix_text(mut self, text: &str) -> Self {
        self.fix = Some(Fix {
            kind: "text".into(),
            service: None,
            text: Some(text.into()),
        });
        self
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Auth {
    pub issued_at: DateTime<Utc>,
}

/// One source's report; mirrors SourceHealth in the sidecar (null fields left out).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SourceHealth {
    pub source: String,
    pub label: String,
    pub state: String,
    #[serde(default)]
    pub last_ok_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub next_poll_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub auth: Option<Auth>,
    pub issues: Vec<Issue>,
}

#[derive(Deserialize)]
pub struct Report {
    pub sources: Vec<SourceHealth>,
}

/// A source this binary polls itself.
#[derive(Clone, Copy)]
pub enum Source {
    Bus,
    Tfl,
    Weather,
    Chargers,
    Units,
}

impl Source {
    fn id(self) -> &'static str {
        match self {
            Self::Bus => "bus",
            Self::Tfl => "tfl",
            Self::Weather => "weather",
            Self::Chargers => "chargers",
            Self::Units => "units",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bus => "153 buses",
            Self::Tfl => "TfL",
            Self::Weather => "Weather",
            Self::Chargers => "EV chargers",
            Self::Units => "Units",
        }
    }
}

struct Own {
    source: Source,
    stale_after: Duration,
    last_ok: Option<DateTime<Utc>>,
    attempted: bool,
    failures: u32,
    last_failure: String,
    custom: Vec<Issue>,
}

pub struct Health {
    started: DateTime<Utc>,
    own: BTreeMap<&'static str, Own>,
    sidecar: Vec<SourceHealth>,
    sidecar_failures: u32,
    sidecar_last_ok: Option<DateTime<Utc>>,
    /// "source/code" -> first seen.
    first_seen: HashMap<String, DateTime<Utc>>,
}

pub fn ago(d: Duration) -> String {
    let mins = d.num_seconds().max(0) as f64 / 60.0;
    if mins < 60.0 {
        format!("{} min", mins.round())
    } else if mins < 48.0 * 60.0 {
        format!("{} h", (mins / 60.0).round())
    } else {
        format!("{} days", (mins / 1440.0).round())
    }
}

impl Health {
    pub fn new(now: DateTime<Utc>) -> Self {
        Self {
            started: now,
            own: BTreeMap::new(),
            sidecar: vec![],
            sidecar_failures: 0,
            sidecar_last_ok: None,
            first_seen: HashMap::new(),
        }
    }

    /// Starts tracking a source; data older than `stale_after` is stale.
    pub fn track(&mut self, source: Source, stale_after: std::time::Duration) {
        self.own.entry(source.id()).or_insert(Own {
            source,
            stale_after: Duration::from_std(stale_after).unwrap_or(Duration::MAX),
            last_ok: None,
            attempted: false,
            failures: 0,
            last_failure: String::new(),
            custom: vec![],
        });
    }

    fn get(&mut self, source: Source) -> Option<&mut Own> {
        self.own.get_mut(source.id())
    }

    /// An update worked: clears failures and staleness.
    pub fn ok(&mut self, source: Source, now: DateTime<Utc>) {
        if let Some(s) = self.get(source) {
            s.last_ok = Some(now);
            s.attempted = true;
            s.failures = 0;
        }
    }

    /// An update failed; `reason` is short and has no secrets in it.
    pub fn failed(&mut self, source: Source, reason: &str) {
        if let Some(s) = self.get(source) {
            s.attempted = true;
            s.failures += 1;
            s.last_failure = reason.into();
        }
    }

    /// Replaces the source's own issues; empty clears them.
    pub fn issues(&mut self, source: Source, list: Vec<Issue>) {
        if let Some(s) = self.get(source) {
            s.custom = list;
        }
    }

    pub fn sidecar_ok(&mut self, report: Report, now: DateTime<Utc>) {
        self.sidecar = report.sources;
        self.sidecar_failures = 0;
        self.sidecar_last_ok = Some(now);
    }

    /// Keeps the last report: its sources' issues are still true.
    pub fn sidecar_failed(&mut self) {
        self.sidecar_failures += 1;
    }

    fn common(s: &Own, started: DateTime<Utc>, now: DateTime<Utc>) -> Option<Issue> {
        if s.failures >= FAILURES_BEFORE_WARNING {
            return Some(
                Issue::new("poll_failing", Severity::Soon, "Updates failing").detail(format!(
                    "{} updates in a row failed ({}).",
                    s.failures, s.last_failure
                )),
            );
        }
        match s.last_ok {
            Some(at) if now - at > s.stale_after => Some(Issue::new(
                "stale",
                Severity::Soon,
                format!("No fresh data for {}", ago(now - at)),
            )),
            None if now - started > s.stale_after => Some(Issue::new(
                "no_data",
                Severity::Soon,
                "No data since the kiosk started",
            )),
            _ => None,
        }
    }

    /// Every source, sorted by label, with `since` on each issue.
    pub fn report(&mut self, now: DateTime<Utc>) -> Vec<SourceHealth> {
        let mut out = vec![];
        let mut live = vec![];
        for s in self.own.values() {
            let mut issues: Vec<Issue> = Self::common(s, self.started, now)
                .into_iter()
                .chain(s.custom.iter().cloned())
                .collect();
            for i in &mut issues {
                let key = format!("{}/{}", s.source.id(), i.code);
                i.since = Some(*self.first_seen.entry(key.clone()).or_insert(now));
                live.push(key);
            }
            let state = if issues.iter().any(|i| i.severity == Severity::NeedsYou) {
                "needs_you"
            } else if !issues.is_empty() {
                "soon"
            } else if s.attempted {
                "ok"
            } else {
                "starting"
            };
            out.push(SourceHealth {
                source: s.source.id().into(),
                label: s.source.label().into(),
                state: state.into(),
                last_ok_at: s.last_ok,
                next_poll_at: None,
                auth: None,
                issues,
            });
        }
        if self.sidecar_failures >= FAILURES_BEFORE_WARNING {
            let mut issue = Issue::new(
                "poll_failing",
                Severity::NeedsYou,
                "Data service not responding",
            )
            .fix_text("Check the browser service logs in the balena dashboard");
            issue.since = Some(
                *self
                    .first_seen
                    .entry("data/poll_failing".into())
                    .or_insert(now),
            );
            live.push("data/poll_failing".into());
            out.push(SourceHealth {
                source: "data".into(),
                label: "Data service".into(),
                state: "needs_you".into(),
                last_ok_at: self.sidecar_last_ok,
                next_poll_at: None,
                auth: None,
                issues: vec![issue],
            });
        }
        self.first_seen.retain(|k, _| live.contains(k));
        out.extend(self.sidecar.iter().cloned());
        out.sort_by(|a, b| a.label.cmp(&b.label));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(min: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_765_000_000 + min * 60, 0).unwrap()
    }

    fn codes(r: &[SourceHealth]) -> Vec<String> {
        r.iter()
            .flat_map(|s| s.issues.iter().map(|i| format!("{}/{}", s.source, i.code)))
            .collect()
    }

    #[test]
    fn failing_then_stale_then_clear() {
        let mut h = Health::new(at(0));
        h.track(Source::Tfl, std::time::Duration::from_secs(360));
        h.ok(Source::Tfl, at(0));
        h.failed(Source::Tfl, "HTTP 500");
        assert!(codes(&h.report(at(1))).is_empty());
        h.failed(Source::Tfl, "HTTP 500");
        let r = h.report(at(2));
        assert_eq!(codes(&r), ["tfl/poll_failing"]);
        assert_eq!(r[0].issues[0].since, Some(at(2)));
        assert_eq!(h.report(at(3))[0].issues[0].since, Some(at(2)));
        h.ok(Source::Tfl, at(4));
        assert!(codes(&h.report(at(4))).is_empty());
        assert_eq!(codes(&h.report(at(11))), ["tfl/stale"]);
        assert_eq!(
            h.report(at(11))[0].issues[0].title,
            "No fresh data for 7 min"
        );
    }

    #[test]
    fn no_data_and_sidecar_down() {
        let mut h = Health::new(at(0));
        h.track(Source::Weather, std::time::Duration::from_secs(30 * 60));
        assert!(codes(&h.report(at(10))).is_empty());
        h.sidecar_failed();
        h.sidecar_failed();
        let r = h.report(at(31));
        assert_eq!(codes(&r), ["data/poll_failing", "weather/no_data"]);
        assert_eq!(r[0].issues[0].severity, Severity::NeedsYou);
    }

    #[test]
    fn parses_sidecar_report() {
        let body = r#"{"checked_at":"2026-12-13T09:00:00Z","sources":[{"source":"porsche",
            "label":"Porsche","state":"needs_you","auth":{"issued_at":"2026-12-01T00:00:00Z"},
            "issues":[{"code":"login_needed","severity":"needs_you","title":"Porsche login expired",
            "since":"2026-12-13T08:00:00Z","fix":{"kind":"cli","service":"porsche"}}]}]}"#;
        let r: Report = serde_json::from_str(body).unwrap();
        let i = &r.sources[0].issues[0];
        assert_eq!(
            i.fix.as_ref().and_then(Fix::command).as_deref(),
            Some("kiosk-creds login porsche")
        );
        assert!(r.sources[0].auth.is_some());
    }
}
