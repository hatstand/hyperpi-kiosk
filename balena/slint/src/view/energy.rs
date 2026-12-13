//! Home energy (energy.ts): power now, and today's usage and cost, from Home
//! Assistant through the sidecar. The Home Mini reports about once a minute.

use chrono::{DateTime, Utc};

use super::{Cell, MUTED, NORMAL, WARN};
use crate::sources::sidecar::HomeAssistant;

/// Five minutes without a meter report means the reading is stuck.
const POWER_STALE_SECS: i64 = 5 * 60;

#[derive(Clone, Copy, PartialEq)]
pub enum Which {
    Power,
    Today,
    Cost,
}

/// `ha`: None before the first answer, Some(Err) when the sidecar is unreachable.
pub fn cell(ha: Option<&Result<HomeAssistant, ()>>, which: Which, now: DateTime<Utc>) -> Cell {
    let label = match which {
        Which::Power => "Using now",
        Which::Today => "Today",
        Which::Cost => "Cost",
    };
    let state = match ha {
        Some(Ok(s)) => Some(s),
        _ => None,
    };
    let value: Option<(String, String)> = state.and_then(|s| match which {
        // "812 W" below a kilowatt, "1.4 kW" above.
        Which::Power => s.power_w.map(|w| {
            if w < 1000.0 {
                (format!("{w:.0}"), "W".into())
            } else {
                (format!("{:.1}", w / 1000.0), "kW".into())
            }
        }),
        Which::Today => s.energy_kwh.map(|k| (format!("{k:.1}"), "kWh".into())),
        Which::Cost => s.cost.map(|c| match s.currency.as_deref() {
            Some("GBP") => (format!("£{c:.2}"), String::new()),
            Some("EUR") => (format!("€{c:.2}"), String::new()),
            Some("USD") => (format!("${c:.2}"), String::new()),
            Some(other) => (format!("{c:.2}"), other.to_owned()),
            None => (format!("{c:.2}"), String::new()),
        }),
    });
    match (state, value) {
        (Some(s), Some((value, unit))) => {
            let stale = s.error.is_some()
                || (which == Which::Power
                    && s.power_at
                        .is_some_and(|t| (now - t).num_seconds() > POWER_STALE_SECS));
            Cell {
                label: label.into(),
                value,
                unit,
                tone: if stale { WARN } else { NORMAL },
                ..Cell::default()
            }
        }
        // A pair cell keeps its label so the page still says what's missing.
        _ if which != Which::Power => Cell {
            label: label.into(),
            value: "--".into(),
            tone: MUTED,
            ..Cell::default()
        },
        _ => {
            let msg = match ha {
                None => "Loading…",
                Some(Err(())) => "Data service offline",
                Some(Ok(s)) => match s.status.as_str() {
                    "starting" => "Loading…",
                    "login_needed" => "Home Assistant login needed",
                    "entity_missing" => "Sensor missing",
                    _ => "No data",
                },
            };
            // No label and no unit: the hero shows the value as a message.
            Cell {
                value: msg.into(),
                tone: MUTED,
                ..Cell::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    #[test]
    fn formats_power_and_cost() {
        let now = Utc::now();
        let ha = Ok(HomeAssistant {
            status: "ok".into(),
            power_w: Some(1432.0),
            power_at: Some(now - TimeDelta::minutes(6)),
            energy_kwh: Some(7.31),
            cost: Some(2.1),
            currency: Some("GBP".into()),
            ..HomeAssistant::default()
        });
        let p = cell(Some(&ha), Which::Power, now);
        assert_eq!(
            (p.value.as_str(), p.unit.as_str(), p.tone),
            ("1.4", "kW", WARN)
        );
        assert_eq!(cell(Some(&ha), Which::Today, now).value, "7.3");
        assert_eq!(cell(Some(&ha), Which::Cost, now).value, "£2.10");
    }

    #[test]
    fn offline_says_so() {
        let now = Utc::now();
        assert_eq!(
            cell(Some(&Err(())), Which::Power, now).value,
            "Data service offline"
        );
        assert_eq!(cell(Some(&Err(())), Which::Cost, now).value, "--");
    }
}
