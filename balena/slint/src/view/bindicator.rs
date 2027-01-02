//! The Bindicator: when the bins next go out. Home has a row each for the rubbish
//! and the recycling; the Bins page has one for every kind. A row is lit from the
//! day before until noon on the day, while there's something to do.

use chrono::{DateTime, Local, NaiveDate, TimeDelta, Timelike};

use crate::sources::sidecar::{BinCollection, Bindicator};

/// The lorries have been by now, so move on to the next collection.
const COLLECTED_BY_HOUR: u32 = 12;
/// The Bins page's order; a kind the council adds goes after these.
const KINDS: [&str; 4] = ["Rubbish", "Recycling", "Food", "Garden"];
/// As many rows as the page fits.
const MAX_ROWS: usize = 4;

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

/// One kind on the Bins page.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Kind {
    pub name: String,
    /// "Fri 8 Jan", "Tonight" or "Today".
    pub when: String,
    /// "usually Thu" when a holiday moved it, else the one after: "then 15 Jan".
    pub sub: String,
    pub lit: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct All {
    pub rows: Vec<Kind>,
    /// Shown instead of rows.
    pub msg: String,
}

fn is_recycling(kind: &str) -> bool {
    matches!(kind, "Recycling" | "Food" | "Garden")
}

/// The collections still to come, soonest first.
fn upcoming(b: &Bindicator, now: DateTime<Local>) -> impl Iterator<Item = &BinCollection> {
    let today = now.date_naive();
    let from = if now.hour() < COLLECTED_BY_HOUR {
        today
    } else {
        today + TimeDelta::days(1)
    };
    b.collections.iter().filter(move |c| c.date >= from)
}

/// "Today" or "Tonight" while there's something to do.
fn due(date: NaiveDate, now: DateTime<Local>) -> Option<&'static str> {
    match (date - now.date_naive()).num_days() {
        0 => Some("Today"),
        1 => Some("Tonight"),
        _ => None,
    }
}

/// Home's rows. `b` is the last good reading; nothing shows before one.
pub fn bins(b: Option<&Bindicator>, now: DateTime<Local>) -> Bins {
    let row = |recycling| {
        b.and_then(|b| upcoming(b, now).find(|c| is_recycling(&c.kind) == recycling))
            .map_or_else(Row::default, |c| {
                let due = due(c.date, now);
                // A weekday alone would read as this week's.
                let near = (c.date - now.date_naive()).num_days() < 7;
                let day = if near { "%a" } else { "%-d %b" };
                Row {
                    when: due.map_or_else(|| c.date.format(day).to_string(), Into::into),
                    lit: due.is_some(),
                }
            })
    };
    Bins {
        rubbish: row(false),
        recycling: row(true),
    }
}

/// The Bins page.
pub fn all(b: Option<&Bindicator>, now: DateTime<Local>) -> All {
    let mut kinds: Vec<&str> = Vec::new();
    for c in b.iter().flat_map(|b| upcoming(b, now)) {
        if !kinds.contains(&c.kind.as_str()) {
            kinds.push(&c.kind);
        }
    }
    kinds.sort_by_key(|k| KINDS.iter().position(|o| o == k).unwrap_or(KINDS.len()));
    let rows: Vec<Kind> = kinds
        .into_iter()
        .take(MAX_ROWS)
        .filter_map(|kind| {
            let mut dates = upcoming(b?, now).filter(|c| c.kind == kind);
            let next = dates.next()?;
            let due = due(next.date, now);
            Some(Kind {
                name: kind.to_owned(),
                when: due.map_or_else(|| next.date.format("%a %-d %b").to_string(), Into::into),
                sub: if next.usual == next.date {
                    dates
                        .next()
                        .map(|c| c.date.format("then %-d %b").to_string())
                        .unwrap_or_default()
                } else {
                    next.usual.format("usually %a").to_string()
                },
                lit: due.is_some(),
            })
        })
        .collect();
    let msg = match b.map(|b| b.status.as_str()) {
        _ if !rows.is_empty() => "",
        None | Some("starting") => "Loading…",
        Some("not_set_up") => "No address set",
        Some("offline") => "Data service offline",
        Some("no_collections") => "No collections found for this address",
        Some(_) => "No data",
    };
    All {
        rows,
        msg: msg.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn on(day: u32, kind: &str, usual: u32) -> BinCollection {
        let date = |d| NaiveDate::from_ymd_opt(2027, 1, d).unwrap();
        BinCollection {
            date: date(day),
            kind: kind.into(),
            usual: date(usual),
        }
    }

    fn reading() -> Bindicator {
        Bindicator {
            status: "ok".into(),
            collections: vec![
                on(7, "Food", 6),
                on(8, "Rubbish", 7),
                on(14, "Food", 14),
                on(14, "Recycling", 14),
                on(14, "Rubbish", 14),
                on(21, "Recycling", 21),
            ],
        }
    }

    fn at(day: u32, hour: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2027, 1, day, hour, 0, 0).unwrap()
    }

    fn show(day: u32, hour: u32) -> [(String, bool); 2] {
        let b = bins(Some(&reading()), at(day, hour));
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
    fn the_page_has_a_row_per_kind() {
        let row = |name: &str, when: &str, sub: &str, lit| Kind {
            name: name.into(),
            when: when.into(),
            sub: sub.into(),
            lit,
        };
        let got = all(Some(&reading()), at(6, 9));
        assert_eq!(
            got.rows,
            [
                row("Rubbish", "Fri 8 Jan", "usually Thu", false),
                row("Recycling", "Thu 14 Jan", "then 21 Jan", false),
                row("Food", "Tonight", "usually Wed", true),
            ]
        );
        assert_eq!(got.msg, "");
    }

    #[test]
    fn says_why_without_dates() {
        let msg = |status: &str| {
            let b = Bindicator {
                status: status.into(),
                collections: vec![],
            };
            all(Some(&b), at(1, 9)).msg
        };
        assert_eq!(bins(None, at(1, 9)), Bins::default());
        assert_eq!(bins(Some(&reading()), at(22, 9)), Bins::default());
        assert_eq!(all(None, at(1, 9)).msg, "Loading…");
        assert_eq!(msg("not_set_up"), "No address set");
        assert_eq!(msg("failed"), "No data");
    }
}
