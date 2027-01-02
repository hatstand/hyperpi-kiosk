//! The latest readings and how each page shows them: the browser tiles'
//! formatting rules, ported. Pure functions of the readings, the settings and
//! the time, so they're tested without a screen. The UI only lays them out.

pub mod bindicator;
pub mod bus;
pub mod chargers;
pub mod energy;
pub mod taycan;
pub mod tube;
pub mod warnings;
pub mod weather;
pub mod zones;

use chrono::{DateTime, Local, Utc};

use crate::config::Config;
use crate::health::SourceHealth;
use crate::sources::sidecar::{Bindicator, HomeAssistant, Porsche};

/// Everything the poller has read.
#[derive(Default)]
pub struct Readings {
    pub bus: bus::Bus,
    pub tube: tube::Tube,
    pub weather: weather::Weather,
    /// None until the first answer; Err when the sidecar is unreachable.
    pub porsche: Option<Result<Porsche, ()>>,
    pub home_assistant: Option<Result<HomeAssistant, ()>>,
    /// The last answer with dates, which a failed poll keeps since bin days rarely
    /// change; before one, only a status.
    pub bindicator: Option<Bindicator>,
    /// The Taycan's picture, once fetched for the path /porsche names.
    pub picture: Option<taycan::Picture>,
    pub chargers: chargers::Chargers,
    /// The merged health report, newest.
    pub health: Vec<SourceHealth>,
}

/// Tones, as kiosk.slint's Tokens.tone-color() reads them.
pub const NORMAL: i32 = 0;
pub const GOOD: i32 = 1;
pub const WARN: i32 = 2;
pub const MUTED: i32 = 3;

/// A design-system cell: label over one value.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cell {
    pub label: String,
    pub label_tone: i32,
    pub value: String,
    pub unit: String,
    pub tone: i32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Home {
    pub weather: weather::Cap,
    /// Southbound only.
    pub bus: bus::Sign,
    /// One per tube::HOME_LINES.
    pub tube: Vec<tube::Status>,
    pub taycan: Cell,
    pub bins: bindicator::Bins,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Travel {
    pub bus: [bus::Sign; 2],
    /// The first two of KIOSK_TUBE_LINES.
    pub tube: Vec<tube::Status>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Garage {
    pub ring: taycan::Ring,
    pub taycan: taycan::Hero,
    pub chargers: Cell,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Energy {
    pub power: Cell,
    pub today: Cell,
    pub cost: Cell,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    pub home: Home,
    pub travel: Travel,
    pub tube: tube::Departures,
    pub garage: Garage,
    pub weather: weather::Hero,
    pub heating: zones::Zones,
    pub energy: Energy,
    pub bindicator: bindicator::All,
    pub warnings: warnings::Warnings,
}

pub fn view(r: &Readings, c: &Config, now: DateTime<Utc>) -> View {
    View {
        home: Home {
            weather: weather::cap(&r.weather, c.units, now),
            bus: bus::sign(&r.bus, bus::SOUTHBOUND, now),
            tube: tube::HOME_LINES
                .iter()
                .map(|l| tube::status(&r.tube, l))
                .collect(),
            taycan: taycan::pair(r.porsche.as_ref()),
            bins: bindicator::bins(r.bindicator.as_ref(), now.with_timezone(&Local)),
        },
        travel: Travel {
            bus: [bus::sign(&r.bus, 0, now), bus::sign(&r.bus, 1, now)],
            tube: c
                .tube_lines
                .iter()
                .take(2)
                .map(|l| tube::status(&r.tube, l))
                .collect(),
        },
        tube: tube::departures(&r.tube, now),
        garage: Garage {
            ring: taycan::ring(r.porsche.as_ref()),
            taycan: taycan::hero(r.porsche.as_ref(), r.picture.as_ref(), c.units, now),
            chargers: chargers::cell(&r.chargers, now),
        },
        weather: weather::hero(&r.weather, c.units, now),
        heating: zones::zones(r.home_assistant.as_ref(), c.units, now),
        energy: Energy {
            power: energy::cell(r.home_assistant.as_ref(), energy::Which::Power, now),
            today: energy::cell(r.home_assistant.as_ref(), energy::Which::Today, now),
            cost: energy::cell(r.home_assistant.as_ref(), energy::Which::Cost, now),
        },
        bindicator: bindicator::all(r.bindicator.as_ref(), now.with_timezone(&Local)),
        warnings: warnings::warnings(&r.health, now),
    }
}
