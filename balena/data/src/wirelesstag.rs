//! Wireless Sensor Tags (wirelesstag.net) temperatures and humidity.
//!
//! Reads every tag on the account's selected Tag Manager with one call to the
//! cloud JSON API (`ethClient.asmx/GetTagList`), authenticated with an OAuth2
//! access token. `kiosk-creds login wirelesstag` (tools/creds), run once on a
//! laptop, gets the token and sets it as a balena variable, so the account
//! password never reaches the kiosk.
//!
//! Settings (balena variables on the `browser` service):
//!
//! ```text
//! WIRELESSTAG_TOKEN  OAuth2 access token (required; provider is skipped without it)
//! WIRELESSTAG_TAGS   optional comma-separated tag names, in display order;
//!                    default is every tag, in the order the API returns them
//! WIRELESSTAG_HOST   optional API base URL, default https://wirelesstag.net
//! ```
//!
//! State on /wirelesstag: `{"tags": [{"name", "uuid", "temp_c", "humidity",
//! "battery", "updated_at", "alive", "out_of_range"}]}`. `humidity` is null for
//! tags without a humidity sensor; `battery` is 0-100 or null; `updated_at` is
//! the tag's last report (ISO 8601 UTC).

use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::provider::{
    Fix, Issue, PollError, PollRecord, Provider, ProviderError, Severity, State, env, int, iso,
    num, round1,
};

const DEFAULT_HOST: &str = "https://wirelesstag.net";
const TIMEOUT: Duration = Duration::from_secs(20);

/// Battery % at or below which a tag needs a new cell.
const LOW_BATTERY_PCT: f64 = 15.0;
/// How long a tag can go without reporting (default interval is 10 minutes).
const SILENT_AFTER_S: i64 = 3 * 3600;

/// `lastComm` is a Windows FILETIME: 100 ns ticks since 1601-01-01 UTC.
const FILETIME_UNIX_EPOCH: f64 = 116_444_736_000_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub name: String,
    pub uuid: Value,
    pub temp_c: Option<f64>,
    pub humidity: Option<f64>,
    pub battery: Option<f64>,
    pub updated_at: Option<DateTime<Utc>>,
    pub alive: bool,
    pub out_of_range: bool,
}

impl Tag {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "uuid": self.uuid,
            "temp_c": self.temp_c.map_or(Value::Null, num),
            "humidity": self.humidity.map_or(Value::Null, int),
            "battery": self.battery.map_or(Value::Null, int),
            "updated_at": self.updated_at.map(iso),
            "alive": self.alive,
            "out_of_range": self.out_of_range,
        })
    }
}

#[allow(clippy::cast_possible_truncation)]
fn filetime(ticks: Option<f64>) -> Option<DateTime<Utc>> {
    let ticks = ticks.filter(|t| *t > FILETIME_UNIX_EPOCH)?;
    let seconds = (ticks - FILETIME_UNIX_EPOCH) / 10_000_000.0;
    DateTime::from_timestamp(seconds.floor() as i64, 0)
}

/// Python's truthiness, for the API's loosely typed flags.
fn truthy(v: Option<&Value>, default: bool) -> bool {
    match v {
        None => default,
        Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

pub fn parse_tag(raw: &Map<String, Value>) -> Tag {
    let number = |key: &str| raw.get(key).and_then(Value::as_f64);
    let name = match raw.get("name") {
        Some(Value::String(s)) => s.trim().to_owned(),
        _ => String::new(),
    };
    // "cap" is relative humidity on tags that have the sensor and 0 on those that don't.
    Tag {
        name,
        uuid: raw.get("uuid").cloned().unwrap_or(Value::Null),
        temp_c: number("temperature").map(round1),
        humidity: number("cap").filter(|c| *c > 0.0),
        battery: number("batteryRemaining").map(|b| b * 100.0),
        updated_at: filetime(number("lastComm")),
        alive: truthy(raw.get("alive"), true),
        out_of_range: truthy(raw.get("OutOfRange"), false),
    }
}

pub fn select_tags(tags: Vec<Tag>, wanted: &[String]) -> Vec<Tag> {
    if wanted.is_empty() {
        return tags;
    }
    wanted
        .iter()
        .filter_map(|w| {
            tags.iter()
                .rev() // the last tag of a name wins, as in a dict
                .find(|t| t.name.to_lowercase() == w.to_lowercase())
                .cloned()
        })
        .collect()
}

/// Problems only the tags know about, from the latest good poll.
#[allow(clippy::cast_possible_truncation)]
pub fn tag_issues(tags: &[Tag], now: DateTime<Utc>) -> Vec<Issue> {
    let mut issues = Vec::new();
    for t in tags {
        let name = if t.name.is_empty() { "Tag" } else { &t.name };
        if let Some(battery) = t.battery.map(f64::round_ties_even)
            && battery <= LOW_BATTERY_PCT
        {
            issues.push(Issue {
                code: format!("tag_battery_low:{name}"),
                severity: Severity::Soon,
                title: format!("{name}: Wireless Tag battery low"),
                detail: Some(format!("{}% left", battery as i64)),
                fix: Some(Fix::text(format!("Replace the battery in the {name} tag."))),
            });
        }
        let silent = t
            .updated_at
            .is_some_and(|last| (now - last).num_seconds() > SILENT_AFTER_S);
        if t.out_of_range || silent {
            issues.push(Issue {
                code: format!("tag_offline:{name}"),
                severity: Severity::Soon,
                title: format!("{name}: Wireless Tag not reporting"),
                detail: Some(
                    if t.out_of_range {
                        "Out of range of the Tag Manager"
                    } else {
                        "No reading for over 3 hours"
                    }
                    .to_owned(),
                ),
                fix: Some(Fix::text(
                    "Check the tag's battery and that it's in range of the Tag Manager.",
                )),
            });
        }
    }
    issues
}

pub struct WirelessTag {
    token: String,
    host: String,
    wanted: Vec<String>,
    /// The latest good poll, for health().
    tags: Mutex<Vec<Tag>>,
}

impl WirelessTag {
    fn get_tag_list(&self) -> Result<Vec<Value>, PollError> {
        let mut resp = crate::http::agent(TIMEOUT)
            .post(&format!("{}/ethClient.asmx/GetTagList", self.host))
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Content-Type", "application/json; charset=utf-8")
            .send("{}")?;
        let code = resp.status().as_u16();
        if code >= 400 {
            // A bad or revoked token comes back as 401, or as a 500 whose
            // ASP.NET error body says authentication failed.
            let detail = resp
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
                .unwrap_or_default()
                .to_lowercase();
            if code == 401
                || code == 403
                || detail.contains("authenticat")
                || detail.contains("sign in")
            {
                return Err(ProviderError::new(
                    "login_needed",
                    "Wireless Tag token rejected; run kiosk-creds login wirelesstag again",
                )
                .retry_after(1800)
                .into());
            }
            return Err(PollError::Failed(format!("Http{code}")));
        }
        let body: Value = resp.body_mut().read_json()?;
        match body.get("d") {
            Some(Value::Array(tags)) => Ok(tags.clone()),
            _ => Err(PollError::Failed("UnexpectedResponse".to_owned())),
        }
    }
}

impl Provider for WirelessTag {
    fn name(&self) -> &'static str {
        "wirelesstag"
    }
    fn label(&self) -> &'static str {
        "Wireless Tag"
    }
    /// The tags themselves report every 10 minutes by default.
    fn interval(&self) -> u64 {
        300
    }
    fn creds_service(&self) -> Option<&'static str> {
        Some("wirelesstag")
    }
    fn issued_at_var(&self) -> Option<&'static str> {
        Some("WIRELESSTAG_TOKEN_ISSUED_AT")
    }

    fn poll(&self) -> Result<State, PollError> {
        let tags: Vec<Tag> = self
            .get_tag_list()?
            .iter()
            .filter_map(Value::as_object)
            .map(parse_tag)
            .collect();
        let tags = select_tags(tags, &self.wanted);
        let mut state = State::new();
        state.insert(
            "tags".to_owned(),
            Value::Array(tags.iter().map(Tag::to_json).collect()),
        );
        *self
            .tags
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = tags;
        Ok(state)
    }

    fn health(&self, _record: &PollRecord) -> Vec<Issue> {
        let tags = self
            .tags
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tag_issues(&tags, Utc::now())
    }
}

pub fn create() -> Option<WirelessTag> {
    let token = env("WIRELESSTAG_TOKEN")?;
    let wanted = std::env::var("WIRELESSTAG_TAGS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    let host = env("WIRELESSTAG_HOST").unwrap_or_else(|| DEFAULT_HOST.to_owned());
    Some(WirelessTag {
        token,
        host: host.trim_end_matches('/').to_owned(),
        wanted,
        tags: Mutex::new(Vec::new()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn raw(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn parses_a_tag() {
        // 2026-12-10T12:00:00Z as a FILETIME.
        let ticks = 116_444_736_000_000_000_i64 + 1_796_904_000 * 10_000_000;
        let tag = parse_tag(&raw(json!({
            "name": " Kitchen ", "uuid": "abc", "temperature": 19.04, "cap": 55.6,
            "batteryRemaining": 0.875, "lastComm": ticks, "alive": true, "OutOfRange": false,
        })));
        assert_eq!(
            tag.to_json(),
            json!({
                "name": "Kitchen", "uuid": "abc", "temp_c": 19.0, "humidity": 56,
                "battery": 88, "updated_at": "2026-12-10T12:00:00+00:00",
                "alive": true, "out_of_range": false,
            })
        );
    }

    #[test]
    fn no_humidity_sensor_and_missing_fields() {
        let tag = parse_tag(&raw(json!({"name": "Shed", "cap": 0, "lastComm": 0})));
        let j = tag.to_json();
        assert_eq!(j["humidity"], Value::Null);
        assert_eq!(j["temp_c"], Value::Null);
        assert_eq!(j["battery"], Value::Null);
        assert_eq!(j["updated_at"], Value::Null);
        assert_eq!(j["alive"], true);
        assert_eq!(j["out_of_range"], false);
    }

    #[test]
    fn selects_tags_by_name_in_order() {
        let tags: Vec<Tag> = ["A", "b", "C"]
            .iter()
            .map(|n| parse_tag(&raw(json!({ "name": n }))))
            .collect();
        let picked = select_tags(
            tags.clone(),
            &["c".to_owned(), "x".to_owned(), "B".to_owned()],
        );
        let names: Vec<&str> = picked.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["C", "b"]);
        assert_eq!(select_tags(tags, &[]).len(), 3);
    }

    #[test]
    fn issues_for_low_battery_and_silent_or_out_of_range_tags() {
        let now = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
        let mut ok = parse_tag(&raw(json!({"name": "Ok", "batteryRemaining": 0.5})));
        ok.updated_at = Some(now);
        let mut low = ok.clone();
        low.name = "Low".to_owned();
        low.battery = Some(15.0);
        let mut silent = ok.clone();
        silent.name = "Silent".to_owned();
        silent.updated_at = Some(now - chrono::TimeDelta::hours(4));
        let mut away = ok.clone();
        away.name = "Away".to_owned();
        away.out_of_range = true;
        let issues = tag_issues(&[ok, low, silent, away], now);
        let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
        assert_eq!(
            codes,
            [
                "tag_battery_low:Low",
                "tag_offline:Silent",
                "tag_offline:Away"
            ]
        );
        assert_eq!(issues[0].detail.as_deref(), Some("15% left"));
        assert_eq!(
            issues[2].detail.as_deref(),
            Some("Out of range of the Tag Manager")
        );
    }
}
