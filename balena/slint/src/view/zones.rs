//! Heating zones (zones.ts): a row per Home Assistant heating zone (HA_ZONES),
//! up to five, each the room with a dot (green while it heats) and its
//! temperature. Targets are left out to keep five rows readable across the room.

use chrono::{DateTime, Utc};

use super::{MUTED, NORMAL, WARN};
use crate::sources::sidecar::{HomeAssistant, Zone};
use crate::units::Units;

pub const MAX_ROWS: usize = 5;
/// Generic Thermostat and Mill report at least every few minutes.
const STALE_SECS: i64 = 15 * 60;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub name: String,
    pub heating: bool,
    pub value: String,
    pub tone: i32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Zones {
    pub rows: Vec<Row>,
    pub msg: String,
}

fn stale(z: &Zone, now: DateTime<Utc>) -> bool {
    !z.ok
        || z.updated_at
            .is_some_and(|t| (now - t).num_seconds() > STALE_SECS)
}

pub fn zones(ha: Option<&Result<HomeAssistant, ()>>, units: Units, now: DateTime<Utc>) -> Zones {
    let list = match ha {
        Some(Ok(s)) => s.zones.as_slice(),
        _ => &[],
    };
    if list.is_empty() {
        let msg = match ha {
            None => "Loading…",
            Some(Err(())) => "Data service offline",
            Some(Ok(s)) if s.status == "starting" => "Loading…",
            Some(Ok(s)) if s.status == "login_needed" => "Home Assistant login needed",
            Some(Ok(_)) => "No heating zones",
        };
        return Zones {
            rows: vec![],
            msg: msg.into(),
        };
    }
    Zones {
        rows: list
            .iter()
            .take(MAX_ROWS)
            .map(|z| Row {
                name: z.name.clone(),
                heating: z.action.as_deref() == Some("heating"),
                value: units.temp(z.temp_c, 1),
                // A zone that stopped answering: its last reading in amber. Off: quieter.
                tone: if stale(z, now) {
                    WARN
                } else if z.action.as_deref() == Some("off") {
                    MUTED
                } else {
                    NORMAL
                },
            })
            .collect(),
        msg: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows() {
        let now = Utc::now();
        let zone = |name: &str, action: &str, ok: bool| Zone {
            name: name.into(),
            ok,
            updated_at: Some(now),
            temp_c: Some(19.46),
            action: Some(action.into()),
        };
        let ha = Ok(HomeAssistant {
            status: "ok".into(),
            zones: vec![
                zone("Living room", "heating", true),
                zone("Office", "off", true),
                zone("Bedroom", "idle", false),
            ],
            ..HomeAssistant::default()
        });
        let z = zones(Some(&ha), Units::Uk, now);
        assert_eq!(
            z.rows[0],
            Row {
                name: "Living room".into(),
                heating: true,
                value: "19.5".into(),
                tone: NORMAL
            }
        );
        assert_eq!((z.rows[1].tone, z.rows[2].tone), (MUTED, WARN));
        assert_eq!(zones(None, Units::Uk, now).msg, "Loading…");
    }
}
