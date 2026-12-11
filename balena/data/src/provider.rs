//! What every data provider shares: the trait, its errors, and the issues it
//! reports for the kiosk's warnings page.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value};

/// A provider's state as served on `/<name>`: a JSON object.
pub type State = Map<String, Value>;

/// How urgent an issue is. The warnings page shows the two differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Degraded, or failing on and off: worth knowing about.
    Soon,
    /// Broken until someone does something.
    NeedsYou,
}

/// What the person should do about an issue. `kind` "cli" means run
/// `kiosk-creds login <service>` on your computer (tools/creds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fix {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Fix {
    pub fn cli(service: &str) -> Self {
        Fix {
            kind: "cli",
            service: Some(service.to_owned()),
            text: None,
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Fix {
            kind: "text",
            service: None,
            text: Some(text.into()),
        }
    }
}

/// One problem for the warnings page. `code` is a short stable word; the
/// server remembers when each code was first seen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub code: String,
    pub severity: Severity,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

/// A known problem the page should show, such as an expired login.
///
/// `status` is a short machine-readable word for the page and `message` is for
/// people. `retry_after` (seconds) overrides the poll interval. `login_needed`
/// defaults to needs-you with a `kiosk-creds login` fix.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderError {
    pub status: String,
    pub message: String,
    pub retry_after: Option<u64>,
    pub severity: Option<Severity>,
    pub fix: Option<Fix>,
}

impl ProviderError {
    pub fn new(status: &str, message: &str) -> Self {
        ProviderError {
            status: status.to_owned(),
            message: message.to_owned(),
            retry_after: None,
            severity: None,
            fix: None,
        }
    }

    pub fn retry_after(mut self, seconds: u64) -> Self {
        self.retry_after = Some(seconds);
        self
    }

    pub fn severity(mut self, severity: Severity) -> Self {
        self.severity = Some(severity);
        self
    }

    pub fn fix(mut self, fix: Fix) -> Self {
        self.fix = Some(fix);
        self
    }
}

/// Why a poll failed.
#[derive(Debug)]
pub enum PollError {
    /// A known problem, shown as the provider's status.
    Known(Box<ProviderError>),
    /// Anything else. The string names the kind of failure only: messages can
    /// carry URLs with secrets or personal data.
    Failed(String),
}

impl From<ProviderError> for PollError {
    fn from(e: ProviderError) -> Self {
        PollError::Known(Box::new(e))
    }
}

impl From<ureq::Error> for PollError {
    fn from(e: ureq::Error) -> Self {
        PollError::Failed(http_failure(&e))
    }
}

impl From<serde_json::Error> for PollError {
    fn from(_: serde_json::Error) -> Self {
        PollError::Failed("BadJson".to_owned())
    }
}

impl From<std::io::Error> for PollError {
    fn from(e: std::io::Error) -> Self {
        PollError::Failed(format!("Io({:?})", e.kind()))
    }
}

/// A short name for an HTTP failure, without its URL.
pub fn http_failure(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("Http{code}"),
        ureq::Error::Timeout(_) => "Timeout".to_owned(),
        ureq::Error::HostNotFound => "HostNotFound".to_owned(),
        ureq::Error::ConnectionFailed => "ConnectionFailed".to_owned(),
        ureq::Error::Io(io) => format!("Io({:?})", io.kind()),
        ureq::Error::Tls(_) | ureq::Error::NativeTls(_) => "Tls".to_owned(),
        _ => "HttpError".to_owned(),
    }
}

/// The server's bookkeeping for one provider, handed to `Provider::health`.
#[derive(Debug, Clone, Default)]
pub struct PollRecord {
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub next_poll_at: Option<DateTime<Utc>>,
    pub consecutive_failures: u32,
    /// A known problem from the latest poll.
    pub last_error: Option<ProviderError>,
    /// The kind of the latest unexpected failure.
    pub last_failure: Option<String>,
}

/// One data source. Each runs on its own thread; `health` is called from the
/// HTTP thread, so anything it reads that `poll` writes sits behind a lock.
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// Shown on the warnings page.
    fn label(&self) -> &'static str;
    /// Seconds between polls.
    fn interval(&self) -> u64;
    /// The tools/creds service that logs in to this source, if any.
    fn creds_service(&self) -> Option<&'static str> {
        None
    }
    /// The variable `kiosk-creds` sets at login, reported as auth detail.
    fn issued_at_var(&self) -> Option<&'static str> {
        None
    }
    /// Data older than this is stale. Defaults to three poll intervals.
    fn stale_after(&self) -> u64 {
        3 * self.interval()
    }
    /// The provider's current state.
    fn poll(&self) -> Result<State, PollError>;
    /// Issues only this provider knows about, beyond the common checks. Keep
    /// it cheap: no network calls.
    fn health(&self, _record: &PollRecord) -> Vec<Issue> {
        Vec::new()
    }
    /// A file the provider serves at `/<name>/<file>`, such as a cached
    /// picture: its content type and bytes. Called from the HTTP thread, so
    /// read it from the data volume, no network calls.
    fn file(&self, _file: &str) -> Option<File> {
        None
    }
}

/// A file served by a provider (see `Provider::file`).
pub struct File {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

/// Where providers keep files across restarts: the `data` volume.
pub fn data_dir(provider: &str) -> std::io::Result<PathBuf> {
    let root = std::env::var_os("DATA_DIR").map_or_else(|| PathBuf::from("/data"), PathBuf::from);
    let dir = root.join(provider);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// A non-empty, trimmed environment variable.
pub fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Python's `round()`: ties go to the even neighbour.
pub fn round_even(x: f64) -> f64 {
    x.round_ties_even()
}

/// Round to one decimal place, as `round(x, 1)`.
pub fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

/// A JSON number from `f64`, or null when it isn't finite.
pub fn num(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// An integer-valued JSON number, as Python's `round(x)` gives.
#[allow(clippy::cast_possible_truncation)]
pub fn int(x: f64) -> Value {
    Value::from(round_even(x) as i64)
}

/// `isoformat()` of a UTC time in whole seconds: `2026-12-11T10:00:00+00:00`.
pub fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}
