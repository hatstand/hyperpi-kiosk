//! The Warnings page and Home's warning chip (browser src/warnings.ts and
//! tiles/warnings.ts): every issue, worst first, with what to do about it.

use chrono::{DateTime, Local, Utc};

use crate::health::{Issue, Severity, SourceHealth, ago};

/// Home's caption chip: the worst issue and how many more.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Chip {
    pub needs_you: bool,
    pub text: String,
    /// "· +2", or "" for none.
    pub more: String,
}

/// One issue on the Warnings page, and its detail panel.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    /// "source/code", to keep the same row open while the list changes.
    pub key: String,
    pub needs_you: bool,
    /// "Porsche · 5 min"
    pub meta: String,
    pub title: String,
    /// The fix if there is one, else the detail.
    pub fix: String,
    pub detail: String,
    pub facts: String,
    /// "On your computer, run" over `code`, or the fix's text with no code.
    pub fix_lead: String,
    pub fix_code: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Warnings {
    pub chip: Option<Chip>,
    pub rows: Vec<Row>,
    pub needs_you: usize,
    pub soon: usize,
    pub caption: String,
    pub checked: String,
}

fn hhmm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

fn age(t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if (now - t).num_seconds() < 90 {
        "just now".into()
    } else {
        ago(now - t)
    }
}

/// "Porsche login expired": prefix the source unless the title already names it.
fn headline(label: &str, issue: &Issue) -> String {
    let short = label.split(' ').next().unwrap_or(label);
    if issue.title.to_lowercase().contains(&short.to_lowercase()) {
        issue.title.clone()
    } else {
        format!("{short}: {}", issue.title)
    }
}

fn row(s: &SourceHealth, i: &Issue, now: DateTime<Utc>) -> Row {
    let since = i.since.unwrap_or(now);
    let command = i.fix.as_ref().and_then(|f| f.command());
    let fix_text = i.fix.as_ref().and_then(|f| f.text.clone());
    let mut facts = vec![match s.last_ok_at {
        Some(t) => format!("Last data {} ({} ago)", hhmm(t), age(t, now)),
        None => "No good data yet".into(),
    }];
    if let Some(t) = s.next_poll_at {
        facts.push(format!("Next try {}", hhmm(t)));
    }
    if let Some(a) = &s.auth {
        facts.push(format!("Logged in {} ago", age(a.issued_at, now)));
    }
    Row {
        key: format!("{}/{}", s.source, i.code),
        needs_you: i.severity == Severity::NeedsYou,
        meta: format!("{} · {}", s.label, age(since, now)),
        title: i.title.clone(),
        fix: command
            .clone()
            .or_else(|| fix_text.clone())
            .or_else(|| i.detail.clone())
            .unwrap_or_default(),
        detail: i.detail.clone().unwrap_or_else(|| {
            format!(
                "{}, since {} ({} ago).",
                s.label,
                hhmm(since),
                age(since, now)
            )
        }),
        facts: facts.join("\n"),
        fix_lead: if command.is_some() {
            "On your computer, run".into()
        } else {
            fix_text.unwrap_or_default()
        },
        fix_code: command.unwrap_or_default(),
    }
}

pub fn warnings(report: &[SourceHealth], now: DateTime<Utc>) -> Warnings {
    let mut all: Vec<(&SourceHealth, &Issue)> = report
        .iter()
        .flat_map(|s| s.issues.iter().map(move |i| (s, i)))
        .collect();
    // Worst first, then oldest.
    all.sort_by_key(|(_, i)| (i.severity != Severity::NeedsYou, i.since));
    let needs_you = all
        .iter()
        .filter(|(_, i)| i.severity == Severity::NeedsYou)
        .count();
    let ok = report.iter().filter(|s| s.state == "ok").count();
    let plural = if ok == 1 { "" } else { "s" };
    Warnings {
        chip: all.first().map(|(s, i)| Chip {
            needs_you: i.severity == Severity::NeedsYou,
            text: headline(&s.label, i),
            more: if all.len() > 1 {
                format!("· +{}", all.len() - 1)
            } else {
                String::new()
            },
        }),
        rows: all.iter().map(|(s, i)| row(s, i, now)).collect(),
        needs_you,
        soon: all.len() - needs_you,
        caption: if all.is_empty() {
            format!("{ok} source{plural} OK")
        } else {
            format!("{ok} other source{plural} OK")
        },
        checked: format!(
            "checked {}{}",
            hhmm(now),
            if all.is_empty() {
                ""
            } else {
                " · tap a row for details"
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::{Fix, Health, Report, Source};

    #[test]
    fn worst_first_with_chip() {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        let mut h = Health::new(now - chrono::Duration::hours(1));
        h.track(Source::Weather, std::time::Duration::from_secs(1800));
        h.track(Source::Tfl, std::time::Duration::from_secs(360));
        h.ok(Source::Tfl, now);
        let mut login = Issue::new("login_needed", Severity::NeedsYou, "Porsche login expired");
        login.fix = Some(Fix {
            kind: "cli".into(),
            service: Some("porsche".into()),
            text: None,
        });
        login.since = Some(now - chrono::Duration::minutes(5));
        h.sidecar_ok(
            Report {
                sources: vec![SourceHealth {
                    source: "porsche".into(),
                    label: "Porsche".into(),
                    state: "needs_you".into(),
                    last_ok_at: None,
                    next_poll_at: None,
                    auth: None,
                    issues: vec![login],
                }],
            },
            now,
        );
        let w = warnings(&h.report(now), now);
        assert_eq!((w.needs_you, w.soon), (1, 1));
        let chip = w.chip.unwrap();
        assert_eq!(chip.text, "Porsche login expired");
        assert_eq!(chip.more, "· +1");
        assert_eq!(w.rows[0].meta, "Porsche · 5 min");
        assert_eq!(w.rows[0].fix, "kiosk-creds login porsche");
        assert_eq!(w.rows[0].fix_code, "kiosk-creds login porsche");
        assert_eq!(w.rows[1].key, "weather/no_data");
        assert_eq!(w.rows[1].title, "No data since the kiosk started");
        assert_eq!(w.caption, "1 other source OK");
    }

    #[test]
    fn headline_prefixes_source() {
        let i = Issue::new("stale", Severity::Soon, "No fresh data for 7 min");
        assert_eq!(headline("153 buses", &i), "153: No fresh data for 7 min");
        assert_eq!(headline("EV chargers", &i), "EV: No fresh data for 7 min");
    }
}
