//! Tube (tube.ts): line status for the pair cells, and departures from the
//! KIOSK_TUBE_STOP stations for the Tube page.

use chrono::{DateTime, Local, Utc};

use super::{Cell, GOOD, MUTED, NORMAL, WARN};
use crate::sources::tfl::{Arrival, Line};

pub const STATUS_STALE_SECS: i64 = 5 * 60;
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

/// A cell's status in a word or two, big enough to read from a metre away.
fn short_status(text: &str) -> String {
    let t = text.to_lowercase();
    let word = if t.starts_with("good") {
        "Good"
    } else if t.contains("part") {
        "Partial"
    } else if t.contains("suspend") {
        "Stopped"
    } else if t.contains("closed") || t.contains("closure") || t.contains("not running") {
        "Closed"
    } else if t.contains("severe") {
        "Severe"
    } else if t.contains("minor") || t.contains("delay") {
        "Delays"
    } else {
        return text.to_owned();
    };
    word.to_owned()
}

/// The line bar colours from tokens.css; unknown lines are muted.
pub fn line_colour(id: &str) -> u32 {
    match id {
        "bakerloo" => 0xb36305,
        "central" => 0xe32017,
        "circle" => 0xffd300,
        "district" => 0x00782a,
        "hammersmith-city" => 0xf3a9bb,
        "jubilee" => 0xa0a5a9,
        "metropolitan" => 0x9b0056,
        "northern" => 0x000000,
        "piccadilly" => 0x003688,
        "victoria" => 0x0098d4,
        "waterloo-city" => 0x95cdba,
        "elizabeth" => 0x6950a1,
        "dlr" => 0x00a4a7,
        "liberty" => 0x676767,
        "lioness" => 0xf1b41c,
        "mildmay" => 0x437ec1,
        "suffragette" => 0x39b97a,
        "weaver" => 0x893b67,
        "windrush" => 0xdc241f,
        _ => 0xb4bec8,
    }
}

struct LineState<'a> {
    id: &'a str,
    name: &'a str,
    level: u8,
    text: String,
}

/// A pair cell for `lines`: the worst disrupted line, else the first one.
pub fn cell(t: &Tube, lines: &[String]) -> Cell {
    let Some(data) = &t.lines else {
        let value = if t.lines_error { "No data" } else { "…" };
        return Cell {
            label: "Tube".into(),
            value: value.into(),
            tone: MUTED,
            ..Cell::default()
        };
    };
    let states: Vec<LineState> = lines
        .iter()
        .filter_map(|id| data.iter().find(|l| &l.id == id))
        .map(|l| {
            // A line can report several statuses (part closure + minor delays): show the worst.
            let worst = l
                .line_statuses
                .iter()
                .max_by_key(|s| level(s.status_severity));
            LineState {
                id: &l.id,
                name: &l.name,
                level: worst.map_or(0, |s| level(s.status_severity)),
                text: match worst {
                    Some(s) if level(s.status_severity) != 0 => {
                        s.status_severity_description.clone()
                    }
                    _ => "Good service".into(),
                },
            }
        })
        .collect();
    let worst = states
        .iter()
        .filter(|s| s.level >= 2)
        .max_by_key(|s| s.level);
    let Some(shown) = worst.or(states.first()) else {
        return Cell {
            label: "Tube".into(),
            value: "No data".into(),
            tone: MUTED,
            ..Cell::default()
        };
    };
    let n_bad = states.iter().filter(|s| s.level >= 2).count();
    let all_closed = states.iter().all(|s| s.level == 1);
    let (text, tone) = match worst {
        Some(w) => (short_status(&w.text), WARN),
        None if all_closed => ("Closed".into(), MUTED),
        None => ("Good".into(), GOOD),
    };
    let more = if n_bad > 1 {
        format!(" +{}", n_bad - 1)
    } else {
        String::new()
    };
    Cell {
        label: format!("{}{more}", shown.name),
        label_tone: NORMAL,
        value: text,
        unit: String::new(),
        tone,
        bar: Some(line_colour(shown.id)),
    }
}

/// One row per station + line + direction: direction over station, next train big.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Departure {
    pub bar: u32,
    pub dir: String,
    pub station: String,
    /// "3", "due" or "".
    pub next: String,
    /// "then 5", "then due" or "".
    pub then: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Departures {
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
            msg: msg.into(),
            ..Departures::default()
        };
    };
    struct Row {
        order: usize,
        line: String,
        station: String,
        label: String,
        secs: Vec<i64>,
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
            let label = if dir.to_lowercase().ends_with("bound") {
                dir.to_owned()
            } else {
                let to = [&a.destination_name, &a.towards]
                    .into_iter()
                    .flatten()
                    .find(|s| !s.is_empty());
                place_name(to.map_or(dir, String::as_str))
            };
            let station = place_name(a.station_name.as_deref().unwrap_or(""));
            match rows
                .iter_mut()
                .find(|r| r.order == order && r.line == a.line_id && r.label == label)
            {
                Some(r) => r.secs.push(a.time_to_station),
                None => rows.push(Row {
                    order,
                    line: a.line_id.clone(),
                    station,
                    label,
                    secs: vec![a.time_to_station],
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
    Departures {
        rows: rows
            .into_iter()
            .take(MAX_DEPARTURE_ROWS)
            .map(|mut r| {
                r.secs.sort_unstable();
                Departure {
                    bar: line_colour(&r.line),
                    dir: r.label,
                    station: r.station,
                    next: r.secs.first().map(|&s| mins(s)).unwrap_or_default(),
                    then: r
                        .secs
                        .get(1)
                        .map(|&s| format!("then {}", mins(s)))
                        .unwrap_or_default(),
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

    fn lines(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn shows_worst_line() {
        let t = Tube {
            lines: Some(vec![
                line("victoria", "Victoria", 10, "Good Service"),
                line("mildmay", "Mildmay", 9, "Minor Delays"),
                line("windrush", "Windrush", 6, "Severe Delays"),
            ]),
            ..Tube::default()
        };
        let c = cell(&t, &lines(&["victoria", "mildmay", "windrush"]));
        assert_eq!(
            (c.label.as_str(), c.value.as_str(), c.tone, c.bar),
            ("Windrush +1", "Severe", WARN, Some(0xdc241f))
        );
        // Travel's cells show one line each.
        let one = cell(&t, &lines(&["victoria"]));
        assert_eq!(
            (one.label.as_str(), one.value.as_str(), one.tone),
            ("Victoria", "Good", GOOD)
        );
    }

    #[test]
    fn overnight_closure_is_muted() {
        let t = Tube {
            lines: Some(vec![line("victoria", "Victoria", 20, "Service Closed")]),
            ..Tube::default()
        };
        let c = cell(&t, &lines(&["victoria"]));
        assert_eq!((c.value.as_str(), c.tone), ("Closed", MUTED));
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
        assert_eq!(d.rows.len(), 2);
        assert_eq!(
            (
                d.rows[0].dir.as_str(),
                d.rows[0].next.as_str(),
                d.rows[0].then.as_str()
            ),
            ("Northbound", "3", "")
        );
        assert_eq!(
            (
                d.rows[1].dir.as_str(),
                d.rows[1].next.as_str(),
                d.rows[1].then.as_str()
            ),
            ("Southbound", "due", "then 6")
        );
        assert_eq!(d.rows[1].station, "Highbury & Islington");
    }
}
