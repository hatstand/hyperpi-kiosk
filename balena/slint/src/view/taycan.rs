//! Taycan (taycan.ts): battery as the Home pair cell and the Garage hero, and
//! the Garage bezel ring, from the sidecar's /porsche.

use chrono::{DateTime, Local, Utc};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use super::{Cell, GOOD, MUTED, NORMAL, WARN};
use crate::sources::sidecar::Porsche;
use crate::units::Units;

pub const LOW_PERCENT: f64 = 20.0;
/// The car hasn't reported for this long: show its age in the warning colour.
const OLD_AFTER_SECS: i64 = 6 * 3600;

/// The car's front-view picture, decoded. Equal when it's the same served version.
#[derive(Clone)]
pub struct Picture {
    pub path: String,
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({})", self.path)
    }
}

/// Decodes the sidecar's PNG into pixels Slint can draw.
pub fn decode_png(path: &str, bytes: &[u8]) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("picture too big")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    if info.color_type != png::ColorType::Rgba {
        return Err(format!("unexpected colour type {:?}", info.color_type));
    }
    let pixels =
        SharedPixelBuffer::clone_from_slice(&buf[..info.buffer_size()], info.width, info.height);
    Ok(Picture {
        path: path.to_owned(),
        pixels,
    })
}

/// `p`: None before the first answer, Some(Err) when the sidecar is unreachable.
pub fn pair(p: Option<&Result<Porsche, ()>>) -> Cell {
    let problem = |text: &str| Cell {
        label: "Taycan".into(),
        value: text.into(),
        tone: MUTED,
        ..Cell::default()
    };
    match p {
        None => problem("…"),
        Some(Err(())) => problem("Offline"),
        Some(Ok(p)) => match (p.status.as_str(), p.battery_percent) {
            ("ok", Some(pct)) => Cell {
                label: if p.charging {
                    "Charging".into()
                } else {
                    p.name.clone().unwrap_or_else(|| "Taycan".into())
                },
                label_tone: if p.charging { GOOD } else { NORMAL },
                value: format!("{pct:.0}"),
                unit: "%".into(),
                tone: if pct <= LOW_PERCENT { WARN } else { NORMAL },
                bar: None,
            },
            ("starting", _) => problem("…"),
            ("login_needed", _) => problem("Login"),
            _ => problem("No data"),
        },
    }
}

/// A hero line and its tone.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Line {
    pub text: String,
    pub tone: i32,
    /// Smaller (the age note).
    pub small: bool,
}

/// Garage's hero: big percentage (beside the car's picture once there is one), then
/// range, charging, and the age only once it's worth a look.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hero {
    /// Shown alone when there's no reading.
    pub msg: String,
    pub pct: String,
    pub low: bool,
    pub picture: Option<Picture>,
    pub lines: Vec<Line>,
}

/// The bezel ring: the battery level (0-100) on a 300° arc, None for no reading.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ring {
    pub level: Option<f64>,
    pub low: bool,
}

fn age(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let mins = (now - t).num_seconds() as f64 / 60.0;
    if mins < 2.0 {
        "just now".into()
    } else if mins < 60.0 {
        format!("{} min ago", mins.round())
    } else if mins < 48.0 * 60.0 {
        format!("{} h ago", (mins / 60.0).round())
    } else {
        format!("{} days ago", (mins / 1440.0).round())
    }
}

fn problem(p: Option<&Result<Porsche, ()>>) -> String {
    match p {
        None => "loading…".into(),
        Some(Err(())) => "Taycan data unavailable".into(),
        Some(Ok(p)) => match p.status.as_str() {
            "starting" => "loading…".into(),
            "no_car" => "No electric car on this Porsche ID".into(),
            "login_needed" => "Porsche login expired".into(),
            _ => p
                .message
                .clone()
                .unwrap_or_else(|| "Taycan data unavailable".into()),
        },
    }
}

pub fn hero(
    p: Option<&Result<Porsche, ()>>,
    picture: Option<&Picture>,
    units: Units,
    now: DateTime<Utc>,
) -> Hero {
    let reading = match p {
        Some(Ok(car)) if car.status == "ok" => car.battery_percent.map(|pct| (car, pct)),
        _ => None,
    };
    let Some((car, pct)) = reading else {
        return Hero {
            msg: problem(p),
            ..Hero::default()
        };
    };
    let mut lines = vec![];
    if car.range_km.is_some() {
        lines.push(Line {
            text: format!("{} range", units.distance(car.range_km)),
            tone: NORMAL,
            small: false,
        });
    }
    if car.charging {
        let kw = car
            .charging_kw
            .map_or(String::new(), |k| format!(" {k:.0} kW"));
        let until = car.charge_finish_at.map_or(String::new(), |t| {
            format!(" · {}", t.with_timezone(&Local).format("%H:%M"))
        });
        lines.push(Line {
            text: format!("Charging{kw}{until}"),
            tone: GOOD,
            small: false,
        });
    } else if car.charging_status.as_deref() == Some("CHARGING_COMPLETED") {
        let target = car.charge_target_percent.unwrap_or(pct);
        lines.push(Line {
            text: format!("Charged to {target:.0}%"),
            tone: NORMAL,
            small: false,
        });
    }
    if let Some(t) = car
        .updated_at
        .filter(|t| (now - *t).num_seconds() > OLD_AFTER_SECS)
    {
        lines.push(Line {
            text: format!("updated {}", age(t, now)),
            tone: WARN,
            small: true,
        });
    }
    let picture = picture
        .filter(|pic| car.picture.as_deref() == Some(pic.path.as_str()))
        .cloned();
    if picture.is_some() {
        // With the picture beside the number there's room for two lines under them.
        lines.truncate(2);
    }
    Hero {
        msg: String::new(),
        pct: format!("{pct:.0}"),
        low: pct <= LOW_PERCENT,
        picture,
        lines,
    }
}

pub fn ring(p: Option<&Result<Porsche, ()>>) -> Ring {
    match p {
        Some(Ok(car)) if car.status == "ok" => {
            let level = car.battery_percent.map(|v| v.clamp(0.0, 100.0));
            Ring {
                level,
                low: level.is_some_and(|v| v <= LOW_PERCENT),
            }
        }
        _ => Ring::default(),
    }
}

/// SVG path data for an arc of the bezel ring, `from` and `to` in degrees clockwise
/// from 3 o'clock, on the 480 grid (centre 240,240, radius 226).
pub fn arc(from: f64, to: f64) -> String {
    let (cx, cy, r) = (240.0, 240.0, 226.0);
    let point = |deg: f64| {
        let a = deg.to_radians();
        (cx + r * a.cos(), cy + r * a.sin())
    };
    let (x0, y0) = point(from);
    let (x1, y1) = point(to);
    let large = if to - from > 180.0 { 1 } else { 0 };
    format!("M {x0:.2} {y0:.2} A {r} {r} 0 {large} 1 {x1:.2} {y1:.2}")
}

/// The ring starts at 120° (about 7 o'clock) and runs 300° clockwise, leaving the gap at the bottom.
pub const RING_FROM: f64 = 120.0;
pub const RING_SWEEP: f64 = 300.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_and_charging() {
        let p = Ok(Porsche {
            status: "ok".into(),
            battery_percent: Some(18.0),
            charging: true,
            ..Porsche::default()
        });
        let c = pair(Some(&p));
        assert_eq!(
            (c.label.as_str(), c.label_tone, c.value.as_str(), c.tone),
            ("Charging", GOOD, "18", WARN)
        );
    }

    #[test]
    fn hero_lines() {
        let now = Utc::now();
        let p = Ok(Porsche {
            status: "ok".into(),
            battery_percent: Some(78.0),
            range_km: Some(305.0),
            charging: true,
            charging_kw: Some(10.6),
            updated_at: Some(now - chrono::TimeDelta::hours(7)),
            ..Porsche::default()
        });
        let h = hero(Some(&p), None, Units::Uk, now);
        let texts: Vec<&str> = h.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(h.pct, "78");
        assert_eq!(texts, ["190 mi range", "Charging 11 kW", "updated 7 h ago"]);
        assert_eq!(
            hero(Some(&Err(())), None, Units::Uk, now).msg,
            "Taycan data unavailable"
        );
    }

    #[test]
    fn ring_arc() {
        assert_eq!(
            ring(Some(&Ok(Porsche {
                status: "ok".into(),
                battery_percent: Some(15.0),
                ..Porsche::default()
            }))),
            Ring {
                level: Some(15.0),
                low: true
            }
        );
        // From about 7 o'clock, the long way round to about 5 o'clock.
        assert_eq!(
            arc(120.0, 420.0),
            "M 127.00 435.72 A 226 226 0 1 1 353.00 435.72"
        );
    }
}
