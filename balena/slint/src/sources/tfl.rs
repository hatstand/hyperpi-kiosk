//! TfL's unified API (no key needed): 153 bus arrivals and stop closures
//! (bus.ts), tube line status and station departures (tube.ts).

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::Sources;

const API: &str = "https://api.tfl.gov.uk";

impl Sources {
    fn tfl<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let url = format!("{API}{path}");
        match &self.tfl_key {
            Some(key) => self.get(&url, &[("app_key", key)]),
            None => self.get(&url, &[]),
        }
    }

    /// The end of an active closure at a stop, if it's closed now.
    pub fn stop_closed_until(
        &self,
        stop: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<DateTime<Utc>>, String> {
        let list: Vec<Disruption> = self.tfl(&format!("/StopPoint/{stop}/Disruption"))?;
        Ok(list
            .into_iter()
            .filter(|d| d.kind == "Closure")
            .find(|d| d.from_date <= now && now < d.to_date)
            .map(|d| d.to_date))
    }

    /// Every arrival at a stop (bus or tube).
    pub fn arrivals(&self, stop: &str) -> Result<Vec<Arrival>, String> {
        self.tfl(&format!("/StopPoint/{stop}/Arrivals"))
    }

    pub fn line_status(&self, lines: &[String]) -> Result<Vec<Line>, String> {
        self.tfl(&format!("/Line/{}/Status", lines.join(",")))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Disruption {
    #[serde(rename = "type")]
    kind: String,
    from_date: DateTime<Utc>,
    to_date: DateTime<Utc>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Arrival {
    pub line_id: String,
    pub line_name: String,
    pub expected_arrival: Option<DateTime<Utc>>,
    /// e.g. "Southbound - Platform 3"
    pub platform_name: Option<String>,
    pub destination_name: Option<String>,
    pub towards: Option<String>,
    /// e.g. "Highbury & Islington Underground Station"
    pub station_name: Option<String>,
    /// Seconds.
    pub time_to_station: i64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub line_statuses: Vec<LineStatus>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LineStatus {
    pub status_severity: i32,
    pub status_severity_description: String,
}
