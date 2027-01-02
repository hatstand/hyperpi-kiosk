//! Local data server for the kiosk page.
//!
//! Some dashboard tiles need data the page can't fetch itself: APIs that need
//! secrets, logins, or a LAN the browser can't reach without CORS. Each such
//! source is a provider. This server polls every configured provider on its own
//! interval, each on its own thread, and serves its latest result as JSON:
//!
//! ```text
//! GET http://127.0.0.1:8081/            -> {"providers": [names]}
//! GET http://127.0.0.1:8081/<provider>  -> the provider's latest state
//! GET http://127.0.0.1:8081/health      -> every provider's health (see health.rs)
//! GET http://127.0.0.1:8081/<provider>/<file> -> a file the provider serves,
//!                                        such as the Taycan's picture
//! ```
//!
//! A provider's state always has "status" ("starting", "ok", or a provider
//! specific problem such as "login_needed") and "checked_at". When a poll fails
//! after an earlier success, the last good reading is kept and "error" is added,
//! so the page can show stale data with its age rather than nothing.
//!
//! To add a provider: write a module with a `Provider` impl and a
//! `create() -> Option<…>` that returns None when its settings (balena
//! variables) are missing, then add it to `configured_providers`. Secrets come
//! from balena variables at runtime, never from the repo. Anything a provider
//! must keep across restarts (such as a rotated token) goes in
//! `provider::data_dir`, on the `data` volume.

mod bindicator;
mod health;
mod homeassistant;
mod http;
mod mill;
mod porsche;
mod provider;
mod wirelesstag;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, SubsecRound, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::health::{HealthReport, Tracker};
use crate::provider::{File, PollError, PollRecord, Provider, State, iso};

/// Seconds to read a request before giving up on the client.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

fn log(msg: &str) {
    eprintln!("data: {msg}");
}

fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(0)
}

struct Entry {
    provider: Arc<dyn Provider>,
    state: State,
    record: PollRecord,
}

/// The providers, their latest states and the bookkeeping behind /health.
struct Sidecar {
    entries: BTreeMap<&'static str, Entry>,
    tracker: Tracker,
    started_at: DateTime<Utc>,
}

type Shared = Arc<Mutex<Sidecar>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Sidecar> {
    // A panic elsewhere mustn't take the server down with it.
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Sidecar {
    fn publish(&mut self, name: &str, mut state: State) {
        state.insert("checked_at".to_owned(), Value::String(iso(now())));
        if let Some(e) = self.entries.get_mut(name) {
            e.state = state;
        }
    }

    fn health(&mut self) -> HealthReport {
        let now = now();
        let mut sources = Vec::new();
        for e in self.entries.values() {
            sources.push(
                self.tracker
                    .report(e.provider.as_ref(), &e.record, now, self.started_at),
            );
        }
        HealthReport {
            checked_at: now,
            sources,
        }
    }

    fn respond(&mut self, method: &str, path: &str) -> Reply {
        if method != "GET" {
            return Reply::status(405, "Method Not Allowed");
        }
        let path = path.split('?').next().unwrap_or("").trim_matches('/');
        let (name, file) = path.split_once('/').unwrap_or((path, ""));
        let body = if name.is_empty() {
            let names: Vec<&str> = self.entries.keys().copied().collect();
            json!({ "providers": names }).to_string()
        } else if name == "health" && file.is_empty() {
            serde_json::to_string(&self.health()).unwrap_or_default()
        } else if let Some(e) = self.entries.get(name) {
            if !file.is_empty() {
                // Read outside the lock: the caller does it.
                return Reply::File(Arc::clone(&e.provider), file.to_owned());
            }
            Value::Object(e.state.clone()).to_string()
        } else {
            return Reply::status(404, "Not Found");
        };
        Reply::Body {
            code: 200,
            reason: "OK",
            content_type: "application/json",
            cache: "no-store",
            body: body.into_bytes(),
        }
    }
}

/// What to send back for one request.
enum Reply {
    Body {
        code: u16,
        reason: &'static str,
        content_type: &'static str,
        cache: &'static str,
        body: Vec<u8>,
    },
    /// A provider's file, read once the server lock is released.
    File(Arc<dyn Provider>, String),
}

impl Reply {
    fn status(code: u16, reason: &'static str) -> Self {
        Reply::Body {
            code,
            reason,
            content_type: "application/json",
            cache: "no-store",
            body: Vec::new(),
        }
    }

    /// Resolve a file reply into a body.
    fn resolve(self) -> Self {
        let Reply::File(provider, file) = self else {
            return self;
        };
        match provider.file(&file) {
            // Files are addressed by a versioned URL, so the browser may keep them.
            Some(File {
                content_type,
                bytes,
            }) => Reply::Body {
                code: 200,
                reason: "OK",
                content_type,
                cache: "max-age=86400",
                body: bytes,
            },
            None => Reply::status(404, "Not Found"),
        }
    }
}

fn status_state(status: &str) -> State {
    let mut s = State::new();
    s.insert("status".to_owned(), Value::from(status));
    s
}

/// The state after a failed poll: the last reading, if there is one, with the
/// failure's kind as `error`. Before any reading the status is `failed`, so
/// pages say the data is unavailable instead of loading forever.
fn failed_state(prev: Option<&State>, kind: &str) -> State {
    let mut s = prev.cloned().unwrap_or_default();
    if s.get("status")
        .and_then(Value::as_str)
        .is_none_or(|v| v == "starting")
    {
        s.insert("status".to_owned(), Value::from("failed"));
    }
    s.insert("error".to_owned(), Value::from(kind));
    s
}

fn run_provider(shared: &Shared, p: &Arc<dyn Provider>) {
    let name = p.name();
    lock(shared).publish(name, status_state("starting"));
    loop {
        let started = now();
        let result = p.poll();
        let mut delay = p.interval();
        {
            let mut side = lock(shared);
            match result {
                Ok(state) => {
                    let mut s = status_state("ok");
                    s.extend(state);
                    side.publish(name, s);
                    if let Some(e) = side.entries.get_mut(name) {
                        let rec = &mut e.record;
                        rec.last_ok_at = Some(started);
                        rec.last_error = None;
                        rec.last_failure = None;
                        rec.consecutive_failures = 0;
                    }
                }
                Err(PollError::Known(err)) => {
                    log(&format!("{name}: {}", err.status));
                    let mut s = status_state(&err.status);
                    s.insert("message".to_owned(), Value::from(err.message.clone()));
                    side.publish(name, s);
                    delay = err.retry_after.unwrap_or(delay);
                    if let Some(e) = side.entries.get_mut(name) {
                        let rec = &mut e.record;
                        rec.last_error = Some(*err);
                        rec.last_failure = None;
                        rec.consecutive_failures += 1;
                    }
                }
                Err(PollError::Failed(kind)) => {
                    log(&format!("{name}: poll failed ({kind})"));
                    let s = failed_state(side.entries.get(name).map(|e| &e.state), &kind);
                    side.publish(name, s);
                    if let Some(e) = side.entries.get_mut(name) {
                        let rec = &mut e.record;
                        rec.last_error = None;
                        rec.last_failure = Some(kind);
                        rec.consecutive_failures += 1;
                    }
                }
            }
            if let Some(e) = side.entries.get_mut(name) {
                e.record.last_attempt_at = Some(started);
                e.record.next_poll_at =
                    Some(now() + TimeDelta::seconds(i64::try_from(delay).unwrap_or(i64::MAX)));
            }
        }
        thread::sleep(Duration::from_secs(delay));
    }
}

/// A minimal HTTP/1.0 GET responder: one request per connection.
fn handle(shared: &Shared, stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    // Two statements, so the lock is released before a file is read.
    let reply = lock(shared).respond(method, path);
    let reply = reply.resolve();
    let Reply::Body {
        code,
        reason,
        content_type,
        cache,
        body,
    } = reply
    else {
        return Ok(());
    };
    let head = format!(
        "HTTP/1.0 {code} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Cache-Control: {cache}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let mut stream = stream;
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

fn configured_providers() -> Vec<Arc<dyn Provider>> {
    let mut out: Vec<Arc<dyn Provider>> = Vec::new();
    let mut add = |name: &str, p: Result<Option<Arc<dyn Provider>>, String>| match p {
        Ok(Some(p)) => out.push(p),
        Ok(None) => log(&format!("{name}: not configured, skipping")),
        Err(e) => log(&format!("{name}: failed to start ({e})")),
    };
    add(
        "bindicator",
        Ok(bindicator::create().map(|p| Arc::new(p) as Arc<dyn Provider>)),
    );
    add(
        "homeassistant",
        Ok(homeassistant::create().map(|p| Arc::new(p) as Arc<dyn Provider>)),
    );
    add(
        "mill",
        Ok(mill::create().map(|p| Arc::new(p) as Arc<dyn Provider>)),
    );
    add(
        "porsche",
        porsche::create().map(|p| p.map(|p| Arc::new(p) as Arc<dyn Provider>)),
    );
    add(
        "wirelesstag",
        Ok(wirelesstag::create().map(|p| Arc::new(p) as Arc<dyn Provider>)),
    );
    out
}

fn main() -> std::io::Result<()> {
    let port: u16 = std::env::var("DATA_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8081);
    let providers = configured_providers();
    let shared: Shared = Arc::new(Mutex::new(Sidecar {
        entries: providers
            .iter()
            .map(|p| {
                (
                    p.name(),
                    Entry {
                        provider: Arc::clone(p),
                        state: State::new(),
                        record: PollRecord::default(),
                    },
                )
            })
            .collect(),
        tracker: Tracker::default(),
        started_at: now(),
    }));

    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let names: Vec<&str> = providers.iter().map(|p| p.name()).collect();
    let names = if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    };
    log(&format!(
        "Serving http://127.0.0.1:{port}/ with providers: {names}"
    ));

    for p in providers {
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name(p.name().to_owned())
            .spawn(move || run_provider(&shared, &p))?;
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = Arc::clone(&shared);
        // A slow client mustn't hold up the next one.
        let spawned = thread::Builder::new().stack_size(64 * 1024).spawn(move || {
            let _ = handle(&shared, stream);
        });
        if let Err(e) = spawned {
            log(&format!("can't start a request thread ({:?})", e.kind()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_poll_keeps_the_last_reading() {
        let mut ok = status_state("ok");
        ok.insert("battery_percent".to_owned(), Value::from(64));
        let s = failed_state(Some(&ok), "Http400");
        assert_eq!(
            Value::Object(s),
            json!({"status": "ok", "battery_percent": 64, "error": "Http400"})
        );
    }

    #[test]
    fn failed_first_poll_is_not_loading() {
        let s = failed_state(Some(&status_state("starting")), "NoCarInList");
        assert_eq!(
            Value::Object(s),
            json!({"status": "failed", "error": "NoCarInList"})
        );
        assert_eq!(failed_state(None, "X")["status"], "failed");
    }
}
