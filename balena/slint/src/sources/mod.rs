//! The pages' data sources, ported from the browser tiles. Each fetch returns
//! the parsed reading or a short reason (never a URL, which can carry the TfL
//! key). Nothing here keeps state; the poller in main.rs owns the readings.

pub mod oevm;
pub mod sidecar;
pub mod tfl;
pub mod weather;

use std::time::Duration;

use serde::de::DeserializeOwned;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::config::Config;

pub struct Sources {
    agent: Agent,
    tfl_key: Option<String>,
    sidecar: String,
}

impl Sources {
    pub fn new(config: &Config) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into();
        Self {
            agent,
            tfl_key: config.tfl_key.clone(),
            sidecar: config.sidecar.clone(),
        }
    }

    fn get<T: DeserializeOwned>(&self, url: &str, query: &[(&str, &str)]) -> Result<T, String> {
        let mut req = self.agent.get(url);
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(|e| short_error(&e))?;
        resp.body_mut()
            .with_config()
            .limit(8 << 20)
            .read_json::<T>()
            .map_err(|_| "bad response".to_owned())
    }

    fn get_text(&self, url: &str) -> Result<String, String> {
        let mut resp = self.agent.get(url).call().map_err(|e| short_error(&e))?;
        resp.body_mut()
            .with_config()
            .limit(32 << 20)
            .read_to_string()
            .map_err(|_| "bad response".to_owned())
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut resp = self.agent.get(url).call().map_err(|e| short_error(&e))?;
        resp.body_mut()
            .with_config()
            .limit(4 << 20)
            .read_to_vec()
            .map_err(|_| "bad response".to_owned())
    }
}

/// "HTTP 503", "timeout", "network error".
fn short_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        ureq::Error::Timeout(_) => "timeout".into(),
        _ => "network error".into(),
    }
}
