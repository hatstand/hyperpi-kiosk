//! Readings for --screenshot: a weekday evening with one tube line delayed. The
//! same data as the browser comparison renders, so the two can sit side by side.

use chrono::{DateTime, Local, TimeDelta, Utc};

use crate::health::{Auth, Fix, Issue, Severity, SourceHealth};
use crate::sources::sidecar::Zone;
use crate::sources::sidecar::{BinCollection, Bindicator, HomeAssistant, Porsche};
use crate::sources::tfl::{Arrival, Line, LineStatus};
use crate::sources::weather::{Current, Daily, Forecast, Hourly};
use crate::view::bus::Arrivals;
use crate::view::chargers::{Chargers, Site, Summary};
use crate::view::{Readings, bus, tube, weather};

fn line(id: &str, name: &str, severity: i32, text: &str) -> Line {
    Line {
        id: id.into(),
        name: name.into(),
        line_statuses: vec![LineStatus {
            status_severity: severity,
            status_severity_description: text.into(),
        }],
    }
}

fn train(line: &str, platform: &str, dest: &str, station: &str, secs: i64) -> Arrival {
    Arrival {
        line_id: line.into(),
        line_name: line[..1].to_uppercase() + &line[1..],
        platform_name: Some(platform.into()),
        destination_name: Some(dest.into()),
        station_name: Some(station.into()),
        time_to_station: secs,
        ..Arrival::default()
    }
}

fn zone(name: &str, temp: f64, action: &str, now: DateTime<Utc>) -> Zone {
    Zone {
        name: name.into(),
        ok: true,
        updated_at: Some(now),
        temp_c: Some(temp),
        action: Some(action.into()),
    }
}

pub fn readings(now: DateTime<Utc>) -> Readings {
    let at = |secs: i64| now + TimeDelta::seconds(secs);
    let hbi = "Highbury & Islington Underground Station";
    let t0 = now.timestamp() / 3600 * 3600;
    let pops = [
        10.0, 20.0, 60.0, 70.0, 40.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    Readings {
        bus: bus::Bus {
            arrivals: [
                Some(Arrivals {
                    stop: 0,
                    skipped: vec![],
                    times: vec![at(200), at(560), at(920)],
                }),
                Some(Arrivals {
                    stop: 0,
                    skipped: vec![],
                    times: vec![at(20), at(740)],
                }),
            ],
            ok_at: Some(now),
            ..bus::Bus::default()
        },
        tube: tube::Tube {
            lines: Some(vec![
                line("victoria", "Victoria", 10, "Good Service"),
                line("piccadilly", "Piccadilly", 6, "Severe Delays"),
                line("mildmay", "Mildmay", 9, "Minor Delays"),
                line("windrush", "Windrush", 10, "Good Service"),
            ]),
            lines_error: false,
            departures: Some(vec![Some(vec![
                train(
                    "victoria",
                    "Southbound - Platform 3",
                    "Brixton Underground Station",
                    hbi,
                    50,
                ),
                train(
                    "victoria",
                    "Southbound - Platform 3",
                    "Brixton Underground Station",
                    hbi,
                    290,
                ),
                train(
                    "victoria",
                    "Northbound - Platform 4",
                    "Walthamstow Central Underground Station",
                    hbi,
                    170,
                ),
                train(
                    "victoria",
                    "Northbound - Platform 4",
                    "Walthamstow Central Underground Station",
                    hbi,
                    420,
                ),
                train(
                    "mildmay",
                    "Westbound - Platform 2",
                    "Richmond",
                    "Highbury & Islington Rail Station",
                    360,
                ),
                train(
                    "windrush",
                    "Southbound - Platform 1",
                    "Clapham Junction",
                    "Highbury & Islington Rail Station",
                    540,
                ),
            ])]),
            departures_error: false,
            departures_ok_at: Some(now),
        },
        weather: weather::Weather {
            forecast: Some(Forecast {
                current: Current {
                    temperature_2m: Some(7.4),
                    weather_code: 2,
                    is_day: 1,
                },
                hourly: Hourly {
                    time: (0..pops.len() as i64).map(|i| t0 + i * 3600).collect(),
                    temperature_2m: [7.0, 7.0, 6.0, 6.0, 5.0, 5.0, 4.0, 4.0, 4.0, 3.0, 3.0, 3.0]
                        .map(Some)
                        .to_vec(),
                    precipitation_probability: pops.map(Some).to_vec(),
                },
                daily: Daily {
                    temperature_2m_max: vec![Some(9.0)],
                    temperature_2m_min: vec![Some(3.0)],
                },
            }),
            ok_at: Some(now),
            failing: false,
        },
        porsche: Some(Ok(Porsche {
            status: "ok".into(),
            name: Some("Taycan".into()),
            battery_percent: Some(78.0),
            range_km: Some(305.0),
            updated_at: Some(at(-600)),
            ..Porsche::default()
        })),
        home_assistant: Some(Ok(HomeAssistant {
            status: "ok".into(),
            power_w: Some(1432.0),
            power_at: Some(now),
            energy_kwh: Some(14.6),
            cost: Some(3.65),
            currency: Some("GBP".into()),
            zones: vec![
                zone("Living room", 20.5, "heating", now),
                zone("Kitchen", 19.0, "idle", now),
                zone("Bedroom", 17.5, "idle", now),
                zone("Office", 18.2, "heating", now),
                zone("Bathroom", 21.0, "off", now),
            ],
            ..HomeAssistant::default()
        })),
        // The evening before a collection, when its row is lit.
        bindicator: Some(Bindicator {
            status: "ok".into(),
            collections: [
                (1, "Recycling", 0),
                (3, "Food", 1),
                (3, "Rubbish", 1),
                (5, "Garden", 0),
                (8, "Recycling", 0),
                (12, "Garden", 0),
            ]
            .map(|(days, kind, moved)| {
                let date = now.with_timezone(&Local).date_naive() + TimeDelta::days(days);
                BinCollection {
                    date,
                    kind: kind.into(),
                    usual: date - TimeDelta::days(moved),
                }
            })
            .to_vec(),
        }),
        picture: None,
        chargers: Chargers {
            sites: vec![Site {
                name: Some("Holloway Rd".into()),
                oevm: vec!["0123456789abcdef".into()],
                evses: vec![],
                min_kw: None,
            }],
            gone: vec![],
            results: vec![Some(Summary {
                free: 3,
                total: 4,
                at: Some(now),
            })],
        },
        health: health(now),
    }
}

/// Two issues: the Porsche login has expired, and TfL has been failing a while.
fn health(now: DateTime<Utc>) -> Vec<SourceHealth> {
    let mins = |m: i64| now - TimeDelta::minutes(m);
    let mut login = Issue::new("login_needed", Severity::NeedsYou, "Porsche login expired")
        .detail("The Porsche token was refused. Log in again from your computer.");
    login.fix = Some(Fix {
        kind: "cli".into(),
        service: Some("porsche".into()),
        text: None,
    });
    login.since = Some(mins(42));
    let mut failing = Issue::new("poll_failing", Severity::Soon, "Updates failing")
        .detail("3 updates in a row failed (HTTP 503).");
    failing.since = Some(mins(6));
    let source = |id: &str, label: &str, state: &str, issues: Vec<Issue>| SourceHealth {
        source: id.into(),
        label: label.into(),
        state: state.into(),
        last_ok_at: Some(mins(if issues.is_empty() { 0 } else { 50 })),
        next_poll_at: None,
        auth: None,
        issues,
    };
    let mut porsche = source("porsche", "Porsche", "needs_you", vec![login]);
    porsche.auth = Some(Auth {
        issued_at: now - TimeDelta::days(30),
    });
    vec![
        source("bus", "153 buses", "ok", vec![]),
        source("homeassistant", "Home Assistant", "ok", vec![]),
        porsche,
        source("tfl", "TfL", "soon", vec![failing]),
        source("weather", "Weather", "ok", vec![]),
    ]
}
