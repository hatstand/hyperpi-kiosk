//! The Bindicator: which bins go out next, and when. Lit from the day before until
//! noon on the day, while there's something to do.

use chrono::{DateTime, Local, TimeDelta, Timelike};

use crate::sources::sidecar::Bindicator;

/// The lorries have been by now, so move on to the next collection.
const COLLECTED_BY_HOUR: u32 = 12;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bins {
    /// "Bins", or the kind when only one is collected ("Recycling").
    pub label: String,
    /// "Fri", "Tonight" or "Today"; "" hides the cell.
    pub when: String,
    /// Time to put them out.
    pub lit: bool,
}

/// `b` is the last good reading. Nothing shows before one, or when it has run out.
pub fn bins(b: Option<&Bindicator>, now: DateTime<Local>) -> Bins {
    let today = now.date_naive();
    let from = if now.hour() < COLLECTED_BY_HOUR {
        today
    } else {
        today + TimeDelta::days(1)
    };
    let Some(next) = b.and_then(|b| b.collections.iter().find(|c| c.date >= from)) else {
        return Bins::default();
    };
    let days = (next.date - today).num_days();
    Bins {
        label: match next.kinds.as_slice() {
            [only] => only.clone(),
            _ => "Bins".into(),
        },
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

    fn show(day: u32, hour: u32) -> (String, String, bool) {
        let on = |day, kinds: &[&str]| BinCollection {
            date: NaiveDate::from_ymd_opt(2027, 1, day).unwrap(),
            kinds: kinds.iter().map(|k| (*k).into()).collect(),
        };
        let b = Bindicator {
            collections: vec![on(8, &["Food", "Rubbish"]), on(14, &["Recycling"])],
        };
        let now = Local.with_ymd_and_hms(2027, 1, day, hour, 0, 0).unwrap();
        let b = bins(Some(&b), now);
        (b.label, b.when, b.lit)
    }

    #[test]
    fn counts_down_to_the_collection() {
        let is = |label: &str, when: &str, lit| (label.to_owned(), when.to_owned(), lit);
        assert_eq!(show(1, 9), is("Bins", "8 Jan", false));
        assert_eq!(show(2, 9), is("Bins", "Fri", false));
        assert_eq!(show(7, 0), is("Bins", "Tonight", true));
        assert_eq!(show(8, 11), is("Bins", "Today", true));
        assert_eq!(show(8, 12), is("Recycling", "Thu", false));
    }

    #[test]
    fn hides_without_dates() {
        assert_eq!(bins(None, Local::now()), Bins::default());
        assert_eq!(show(20, 9).1, "");
    }
}
