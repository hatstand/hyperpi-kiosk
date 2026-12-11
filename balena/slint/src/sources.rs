//! The Home and Energy pages' data sources, ported from the browser tiles:
//! TfL (src/tiles/bus.ts, tube.ts), Open-Meteo (weather.ts) and the data
//! sidecar's /porsche and /homeassistant (taycan.ts, energy.ts).
//!
//! Each fetch returns the parsed reading or a short reason. Nothing here keeps
//! state; the worker in main.rs owns the latest readings.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const TFL: &str = "https://api.tfl.gov.uk";

pub struct Sources {
    agent: Agent,
    tfl_key: Option<String>,
    sidecar: String,
}

/// Settings from KIOSK_* variables, as config.js hands them to the pages.
pub struct Settings {
    pub tfl_key: Option<String>,
    pub sidecar: String,
    pub tube_lines: Vec<String>,
    pub weather_place: Option<String>,
}

impl Settings {
    pub fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Self {
            tfl_key: var("KIOSK_TFL_APP_KEY"),
            sidecar: var("KIOSK_DATA_URL")
                .unwrap_or_else(|| "http://127.0.0.1:8081".into())
                .trim_end_matches('/')
                .to_owned(),
            tube_lines: var("KIOSK_TUBE_LINES")
                .unwrap_or_else(|| "victoria,mildmay,windrush".into())
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            weather_place: var("KIOSK_WEATHER_PLACE"),
        }
    }
}

impl Sources {
    pub fn new(settings: &Settings) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Self {
            agent,
            tfl_key: settings.tfl_key.clone(),
            sidecar: settings.sidecar.clone(),
        }
    }

    fn get<T: DeserializeOwned>(&self, url: &str, query: &[(&str, &str)]) -> Result<T, String> {
        let mut req = self.agent.get(url);
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(|e| short_error(&e))?;
        resp.body_mut()
            .read_json::<T>()
            .map_err(|_| "bad response".to_owned())
    }

    fn tfl<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let url = format!("{TFL}{path}");
        match &self.tfl_key {
            Some(key) => self.get(&url, &[("app_key", key)]),
            None => self.get(&url, &[]),
        }
    }

    /// The active closure's end at a bus stop, if it's closed now.
    pub fn stop_closed_until(
        &self,
        stop: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, String> {
        let list: Vec<TflDisruption> = self.tfl(&format!("/StopPoint/{stop}/Disruption"))?;
        Ok(list
            .into_iter()
            .filter(|d| d.kind == "Closure")
            .find(|d| d.from_date <= now && now < d.to_date)
            .map(|d| d.to_date))
    }

    /// Arrival times of `line` at a stop, soonest first.
    pub fn arrivals(&self, stop: &str, line: &str) -> Result<Vec<DateTime<Utc>>, String> {
        let list: Vec<TflArrival> = self.tfl(&format!("/StopPoint/{stop}/Arrivals"))?;
        let mut times: Vec<_> = list
            .into_iter()
            .filter(|a| a.line_name == line)
            .map(|a| a.expected_arrival)
            .collect();
        times.sort();
        Ok(times)
    }

    pub fn line_status(&self, lines: &[String]) -> Result<Vec<TflLine>, String> {
        self.tfl(&format!("/Line/{}/Status", lines.join(",")))
    }

    /// Latitude and longitude for KIOSK_WEATHER_PLACE ("Islington" or "Islington, GB"):
    /// the most populous match, as weather.ts picks it (without its ambiguity warning).
    pub fn geocode(&self, place: &str) -> Result<(f64, f64), String> {
        let name = place.split(',').next().unwrap_or(place).trim();
        let found: GeoResults = self.get(
            "https://geocoding-api.open-meteo.com/v1/search",
            &[("name", name), ("count", "10")],
        )?;
        found
            .results
            .into_iter()
            .max_by_key(|g| g.population.unwrap_or(0))
            .map(|g| (g.latitude, g.longitude))
            .ok_or_else(|| "place not found".to_owned())
    }

    pub fn weather(&self, lat: f64, lon: f64) -> Result<Forecast, String> {
        let (lat, lon) = (lat.to_string(), lon.to_string());
        self.get(
            "https://api.open-meteo.com/v1/forecast",
            &[
                ("latitude", &lat),
                ("longitude", &lon),
                ("timezone", "auto"),
                ("forecast_days", "1"),
                ("current", "temperature_2m,weather_code,is_day"),
            ],
        )
    }

    pub fn porsche(&self) -> Result<Porsche, String> {
        self.get(&format!("{}/porsche", self.sidecar), &[])
    }

    pub fn home_assistant(&self) -> Result<HomeAssistant, String> {
        self.get(&format!("{}/homeassistant", self.sidecar), &[])
    }
}

/// "HTTP 503", "timeout", "network error": never the URL, which can carry the TfL key.
fn short_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        ureq::Error::Timeout(_) => "timeout".into(),
        _ => "network error".into(),
    }
}

// --- TfL ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TflDisruption {
    #[serde(rename = "type")]
    kind: String,
    from_date: DateTime<Utc>,
    to_date: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TflArrival {
    line_name: String,
    expected_arrival: DateTime<Utc>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TflLine {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub line_statuses: Vec<TflLineStatus>,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TflLineStatus {
    pub status_severity: i32,
    pub status_severity_description: String,
}

// --- Open-Meteo ----------------------------------------------------------------------

#[derive(Deserialize)]
struct GeoResults {
    #[serde(default)]
    results: Vec<GeoPlace>,
}

#[derive(Deserialize)]
struct GeoPlace {
    latitude: f64,
    longitude: f64,
    population: Option<u64>,
}

#[derive(Deserialize, Clone)]
pub struct Forecast {
    pub current: Current,
}

#[derive(Deserialize, Clone)]
pub struct Current {
    pub temperature_2m: Option<f64>,
    pub weather_code: i32,
    pub is_day: i32,
}

// --- Data sidecar (balena/data) ------------------------------------------------------

/// The sidecar's /porsche state (browser/src/types/porsche.d.ts); only what Home shows.
#[derive(Deserialize, Clone, Default)]
pub struct Porsche {
    pub status: String,
    pub name: Option<String>,
    pub battery_percent: Option<f64>,
    #[serde(default)]
    pub charging: bool,
}

/// The sidecar's /homeassistant state (browser/src/types/homeassistant.d.ts).
#[derive(Deserialize, Clone, Default)]
pub struct HomeAssistant {
    pub status: String,
    pub error: Option<String>,
    pub power_w: Option<f64>,
    pub power_at: Option<DateTime<Utc>>,
    pub energy_kwh: Option<f64>,
    pub cost: Option<f64>,
    pub currency: Option<String>,
}
