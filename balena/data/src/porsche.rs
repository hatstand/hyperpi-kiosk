//! Porsche (Taycan) battery level, as the My Porsche app shows it.
//!
//! Unofficial: talks to the My Porsche app's API the way the community client
//! pyporscheconnectapi does (same client ids, endpoints and measurements).
//! Porsche can break it at any time.
//!
//! Reads the server-cached overview only, so polling never wakes the car.
//!
//! Settings (balena variables on the `browser` service):
//!
//! ```text
//! PORSCHE_TOKEN         token JSON set by `kiosk-creds login porsche` (required)
//! PORSCHE_VIN           which car, if the Porsche ID has more than one EV
//! PORSCHE_POLL_MINUTES  default 15
//! ```
//!
//! No password is stored on the device. Porsche rotates the refresh token on
//! every refresh, so the latest token is kept in the data volume
//! (`porsche/token.json`, beside `seed.sha256`, the hash of the PORSCHE_TOKEN it
//! started from). A new PORSCHE_TOKEN value wins over the saved token.
//!
//! The car's front-view picture (the transparent studio render in its own
//! colour that the My Porsche app shows) is fetched once, kept in the data
//! volume (`porsche/picture.*`) and served at `/porsche/picture`. It is fetched
//! again when the VIN changes or the copy is a month old. The state's `picture`
//! is its URL path with a version, or null until a copy exists.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::http::Response;

use crate::provider::{
    File, Fix, PollError, Provider, ProviderError, Severity, State, data_dir, env, http_failure,
};

const TOKEN_URL: &str = "https://identity.porsche.com/oauth/token";
const API_BASE_URL: &str = "https://api.ppa.porsche.com/app";
const CLIENT_ID: &str = "XhygisuebbrqQ80byOuU5VncxLIm8E6H";
const X_CLIENT_ID: &str = "41843fb4-691d-4970-85c7-2673e8ecef40";
const USER_AGENT: &str = "de.porsche.one/21.26.48-row+197861 (android)";
const TIMEOUT: Duration = Duration::from_secs(90);
/// Refresh this long before the access token runs out.
const LEEWAY_S: i64 = 60;
/// After a login failure, wait this long: repeated failed logins get a
/// Porsche ID throttled or blocked.
const LOGIN_RETRY_SECONDS: u64 = 6 * 3600;
/// Transient errors (429, 502-504, transport) on a GET are retried this often.
const RETRIES: u32 = 2;
/// Porsche's vehicle list sometimes comes back without the car for a while
/// (seen 2026-12-19). Only after this many polls in a row without an electric
/// car is it shown as `no_car`; before that the last reading stays.
const NO_CAR_POLLS: u32 = 4;

/// Only what the state needs, from the server's cached overview.
const MEASUREMENTS: &[&str] = &[
    "BATTERY_LEVEL",
    "CHARGING_RATE",
    "CHARGING_SETTINGS",
    "CHARGING_SUMMARY",
    "DEPARTURES",
    "E_RANGE",
    "GLOBAL_TIMESTAMP",
    "LOCK_STATE_VEHICLE",
    "RANGE",
];

/// The picture: which view, at what size (the renderer scales to fit).
const PICTURE_VIEW: &str = "frontView";
const PICTURE_SIZE: &[(&str, &str)] = &[("width", "400"), ("height", "225"), ("format", "png")];
/// Fetch the picture again after this long, in case Porsche re-renders it.
const PICTURE_MAX_AGE_S: i64 = 30 * 86_400;
/// After a failed picture fetch, wait this long before the next try.
const PICTURE_RETRY_S: i64 = 6 * 3600;
const PICTURE_MAX_BYTES: u64 = 4 << 20;

type Token = Map<String, Value>;

fn login_expired() -> PollError {
    ProviderError::new("login_needed", "Porsche login expired")
        .retry_after(LOGIN_RETRY_SECONDS)
        .into()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

/// Token JSON with an `expires_at` (unix seconds), as the Python client keeps it.
fn normalise(mut token: Token, now: i64) -> Token {
    let expires_at = token.get("expires_at").and_then(Value::as_f64);
    if expires_at.is_none_or(|e| e == 0.0)
        && let Some(expires_in) = token.get("expires_in").and_then(Value::as_f64)
        && expires_in != 0.0
    {
        #[allow(clippy::cast_possible_truncation)]
        token.insert(
            "expires_at".to_owned(),
            Value::from(now + expires_in as i64),
        );
    }
    token
}

/// None: no expiry recorded, so refresh to be safe.
fn is_expired(token: &Token, now: i64) -> Option<bool> {
    let expires_at = token.get("expires_at").and_then(Value::as_f64)?;
    if expires_at == 0.0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    Some(expires_at - (LEEWAY_S as f64) < now as f64)
}

fn str_field<'a>(token: &'a Token, key: &str) -> Option<&'a str> {
    token
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn is_transient(code: u16) -> bool {
    matches!(code, 429 | 502 | 503 | 504)
}

pub struct Porsche {
    seed: String,
    vin: Option<String>,
    interval: u64,
    dir: PathBuf,
    /// Serialises polls' use of the token file (there's only one poller, but
    /// the token must never be refreshed twice at once).
    token_lock: Mutex<()>,
    /// Polls in a row whose vehicle list had no electric car.
    no_car_polls: AtomicU32,
}

impl Porsche {
    fn load_token(&self) -> Result<Token, PollError> {
        let token_file = self.dir.join("token.json");
        let seed_file = self.dir.join("seed.sha256");
        let seed_hash = format!("{:x}", Sha256::digest(self.seed.as_bytes()));
        let same_seed = fs::read_to_string(&seed_file).is_ok_and(|s| s.trim() == seed_hash);
        if same_seed && let Ok(text) = fs::read_to_string(&token_file) {
            let token: Token = serde_json::from_str(&text)?;
            return Ok(token);
        }
        // A new seed: start from it.
        let token: Token = serde_json::from_str(&self.seed).map_err(|_| login_expired())?;
        let token = normalise(token, Utc::now().timestamp());
        self.save_token(&token)?;
        write_private(&seed_file, &seed_hash)?;
        Ok(token)
    }

    fn save_token(&self, token: &Token) -> std::io::Result<()> {
        let text = serde_json::to_string(token).map_err(std::io::Error::other)?;
        write_private(&self.dir.join("token.json"), &text)
    }

    /// Swap the refresh token for a new access token, or fail with login_needed.
    fn refresh(agent: &Agent, token: &mut Token) -> Result<(), PollError> {
        let Some(refresh_token) = str_field(token, "refresh_token").map(str::to_owned) else {
            return Err(login_expired());
        };
        let mut attempt = 0;
        let mut resp = loop {
            let result = agent
                .post(TOKEN_URL)
                .header("User-Agent", USER_AGENT)
                .header("X-Client-ID", X_CLIENT_ID)
                .send_form([
                    ("client_id", CLIENT_ID),
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh_token.as_str()),
                ]);
            match result {
                Ok(r) if is_transient(r.status().as_u16()) && attempt < RETRIES => {}
                Ok(r) => break r,
                Err(e) if attempt < RETRIES => {
                    let _ = e;
                }
                Err(e) => return Err(e.into()),
            }
            attempt += 1;
            thread::sleep(Duration::from_secs(2 << attempt));
        };
        let code = resp.status().as_u16();
        // 403: the refresh token is no longer accepted.
        if code == 403 {
            return Err(login_expired());
        }
        if code >= 400 {
            return Err(PollError::Failed(format!("TokenHttp{code}")));
        }
        let fresh: Token = resp.body_mut().read_json()?;
        if str_field(&fresh, "access_token").is_none() {
            return Err(login_expired());
        }
        let now = Utc::now().timestamp();
        token.extend(fresh);
        token.remove("expires_at");
        *token = normalise(std::mem::take(token), now);
        Ok(())
    }

    /// GET from the API with the token, refreshing it once on a 401.
    fn get(agent: &Agent, token: &mut Token, path: &str) -> Result<Value, PollError> {
        let mut reauthed = false;
        let mut attempt = 0;
        loop {
            let access = str_field(token, "access_token").unwrap_or("").to_owned();
            let result = agent
                .get(&format!("{API_BASE_URL}{path}"))
                .header("User-Agent", USER_AGENT)
                .header("X-Client-ID", X_CLIENT_ID)
                .header("Authorization", &format!("Bearer {access}"))
                .call();
            let mut resp: Response<ureq::Body> = match result {
                Ok(r) => r,
                Err(_) if attempt < RETRIES => {
                    attempt += 1;
                    thread::sleep(Duration::from_secs(2 << attempt));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let code = resp.status().as_u16();
            if code == 401 && !reauthed {
                reauthed = true;
                Self::refresh(agent, token)?;
                continue;
            }
            if is_transient(code) && attempt < RETRIES {
                attempt += 1;
                thread::sleep(Duration::from_secs(2 << attempt));
                continue;
            }
            if code >= 400 {
                return Err(PollError::Failed(format!("Http{code}")));
            }
            return Ok(resp.body_mut().with_config().limit(4 << 20).read_json()?);
        }
    }

    /// The cached picture's details, if there is a copy.
    fn picture_meta(&self) -> Option<Map<String, Value>> {
        let text = fs::read_to_string(self.dir.join("picture.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// The state's `picture` field: the served path, versioned by fetch time.
    /// Fetches the picture first when there's no current copy for this car;
    /// a failure there never fails the poll.
    fn picture(&self, agent: &Agent, token: &mut Token, vin: &str) -> Value {
        let now = Utc::now().timestamp();
        let meta = self.picture_meta();
        let field = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_i64);
        let current = meta.as_ref().filter(|m| {
            m.get("vin").and_then(Value::as_str) == Some(vin)
                && field(m, "fetched_at").is_some_and(|t| now - t < PICTURE_MAX_AGE_S)
        });
        let tried_recently = meta
            .as_ref()
            .and_then(|m| field(m, "failed_at"))
            .is_some_and(|t| now - t < PICTURE_RETRY_S);
        if current.is_none()
            && !tried_recently
            && let Err(kind) = self.fetch_picture(agent, token, vin, now)
        {
            eprintln!("data: porsche: picture fetch failed ({kind})");
            // Keep any older copy; note the failure so we don't retry every poll.
            let mut m = meta.clone().unwrap_or_default();
            m.insert("failed_at".to_owned(), Value::from(now));
            if let Ok(text) = serde_json::to_string(&m) {
                let _ = write_private(&self.dir.join("picture.json"), &text);
            }
        }
        match self.picture_meta() {
            Some(m) if self.dir.join("picture.img").exists() => field(&m, "fetched_at")
                .map_or(Value::Null, |t| {
                    Value::from(format!("/porsche/picture?v={t}"))
                }),
            _ => Value::Null,
        }
    }

    fn fetch_picture(
        &self,
        agent: &Agent,
        token: &mut Token,
        vin: &str,
        now: i64,
    ) -> Result<(), String> {
        let pictures = Self::get(
            agent,
            token,
            &format!("/connect/v1/vehicles/{vin}/pictures"),
        )
        .map_err(|e| match e {
            PollError::Failed(kind) => kind,
            PollError::Known(e) => e.status,
        })?;
        let url = picture_url(&pictures, PICTURE_VIEW).ok_or("NoFrontView")?;
        let mut resp = agent
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|e| http_failure(&e))?;
        let code = resp.status().as_u16();
        if code >= 400 {
            return Err(format!("PictureHttp{code}"));
        }
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(PICTURE_MAX_BYTES)
            .read_to_vec()
            .map_err(|e| http_failure(&e))?;
        let content_type = image_type(&bytes).ok_or("NotAnImage")?;
        fs::write(self.dir.join("picture.tmp"), &bytes)
            .map_err(|e| format!("Io({:?})", e.kind()))?;
        fs::rename(self.dir.join("picture.tmp"), self.dir.join("picture.img"))
            .map_err(|e| format!("Io({:?})", e.kind()))?;
        let meta = json!({"vin": vin, "view": PICTURE_VIEW, "content_type": content_type, "fetched_at": now});
        write_private(&self.dir.join("picture.json"), &meta.to_string())
            .map_err(|e| format!("Io({:?})", e.kind()))
    }

    fn poll_with(&self, agent: &Agent, token: &mut Token) -> Result<State, PollError> {
        // Refresh here, before any call, so a dead refresh token shows as
        // login_needed rather than a failed request.
        if is_expired(token, Utc::now().timestamp()) != Some(false) {
            Self::refresh(agent, token)?;
        }
        let vehicles = Self::get(agent, token, "/connect/v1/vehicles")?;
        let Some(list) = vehicles.as_array() else {
            // Not a list at all: Porsche's side, not the account.
            return Err(PollError::Failed(format!(
                "VehiclesNotAList({})",
                json_kind(&vehicles)
            )));
        };
        let evs: Vec<&Value> = list.iter().filter(|v| is_ev(v)).collect();
        let car = evs
            .iter()
            .find(|v| {
                self.vin.is_some() && v.get("vin").and_then(Value::as_str) == self.vin.as_deref()
            })
            .or_else(|| evs.first())
            .copied();
        let Some(car) = car else {
            let polls = self.no_car_polls.fetch_add(1, Ordering::Relaxed) + 1;
            // What came back, without VINs, so the log says why.
            let shape = list_shape(list);
            if polls < NO_CAR_POLLS {
                // Keep the last reading and try again at the usual interval.
                return Err(PollError::Failed(format!("NoCarInList({shape})")));
            }
            eprintln!("data: porsche: no electric car in {polls} polls ({shape})");
            return Err(
                ProviderError::new("no_car", "No electric car on this Porsche ID")
                    .severity(Severity::NeedsYou)
                    .fix(Fix::text(
                        "Check PORSCHE_VIN, or log in with the Porsche ID that owns the car",
                    ))
                    .into(),
            );
        };
        self.no_car_polls.store(0, Ordering::Relaxed);
        let vin = car.get("vin").and_then(Value::as_str).unwrap_or_default();
        let query: Vec<String> = MEASUREMENTS.iter().map(|m| format!("mf={m}")).collect();
        let status = Self::get(
            agent,
            token,
            &format!("/connect/v1/vehicles/{vin}?{}", query.join("&")),
        )?;
        let mut state = car_state(car, &status);
        state.insert("picture".to_owned(), self.picture(agent, token, vin));
        Ok(state)
    }
}

/// The transparent studio render of `view` from a /pictures response (a list
/// of `{view, url, whiteRoomAlphaUrl}`), sized for the kiosk. Falls back to
/// the plain `url` when there's no transparent one.
fn picture_url(pictures: &Value, view: &str) -> Option<String> {
    let p = pictures
        .as_array()?
        .iter()
        .find(|p| p.get("view").and_then(Value::as_str) == Some(view))?;
    let url = ["whiteRoomAlphaUrl", "url"].iter().find_map(|k| {
        p.get(*k)
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
    })?;
    Some(with_size(url))
}

/// `url` with our size parameters in place of any it already has.
fn with_size(url: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut params: Vec<String> = query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .filter(|kv| {
            let key = kv.split('=').next().unwrap_or("");
            !PICTURE_SIZE.iter().any(|(k, _)| *k == key)
        })
        .map(str::to_owned)
        .collect();
    params.extend(PICTURE_SIZE.iter().map(|(k, v)| format!("{k}={v}")));
    format!("{base}?{}", params.join("&"))
}

/// The content type of PNG, JPEG or WebP bytes.
fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// A vehicle list's shape for the log: its length and each entry's engine.
fn list_shape(list: &[Value]) -> String {
    let engines: Vec<&str> = list
        .iter()
        .map(|v| {
            v.pointer("/modelType/engine")
                .and_then(Value::as_str)
                .unwrap_or("?")
        })
        .collect();
    format!("vehicles={} engines=[{}]", list.len(), engines.join(","))
}

/// The JSON type of `v`, for the log.
fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_ev(vehicle: &Value) -> bool {
    matches!(
        vehicle.pointer("/modelType/engine").and_then(Value::as_str),
        Some("BEV" | "PHEV")
    )
}

/// The enabled measurements of an overview, by key. Disabled ones (privacy
/// mode, an expired contract) and ones without a value are left out.
fn measurements(status: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for m in status
        .get("measurements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(key) = m.get("key").and_then(Value::as_str) else {
            continue;
        };
        let enabled = m.pointer("/status/isEnabled").and_then(Value::as_bool) == Some(true);
        match m.get("value") {
            Some(v) if enabled && !v.is_null() => {
                out.insert(key.to_owned(), v.clone());
            }
            _ => {}
        }
    }
    out
}

/// Porsche timestamps, with a trailing Z or an offset, as ISO 8601 with offset.
fn porsche_time(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    let t: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(s).ok()?;
    Some(t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false))
}

fn truthy_num(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| v.as_f64().is_some_and(|n| n != 0.0))
}

/// The charge target, as the My Porsche app works it out.
fn charge_target(m: &Map<String, Value>) -> Value {
    let summary = m.get("CHARGING_SUMMARY");
    let Some(summary) = summary.and_then(Value::as_object) else {
        return Value::Null;
    };
    let mut target = summary.get("minSoC").cloned().unwrap_or(Value::Null);
    let explicit = summary.get("targetSoC").filter(|v| !v.is_null());
    let mode = summary.get("mode").and_then(Value::as_str);
    if let Some(t) = explicit {
        // Newer payloads give the active target directly.
        target = t.clone();
    } else if mode == Some("PROFILE") {
        target = summary
            .get("chargingProfile")
            .and_then(|p| p.get("minSoC"))
            .cloned()
            .unwrap_or(Value::Null);
    }
    let departures = m.contains_key("DEPARTURES");
    if departures
        && explicit.is_none()
        && let Some(soc) = m
            .get("CHARGING_SETTINGS")
            .and_then(|s| truthy_num(s.get("targetSoc")))
    {
        target = soc.clone();
    }
    if !departures && mode == Some("DIRECT") && target.is_null() {
        // Direct charging leaves the target unset: it charges to 100.
        target = Value::from(100);
    }
    target
}

/// The page's state from the vehicle list entry and its overview.
pub fn car_state(car: &Value, status: &Value) -> State {
    let m = measurements(status);
    let get = |key: &str, field: &str| m.get(key).and_then(|v| v.get(field)).cloned();
    let summary = m.get("CHARGING_SUMMARY");

    let name = status
        .get("customName")
        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        .or_else(|| status.get("modelName"))
        .or_else(|| {
            car.get("customName")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        })
        .or_else(|| car.get("modelName"))
        .cloned()
        .unwrap_or(Value::from("not available"));

    // The rate is only meaningful while charging; otherwise power is 0.
    let rate = m.get("CHARGING_RATE");
    let charging = rate.is_some_and(|r| truthy_num(r.get("chargingRate")).is_some());
    let power = if charging {
        rate.and_then(|r| r.get("chargingPower"))
            .filter(|v| v.as_f64().is_some_and(|n| n != 0.0))
            .cloned()
            .unwrap_or(Value::from(0))
    } else {
        Value::from(0)
    };

    // CHARGING_SUMMARY.status, e.g. CHARGING, CHARGING_COMPLETED, NOT_CHARGING,
    // NOT_PLUGGED (values as observed by evcc's Porsche provider).
    let charging_status = summary
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_uppercase);
    let is_charging =
        charging_status.as_deref() == Some("CHARGING") || power.as_f64().unwrap_or(0.0) > 0.0;

    let range = truthy_num(get("E_RANGE", "kilometers").as_ref())
        .cloned()
        .or_else(|| get("RANGE", "kilometers"))
        .unwrap_or(Value::Null);
    let locked = get("LOCK_STATE_VEHICLE", "isLocked").filter(Value::is_boolean);

    json!({
        "name": name,
        "battery_percent": get("BATTERY_LEVEL", "percent").unwrap_or(Value::from(0)),
        "range_km": range,
        "charging": is_charging,
        "charging_status": charging_status,
        "charging_kw": power,
        "charge_target_percent": charge_target(&m),
        "charge_finish_at": porsche_time(summary.and_then(|s| s.get("targetDateTimeWithOffset"))),
        "locked": locked,
        "updated_at": porsche_time(m.get("GLOBAL_TIMESTAMP").and_then(|t| t.get("timestamp"))),
    })
    .as_object()
    .cloned()
    .unwrap_or_default()
}

impl Provider for Porsche {
    fn name(&self) -> &'static str {
        "porsche"
    }
    fn label(&self) -> &'static str {
        "Porsche Taycan"
    }
    fn interval(&self) -> u64 {
        self.interval
    }
    fn creds_service(&self) -> Option<&'static str> {
        Some("porsche")
    }
    fn issued_at_var(&self) -> Option<&'static str> {
        Some("PORSCHE_TOKEN_ISSUED_AT")
    }

    fn poll(&self) -> Result<State, PollError> {
        let _guard = self
            .token_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut token = self.load_token()?;
        let agent = crate::http::agent(TIMEOUT);
        let result = self.poll_with(&agent, &mut token);
        // Keep whatever token we ended up with: a refresh rotates the old one away.
        if str_field(&token, "access_token").is_some() {
            self.save_token(&token)?;
        }
        result
    }

    fn file(&self, file: &str) -> Option<File> {
        if file != "picture" {
            return None;
        }
        let bytes = fs::read(self.dir.join("picture.img")).ok()?;
        let content_type = image_type(&bytes)?;
        Some(File {
            content_type,
            bytes,
        })
    }
}

pub fn create() -> Result<Option<Porsche>, String> {
    let Some(seed) = env("PORSCHE_TOKEN") else {
        return Ok(None);
    };
    let minutes: u64 = env("PORSCHE_POLL_MINUTES")
        .and_then(|m| m.parse().ok())
        .unwrap_or(15);
    let dir = data_dir("porsche").map_err(|e| format!("data dir: {:?}", e.kind()))?;
    Ok(Some(Porsche {
        seed,
        vin: env("PORSCHE_VIN"),
        interval: 60 * minutes,
        dir,
        token_lock: Mutex::new(()),
        no_car_polls: AtomicU32::new(0),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview(measurements: Value) -> Value {
        json!({"vin": "WP0", "modelName": "Taycan 4S", "measurements": measurements})
    }

    fn m(key: &str, value: Value) -> Value {
        json!({"key": key, "status": {"isEnabled": true}, "value": value})
    }

    #[test]
    fn state_while_charging() {
        let car = json!({"vin": "WP0", "modelName": "Taycan 4S", "modelType": {"engine": "BEV"}});
        let status = overview(json!([
            m("BATTERY_LEVEL", json!({"percent": 64})),
            m("E_RANGE", json!({"kilometers": 250})),
            m("RANGE", json!({"kilometers": 260})),
            m("CHARGING_RATE", json!({"chargingRate": 5.5, "chargingPower": 11.2})),
            m("CHARGING_SUMMARY", json!({"status": "charging", "mode": "DIRECT", "targetSoC": 80,
                                         "targetDateTimeWithOffset": "2026-12-11T06:30:00.000+01:00"})),
            m("LOCK_STATE_VEHICLE", json!({"isLocked": true})),
            m("GLOBAL_TIMESTAMP", json!({"timestamp": "2026-12-10T22:01:02Z"})),
            {"key": "GPS_LOCATION", "status": {"isEnabled": false}},
        ]));
        assert_eq!(
            Value::Object(car_state(&car, &status)),
            json!({
                "name": "Taycan 4S", "battery_percent": 64, "range_km": 250,
                "charging": true, "charging_status": "CHARGING", "charging_kw": 11.2,
                "charge_target_percent": 80,
                "charge_finish_at": "2026-12-11T06:30:00+01:00",
                "locked": true, "updated_at": "2026-12-10T22:01:02+00:00",
            })
        );
    }

    #[test]
    fn state_while_parked() {
        let car = json!({"vin": "WP0", "modelName": "Taycan", "modelType": {"engine": "BEV"}});
        let status = json!({"vin": "WP0", "customName": "Kermit", "modelName": "Taycan", "measurements": [
            m("BATTERY_LEVEL", json!({"percent": 80})),
            m("E_RANGE", json!({"kilometers": 0})),
            m("RANGE", json!({"kilometers": 300})),
            m("CHARGING_RATE", json!({"chargingRate": 0, "chargingPower": 3})),
            m("CHARGING_SUMMARY", json!({"status": "NOT_PLUGGED", "mode": "PROFILE",
                                         "chargingProfile": {"minSoC": 30}})),
            {"key": "LOCK_STATE_VEHICLE", "status": {"isEnabled": true}, "value": null},
        ]});
        let s = Value::Object(car_state(&car, &status));
        assert_eq!(s["name"], "Kermit");
        assert_eq!(s["range_km"], 300);
        assert_eq!(s["charging"], false);
        assert_eq!(s["charging_kw"], 0);
        assert_eq!(s["charge_target_percent"], 30);
        assert_eq!(s["charge_finish_at"], Value::Null);
        assert_eq!(s["locked"], Value::Null);
        assert_eq!(s["updated_at"], Value::Null);
    }

    #[test]
    fn departures_target_and_direct_default() {
        let mut ms = Map::new();
        ms.insert(
            "CHARGING_SUMMARY".into(),
            json!({"mode": "TIMER", "minSoC": 50}),
        );
        ms.insert("CHARGING_SETTINGS".into(), json!({"targetSoc": 90}));
        ms.insert("DEPARTURES".into(), json!([]));
        assert_eq!(charge_target(&ms), 90);
        let mut direct = Map::new();
        direct.insert(
            "CHARGING_SUMMARY".into(),
            json!({"mode": "DIRECT", "minSoC": null}),
        );
        assert_eq!(charge_target(&direct), 100);
    }

    #[test]
    fn token_expiry() {
        let t = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(is_expired(&t(json!({})), 1000), None);
        assert_eq!(
            is_expired(&t(json!({"expires_at": 2000})), 1000),
            Some(false)
        );
        assert_eq!(
            is_expired(&t(json!({"expires_at": 1050})), 1000),
            Some(true)
        );
        let n = normalise(t(json!({"expires_in": 3600})), 1000);
        assert_eq!(n["expires_at"], 4600);
    }

    #[test]
    fn picture_url_prefers_transparent_front_view() {
        let pictures = json!([
            {"view": "sideView", "url": "https://img.example/side.png", "whiteRoomAlphaUrl": "https://img.example/side-a.png"},
            {"view": "frontView", "url": "https://img.example/front.png", "whiteRoomAlphaUrl": "https://img.example/front-a.png?width=1920&bg=none"},
        ]);
        assert_eq!(
            picture_url(&pictures, "frontView").as_deref(),
            Some("https://img.example/front-a.png?bg=none&width=400&height=225&format=png")
        );
        let plain = json!([{"view": "frontView", "url": "https://img.example/front.png"}]);
        assert_eq!(
            picture_url(&plain, "frontView").as_deref(),
            Some("https://img.example/front.png?width=400&height=225&format=png")
        );
        assert_eq!(picture_url(&json!([]), "frontView"), None);
        assert_eq!(
            picture_url(
                &json!([{"view": "frontView", "url": "http://x/y"}]),
                "frontView"
            ),
            None
        );
    }

    #[test]
    fn image_types() {
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(image_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(image_type(b"<html>"), None);
    }

    #[test]
    fn list_shapes() {
        let list = json!([{"vin": "WP0", "modelType": {"engine": "COMBUSTION"}}, {"vin": "WP1"}]);
        assert_eq!(
            list_shape(list.as_array().unwrap()),
            "vehicles=2 engines=[COMBUSTION,?]"
        );
        assert_eq!(list_shape(&[]), "vehicles=0 engines=[]");
        assert_eq!(json_kind(&json!({"error": 1})), "object");
    }

    #[test]
    fn evs_only() {
        assert!(is_ev(&json!({"modelType": {"engine": "BEV"}})));
        assert!(!is_ev(&json!({"modelType": {"engine": "COMBUSTION"}})));
    }
}
