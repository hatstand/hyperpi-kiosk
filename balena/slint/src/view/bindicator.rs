//! The Bindicator: when the rubbish and the recycling next go out, each on its own
//! row. A row is lit from the day before until noon on the day, while there's
//! something to do.

use chrono::{DateTime, Local, TimeDelta, Timelike};

use crate::sources::sidecar::Bindicator;

/// The lorries have been by now, so move on to the next collection.
const COLLECTED_BY_HOUR: u32 = 12;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    /// "Fri", "Tonight" or "Today"; "" hides the row.
    pub when: String,
    /// Time to put them out.
    pub lit: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bins {
    pub rubbish: Row,
    /// Food and garden waste too: the council recycles them.
    pub recycling: Row,
}

fn is_recycling(kind: &str) -> bool {
    matches!(kind, "Recycling" | "Food" | "Garden")
}

/// `b` is the last good reading. Nothing shows before one, or when it has run out.
pub fn bins(b: Option<&Bindicator>, now: DateTime<Local>) -> Bins {
    let row = |recycling| b.map_or_else(Row::default, |b| next(b, recycling, now));
    Bins {
        rubbish: row(false),
        recycling: row(true),
    }
}

fn next(b: &Bindicator, recycling: bool, now: DateTime<Local>) -> Row {
    let today = now.date_naive();
    let from = if now.hour() < COLLECTED_BY_HOUR {
        today
    } else {
        today + TimeDelta::days(1)
    };
    let Some(next) = b
        .collections
        .iter()
        .find(|c| c.date >= from && c.kinds.iter().any(|k| is_recycling(k) == recycling))
    else {
        return Row::default();
    };
    let days = (next.date - today).num_days();
    Row {
        when: match days {
            0 => "Today".into(),
            1 => "Tonight".into(),
            2..=6 => next.date.format("%a").to_string(),
            // A weekday alone would read as this week's.
            _ => next.date.format("%-d %b").to_string(),
        },
        lit: days <= 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, TimeZone};

    use crate::sources::sidecar::BinCollection;

    fn show(day: u32, hour: u32) -> [(String, bool); 2] {
        let on = |day, kinds: &[&str]| BinCollection {
            date: NaiveDate::from_ymd_opt(2027, 1, day).unwrap(),
            kinds: kinds.iter().map(|k| (*k).into()).collect(),
        };
        let b = Bindicator {
            collections: vec![
                on(7, &["Food"]),
                on(8, &["Rubbish"]),
                on(14, &["Recycling", "Rubbish"]),
            ],
        };
        let now = Local.with_ymd_and_hms(2027, 1, day, hour, 0, 0).unwrap();
        let b = bins(Some(&b), now);
        [b.rubbish, b.recycling].map(|r| (r.when, r.lit))
    }

    #[test]
    fn each_row_counts_down_to_its_own_collection() {
        let is = |rubbish: (&str, bool), recycling: (&str, bool)| {
            [rubbish, recycling].map(|(when, lit)| (when.to_owned(), lit))
        };
        assert_eq!(show(1, 9), is(("8 Jan", false), ("Thu", false)));
        assert_eq!(show(6, 0), is(("Fri", false), ("Tonight", true)));
        assert_eq!(show(7, 11), is(("Tonight", true), ("Today", true)));
        assert_eq!(show(7, 12), is(("Tonight", true), ("14 Jan", false)));
        assert_eq!(show(8, 12), is(("Thu", false), ("Thu", false)));
    }

    #[test]
    fn hides_without_dates() {
        assert_eq!(bins(None, Local::now()), Bins::default());
        assert_eq!(
            show(20, 9),
            [(String::new(), false), (String::new(), false)]
        );
    }
}
