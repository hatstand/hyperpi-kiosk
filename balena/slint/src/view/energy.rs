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

/// A pair cell is 116 px inside its padding, which holds three bold digits
/// and a "kWh", or five glyphs with no unit, before the value elides. So drop
/// the detail that matters least at a glance rather than shrink the type.
///
/// Today's usage: "7.3" below 10 kWh, whole kWh from there ("14"), and from
/// 100 kWh (a day with a home car charge) the unit moves up into the label.
fn kwh(k: f64) -> (String, &'static str, &'static str) {
    if k < 9.95 {
        (format!("{k:.1}"), "kWh", "Today")
    } else if k < 99.5 {
        (format!("{k:.0}"), "kWh", "Today")
    } else {
        (format!("{k:.0}"), "", "Today kWh")
    }
}

/// Cost: pence below 10 ("£2.61"), whole units from there ("£13").
fn money(c: f64, symbol: &str) -> String {
    if c < 9.995 {
        format!("{symbol}{c:.2}")
    } else {
        format!("{symbol}{c:.0}")
    }
}

/// `ha`: None before the first answer, Some(Err) when the sidecar is unreachable.
pub fn cell(ha: Option<&Result<HomeAssistant, ()>>, which: Which, now: DateTime<Utc>) -> Cell {
    let mut label = match which {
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
        Which::Today => s.energy_kwh.map(|k| {
            let (value, unit, today) = kwh(k);
            label = today;
            (value, unit.into())
        }),
        Which::Cost => s.cost.map(|c| match s.currency.as_deref() {
            Some("GBP") => (money(c, "£"), String::new()),
            Some("EUR") => (money(c, "€"), String::new()),
            Some("USD") => (money(c, "$"), String::new()),
            Some(other) => (money(c, ""), other.to_owned()),
            None => (money(c, ""), String::new()),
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
    fn today_drops_detail_as_it_grows() {
        assert_eq!(kwh(0.04), ("0.0".into(), "kWh", "Today"));
        assert_eq!(kwh(9.94), ("9.9".into(), "kWh", "Today"));
        // Would round to "10.0", four glyphs.
        assert_eq!(kwh(9.96), ("10".into(), "kWh", "Today"));
        assert_eq!(kwh(14.6), ("15".into(), "kWh", "Today"));
        assert_eq!(kwh(99.6), ("100".into(), "", "Today kWh"));
        assert_eq!(kwh(123.4), ("123".into(), "", "Today kWh"));
    }

    #[test]
    fn cost_drops_pence_from_ten() {
        assert_eq!(money(2.61, "£"), "£2.61");
        assert_eq!(money(9.996, "£"), "£10");
        assert_eq!(money(12.61, "£"), "£13");
        assert_eq!(money(123.4, "£"), "£123");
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
