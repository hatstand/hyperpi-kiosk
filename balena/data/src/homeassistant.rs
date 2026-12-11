//! Home Assistant: home energy (power now, today's usage and cost) and heating
//! zones (each climate entity's room temperature, target and whether it heats).
//!
//! Reads three entities over Home Assistant's REST API (`GET /api/states/<id>`)
//! with a long-lived access token. It only reads. Built for the Octopus Energy
//! integration with a Home Mini (`..._current_demand`,
//! `..._current_accumulative_consumption`, `..._current_accumulative_cost`), but
//! any power, energy and monetary sensors work. Home Assistant is usually on the
//! tailnet (see entrypoint.sh), so `HA_URL` is a tailnet IP: MagicDNS is off.
//!
//! Settings (balena variables on the `browser` service), all set by
//! `kiosk-creds login homeassistant`, which finds the entities for you:
//!
//! ```text
//! HA_URL               e.g. http://100.101.102.103:8123. Required.
//! HA_TOKEN             long-lived access token. Required.
//! HA_POWER_ENTITY      power now (W or kW).
//! HA_ENERGY_ENTITY     energy used today (Wh or kWh).
//! HA_COST_ENTITY       cost today (state in currency units, e.g. GBP).
//! HA_ZONES             heating zones in display order, each `Name=climate.x`
//!                      or just `climate.x` (named by Home Assistant).
//! ```
//!
//! At least one entity or zone is required. State on /homeassistant:
//! `{"power_w", "power_at", "energy_kwh", "cost", "currency"}`; a value is null
//! while its entity is unset, `unknown` or `unavailable`. `power_at` is when Home
//! Assistant last heard the power reading, so the page can tell a stuck meter.
//! With zones, `"zones": [{"name", "entity", "ok", "updated_at", "temp_c",
//! "target_c", "action"}]`; `action` is `heating`, `idle` or `off` (null when
//! Home Assistant doesn't say). Temperatures are as Home Assistant reports them,
//! which is °C on a metric install. A zone that fails keeps its last reading
//! with `ok` false, and after three misses in a row the warnings page names it.

use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::provider::{
    Fix, Issue, PollError, PollRecord, Provider, ProviderError, Severity, State, env, int, num,
    round1,
};

const TIMEOUT: Duration = Duration::from_secs(10);

/// One entity's state as `GET /api/states/<id>` returns it (fields used only).
#[derive(Debug, Deserialize)]
pub struct EntityState {
    state: String,
    #[serde(default)]
    attributes: Attributes,
    #[serde(default)]
    last_updated: Option<String>,
    /// Home Assistant 2024.3+: also moves when the value is re-reported unchanged.
    #[serde(default)]
    last_reported: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Attributes {
    #[serde(default)]
    unit_of_measurement: Option<String>,
    #[serde(default)]
    friendly_name: Option<String>,
    // Climate entities.
    #[serde(default)]
    current_temperature: Option<f64>,
    #[serde(default)]
    temperature: Option<f64>,
    #[serde(default)]
    hvac_action: Option<String>,
}

impl EntityState {
    fn value(&self) -> Option<f64> {
        self.state.parse::<f64>().ok().filter(|v| v.is_finite())
    }

    fn unit(&self) -> &str {
        self.attributes.unit_of_measurement.as_deref().unwrap_or("")
    }

    /// Scale to the base unit: `k` (kW, kWh) x1000, `M` x1e6, else as is.
    fn scaled(&self, base: &str) -> Option<f64> {
        let v = self.value()?;
        let factor = match self.unit().strip_suffix(base)? {
            "" => 1.0,
            "k" => 1e3,
            "M" => 1e6,
            "m" => 1e-3,
            _ => return None,
        };
        Some(v * factor)
    }

    fn reported_at(&self) -> Option<&str> {
        self.last_reported
            .as_deref()
            .or(self.last_updated.as_deref())
    }
}

pub fn power_w(s: &EntityState) -> Option<f64> {
    s.scaled("W")
}

pub fn energy_kwh(s: &EntityState) -> Option<f64> {
    s.scaled("Wh").map(|wh| round1(wh / 1e3))
}

/// Cost in currency units, to the penny/cent.
pub fn cost(s: &EntityState) -> Option<f64> {
    s.value().map(|v| (v * 100.0).round() / 100.0)
}

/// The page's state from whichever entities are configured.
pub fn state_json(
    power: Option<&EntityState>,
    energy: Option<&EntityState>,
    money: Option<&EntityState>,
) -> State {
    let opt = |v: Option<f64>| v.map_or(Value::Null, num);
    let currency = money
        .map(EntityState::unit)
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    let v = json!({
        "power_w": power.and_then(power_w).map_or(Value::Null, int),
        "power_at": power.and_then(EntityState::reported_at),
        "energy_kwh": opt(energy.and_then(energy_kwh)),
        "cost": opt(money.and_then(cost)),
        "currency": currency,
    });
    match v {
        Value::Object(m) => m,
        _ => State::new(),
    }
}

/// One heating zone's latest good reading.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneReading {
    pub name: Option<String>,
    pub temp_c: Option<f64>,
    pub target_c: Option<f64>,
    pub action: Option<&'static str>,
    pub updated_at: Option<String>,
}

/// A climate entity's reading, or None while Home Assistant has it unavailable.
pub fn zone_reading(s: &EntityState) -> Option<ZoneReading> {
    if s.state == "unavailable" || s.state == "unknown" {
        return None;
    }
    let a = &s.attributes;
    // hvac_action is what it's doing now; without one, only "off" is certain.
    let action = match a.hvac_action.as_deref().or(Some(s.state.as_str())) {
        Some("heating" | "preheating") => Some("heating"),
        Some("idle" | "fan") => Some("idle"),
        Some("off") => Some("off"),
        _ => None,
    };
    Some(ZoneReading {
        name: a.friendly_name.clone(),
        temp_c: a.current_temperature.filter(|t| t.is_finite()).map(round1),
        target_c: a.temperature.filter(|t| t.is_finite()).map(round1),
        action,
        updated_at: s.reported_at().map(str::to_owned),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// From HA_ZONES; None uses Home Assistant's friendly name.
    pub name: Option<String>,
    pub entity: String,
}

/// `"Hall=climate.hall, climate.study"` -> zones, in order.
pub fn parse_zones(value: &str) -> Vec<Zone> {
    value
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .filter_map(|e| {
            let (name, entity) = e.split_once('=').unwrap_or(("", e));
            let entity = entity.trim();
            (!entity.is_empty()).then(|| Zone {
                name: Some(name.trim().to_owned()).filter(|n| !n.is_empty()),
                entity: entity.to_owned(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct ZoneTracked {
    pub reading: Option<ZoneReading>,
    pub failures: u32,
}

/// A minute and a half of misses: one is usually a restart in Home Assistant.
const FAILURES_BEFORE_WARNING: u32 = 3;

impl Zone {
    fn display(&self, t: &ZoneTracked) -> String {
        self.name
            .clone()
            .or_else(|| t.reading.as_ref().and_then(|r| r.name.clone()))
            .unwrap_or_else(|| self.entity.clone())
    }
}

pub fn zone_json(z: &Zone, t: &ZoneTracked) -> Value {
    let r = t.reading.as_ref();
    json!({
        "name": z.display(t),
        "entity": z.entity,
        "ok": t.failures == 0,
        "updated_at": r.and_then(|r| r.updated_at.clone()),
        "temp_c": r.and_then(|r| r.temp_c).map(num),
        "target_c": r.and_then(|r| r.target_c).map(num),
        "action": r.and_then(|r| r.action),
    })
}

pub fn zone_issues(zones: &[Zone], tracked: &[ZoneTracked]) -> Vec<Issue> {
    zones
        .iter()
        .zip(tracked)
        .filter(|(_, t)| t.failures >= FAILURES_BEFORE_WARNING)
        .map(|(z, t)| {
            let name = z.display(t);
            Issue {
                code: format!("zone_offline:{name}"),
                severity: Severity::Soon,
                title: format!("{name}: heating zone unavailable"),
                detail: Some(format!(
                    "{} polls in a row failed ({})",
                    t.failures, z.entity
                )),
                fix: Some(Fix::text(format!(
                    "Check {} in Home Assistant, or run kiosk-creds login homeassistant to pick zones again.",
                    z.entity
                ))),
            }
        })
        .collect()
}

pub struct HomeAssistant {
    base: String,
    token: String,
    power: Option<String>,
    energy: Option<String>,
    cost: Option<String>,
    zones: Vec<Zone>,
    tracked: Mutex<Vec<ZoneTracked>>,
}

fn login_needed() -> PollError {
    ProviderError::new(
        "login_needed",
        "Home Assistant rejected the token; run kiosk-creds login homeassistant again",
    )
    .retry_after(1800)
    .into()
}

impl HomeAssistant {
    /// One zone's state: Ok(None) when it's missing or unavailable, an error
    /// only for a rejected token (which fails the whole poll).
    fn fetch_zone(&self, zone: &Zone) -> Result<Option<ZoneReading>, PollError> {
        let mut resp = match crate::http::agent(TIMEOUT)
            .get(&format!("{}/api/states/{}", self.base, zone.entity))
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()
        {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        match resp.status().as_u16() {
            401 | 403 => Err(login_needed()),
            code if code >= 400 => Ok(None),
            _ => Ok(resp
                .body_mut()
                .read_json::<EntityState>()
                .ok()
                .as_ref()
                .and_then(zone_reading)),
        }
    }

    fn poll_zones(&self) -> Result<Vec<Value>, PollError> {
        let mut results = Vec::with_capacity(self.zones.len());
        for z in &self.zones {
            results.push(self.fetch_zone(z)?);
        }
        let mut tracked = self
            .tracked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (t, r) in tracked.iter_mut().zip(results) {
            match r {
                Some(r) => {
                    t.reading = Some(r);
                    t.failures = 0;
                }
                None => t.failures += 1,
            }
        }
        if !self.zones.is_empty() && tracked.iter().all(|t| t.failures > 0) {
            return Err(PollError::Failed("NoZoneAnswered".to_owned()));
        }
        Ok(self
            .zones
            .iter()
            .zip(tracked.iter())
            .map(|(z, t)| zone_json(z, t))
            .collect())
    }

    fn fetch(&self, entity: Option<&String>) -> Result<Option<EntityState>, PollError> {
        let Some(entity) = entity else {
            return Ok(None);
        };
        let mut resp = crate::http::agent(TIMEOUT)
            .get(&format!("{}/api/states/{entity}", self.base))
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()?;
        match resp.status().as_u16() {
            401 | 403 => Err(login_needed()),
            404 => Err(ProviderError::new(
                "entity_missing",
                &format!("Home Assistant has no entity {entity}"),
            )
            .severity(Severity::NeedsYou)
            .fix(Fix::cli("homeassistant"))
            .retry_after(1800)
            .into()),
            code if code >= 400 => Err(PollError::Failed(format!("Http{code}"))),
            _ => Ok(Some(resp.body_mut().read_json()?)),
        }
    }
}

impl Provider for HomeAssistant {
    fn name(&self) -> &'static str {
        "homeassistant"
    }
    fn label(&self) -> &'static str {
        "Home Assistant"
    }
    /// A Home Mini reports once a minute; twice that catches each new value
    /// within half a minute. Zones change more slowly, but cost no more.
    fn interval(&self) -> u64 {
        30
    }
    fn creds_service(&self) -> Option<&'static str> {
        Some("homeassistant")
    }
    fn issued_at_var(&self) -> Option<&'static str> {
        Some("HA_TOKEN_ISSUED_AT")
    }

    fn poll(&self) -> Result<State, PollError> {
        let power = self.fetch(self.power.as_ref())?;
        let energy = self.fetch(self.energy.as_ref())?;
        let money = self.fetch(self.cost.as_ref())?;
        let mut state = state_json(power.as_ref(), energy.as_ref(), money.as_ref());
        if !self.zones.is_empty() {
            state.insert("zones".to_owned(), Value::Array(self.poll_zones()?));
        }
        Ok(state)
    }

    fn health(&self, record: &PollRecord) -> Vec<Issue> {
        if record.last_error.is_some() {
            return Vec::new(); // the common checks already report it
        }
        let tracked = self
            .tracked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        zone_issues(&self.zones, &tracked)
    }
}

pub fn create() -> Option<HomeAssistant> {
    let base = env("HA_URL")?.trim_end_matches('/').to_owned();
    let token = env("HA_TOKEN")?;
    let (power, energy, cost) = (
        env("HA_POWER_ENTITY"),
        env("HA_ENERGY_ENTITY"),
        env("HA_COST_ENTITY"),
    );
    let zones = parse_zones(&env("HA_ZONES").unwrap_or_default());
    if power.is_none() && energy.is_none() && cost.is_none() && zones.is_empty() {
        return None;
    }
    let tracked = Mutex::new(vec![ZoneTracked::default(); zones.len()]);
    Some(HomeAssistant {
        base,
        token,
        power,
        energy,
        cost,
        zones,
        tracked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(v: Value) -> EntityState {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn octopus_home_mini_entities() {
        // Shapes as the Octopus Energy integration reports them.
        let power = entity(json!({
            "entity_id": "sensor.octopus_energy_electricity_x_y_current_demand",
            "state": "1432.0",
            "attributes": {"unit_of_measurement": "W", "device_class": "power"},
            "last_updated": "2026-12-11T20:00:00+00:00",
            "last_reported": "2026-12-11T20:01:00+00:00",
        }));
        let energy = entity(json!({
            "state": "7.4567",
            "attributes": {"unit_of_measurement": "kWh"},
        }));
        let money = entity(json!({
            "state": "2.1349",
            "attributes": {"unit_of_measurement": "GBP"},
        }));
        assert_eq!(
            Value::Object(state_json(Some(&power), Some(&energy), Some(&money))),
            json!({
                "power_w": 1432, "power_at": "2026-12-11T20:01:00+00:00",
                "energy_kwh": 7.5, "cost": 2.13, "currency": "GBP",
            })
        );
    }

    #[test]
    fn scales_units_and_rejects_unknown_ones() {
        let s = |state: &str, unit: &str| {
            entity(json!({"state": state, "attributes": {"unit_of_measurement": unit}}))
        };
        assert_eq!(power_w(&s("1.25", "kW")), Some(1250.0));
        assert_eq!(energy_kwh(&s("2500", "Wh")), Some(2.5));
        assert_eq!(power_w(&s("3", "kWh")), None);
        assert_eq!(power_w(&s("3", "")), None);
    }

    #[test]
    fn unavailable_and_missing_entities_are_null() {
        let gone =
            entity(json!({"state": "unavailable", "attributes": {"unit_of_measurement": "W"}}));
        let j = Value::Object(state_json(Some(&gone), None, None));
        assert_eq!(j["power_w"], Value::Null);
        assert_eq!(j["power_at"], Value::Null);
        assert_eq!(j["energy_kwh"], Value::Null);
        assert_eq!(j["currency"], Value::Null);
    }

    #[test]
    fn generic_thermostat_zone() {
        // A Generic Thermostat wrapping a shinywaffle radiator switch.
        let s = entity(json!({
            "entity_id": "climate.hall",
            "state": "heat",
            "attributes": {
                "friendly_name": "Hall", "current_temperature": 18.46,
                "temperature": 20, "hvac_action": "heating",
            },
            "last_reported": "2026-12-11T20:01:00+00:00",
        }));
        let t = ZoneTracked {
            reading: zone_reading(&s),
            failures: 0,
        };
        let z = Zone {
            name: None,
            entity: "climate.hall".to_owned(),
        };
        assert_eq!(
            zone_json(&z, &t),
            json!({
                "name": "Hall", "entity": "climate.hall", "ok": true,
                "updated_at": "2026-12-11T20:01:00+00:00",
                "temp_c": 18.5, "target_c": 20.0, "action": "heating",
            })
        );
    }

    #[test]
    fn zone_actions_and_unavailable() {
        let s = |state: &str, action: Option<&str>| {
            let mut v = json!({"state": state, "attributes": {"current_temperature": 19}});
            if let Some(a) = action {
                v["attributes"]["hvac_action"] = json!(a);
            }
            entity(v)
        };
        assert_eq!(
            zone_reading(&s("heat", Some("idle"))).unwrap().action,
            Some("idle")
        );
        assert_eq!(zone_reading(&s("off", None)).unwrap().action, Some("off"));
        assert_eq!(zone_reading(&s("heat", None)).unwrap().action, None);
        assert!(zone_reading(&s("unavailable", None)).is_none());
    }

    #[test]
    fn parses_zones_and_warns_after_three_misses() {
        let zones = parse_zones(" Living room = climate.lounge , climate.study,, ");
        assert_eq!(
            zones,
            [
                Zone {
                    name: Some("Living room".to_owned()),
                    entity: "climate.lounge".to_owned()
                },
                Zone {
                    name: None,
                    entity: "climate.study".to_owned()
                },
            ]
        );
        let tracked = [
            ZoneTracked {
                failures: 2,
                ..ZoneTracked::default()
            },
            ZoneTracked {
                failures: 3,
                ..ZoneTracked::default()
            },
        ];
        let issues = zone_issues(&zones, &tracked);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "zone_offline:climate.study");
    }
}
