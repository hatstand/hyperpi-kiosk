//! Tube (tube.ts): line status for Home and Travel's blocks, and departures from the
//! KIOSK_TUBE_STOP stations for the Tube page.

use chrono::{DateTime, Local, Utc};

use super::{GOOD, MUTED, WARN};
use crate::sources::tfl::{Arrival, Line};

pub const STATUS_STALE_SECS: i64 = 5 * 60;
/// The lines Home shows, whatever KIOSK_TUBE_LINES says.
pub const HOME_LINES: [&str; 2] = ["victoria", "piccadilly"];
pub const MAX_DEPARTURE_ROWS: usize = 4;

#[derive(Default)]
pub struct Tube {
    pub lines: Option<Vec<Line>>,
    pub lines_error: bool,
    /// Per KIOSK_TUBE_STOP station, its arrivals (None where that stop failed).
    pub departures: Option<Vec<Option<Vec<Arrival>>>>,
    pub departures_error: bool,
    pub departures_ok_at: Option<DateTime<Utc>>,
}

/// 0 good, 1 closed (overnight), 2 minor, 3 severe.
fn level(severity: i32) -> u8 {
    match severity {
        10 | 18 | 19 => 0,
        20 => 1,
        1 | 2 | 4 | 6 | 16 => 3,
        _ => 2,
    }
}

/// A line's status in a word or two, big enough to read from a metre away.
fn short_status(text: &str) -> String {
    let t = text.to_lowercase();
    let word = if t.starts_with("good") {
        "Good service"
    } else if t.contains("part") {
        "Part closed"
    } else if t.contains("suspend") {
        "Suspended"
    } else if t.contains("closed") || t.contains("closure") || t.contains("not running") {
        "Closed"
    } else if t.contains("severe") {
        "Severe delays"
    } else if t.contains("minor") {
        "Minor delays"
    } else if t.contains("delay") {
        "Delays"
    } else if t.contains("reduced") {
        "Reduced"
    } else {
        return text.to_owned();
    };
    word.to_owned()
}

/// TfL's digital colour standard (blog.tfl.gov.uk/2022/12/22/digital-colour-standard).
/// Unknown lines are grey.
pub fn line_colour(id: &str) -> u32 {
    match id {
        "bakerloo" => 0xb26300,
        "central" => 0xdc241f,
        "circle" => 0xffc80a,
        "district" => 0x007d32,
        "hammersmith-city" => 0xf589a6,
        "jubilee" => 0x838d93,
        "metropolitan" => 0x9b0058,
        "northern" => 0x000000,
        "piccadilly" => 0x0019a8,
        "victoria" => 0x039be5,
        "waterloo-city" => 0x76d0bd,
        "elizabeth" => 0x60399e,
        "dlr" => 0x00afad,
        "liberty" => 0x61686b,
        "lioness" => 0xffa600,
        "mildmay" => 0x006fe6,
        "suffragette" => 0x18a95d,
        "weaver" => 0x9b0058,
        "windrush" => 0xdc241f,
        _ => 0x55606b,
    }
}

/// White on a line's colour, or near-black where white wouldn't reach 3:1, the
/// least contrast for large text (WCAG).
pub fn text_on(colour: u32) -> u32 {
    let channel = |shift: u32| {
        let c = f64::from((colour >> shift) & 0xff) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    if 1.05 / (luminance + 0.05) >= 3.0 {
        0xffffff
    } else {
        0x03071c
    }
}

/// Every line to ask TfL about: Home's, then KIOSK_TUBE_LINES, each once.
pub fn status_lines(configured: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = HOME_LINES.map(str::to_owned).to_vec();
    for l in configured {
        if !lines.contains(l) {
            lines.push(l.clone());
        }
    }
    lines
}

/// One line's status, for a block in its colour.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Status {
    pub name: String,
    pub text: String,
    /// GOOD, WARN (disrupted) or MUTED (closed overnight, or no data).
    pub tone: i32,
    pub colour: u32,
}

pub fn status(t: &Tube, id: &str) -> Status {
    let colour = line_colour(id);
    let line = t.lines.iter().flatten().find(|l| l.id == id);
    let Some(line) = line else {
        let loading = t.lines.is_none() && !t.lines_error;
        return Status {
            name: "Tube".into(),
            text: if loading { "Loading" } else { "No data" }.into(),
            tone: MUTED,
            colour,
        };
    };
    // A line can report several statuses (part closure + minor delays): show the worst.
    let worst = line
        .line_statuses
        .iter()
        .max_by_key(|s| level(s.status_severity));
    let (text, tone) = match worst.map(|s| (level(s.status_severity), s)) {
        None | Some((0, _)) => ("Good service".into(), GOOD),
        Some((1, _)) => ("Closed".into(), MUTED),
        Some((_, s)) => (short_status(&s.status_severity_description), WARN),
    };
    Status {
        name: line.name.clone(),
        text,
        tone,
        colour,
    }
}

/// One row per station + line + direction: where the next train goes, and when.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Departure {
    pub colour: u32,
    pub to: String,
    /// "then 5 min", or the line's name without a second train; the station instead
    /// when the page shows more than one.
    pub sub: String,
    /// "3", "due" or "".
    pub next: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Departures {
    /// The station, or "Tube" for several or none.
    pub title: String,
    pub rows: Vec<Departure>,
    /// Shown in place of rows: "…", "No data", "No trains due".
    pub msg: String,
    /// "stale since 14:05", or "".
    pub stale: String,
}

/// "Highbury & Islington Underground Station" -> "Highbury & Islington"
fn place_name(s: &str) -> String {
    let s = match s.rfind(" (") {
        Some(i) if s.ends_with(')') => &s[..i],
        _ => s,
    };
    let s = s.strip_suffix(" Station").map_or(s, |rest| {
        ["Underground", "Rail", "DLR", "Overground", "Elizabeth line"]
            .iter()
            .find_map(|kind| rest.strip_suffix(&format!(" {kind}")))
            .unwrap_or(rest)
    });
    s.trim().to_owned()
}

pub fn departures(t: &Tube, now: DateTime<Utc>) -> Departures {
    let stale = t
        .departures_ok_at
        .filter(|at| (now - *at).num_seconds() > STATUS_STALE_SECS)
        .map(|at| format!("stale since {}", at.with_timezone(&Local).format("%H:%M")))
        .unwrap_or_default();
    let Some(stops) = &t.departures else {
        let msg = if t.departures_error { "No data" } else { "…" };
        return Departures {
            title: "Tube".into(),
            msg: msg.into(),
            ..Departures::default()
        };
    };
    struct Row {
        order: usize,
        line: String,
        line_name: String,
        station: String,
        label: String,
        /// Seconds away, and where to.
        trains: Vec<(i64, String)>,
    }
    let mut rows: Vec<Row> = vec![];
    for (order, arrivals) in stops.iter().enumerate() {
        for a in arrivals.iter().flatten() {
            // "Southbound - Platform 3" -> "Southbound"; else where it's going.
            let dir = a
                .platform_name
                .as_deref()
                .unwrap_or("")
                .split(" - ")
                .next()
                .unwrap_or("")
                .trim();
            let to = [&a.destination_name, &a.towards]
                .into_iter()
                .flatten()
                .find(|s| !s.is_empty());
            let to = place_name(to.map_or(dir, String::as_str));
            let label = if dir.to_lowercase().ends_with("bound") {
                dir.to_owned()
            } else {
                to.clone()
            };
            let station = place_name(a.station_name.as_deref().unwrap_or(""));
            match rows
                .iter_mut()
                .find(|r| r.order == order && r.line == a.line_id && r.label == label)
            {
                Some(r) => r.trains.push((a.time_to_station, to)),
                None => rows.push(Row {
                    order,
                    line: a.line_id.clone(),
                    line_name: a.line_name.clone(),
                    station,
                    label,
                    trains: vec![(a.time_to_station, to)],
                }),
            }
        }
    }
    rows.sort_by(|x, y| {
        x.order
            .cmp(&y.order)
            .then(x.line.cmp(&y.line))
            .then(x.label.cmp(&y.label))
    });
    if rows.is_empty() {
        return Departures {
            title: "Tube".into(),
            msg: "No trains due".into(),
            stale,
            ..Departures::default()
        };
    }
    let mins = |s: i64| {
        if s < 60 {
            "due".to_owned()
        } else {
            (s / 60).to_string()
        }
    };
    rows.truncate(MAX_DEPARTURE_ROWS);
    let one_station = rows.iter().all(|r| r.station == rows[0].station);
    let title = if one_station && !rows[0].station.is_empty() {
        rows[0].station.clone()
    } else {
        "Tube".into()
    };
    Departures {
        title,
        rows: rows
            .into_iter()
            .map(|mut r| {
                r.trains.sort_unstable();
                let then = match r.trains.get(1) {
                    Some(&(s, _)) if s < 60 => "then due".into(),
                    Some(&(s, _)) => format!("then {} min", mins(s)),
                    None if r.line_name.is_empty() => String::new(),
                    None => format!("{} line", r.line_name),
                };
                let (secs, to) = r.trains.swap_remove(0);
                Departure {
                    colour: line_colour(&r.line),
                    to,
                    sub: if one_station { then } else { r.station },
                    next: mins(secs),
                }
            })
            .collect(),
        msg: String::new(),
        stale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::tfl::LineStatus;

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

    #[test]
    fn each_line_has_its_own_status() {
        let mut piccadilly = line("piccadilly", "Piccadilly", 9, "Minor Delays");
        piccadilly.line_statuses.push(LineStatus {
            status_severity: 6,
            status_severity_description: "Severe Delays".into(),
        });
        let t = Tube {
            lines: Some(vec![
                line("victoria", "Victoria", 10, "Good Service"),
                piccadilly,
            ]),
            ..Tube::default()
        };
        let c = status(&t, "victoria");
        assert_eq!(
            (c.name.as_str(), c.text.as_str(), c.tone, c.colour),
            ("Victoria", "Good service", GOOD, 0x039be5)
        );
        // The worst of a line's statuses.
        let c = status(&t, "piccadilly");
        assert_eq!(
            (c.name.as_str(), c.text.as_str(), c.tone, c.colour),
            ("Piccadilly", "Severe delays", WARN, 0x0019a8)
        );
        assert_eq!(status(&t, "mildmay").text, "No data");
    }

    #[test]
    fn polls_home_lines_and_configured_lines_once() {
        let configured = ["victoria", "mildmay"].map(str::to_owned);
        assert_eq!(
            status_lines(&configured),
            ["victoria", "piccadilly", "mildmay"]
        );
    }

    #[test]
    fn overnight_closure_is_muted() {
        let t = Tube {
            lines: Some(vec![line("victoria", "Victoria", 20, "Service Closed")]),
            ..Tube::default()
        };
        let c = status(&t, "victoria");
        assert_eq!((c.text.as_str(), c.tone), ("Closed", MUTED));
    }

    #[test]
    fn place_names() {
        assert_eq!(
            place_name("Highbury & Islington Underground Station"),
            "Highbury & Islington"
        );
        assert_eq!(
            place_name("Brixton Underground Station (Victoria)"),
            "Brixton"
        );
        assert_eq!(place_name("Walthamstow Central"), "Walthamstow Central");
    }

    #[test]
    fn departures_group_by_direction() {
        let a = |line: &str, platform: &str, dest: &str, secs: i64| Arrival {
            line_id: line.into(),
            line_name: "Victoria".into(),
            platform_name: Some(platform.into()),
            destination_name: Some(dest.into()),
            station_name: Some("Highbury & Islington Underground Station".into()),
            time_to_station: secs,
            ..Arrival::default()
        };
        let t = Tube {
            departures: Some(vec![Some(vec![
                a(
                    "victoria",
                    "Southbound - Platform 3",
                    "Brixton Underground Station",
                    400,
                ),
                a(
                    "victoria",
                    "Southbound - Platform 3",
                    "Brixton Underground Station",
                    30,
                ),
                a(
                    "victoria",
                    "Northbound - Platform 4",
                    "Walthamstow Central Underground Station",
                    200,
                ),
            ])]),
            departures_ok_at: Some(Utc::now()),
            ..Tube::default()
        };
        let d = departures(&t, Utc::now());
        assert_eq!(d.title, "Highbury & Islington");
        let rows: Vec<_> = d
            .rows
            .iter()
            .map(|r| (r.to.as_str(), r.next.as_str(), r.sub.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Walthamstow Central", "3", "Victoria line"),
                ("Brixton", "due", "then 6 min")
            ]
        );
    }

    #[test]
    fn several_stations_are_named_in_the_rows() {
        let a = |station: &str, secs: i64| {
            Some(vec![Arrival {
                line_id: "northern".into(),
                line_name: "Northern".into(),
                platform_name: Some("Southbound - Platform 1".into()),
                destination_name: Some("Morden Underground Station".into()),
                station_name: Some(station.into()),
                time_to_station: secs,
                ..Arrival::default()
            }])
        };
        let t = Tube {
            departures: Some(vec![
                a("Angel Underground Station", 120),
                a("Old Street Underground Station", 240),
            ]),
            ..Tube::default()
        };
        let d = departures(&t, Utc::now());
        assert_eq!(d.title, "Tube");
        assert_eq!(d.rows[0].sub, "Angel");
        assert_eq!(d.rows[1].sub, "Old Street");
    }

    #[test]
    fn text_reads_on_light_and_dark_lines() {
        for dark in ["victoria", "piccadilly", "northern", "mildmay", "windrush"] {
            assert_eq!(text_on(line_colour(dark)), 0xffffff, "{dark}");
        }
        for light in ["circle", "hammersmith-city", "waterloo-city", "lioness"] {
            assert_eq!(text_on(line_colour(light)), 0x03071c, "{light}");
        }
    }
}
