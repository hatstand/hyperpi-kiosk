//! Bindicator: when Islington Council next collects the bins.
//!
//! The council has no API, so this reads the same public pages a resident does:
//!
//! - `/your-area?Postcode=…&Uprn=…` lists each collection at an address with its
//!   weekday ("Food waste recycling - …, collected every week on Thursday");
//! - the Christmas and bank holiday pages have a table of usual days and the days
//!   that replace them. The council takes these down out of season, so a 404 there
//!   means no changes.
//!
//! Settings (balena variables on the `browser` service; the repo is public, so
//! they belong nowhere else):
//!
//! ```text
//! BINDICATOR_POSTCODE   the home's postcode. Required.
//! BINDICATOR_UPRN       its Unique Property Reference Number. Required. See
//!                       balena/README.md for how to find it.
//! ```
//!
//! State on /bindicator: `{"collections": [{"date", "kind", "usual"}]}`, soonest
//! first, from yesterday (the page knows the local date, this doesn't) to four
//! weeks ahead. `kind` is a short name ("Rubbish", "Recycling", "Food", "Garden");
//! `usual` is the date a holiday moved it from, or the same date.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc, Weekday};
use serde_json::{Value, json};

use crate::provider::{
    Fix, Issue, PollError, PollRecord, Provider, ProviderError, Severity, State,
};

const SITE: &str = "https://www.islington.gov.uk";
const HOLIDAY_PAGES: [&str; 2] = [
    "/contact-us/christmas-opening-times",
    "/contact-us/bank-holiday-services",
];
const USER_AGENT: &str = "kiosk-data/0.1";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Dates are worked out afresh this often, and failed fetches retried.
const INTERVAL: u64 = 15 * 60;
/// The council's pages change a few times a year.
const FETCH_EVERY: TimeDelta = TimeDelta::hours(12);
/// Keep using pages this old, without a warning, while the council's site is down.
const KEEP_FOR: TimeDelta = TimeDelta::days(3);
const DAYS_AHEAD: i64 = 28;
/// A holiday moves a collection by a few days at most.
const MAX_SHIFT_DAYS: i64 = 7;

/// A weekly collection: what, and on which day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Weekly {
    kind: String,
    day: Weekday,
}

/// Usual date -> the date that replaces it.
type Shifts = BTreeMap<NaiveDate, NaiveDate>;

#[derive(Debug, Clone, Default)]
struct Schedule {
    weekly: Vec<Weekly>,
    shifts: Shifts,
    /// Collections or holiday rows that didn't parse, for the warnings page.
    unread: Vec<String>,
}

// --- Reading the pages ----------------------------------------------------------

/// The text of an HTML fragment: no tags, common entities decoded, spaces collapsed.
fn text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&#39;", "'")
        .replace("&ndash;", "-")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What's inside each `<tag …>…</tag>`; fine for tags that don't nest.
fn elements<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(&open) {
        rest = &rest[at + open.len()..];
        // "<th" also starts "<thead".
        if !rest.starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
            continue;
        }
        let Some((_, body)) = rest.split_once('>') else {
            break;
        };
        let Some((inside, after)) = body.split_once(&close) else {
            break;
        };
        found.push(inside);
        rest = after;
    }
    found
}

fn weekday(word: &str) -> Option<Weekday> {
    // chrono also takes "Mon"; the council writes days in full.
    word.trim_matches(|c: char| !c.is_alphabetic()).parse().ok()
}

fn kind(name: &str) -> String {
    let n = name.to_lowercase();
    // "Food waste recycling" and "Non-recyclable rubbish" need this order.
    let short = if n.contains("food") || n.contains("kitchen") {
        "Food"
    } else if n.contains("garden") {
        "Garden"
    } else if n.contains("rubbish") || n.contains("refuse") {
        "Rubbish"
    } else if n.contains("recycling") {
        "Recycling"
    } else {
        name
    };
    short.to_owned()
}

/// The collections on a `/your-area` page, and the items that don't parse. None
/// when the page has no collections section, as for an unknown UPRN.
fn parse_collections(html: &str) -> Option<(Vec<Weekly>, Vec<String>)> {
    let (_, section) = html.split_once("Waste and recycling collections")?;
    let list = *elements(section.split("<h2").next()?, "ul").first()?;
    let (mut weekly, mut unread) = (Vec::new(), Vec::new());
    for item in elements(list, "li").into_iter().map(text) {
        let days: Option<Vec<Weekday>> = item
            .split_once("collected every week on ")
            .and_then(|(_, days)| days.replace(" and ", ",").split(',').map(weekday).collect());
        let Some(days) = days else {
            // Any other frequency doesn't say which week it's on.
            unread.push(item);
            continue;
        };
        let kind = kind(item.split(" - ").next().unwrap_or(&item));
        for day in days {
            let w = Weekly {
                kind: kind.clone(),
                day,
            };
            if !weekly.contains(&w) {
                weekly.push(w);
            }
        }
    }
    (!weekly.is_empty() || !unread.is_empty()).then_some((weekly, unread))
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// "Friday 1 January": the nearest year to `today` where the weekday is right.
fn parse_date(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let mut words = s.split_whitespace();
    let day = weekday(words.next()?)?;
    let of_month: u32 = words.next()?.parse().ok()?;
    let name = words.next()?.to_lowercase();
    let month = u32::try_from(MONTHS.iter().position(|m| *m == name)?).ok()? + 1;
    (today.year() - 1..=today.year() + 1)
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, of_month))
        .filter(|d| d.weekday() == day)
        .min_by_key(|d| (*d - today).num_days().abs())
}

/// One row of a holiday table. The usual day may be a date, or only a weekday in
/// the week of the new date. Ok(None) is a row that changes nothing.
fn parse_shift(
    usual: &str,
    new: &str,
    today: NaiveDate,
) -> Result<Option<(NaiveDate, NaiveDate)>, ()> {
    if new.to_lowercase().starts_with("no change") {
        return Ok(None);
    }
    let to = parse_date(new, today).ok_or(())?;
    let from = match parse_date(usual, today) {
        Some(d) => d,
        None if !usual.contains(' ') => {
            let day = weekday(usual).ok_or(())?;
            (1..=MAX_SHIFT_DAYS)
                .map(|n| to - TimeDelta::days(n))
                .find(|d| d.weekday() == day)
                .ok_or(())?
        }
        None => return Err(()),
    };
    // Anything further apart is a misread.
    if (to - from).num_days().abs() > MAX_SHIFT_DAYS {
        return Err(());
    }
    Ok(Some((from, to)))
}

/// The changed days on a holiday page, and the rows that don't parse.
fn parse_shifts(html: &str, today: NaiveDate) -> (Shifts, Vec<String>) {
    let (mut shifts, mut unread) = (Shifts::new(), Vec::new());
    for table in elements(html, "table") {
        if !text(table).to_lowercase().contains("usual collection day") {
            continue;
        }
        for row in elements(table, "tr") {
            // Cells are a mix of <th> and <td>; make them all one.
            let row = row.replace("<th", "<td").replace("</th>", "</td>");
            let cells: Vec<String> = elements(&row, "td").into_iter().map(text).collect();
            let [usual, new] = cells.as_slice() else {
                continue;
            };
            if usual.to_lowercase().starts_with("usual") {
                continue;
            }
            match parse_shift(usual, new, today) {
                Ok(Some((from, to))) => {
                    shifts.insert(from, to);
                }
                Ok(None) => {}
                Err(()) => unread.push(format!("{usual}: {new}")),
            }
        }
    }
    (shifts, unread)
}

// --- Dates ----------------------------------------------------------------------

/// One kind's collection on `date`, moved from `usual` if they differ.
#[derive(Debug, PartialEq, Eq)]
struct Collection {
    date: NaiveDate,
    kind: String,
    usual: NaiveDate,
}

/// Every collection from yesterday to four weeks ahead, soonest first.
fn collections(s: &Schedule, today: NaiveDate) -> Vec<Collection> {
    let first = today - TimeDelta::days(1);
    let last = today + TimeDelta::days(DAYS_AHEAD);
    let mut found: BTreeMap<(NaiveDate, &str), NaiveDate> = BTreeMap::new();
    // Start early enough to catch usual days that moved past `first`.
    let start = first - TimeDelta::days(MAX_SHIFT_DAYS);
    for usual in start.iter_days().take_while(|d| *d <= last) {
        let date = s.shifts.get(&usual).copied().unwrap_or(usual);
        if date < first {
            continue;
        }
        for w in s.weekly.iter().filter(|w| w.day == usual.weekday()) {
            // A moved collection can land on the same kind's usual day, which wins.
            let slot = found.entry((date, &w.kind)).or_insert(usual);
            if date == usual {
                *slot = usual;
            }
        }
    }
    found
        .into_iter()
        .map(|((date, kind), usual)| Collection {
            date,
            kind: kind.to_owned(),
            usual,
        })
        .collect()
}

/// True around Christmas while the council's table for it is missing: collections
/// always move then, so the usual days are probably wrong.
fn christmas_missing(shifts: &Shifts, today: NaiveDate) -> bool {
    let season = matches!((today.month(), today.day()), (12, 18..) | (1, ..=5));
    season && !shifts.keys().any(|d| (*d - today).num_days().abs() <= 21)
}

// --- Provider -------------------------------------------------------------------

#[derive(Debug, Default)]
struct Kept {
    schedule: Schedule,
    fetched_at: Option<DateTime<Utc>>,
}

pub struct Bindicator {
    postcode: String,
    uprn: String,
    kept: Mutex<Kept>,
}

/// A page's HTML, or None for a 404.
fn get(path: &str, query: &[(&str, &str)]) -> Result<Option<String>, PollError> {
    let mut req = crate::http::agent(TIMEOUT)
        .get(format!("{SITE}{path}"))
        .header("User-Agent", USER_AGENT);
    for (k, v) in query {
        req = req.query(k, v);
    }
    let mut resp = req.call()?;
    match resp.status().as_u16() {
        404 => Ok(None),
        code if code >= 400 => Err(PollError::Failed(format!("Http{code}"))),
        _ => Ok(Some(resp.body_mut().read_to_string()?)),
    }
}

fn no_collections() -> ProviderError {
    ProviderError::new(
        "no_collections",
        "The council's page lists no bin collections for this address",
    )
    .severity(Severity::NeedsYou)
    .fix(Fix::text(
        "Check BINDICATOR_POSTCODE and BINDICATOR_UPRN in balena against islington.gov.uk/your-area.",
    ))
}

impl Bindicator {
    fn fetch(&self, today: NaiveDate) -> Result<Schedule, PollError> {
        let query = [
            ("Postcode", self.postcode.as_str()),
            ("Uprn", self.uprn.as_str()),
        ];
        let page = get("/your-area", &query)?.ok_or_else(no_collections)?;
        let (weekly, mut unread) = parse_collections(&page).ok_or_else(no_collections)?;
        let mut shifts = Shifts::new();
        for path in HOLIDAY_PAGES {
            if let Some(page) = get(path, &[])? {
                let (found, bad) = parse_shifts(&page, today);
                shifts.extend(found);
                unread.extend(bad);
            }
        }
        Ok(Schedule {
            weekly,
            shifts,
            unread,
        })
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Provider for Bindicator {
    fn name(&self) -> &'static str {
        "bindicator"
    }
    fn label(&self) -> &'static str {
        "Bindicator"
    }
    fn interval(&self) -> u64 {
        INTERVAL
    }

    fn poll(&self) -> Result<State, PollError> {
        let now = Utc::now();
        let today = now.date_naive();
        let age = self.kept().fetched_at.map(|t| now - t);
        if age.is_none_or(|a| a >= FETCH_EVERY) {
            // Fetch without the lock: /health takes it too.
            match self.fetch(today) {
                Ok(schedule) => {
                    *self.kept() = Kept {
                        schedule,
                        fetched_at: Some(now),
                    };
                }
                Err(PollError::Failed(_)) if age.is_some_and(|a| a < KEEP_FOR) => {}
                Err(e) => return Err(e),
            }
        }
        let list: Vec<Value> = collections(&self.kept().schedule, today)
            .into_iter()
            .map(|c| json!({"date": c.date.to_string(), "kind": c.kind, "usual": c.usual.to_string()}))
            .collect();
        let mut state = State::new();
        state.insert("collections".to_owned(), Value::Array(list));
        Ok(state)
    }

    fn health(&self, _record: &PollRecord) -> Vec<Issue> {
        let kept = self.kept();
        if kept.fetched_at.is_none() {
            return Vec::new();
        }
        let check = || Some(Fix::text("Check the days at islington.gov.uk/your-area."));
        let mut issues = Vec::new();
        if let Some(first) = kept.schedule.unread.first() {
            issues.push(Issue {
                code: "unread".to_owned(),
                severity: Severity::Soon,
                title: "Some bin days not understood".to_owned(),
                detail: Some(format!("The council's page says \"{first}\".")),
                fix: check(),
            });
        }
        if christmas_missing(&kept.schedule.shifts, Utc::now().date_naive()) {
            issues.push(Issue {
                code: "christmas_missing".to_owned(),
                severity: Severity::Soon,
                title: "Christmas bin days not found".to_owned(),
                detail: Some("Showing the usual days, which probably change.".to_owned()),
                fix: check(),
            });
        }
        issues
    }
}

pub fn create() -> Option<Bindicator> {
    Some(Bindicator {
        postcode: crate::provider::env("BINDICATOR_POSTCODE")?,
        uprn: crate::provider::env("BINDICATOR_UPRN")?,
        kept: Mutex::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// The layout of islington.gov.uk/your-area on 2027-01-02.
    fn area(items: &[&str]) -> String {
        let items: String = items
            .iter()
            .map(|i| format!("<li>\r\n     {i}\r\n   </li>\r\n"))
            .collect();
        format!(
            "<h2 class=\"btn\">Libraries</h2><ul><li>Other</li></ul>\
             <h2 class=\"btn\" role=\"button\">Waste and recycling collections<span></span></h2>\r\n\
             <div class=\"m-toggle-content\"><ul>\r\n{items}</ul>\
             <p><a href=\"x\">Find out more</a></p></div><h2>Mixed recycling points</h2>"
        )
    }

    /// Rows from the council's 2026-27 Christmas table.
    const CHRISTMAS: &str = "<table class=\"responsive\"> <thead> <tr> <th>Usual collection day</th> \
        <th>Christmas and New Year collection day</th> </tr> </thead> <tbody> \
        <tr> <th>Thursday 24&nbsp;December&nbsp;</th> <td>No change</td> </tr> \
        <tr> <th>Thursday 31 December</th> <td>Saturday 2 January</td> </tr> \
        <tr> <th>Friday 1 January</th> <td>Monday 4 January</td> </tr> \
        <tr> <th>Thursday 7 January&nbsp;</th> <td>Friday 8 January</td> </tr> \
        </tbody> </table>";

    fn weekly(kind: &str, day: Weekday) -> Weekly {
        Weekly {
            kind: kind.to_owned(),
            day,
        }
    }

    #[test]
    fn reads_the_collections() {
        let page = area(&[
            "Non-recyclable rubbish - rubbish bag, collected every week on Thursday",
            "Food waste recycling - kitchen food waste caddy, collected every week on Thursday",
            "Mixed dry recycling - recycling container, collected every week on Thursday, Saturday",
            "Mixed dry recycling - recycling container, collected every week on Thursday",
            "Garden waste - sack, collected every two weeks on Friday",
        ]);
        let (got, unread) = parse_collections(&page).unwrap();
        assert_eq!(
            got,
            [
                weekly("Rubbish", Weekday::Thu),
                weekly("Food", Weekday::Thu),
                weekly("Recycling", Weekday::Thu),
                weekly("Recycling", Weekday::Sat),
            ]
        );
        assert_eq!(
            unread,
            ["Garden waste - sack, collected every two weeks on Friday"]
        );
    }

    #[test]
    fn no_section_or_no_items_is_none() {
        assert_eq!(parse_collections("<h2>Libraries</h2>"), None);
        assert_eq!(parse_collections(&area(&[])), None);
    }

    #[test]
    fn christmas_moves_collections() {
        let today = d(2027, 1, 2);
        let (shifts, unread) = parse_shifts(CHRISTMAS, today);
        assert!(unread.is_empty());
        assert_eq!(shifts.len(), 3);
        let s = Schedule {
            weekly: vec![
                weekly("Rubbish", Weekday::Thu),
                weekly("Food", Weekday::Thu),
            ],
            shifts,
            unread,
        };
        let got: Vec<(NaiveDate, String, NaiveDate)> = collections(&s, today)
            .into_iter()
            .take(5)
            .map(|c| (c.date, c.kind, c.usual))
            .collect();
        let is = |date, kind: &str, usual| (date, kind.to_owned(), usual);
        assert_eq!(
            got,
            [
                is(d(2027, 1, 2), "Food", d(2026, 12, 31)),
                is(d(2027, 1, 2), "Rubbish", d(2026, 12, 31)),
                is(d(2027, 1, 8), "Food", d(2027, 1, 7)),
                is(d(2027, 1, 8), "Rubbish", d(2027, 1, 7)),
                is(d(2027, 1, 14), "Food", d(2027, 1, 14)),
            ]
        );
    }

    #[test]
    fn an_old_table_changes_nothing() {
        // The same page a year on: its weekdays only fit last winter.
        let (shifts, _) = parse_shifts(CHRISTMAS, d(2027, 12, 20));
        assert_eq!(shifts.get(&d(2026, 12, 31)), Some(&d(2027, 1, 2)));
        assert!(christmas_missing(&shifts, d(2027, 12, 20)));
        assert!(!christmas_missing(&shifts, d(2027, 1, 2)));
        assert!(!christmas_missing(&shifts, d(2027, 6, 1)));
    }

    #[test]
    fn bank_holiday_rows_name_only_the_usual_weekday() {
        let page = "<table><tr><th>Usual collection day</th><th>New collection day</th></tr>\
            <tr><td>Monday</td><td>Tuesday 1 September</td></tr>\
            <tr><td>Friday</td><td>Saturday 5 September</td></tr>\
            <tr><td>Sunday</td><td>To be confirmed</td></tr></table>";
        let (shifts, unread) = parse_shifts(page, d(2026, 8, 28));
        assert_eq!(
            shifts.into_iter().collect::<Vec<_>>(),
            [
                (d(2026, 8, 31), d(2026, 9, 1)),
                (d(2026, 9, 4), d(2026, 9, 5)),
            ]
        );
        assert_eq!(unread, ["Sunday: To be confirmed"]);
    }
}
