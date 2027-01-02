//! The 153 bus (bus.ts): next buses both ways from the stops at the end of the
//! road. Each direction lists stops in order of preference; a stop with an
//! active TfL closure is skipped, so the tile moves back by itself when it reopens.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

pub const LINE: &str = "153";
pub const STALE_SECS: i64 = 120;

/// Index into DIRECTIONS of the one Home shows; Travel shows both.
pub const SOUTHBOUND: usize = 1;

pub struct Stop {
    pub id: &'static str,
    pub name: &'static str,
}

pub struct Direction {
    /// Fits beside the big minutes on the LED board.
    pub short: &'static str,
    pub stops: &'static [Stop],
}

pub const DIRECTIONS: [Direction; 2] = [
    Direction {
        short: "Finsbury Pk",
        stops: &[
            Stop {
                id: "490004316N",
                name: "Ellington St (X)",
            },
            Stop {
                id: "490010518N",
                name: "Westbourne Rd (W)",
            },
        ],
    },
    Direction {
        short: "Liverpool St",
        stops: &[
            Stop {
                id: "490003403S",
                name: "Ellington St (U)",
            },
            Stop {
                id: "490010518S",
                name: "Offord Rd (V)",
            },
        ],
    },
];

/// One direction's arrivals at the stop in use.
#[derive(Clone, Debug)]
pub struct Arrivals {
    /// Index into the direction's stops.
    pub stop: usize,
    /// Stops passed over because they're closed.
    pub skipped: Vec<usize>,
    pub times: Vec<DateTime<Utc>>,
}

#[derive(Default)]
pub struct Bus {
    /// Stop id -> when its closure ends.
    pub closed: HashMap<&'static str, DateTime<Utc>>,
    pub arrivals: [Option<Arrivals>; 2],
    pub ok_at: Option<DateTime<Utc>>,
}

impl Bus {
    /// The first stop that isn't closed, and those skipped; the last one if all are.
    pub fn choose(&self, dir: usize) -> (usize, Vec<usize>) {
        let stops = DIRECTIONS[dir].stops;
        let skipped: Vec<usize> = (0..stops.len())
            .take_while(|&i| self.closed.contains_key(stops[i].id))
            .collect();
        let stop = if skipped.len() == stops.len() {
            stops.len() - 1
        } else {
            skipped.len()
        };
        (stop, skipped.into_iter().filter(|&i| i != stop).collect())
    }

    /// Whole minutes to the next `n` buses; 0 means due. None before the first answer.
    fn upcoming(&self, dir: usize, now: DateTime<Utc>, n: usize) -> Option<Vec<i64>> {
        self.arrivals[dir].as_ref().map(|a| {
            a.times
                .iter()
                .map(|t| (*t - now).num_seconds())
                .filter(|s| *s > -30)
                .take(n)
                .map(|s| (s / 60).max(0))
                .collect()
        })
    }

    fn stale_note(&self, now: DateTime<Utc>) -> Option<String> {
        let age = (now - self.ok_at?).num_seconds();
        (age > STALE_SECS).then(|| format!("{} min old", (age + 30) / 60))
    }
}

fn first(m: i64) -> String {
    if m == 0 { "due".into() } else { m.to_string() }
}

/// One direction's LED board: the next bus, then the two after it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sign {
    pub to: String,
    /// "then 9, 15 min", or what's wrong. The LED font has no "…" or "·".
    pub sub: String,
    pub sub_warn: bool,
    /// "3", "due", or "" for none.
    pub first: String,
    /// "Westbourne Rd (W)" while the usual stop is closed, else "".
    pub stop: String,
}

pub fn sign(b: &Bus, dir: usize, now: DateTime<Utc>) -> Sign {
    let mins = b.upcoming(dir, now, 3);
    let stale = b.stale_note(now);
    let sub = match (&stale, &mins) {
        (Some(s), _) => s.clone(),
        (None, None) => "loading".into(),
        (None, Some(m)) if m.is_empty() => "no buses due".into(),
        (None, Some(m)) if m.len() > 1 => {
            let later: Vec<String> = m[1..].iter().map(i64::to_string).collect();
            format!("then {} min", later.join(", "))
        }
        _ => String::new(),
    };
    let stop = b.arrivals[dir]
        .as_ref()
        .filter(|a| !a.skipped.is_empty())
        .map(|a| DIRECTIONS[dir].stops[a.stop].name.to_owned())
        .unwrap_or_default();
    Sign {
        to: DIRECTIONS[dir].short.into(),
        sub,
        sub_warn: stale.is_some(),
        first: mins
            .and_then(|m| m.first().copied())
            .map(first)
            .unwrap_or_default(),
        stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    fn bus(times: [Vec<i64>; 2], now: DateTime<Utc>) -> Bus {
        let [a, b] = times.map(|t| {
            Some(Arrivals {
                stop: 0,
                skipped: vec![],
                times: t.into_iter().map(|s| now + TimeDelta::seconds(s)).collect(),
            })
        });
        Bus {
            arrivals: [a, b],
            ok_at: Some(now),
            ..Bus::default()
        }
    }

    #[test]
    fn home_counts_down_and_says_due() {
        let now = Utc::now();
        let b = bus([vec![20, 545, 960], vec![]], now);
        assert_eq!(
            sign(&b, 0, now),
            Sign {
                to: "Finsbury Pk".into(),
                sub: "then 9, 16 min".into(),
                sub_warn: false,
                first: "due".into(),
                stop: String::new()
            }
        );
        assert_eq!(sign(&b, 1, now).sub, "no buses due");
    }

    #[test]
    fn goes_stale() {
        let now = Utc::now();
        let mut b = bus([vec![300], vec![300]], now);
        b.ok_at = Some(now - TimeDelta::minutes(4));
        let h = sign(&b, 0, now);
        assert_eq!((h.sub.as_str(), h.sub_warn), ("4 min old", true));
    }

    #[test]
    fn skips_closed_stop_and_says_so() {
        let now = Utc::now();
        let mut b = bus([vec![200, 500, 800], vec![]], now);
        b.closed.insert("490004316N", now + TimeDelta::days(3));
        assert_eq!(b.choose(0), (1, vec![0]));
        b.arrivals[0].as_mut().unwrap().stop = 1;
        b.arrivals[0].as_mut().unwrap().skipped = vec![0];
        let s = sign(&b, 0, now);
        assert_eq!((s.first.as_str(), s.sub.as_str()), ("3", "then 8, 13 min"));
        assert_eq!(s.stop, "Westbourne Rd (W)");
    }

    #[test]
    fn all_closed_uses_last_stop() {
        let mut b = Bus::default();
        let end = Utc::now() + TimeDelta::days(1);
        b.closed.insert("490003403S", end);
        b.closed.insert("490010518S", end);
        assert_eq!(b.choose(1), (1, vec![0]));
    }
}
