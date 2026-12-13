//! Weather (weather.ts): the Home cap glance and the Weather page's tall hero
//! (now, four hourly cells and a rain note).

use chrono::{DateTime, Local, TimeZone, Timelike, Utc};

use crate::sources::weather::{Forecast, Hourly};
use crate::units::Units;

pub const STALE_SECS: i64 = 45 * 60;
const HOURS: usize = 4;
/// % chance that counts as rain for the note.
const RAINY_POP: f64 = 50.0;
/// Hours the rain note looks ahead.
const NOTE_LOOKAHEAD: usize = 12;

#[derive(Default)]
pub struct Weather {
    pub forecast: Option<Forecast>,
    pub ok_at: Option<DateTime<Utc>>,
    pub failing: bool,
}

/// weather.ts's stroke icons on a 24px grid, with each <circle> as two arcs.
pub mod icons {
    pub const SUN: &str = "M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0 M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
    pub const MOON: &str = "M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z";
    pub const PART_SUN: &str = "M5 8a3 3 0 1 0 6 0a3 3 0 1 0 -6 0 M8 2v1.5M2 8h1.5M3.8 3.8l1 1M12.2 3.8l-1 1 M9 20a3.5 3.5 0 0 1-.5-6.96A4.8 4.8 0 0 1 17.5 13.5a3.25 3.25 0 0 1 0 6.5z";
    pub const PART_MOON: &str = "M13 8.5A5 5 0 0 1 6.5 2a5 5 0 1 0 6.5 6.5z M9 20a3.5 3.5 0 0 1-.5-6.96A4.8 4.8 0 0 1 17.5 13.5a3.25 3.25 0 0 1 0 6.5z";
    pub const CLOUD: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z";
    pub const FOG: &str =
        "M7 13a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 6a3.5 3.5 0 0 1 0 7z M5 17h14M7 21h10";
    pub const RAIN: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M9 19l-1 2M13 19l-1 2M17 19l-1 2";
    pub const SLEET: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M9 19l-1 2M17 19l-1 2 M11.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0";
    pub const SNOW: &str = "M7 16a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 9a3.5 3.5 0 0 1 0 7z M7.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0 M11.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0 M15.9 20a.6 .6 0 1 0 1.2 0a.6 .6 0 1 0 -1.2 0";
    pub const STORM: &str =
        "M7 13a4 4 0 0 1-.6-7.96A5.5 5.5 0 0 1 17 6a3.5 3.5 0 0 1 0 7z M13 13l-3 4h4l-3 4";
}

/// WMO weather code -> (label, icon), as weather.ts describe().
pub fn describe(code: i32, is_day: bool) -> (&'static str, &'static str) {
    use icons::*;
    let sun = if is_day { SUN } else { MOON };
    let part = if is_day { PART_SUN } else { PART_MOON };
    match code {
        0 => ("Clear", sun),
        1 => ("Mainly clear", sun),
        2 => ("Partly cloudy", part),
        3 => ("Overcast", CLOUD),
        45 | 48 => ("Fog", FOG),
        51..=55 => ("Drizzle", RAIN),
        56 | 57 => ("Freezing drizzle", SLEET),
        61 => ("Light rain", RAIN),
        63 => ("Rain", RAIN),
        65 => ("Heavy rain", RAIN),
        66 | 67 => ("Freezing rain", SLEET),
        71 => ("Light snow", SNOW),
        75 => ("Heavy snow", SNOW),
        72..=77 => ("Snow", SNOW),
        80 => ("Light showers", RAIN),
        81 => ("Showers", RAIN),
        82 => ("Heavy showers", RAIN),
        85 | 86 => ("Snow showers", SNOW),
        95 => ("Thunderstorm", STORM),
        96.. => ("Thunderstorm, hail", STORM),
        _ => ("Unknown", CLOUD),
    }
}

fn deg(units: Units, t: Option<f64>) -> String {
    if t.is_some() {
        format!("{}°", units.temp(t, 0))
    } else {
        "–".into()
    }
}

fn stale_since(w: &Weather, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    w.ok_at.filter(|t| (now - *t).num_seconds() > STALE_SECS)
}

fn hhmm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// Home's cap: icon and temperature only (the condition word is too small to read).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cap {
    /// SVG path data, "" before the first forecast.
    pub icon: &'static str,
    pub temp: String,
    pub stale: bool,
}

pub fn cap(w: &Weather, units: Units, now: DateTime<Utc>) -> Cap {
    let Some(f) = &w.forecast else {
        return Cap::default();
    };
    let c = &f.current;
    Cap {
        icon: describe(c.weather_code, c.is_day == 1).1,
        temp: deg(units, c.temperature_2m),
        stale: stale_since(w, now).is_some(),
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct HourCell {
    pub time: String,
    pub temp: String,
    /// Chance of rain, 0-100.
    pub pop: i32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hero {
    /// "Loading weather…" etc. in place of everything else.
    pub msg: String,
    pub icon: &'static str,
    pub temp: String,
    /// "Partly cloudy · H 9° L 3°"
    pub line: String,
    pub hours: Vec<HourCell>,
    /// Rain note, or the stale note; amber.
    pub note: String,
    pub dim: bool,
}

struct Hour {
    t: DateTime<Local>,
    temp: Option<f64>,
    pop: f64,
}

/// Hourly slots from the current hour on.
fn hours_from(h: &Hourly, now: DateTime<Utc>, n: usize) -> Vec<Hour> {
    h.time
        .iter()
        .enumerate()
        .filter(|(_, t)| (**t + 3600) * 1000 > now.timestamp_millis())
        .take(n)
        .filter_map(|(i, t)| {
            Some(Hour {
                t: Local.timestamp_opt(*t, 0).single()?,
                temp: h.temperature_2m.get(i).copied().flatten(),
                pop: h
                    .precipitation_probability
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(0.0),
            })
        })
        .collect()
}

fn hh(t: DateTime<Local>) -> String {
    format!("{:02}:00", t.hour())
}

/// "Rain until about 18:00" / "Rain from about 15:00", or "".
fn rain_note(h: &Hourly, now: DateTime<Utc>) -> String {
    let hrs = hours_from(h, now, NOTE_LOOKAHEAD);
    let wet = |x: &Hour| x.pop >= RAINY_POP;
    let Some(first) = hrs.first() else {
        return String::new();
    };
    if wet(first) {
        return hrs
            .iter()
            .find(|x| !wet(x))
            .map_or("Rain all day".into(), |dry| {
                format!("Rain until about {}", hh(dry.t))
            });
    }
    hrs.iter().find(|x| wet(x)).map_or(String::new(), |next| {
        format!("Rain from about {}", hh(next.t))
    })
}

pub fn hero(w: &Weather, units: Units, now: DateTime<Utc>) -> Hero {
    let Some(f) = &w.forecast else {
        let msg = if w.failing {
            "Weather unavailable, retrying…"
        } else {
            "Loading weather…"
        };
        return Hero {
            msg: msg.into(),
            ..Hero::default()
        };
    };
    let c = &f.current;
    let (label, icon) = describe(c.weather_code, c.is_day == 1);
    let stale = stale_since(w, now);
    let day = |v: &[Option<f64>]| deg(units, v.first().copied().flatten());
    Hero {
        msg: String::new(),
        icon,
        temp: deg(units, c.temperature_2m),
        line: format!(
            "{label} · H {} L {}",
            day(&f.daily.temperature_2m_max),
            day(&f.daily.temperature_2m_min)
        ),
        hours: hours_from(&f.hourly, now, HOURS)
            .into_iter()
            .map(|x| HourCell {
                time: hh(x.t),
                temp: deg(units, x.temp),
                pop: x.pop.round() as i32,
            })
            .collect(),
        note: stale.map_or_else(
            || rain_note(&f.hourly, now),
            |t| format!("Weather stale since {}", hhmm(t)),
        ),
        dim: stale.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::weather::{Current, Daily};

    fn forecast(now: DateTime<Utc>, pops: &[f64]) -> Forecast {
        let t0 = now.timestamp() / 3600 * 3600;
        Forecast {
            current: Current {
                temperature_2m: Some(6.4),
                weather_code: 2,
                is_day: 0,
            },
            hourly: Hourly {
                time: (0..pops.len() as i64).map(|i| t0 + i * 3600).collect(),
                temperature_2m: pops.iter().map(|_| Some(7.0)).collect(),
                precipitation_probability: pops.iter().map(|p| Some(*p)).collect(),
            },
            daily: Daily {
                temperature_2m_max: vec![Some(9.2)],
                temperature_2m_min: vec![Some(2.6)],
            },
        }
    }

    #[test]
    fn cap_picks_night_icon() {
        let now = Utc::now();
        let w = Weather {
            forecast: Some(forecast(now, &[0.0])),
            ok_at: Some(now),
            failing: false,
        };
        assert_eq!(
            cap(&w, Units::Uk, now),
            Cap {
                icon: icons::PART_MOON,
                temp: "6°".into(),
                stale: false
            }
        );
    }

    #[test]
    fn hero_lines_and_rain_note() {
        let now = Utc::now();
        let w = Weather {
            forecast: Some(forecast(now, &[0.0, 10.0, 60.0, 70.0, 20.0])),
            ok_at: Some(now),
            failing: false,
        };
        let h = hero(&w, Units::Uk, now);
        assert_eq!(h.line, "Partly cloudy · H 9° L 3°");
        assert_eq!(h.hours.len(), 4);
        assert_eq!(h.hours[2].pop, 60);
        assert!(h.note.starts_with("Rain from about "), "{}", h.note);
    }

    #[test]
    fn hero_goes_stale() {
        let now = Utc::now();
        let then = now - chrono::TimeDelta::hours(1);
        let w = Weather {
            forecast: Some(forecast(now, &[0.0])),
            ok_at: Some(then),
            failing: false,
        };
        let h = hero(&w, Units::Uk, now);
        assert!(h.dim && h.note.starts_with("Weather stale since "));
    }
}
