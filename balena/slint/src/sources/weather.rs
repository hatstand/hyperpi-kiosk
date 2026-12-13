//! Open-Meteo (free, no key): KIOSK_WEATHER_PLACE geocoding and the forecast (weather.ts).

use serde::Deserialize;

use super::Sources;

/// London, when KIOSK_WEATHER_PLACE is unset or unknown.
pub const LONDON: (f64, f64) = (51.5074, -0.1278);

/// Where the place is, and why it might not be what was meant.
pub struct Located {
    pub lat: f64,
    pub lon: f64,
    #[allow(dead_code)] // read by the warnings page, which lands next
    pub problem: Option<PlaceProblem>,
}

#[allow(dead_code)]
pub enum PlaceProblem {
    NotFound,
    /// The matches' descriptions, best first; the best is used.
    Ambiguous(Vec<String>),
}

impl Sources {
    /// "Islington" or "Islington, GB": results named Islington whose country or region
    /// matches every qualifier. Ambiguous when another match is at least a tenth the
    /// size of the best (weather.ts geocode()).
    pub fn geocode(&self, query: &str) -> Result<Located, String> {
        let mut parts = query.split(',').map(str::trim);
        let name = parts.next().unwrap_or(query);
        let qualifiers: Vec<String> = parts
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase)
            .collect();
        let found: GeoResults = self.get(
            "https://geocoding-api.open-meteo.com/v1/search",
            &[
                ("name", name),
                ("count", "100"),
                ("language", "en"),
                ("format", "json"),
            ],
        )?;
        let matches: Vec<Place> = found
            .results
            .into_iter()
            .filter(|g| {
                qualifiers
                    .iter()
                    .all(|q| g.fields().any(|f| f.eq_ignore_ascii_case(q)))
            })
            .collect();
        let Some(best) = matches.first() else {
            return Ok(Located {
                lat: LONDON.0,
                lon: LONDON.1,
                problem: Some(PlaceProblem::NotFound),
            });
        };
        let best_pop = best.population.unwrap_or(0);
        let ambiguous = matches[1..]
            .iter()
            .any(|g| g.population.unwrap_or(0) * 10 >= best_pop);
        Ok(Located {
            lat: best.latitude,
            lon: best.longitude,
            problem: ambiguous.then(|| {
                PlaceProblem::Ambiguous(matches.iter().take(3).map(Place::describe).collect())
            }),
        })
    }

    pub fn forecast(&self, lat: f64, lon: f64) -> Result<Forecast, String> {
        let (lat, lon) = (lat.to_string(), lon.to_string());
        self.get(
            "https://api.open-meteo.com/v1/forecast",
            &[
                ("latitude", &lat),
                ("longitude", &lon),
                ("timezone", "auto"),
                ("forecast_days", "2"),
                ("timeformat", "unixtime"),
                ("current", "temperature_2m,weather_code,is_day"),
                ("hourly", "temperature_2m,precipitation_probability"),
                ("daily", "temperature_2m_max,temperature_2m_min"),
            ],
        )
    }
}

#[derive(Deserialize)]
struct GeoResults {
    #[serde(default)]
    results: Vec<Place>,
}

#[derive(Deserialize)]
struct Place {
    name: String,
    latitude: f64,
    longitude: f64,
    country_code: Option<String>,
    country: Option<String>,
    admin1: Option<String>,
    admin2: Option<String>,
    admin3: Option<String>,
    admin4: Option<String>,
    population: Option<u64>,
}

impl Place {
    fn fields(&self) -> impl Iterator<Item = &str> {
        [
            &self.country_code,
            &self.country,
            &self.admin1,
            &self.admin2,
            &self.admin3,
            &self.admin4,
        ]
        .into_iter()
        .filter_map(|f| f.as_deref())
    }

    /// "Richmond, England, GB"
    fn describe(&self) -> String {
        [
            Some(self.name.as_str()),
            self.admin1.as_deref(),
            self.country_code.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Forecast {
    pub current: Current,
    #[serde(default)]
    pub hourly: Hourly,
    #[serde(default)]
    pub daily: Daily,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Current {
    pub temperature_2m: Option<f64>,
    pub weather_code: i32,
    pub is_day: i32,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Hourly {
    /// Unix seconds.
    pub time: Vec<i64>,
    pub temperature_2m: Vec<Option<f64>>,
    pub precipitation_probability: Vec<Option<f64>>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Daily {
    pub temperature_2m_max: Vec<Option<f64>>,
    pub temperature_2m_min: Vec<Option<f64>>,
}
