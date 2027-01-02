//! Settings from KIOSK_* variables (balena fleet or device variables), as the
//! browser pages read them from config.js. See balena/README.md for each one.

use std::time::Duration;

use crate::units::Units;

/// The dashboard's pages, in the order they sit in the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Travel,
    Tube,
    Garage,
    Weather,
    Heating,
    Energy,
    Bindicator,
    /// Only in the strip while some source has an issue.
    Warnings,
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::Home,
        Page::Travel,
        Page::Tube,
        Page::Garage,
        Page::Weather,
        Page::Heating,
        Page::Energy,
        Page::Bindicator,
        Page::Warnings,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Travel => "travel",
            Page::Tube => "tube",
            Page::Garage => "garage",
            Page::Weather => "weather",
            Page::Heating => "heating",
            Page::Energy => "energy",
            Page::Bindicator => "bindicator",
            Page::Warnings => "warnings",
        }
    }

    pub fn from_name(name: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.name() == name)
    }
}

pub struct Config {
    /// Pages to show, in strip order. Warnings is always included; the pager
    /// leaves it out while there are no issues.
    pub pages: Vec<Page>,
    /// Back to Home after this long without a touch; None never.
    pub home_after: Option<Duration>,
    pub units: Units,
    /// KIOSK_UNITS when it isn't a unit system (shown as a warning).
    pub units_unknown: Option<String>,
    pub tfl_key: Option<String>,
    pub tube_lines: Vec<String>,
    pub tube_stops: Vec<String>,
    pub weather_place: Option<String>,
    pub sidecar: String,
    pub ev_sites: Option<String>,
    pub ev_every: Duration,
    pub ev_base: String,
}

fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Config {
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Self {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };

        // KIOSK_PAGES picks pages but never reorders them. "house" was the old local
        // heating page; Home Assistant's Heating page replaced it.
        let wanted: Vec<String> = var("KIOSK_PAGES")
            .map(|v| list(&v.to_lowercase()))
            .unwrap_or_default();
        let pages = Page::ALL
            .into_iter()
            .filter(|p| {
                *p == Page::Warnings || wanted.is_empty() || wanted.iter().any(|w| w == p.name())
            })
            .collect();

        let home_after = match var("KIOSK_HOME_AFTER_S").map(|v| v.parse::<f64>()) {
            None => Some(Duration::from_secs(120)),
            Some(Ok(s)) if s.is_finite() && s > 0.0 => Some(Duration::from_secs_f64(s)),
            Some(Ok(_)) => None,
            Some(Err(_)) => Some(Duration::from_secs(120)),
        };

        let (units, units_unknown) = Units::parse(var("KIOSK_UNITS").as_deref());
        let ev_every = var("KIOSK_EV_EVERY_S")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(900)
            .max(60);

        Self {
            pages,
            home_after,
            units,
            units_unknown,
            tfl_key: var("KIOSK_TFL_APP_KEY"),
            tube_lines: list(
                &var("KIOSK_TUBE_LINES")
                    .unwrap_or_else(|| "victoria,mildmay,windrush".into())
                    .to_lowercase(),
            ),
            tube_stops: {
                let mut stops =
                    list(&var("KIOSK_TUBE_STOP").unwrap_or_else(|| "940GZZLUHAI".into()));
                let mut seen = std::collections::HashSet::new();
                stops.retain(|s| seen.insert(s.clone()));
                stops
            },
            weather_place: var("KIOSK_WEATHER_PLACE"),
            sidecar: var("KIOSK_DATA_URL")
                .unwrap_or_else(|| "http://127.0.0.1:8081".into())
                .trim_end_matches('/')
                .to_owned(),
            ev_sites: var("KIOSK_EV_SITES"),
            ev_every: Duration::from_secs(ev_every),
            ev_base: var("KIOSK_EV_OEVM_URL")
                .unwrap_or_else(|| "https://mcrdavid.github.io/OEVM/data".into())
                .trim_end_matches('/')
                .to_owned(),
        }
    }

    pub fn shows(&self, page: Page) -> bool {
        self.pages.contains(&page)
    }

    /// The label for the weather place: the first part of KIOSK_WEATHER_PLACE, or London.
    pub fn weather_label(&self) -> String {
        self.weather_place
            .as_deref()
            .map_or("London", |p| p.split(',').next().unwrap_or(p).trim())
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Config {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        Config::from_vars(|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
    }

    #[test]
    fn defaults() {
        let c = config(&[]);
        assert_eq!(c.pages, Page::ALL.to_vec());
        assert_eq!(c.home_after, Some(Duration::from_secs(120)));
        assert_eq!(c.tube_lines, ["victoria", "mildmay", "windrush"]);
        assert_eq!(c.weather_label(), "London");
    }

    #[test]
    fn pages_keep_strip_order() {
        let c = config(&[("KIOSK_PAGES", "energy, home,house")]);
        assert_eq!(c.pages, [Page::Home, Page::Energy, Page::Warnings]);
    }

    #[test]
    fn home_after_zero_is_never() {
        assert_eq!(config(&[("KIOSK_HOME_AFTER_S", "0")]).home_after, None);
    }

    #[test]
    fn stops_are_unique() {
        let c = config(&[("KIOSK_TUBE_STOP", "940GZZLUHAI, 940GZZLUAGL,940GZZLUHAI")]);
        assert_eq!(c.tube_stops, ["940GZZLUHAI", "940GZZLUAGL"]);
    }
}
