//! Home energy from Home Assistant: power right now, and today's usage and cost.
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
//! ```
//!
//! At least one entity is required. State on /homeassistant:
//! `{"power_w", "power_at", "energy_kwh", "cost", "currency"}`; a value is null
//! while its entity is unset, `unknown` or `unavailable`. `power_at` is when Home
//! Assistant last heard the power reading, so the page can tell a stuck meter.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::provider::{
    Fix, PollError, Provider, ProviderError, Severity, State, env, int, num, round1,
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

pub struct HomeAssistant {
    base: String,
    token: String,
    power: Option<String>,
    energy: Option<String>,
    cost: Option<String>,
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
        "Home Assistant energy"
    }
    /// A Home Mini reports once a minute; twice that catches each new value
    /// within half a minute.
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
        Ok(state_json(power.as_ref(), energy.as_ref(), money.as_ref()))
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
    if power.is_none() && energy.is_none() && cost.is_none() {
        return None;
    }
    Some(HomeAssistant {
        base,
        token,
        power,
        energy,
        cost,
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
}
