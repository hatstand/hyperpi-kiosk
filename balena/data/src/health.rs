//! Provider health for the kiosk's warnings page, served on `/health`.
//!
//! Every provider gets the same common checks, from the server's bookkeeping
//! (`PollRecord`), and may add its own through `Provider::health`. The common
//! checks report at most one issue per provider, the most direct cause first:
//!
//! 1. the latest poll failed with a `ProviderError` (e.g. `login_needed`);
//! 2. several polls in a row failed unexpectedly (`poll_failing`);
//! 3. the last good data is older than `stale_after` (`stale`), or nothing has
//!    arrived since start (`no_data`).
//!
//! The JSON is the contract with the page (balena/browser/src/types/health.d.ts).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer};

use crate::provider::{Fix, Issue, PollRecord, Provider, Severity};

const FAILURES_BEFORE_WARNING: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    Ok,
    Starting,
    Soon,
    NeedsYou,
}

/// UTC times as `2026-12-11T10:00:00Z`, as the page's other sources write them.
fn ser_time<S: Serializer>(t: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
}

#[allow(clippy::ref_option)] // serde's serialize_with signature
fn ser_opt_time<S: Serializer>(t: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
    match t {
        Some(t) => ser_time(t, s),
        None => s.serialize_none(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportedIssue {
    #[serde(flatten)]
    pub issue: Issue,
    #[serde(serialize_with = "ser_time")]
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthInfo {
    pub issued_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceHealth {
    pub source: String,
    pub label: String,
    pub state: HealthState,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_time"
    )]
    pub last_ok_at: Option<DateTime<Utc>>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_time"
    )]
    pub last_attempt_at: Option<DateTime<Utc>>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_time"
    )]
    pub next_poll_at: Option<DateTime<Utc>>,
    pub stale_after_s: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthInfo>,
    pub issues: Vec<ReportedIssue>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    #[serde(serialize_with = "ser_time")]
    pub checked_at: DateTime<Utc>,
    pub sources: Vec<SourceHealth>,
}

/// "5 min", "3 h", "2 days".
#[allow(clippy::cast_possible_truncation)]
pub fn ago(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round_ties_even() as i64;
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 48 * 60 {
        format!("{} h", (minutes as f64 / 60.0).round_ties_even() as i64)
    } else {
        format!(
            "{} days",
            (minutes as f64 / 1440.0).round_ties_even() as i64
        )
    }
}

fn seconds(d: chrono::TimeDelta) -> f64 {
    d.num_milliseconds() as f64 / 1000.0
}

/// The checks every provider gets. At most one issue.
pub fn common_issues(
    p: &dyn Provider,
    rec: &PollRecord,
    now: DateTime<Utc>,
    started_at: DateTime<Utc>,
) -> Vec<Issue> {
    if let Some(e) = &rec.last_error {
        let login = e.status == "login_needed";
        let fix = e.fix.clone().or_else(|| {
            if login {
                p.creds_service().map(Fix::cli)
            } else {
                None
            }
        });
        let severity = e.severity.unwrap_or(if login {
            Severity::NeedsYou
        } else {
            Severity::Soon
        });
        let title = if e.message.is_empty() {
            &e.status
        } else {
            &e.message
        };
        return vec![Issue {
            code: e.status.clone(),
            severity,
            title: title.clone(),
            detail: None,
            fix,
        }];
    }

    if rec.consecutive_failures >= FAILURES_BEFORE_WARNING {
        let what = rec.last_failure.as_deref().unwrap_or("unknown");
        return vec![Issue {
            code: "poll_failing".to_owned(),
            severity: Severity::Soon,
            title: "Updates failing".to_owned(),
            detail: Some(format!(
                "{} polls in a row failed ({what}).",
                rec.consecutive_failures
            )),
            fix: None,
        }];
    }

    let limit = p.stale_after() as f64;
    match rec.last_ok_at {
        Some(ok) => {
            let age = seconds(now - ok);
            if age > limit {
                return vec![Issue {
                    code: "stale".to_owned(),
                    severity: Severity::Soon,
                    title: format!("No fresh data for {}", ago(age)),
                    detail: None,
                    fix: None,
                }];
            }
        }
        None if seconds(now - started_at) > limit => {
            return vec![Issue {
                code: "no_data".to_owned(),
                severity: Severity::Soon,
                title: "No data since the kiosk started".to_owned(),
                detail: None,
                fix: None,
            }];
        }
        None => {}
    }
    Vec::new()
}

fn state_of(issues: &[ReportedIssue], rec: &PollRecord) -> HealthState {
    if issues
        .iter()
        .any(|i| i.issue.severity == Severity::NeedsYou)
    {
        HealthState::NeedsYou
    } else if !issues.is_empty() {
        HealthState::Soon
    } else if rec.last_attempt_at.is_none() {
        HealthState::Starting
    } else {
        HealthState::Ok
    }
}

/// Remembers when each issue was first seen, so "since" survives repeated checks.
#[derive(Debug, Default)]
pub struct Tracker {
    first_seen: HashMap<(String, String), DateTime<Utc>>,
}

impl Tracker {
    pub fn report(
        &mut self,
        p: &dyn Provider,
        rec: &PollRecord,
        now: DateTime<Utc>,
        started_at: DateTime<Utc>,
    ) -> SourceHealth {
        let name = p.name();
        let mut issues = common_issues(p, rec, now, started_at);
        issues.extend(p.health(rec));

        self.first_seen
            .retain(|(source, code), _| source != name || issues.iter().any(|i| &i.code == code));
        let reported: Vec<ReportedIssue> = issues
            .into_iter()
            .map(|issue| {
                let since = *self
                    .first_seen
                    .entry((name.to_owned(), issue.code.clone()))
                    .or_insert(now);
                ReportedIssue { issue, since }
            })
            .collect();

        let auth = p
            .issued_at_var()
            .and_then(|var| std::env::var(var).ok())
            .map(|issued_at| AuthInfo { issued_at });

        SourceHealth {
            source: name.to_owned(),
            label: p.label().to_owned(),
            state: state_of(&reported, rec),
            last_ok_at: rec.last_ok_at,
            last_attempt_at: rec.last_attempt_at,
            next_poll_at: rec.next_poll_at,
            stale_after_s: p.stale_after(),
            auth,
            issues: reported,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{PollError, ProviderError, State};
    use chrono::{TimeDelta, TimeZone};

    struct Fake(Vec<Issue>);

    impl Provider for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn label(&self) -> &'static str {
            "Fake source"
        }
        fn interval(&self) -> u64 {
            60
        }
        fn creds_service(&self) -> Option<&'static str> {
            Some("fake-creds")
        }
        fn poll(&self) -> Result<State, PollError> {
            Ok(State::new())
        }
        fn health(&self, _: &PollRecord) -> Vec<Issue> {
            self.0.clone()
        }
    }

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
    }

    fn report(p: &Fake, rec: &PollRecord) -> SourceHealth {
        Tracker::default().report(p, rec, t0(), t0() - TimeDelta::hours(1))
    }

    fn polled() -> PollRecord {
        PollRecord {
            last_ok_at: Some(t0()),
            last_attempt_at: Some(t0()),
            ..PollRecord::default()
        }
    }

    fn codes(h: &SourceHealth) -> Vec<&str> {
        h.issues.iter().map(|i| i.issue.code.as_str()).collect()
    }

    #[test]
    fn ok() {
        let r = report(&Fake(vec![]), &polled());
        assert_eq!(r.state, HealthState::Ok);
        assert!(r.issues.is_empty());
        assert_eq!(r.label, "Fake source");
        assert_eq!(r.stale_after_s, 180);
    }

    #[test]
    fn starting_before_first_poll() {
        let r = Tracker::default().report(&Fake(vec![]), &PollRecord::default(), t0(), t0());
        assert_eq!(r.state, HealthState::Starting);
    }

    #[test]
    fn login_needed_suggests_the_creds_cli() {
        let rec = PollRecord {
            last_error: Some(ProviderError::new("login_needed", "Login expired")),
            ..polled()
        };
        let r = report(&Fake(vec![]), &rec);
        assert_eq!(r.state, HealthState::NeedsYou);
        let issue = &r.issues[0].issue;
        assert_eq!(issue.code, "login_needed");
        assert_eq!(issue.title, "Login expired");
        assert_eq!(issue.fix, Some(Fix::cli("fake-creds")));
    }

    #[test]
    fn other_provider_errors_default_to_soon_and_keep_their_fix() {
        let err = ProviderError::new("quota", "Quota hit").fix(Fix::text("Wait until midnight"));
        let rec = PollRecord {
            last_attempt_at: Some(t0()),
            last_error: Some(err),
            ..PollRecord::default()
        };
        let r = report(&Fake(vec![]), &rec);
        assert_eq!(r.state, HealthState::Soon);
        assert_eq!(
            r.issues[0].issue.fix,
            Some(Fix::text("Wait until midnight"))
        );
    }

    #[test]
    fn repeated_failures_warn_after_two() {
        let mut rec = PollRecord {
            consecutive_failures: 1,
            last_failure: Some("Timeout".to_owned()),
            ..polled()
        };
        assert!(report(&Fake(vec![]), &rec).issues.is_empty());
        rec.consecutive_failures = 2;
        let r = report(&Fake(vec![]), &rec);
        assert_eq!(codes(&r), ["poll_failing"]);
        assert!(
            r.issues[0]
                .issue
                .detail
                .as_deref()
                .unwrap()
                .contains("Timeout")
        );
    }

    #[test]
    fn stale_after_three_intervals() {
        let mut rec = PollRecord {
            last_ok_at: Some(t0() - TimeDelta::seconds(179)),
            ..polled()
        };
        assert!(report(&Fake(vec![]), &rec).issues.is_empty());
        rec.last_ok_at = Some(t0() - TimeDelta::hours(2));
        let r = report(&Fake(vec![]), &rec);
        assert_eq!(codes(&r), ["stale"]);
        assert_eq!(r.issues[0].issue.title, "No fresh data for 2 h");
    }

    #[test]
    fn no_data_since_start() {
        let rec = PollRecord {
            last_attempt_at: Some(t0()),
            ..PollRecord::default()
        };
        assert_eq!(codes(&report(&Fake(vec![]), &rec)), ["no_data"]);
    }

    #[test]
    fn only_the_most_direct_common_issue() {
        let rec = PollRecord {
            last_ok_at: Some(t0() - TimeDelta::days(1)),
            last_attempt_at: Some(t0()),
            consecutive_failures: 5,
            last_error: Some(ProviderError::new("login_needed", "")),
            ..PollRecord::default()
        };
        let r = report(&Fake(vec![]), &rec);
        assert_eq!(codes(&r), ["login_needed"]);
        assert_eq!(r.issues[0].issue.title, "login_needed");
    }

    #[test]
    fn custom_issues_are_added_and_keep_their_since() {
        let extra = Issue {
            code: "budget_low".to_owned(),
            severity: Severity::Soon,
            title: "82% of budget".to_owned(),
            detail: Some("Resets 1 Jan".to_owned()),
            fix: None,
        };
        let p = Fake(vec![extra]);
        let mut tracker = Tracker::default();
        let start = t0() - TimeDelta::hours(1);
        let first = tracker.report(&p, &polled(), t0(), start);
        assert_eq!(first.state, HealthState::Soon);
        assert_eq!(first.issues[0].since, t0());
        let later = tracker.report(&p, &polled(), t0() + TimeDelta::minutes(1), start);
        assert_eq!(later.issues[0].since, t0());
        // Once it clears, it starts over.
        let cleared = tracker.report(&Fake(vec![]), &polled(), t0(), start);
        assert!(cleared.issues.is_empty());
        let again = tracker.report(&p, &polled(), t0() + TimeDelta::minutes(2), start);
        assert_eq!(again.issues[0].since, t0() + TimeDelta::minutes(2));
    }

    #[test]
    fn json_leaves_out_nulls_and_writes_z_times() {
        let r = report(&Fake(vec![]), &PollRecord::default());
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "source": "fake", "label": "Fake source", "state": "soon",
                "stale_after_s": 180,
                "issues": [{"code": "no_data", "severity": "soon",
                            "title": "No data since the kiosk started",
                            "since": "2026-12-10T12:00:00Z"}],
            })
        );
    }

    #[test]
    fn ago_matches_the_page() {
        assert_eq!(ago(5.0 * 60.0), "5 min");
        assert_eq!(ago(3.0 * 3600.0), "3 h");
        assert_eq!(ago(3.0 * 86400.0), "3 days");
    }
}
