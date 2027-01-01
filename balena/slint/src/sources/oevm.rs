//! OEVM (github.com/MCRDavid/OEVM): UK operators' open charge point data,
//! republished as static files on GitHub Pages (chargers.ts). Per location, a
//! daily detail file and an hourly status shard shared by every location whose
//! key starts with the same two hex digits.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::value::RawValue;

use super::Sources;

impl Sources {
    /// data/loc/<key[0:2]>/<key>.json. None when OEVM has no such location: a key
    /// changes when a charger moves to another operator's feed.
    pub fn oevm_detail(&self, base: &str, key: &str) -> Result<Option<Detail>, String> {
        match self.get(&format!("{base}/loc/{}/{key}.json", &key[..2]), &[]) {
            Ok(detail) => Ok(Some(detail)),
            Err(e) if e == "HTTP 404" => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// data/live/<prefix>.json, keeping only the locations asked for (a shard
    /// holds a 256th of the country, too much to keep whole on the Pi).
    pub fn oevm_live(&self, base: &str, prefix: &str, keys: &[&str]) -> Result<Live, String> {
        let text = self.get_text(&format!("{base}/live/{prefix}.json"))?;
        let raw: RawShard<'_> =
            serde_json::from_str(&text).map_err(|_| "bad response".to_owned())?;
        let locations = keys
            .iter()
            .filter_map(|k| {
                let v = raw.locations.get(k)?;
                Some((
                    (*k).to_owned(),
                    serde_json::from_str::<LiveLocation>(v.get()).ok()?,
                ))
            })
            .collect();
        Ok(Live {
            schema_version: raw.schema_version,
            locations,
        })
    }
}

#[derive(Deserialize)]
struct RawShard<'a> {
    schema_version: Option<i64>,
    #[serde(borrow, default)]
    locations: HashMap<&'a str, &'a RawValue>,
}

/// A connector; power in kW.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Connector {
    pub max_kw: Option<f64>,
}

/// An EVSE. status is a lower case OCPI 2.2.1 value, or "working".
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Evse {
    pub uid: Option<String>,
    pub status: Option<String>,
    pub connectors: Vec<Connector>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Detail {
    pub fetched_at: Option<String>,
    pub sent_copy: Option<serde_json::Value>,
    pub location: Option<Location>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Location {
    pub provenance: Option<Provenance>,
    pub evses: Vec<Evse>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Provenance {
    pub source_id: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct LiveLocation {
    pub operator: Option<String>,
    pub fetched_at: Option<String>,
    pub evses: Option<Vec<Evse>>,
}

/// The status shard, cut down to the locations asked for.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub schema_version: Option<i64>,
    pub locations: HashMap<String, LiveLocation>,
}
