//! The data sidecar (balena/data) on 127.0.0.1:8081: /porsche, /homeassistant and /health.

use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::Sources;

impl Sources {
    pub fn porsche(&self) -> Result<Porsche, String> {
        self.get(&format!("{}/porsche", self.sidecar), &[])
    }

    pub fn home_assistant(&self) -> Result<HomeAssistant, String> {
        self.get(&format!("{}/homeassistant", self.sidecar), &[])
    }

    pub fn health(&self) -> Result<crate::health::Report, String> {
        self.get(&format!("{}/health", self.sidecar), &[])
    }

    /// A file the sidecar serves, such as the Taycan's picture ("/porsche/picture?v=…").
    pub fn sidecar_file(&self, path: &str) -> Result<Vec<u8>, String> {
        self.get_bytes(&format!("{}{path}", self.sidecar))
    }
}

/// /porsche (browser/src/types/porsche.d.ts).
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Porsche {
    pub status: String,
    pub message: Option<String>,
    pub name: Option<String>,
    pub battery_percent: Option<f64>,
    pub range_km: Option<f64>,
    pub charging: bool,
    pub charging_status: Option<String>,
    pub charging_kw: Option<f64>,
    pub charge_target_percent: Option<f64>,
    pub charge_finish_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    /// Served path of the car's front-view picture, versioned by fetch time.
    pub picture: Option<String>,
}

/// /homeassistant (browser/src/types/homeassistant.d.ts).
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HomeAssistant {
    pub status: String,
    pub error: Option<String>,
    pub power_w: Option<f64>,
    pub power_at: Option<DateTime<Utc>>,
    pub energy_kwh: Option<f64>,
    pub cost: Option<f64>,
    pub currency: Option<String>,
    pub zones: Vec<Zone>,
}

/// One Home Assistant climate entity (HA_ZONES).
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Zone {
    pub name: String,
    pub ok: bool,
    pub updated_at: Option<DateTime<Utc>>,
    pub temp_c: Option<f64>,
    /// "heating" | "idle" | "off"
    pub action: Option<String>,
}
