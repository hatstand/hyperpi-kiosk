//! EV chargers (chargers.ts): free chargers across the KIOSK_EV_SITES, as the
//! Garage pair cell. OEVM statuses are up to about an hour old.

use std::collections::HashMap;

use chrono::{DateTime, Local, Utc};
use serde_json::Value;

use super::{Cell, MUTED, NORMAL, WARN};
use crate::health::{Issue, Severity};
use crate::sources::oevm::{Detail, Evse, Live};

/// OEVM refreshes hourly; after three hours without newer statuses, say so.
pub const STALE_SECS: i64 = 3 * 3600;

#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub name: Option<String>,
    /// OEVM location keys (16 hex digits), summed into one row.
    pub oevm: Vec<String>,
    pub evses: Vec<String>,
    pub min_kw: Option<f64>,
}

/// KIOSK_EV_SITES: a JSON array of {"name", "oevm" (key or list of keys), "evses"?, "minKw"?}.
/// Entries without a usable key are skipped. Also returns how many entries were listed.
pub fn parse_sites(raw: Option<&str>) -> (Vec<Site>, Option<usize>) {
    let Some(list) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else {
        return (vec![], None);
    };
    let Some(list) = list.as_array() else {
        return (vec![], Some(0));
    };
    let sites = list
        .iter()
        .filter_map(|v| {
            let keys: Vec<&Value> = match v.get("oevm")? {
                Value::Array(a) => a.iter().collect(),
                one => vec![one],
            };
            let oevm: Vec<String> = keys
                .into_iter()
                .filter_map(|k| k.as_str())
                .map(str::to_lowercase)
                .filter(|k| k.len() == 16 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                .collect();
            if oevm.is_empty() {
                return None;
            }
            Some(Site {
                name: v
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                oevm,
                evses: v
                    .get("evses")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                min_kw: v.get("minKw").and_then(Value::as_f64),
            })
        })
        .collect();
    (sites, Some(list.len()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Free,
    Busy,
    Down,
    /// In service, but whether it's free isn't published (OEVM "working").
    Unknown,
}

/// OCPI status -> what it means for someone wanting to plug in; None: not built yet or gone.
fn state(status: Option<&str>) -> Option<State> {
    let s = status.unwrap_or("UNKNOWN").to_uppercase().replace('_', "");
    match s.as_str() {
        "AVAILABLE" => Some(State::Free),
        "CHARGING" | "BLOCKED" | "RESERVED" => Some(State::Busy),
        "WORKING" => Some(State::Unknown),
        "PLANNED" | "REMOVED" => None,
        _ => Some(State::Down),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub free: u32,
    pub total: u32,
    /// When the statuses were read from the operator's feed, if known.
    pub at: Option<DateTime<Utc>>,
}

fn kw(e: &Evse) -> f64 {
    e.connectors
        .iter()
        .filter_map(|c| c.max_kw)
        .fold(0.0, f64::max)
        .round()
}

fn parse_time(s: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// The hourly refresh laid over the detail file, as OEVM's map does: a refresh counts
/// only when newer than the detail file and for the same operator; EVSEs match by
/// position when the lists line up, else by a uid unique in both. An EVSE the
/// refresh doesn't list becomes unknown rather than keeping an older status.
fn count_uids(l: &[Evse]) -> HashMap<Option<&str>, u32> {
    let mut m = HashMap::new();
    for e in l {
        *m.entry(e.uid.as_deref()).or_default() += 1;
    }
    m
}

fn overlay(key: &str, detail: &Detail, live: Option<&Live>) -> (Vec<Evse>, Option<DateTime<Utc>>) {
    let Some(loc) = &detail.location else {
        return (vec![], None);
    };
    let at = parse_time(detail.fetched_at.as_deref());
    let entry = live
        .filter(|l| l.schema_version == Some(1))
        .and_then(|l| l.locations.get(key));
    let Some(entry) = entry else {
        return (loc.evses.clone(), at);
    };
    let Some(fresh) = &entry.evses else {
        return (loc.evses.clone(), at);
    };
    let live_at = parse_time(entry.fetched_at.as_deref());
    let operator = loc.provenance.as_ref().and_then(|p| p.source_id.as_deref());
    if detail.sent_copy.as_ref().is_some_and(|v| !v.is_null()) || live_at.is_none() || live_at <= at
    {
        return (loc.evses.clone(), at);
    }
    if operator.is_some() && entry.operator.as_deref() != operator {
        return (loc.evses.clone(), at);
    }
    let (in_detail, in_live) = (count_uids(&loc.evses), count_uids(fresh));
    let same_order =
        fresh.len() == loc.evses.len() && loc.evses.iter().zip(fresh).all(|(a, b)| a.uid == b.uid);
    let evses = loc
        .evses
        .iter()
        .enumerate()
        .map(|(i, e)| {
            if matches!(e.status.as_deref(), Some("planned" | "removed")) {
                return e.clone();
            }
            let uid = e.uid.as_deref();
            let unique = in_detail.get(&uid) == Some(&1) && in_live.get(&uid) == Some(&1);
            let read = if same_order {
                fresh.get(i)
            } else if unique {
                fresh.iter().find(|f| f.uid.as_deref() == uid)
            } else {
                None
            };
            Evse {
                status: Some(
                    read.and_then(|r| r.status.clone())
                        .unwrap_or_else(|| "unknown".into()),
                ),
                ..e.clone()
            }
        })
        .collect();
    (evses, live_at)
}

/// One location's chargers, after the site's filters.
pub fn summarise(site: &Site, key: &str, detail: &Detail, live: Option<&Live>) -> Summary {
    let (evses, at) = overlay(key, detail, live);
    let mut out = Summary {
        at,
        ..Summary::default()
    };
    for e in &evses {
        if !site.evses.is_empty() && !e.uid.as_ref().is_some_and(|u| site.evses.contains(u)) {
            continue;
        }
        let k = kw(e);
        if site.min_kw.is_some_and(|m| k > 0.0 && k < m) {
            continue;
        }
        let Some(s) = state(e.status.as_deref()) else {
            continue;
        };
        out.total += 1;
        if s == State::Free {
            out.free += 1;
        }
    }
    out
}

/// A site's locations as one row; `at` is the oldest location's read time.
pub fn merge(parts: &[Summary]) -> Summary {
    Summary {
        free: parts.iter().map(|p| p.free).sum(),
        total: parts.iter().map(|p| p.total).sum(),
        at: parts.iter().filter_map(|p| p.at).min(),
    }
}

#[derive(Default)]
pub struct Chargers {
    pub sites: Vec<Site>,
    /// Per site, None until its first good fetch, or when OEVM has none of its locations.
    pub results: Vec<Option<Summary>>,
    /// Configured keys OEVM has no location for, so they aren't counted.
    pub gone: Vec<String>,
}

/// Garage's cell: "Chargers" over a big "3 free"; the label turns into a stale warning.
pub fn cell(c: &Chargers, now: DateTime<Utc>) -> Cell {
    if c.sites.is_empty() {
        return Cell {
            label: "Set KIOSK_EV_SITES".into(),
            ..Cell::default()
        };
    }
    let known: Vec<&Summary> = c.results.iter().flatten().collect();
    let oldest_stale = known
        .iter()
        .filter_map(|r| r.at)
        .filter(|t| (now - *t).num_seconds() > STALE_SECS)
        .min();
    let label = match oldest_stale {
        Some(t) => format!("Stale {}", t.with_timezone(&Local).format("%H:%M")),
        None => "Chargers".into(),
    };
    let label_tone = if oldest_stale.is_some() { WARN } else { NORMAL };
    if known.is_empty() {
        return Cell {
            label,
            label_tone,
            value: "…".into(),
            tone: MUTED,
            ..Cell::default()
        };
    }
    let free: u32 = known.iter().map(|r| r.free).sum();
    Cell {
        label,
        label_tone,
        value: free.to_string(),
        unit: "free".into(),
        tone: NORMAL,
        bar: None,
    }
}

const SET_SITES: &str =
    "Set the KIOSK_EV_SITES device variable in balena (see balena/README.md, EV charger tile).";

/// Settings problems, for John to fix on the device.
pub fn config_issues(raw: Option<&str>, sites: &[Site], listed: Option<usize>) -> Vec<Issue> {
    let issue = |code, severity, title: &str| Issue::new(code, severity, title).fix_text(SET_SITES);
    let Some(_) = raw else {
        return vec![issue(
            "not_configured",
            Severity::NeedsYou,
            "No charger sites set",
        )];
    };
    let Some(listed) = listed else {
        return vec![issue(
            "bad_config",
            Severity::NeedsYou,
            "Charger sites setting isn't valid JSON",
        )];
    };
    if sites.is_empty() {
        return vec![
            issue("bad_config", Severity::NeedsYou, "No usable charger sites")
                .detail("No entry in KIOSK_EV_SITES has a 16-hex-digit oevm key."),
        ];
    }
    let skipped = listed.saturating_sub(sites.len());
    if skipped > 0 {
        let s = if skipped == 1 { "" } else { "s" };
        return vec![
            issue(
                "bad_site",
                Severity::Soon,
                &format!("{skipped} charger site{s} skipped"),
            )
            .detail("Entries without a 16-hex-digit oevm key are ignored."),
        ];
    }
    vec![]
}

/// Keys OEVM no longer lists. Retrying won't help: KIOSK_EV_SITES needs the new keys.
pub fn gone_issues(c: &Chargers) -> Vec<Issue> {
    if c.gone.is_empty() {
        return vec![];
    }
    let sites: Vec<String> = c
        .sites
        .iter()
        .filter_map(|s| {
            let n = s.oevm.iter().filter(|k| c.gone.contains(k)).count();
            let name = s.name.as_deref().unwrap_or(&s.oevm[0]);
            (n > 0).then(|| format!("{name} ({n} of {})", s.oevm.len()))
        })
        .collect();
    let n = c.gone.len();
    let s = if n == 1 { "" } else { "s" };
    vec![
        Issue::new(
            "site_gone",
            Severity::NeedsYou,
            format!("{n} charger location{s} not found"),
        )
        .detail(format!(
            "OEVM has no location under the keys set for {}. Keys change when a charger moves to another operator's feed.",
            sites.join(", ")
        ))
        .fix_text(SET_SITES),
    ]
}

/// OEVM can fall behind while our fetches still work, so check the statuses' own time.
pub fn stale_issues(c: &Chargers, now: DateTime<Utc>) -> Vec<Issue> {
    let old: Vec<(&Site, DateTime<Utc>)> = c
        .sites
        .iter()
        .zip(&c.results)
        .filter_map(|(s, r)| Some((s, r.as_ref()?.at?)))
        .filter(|(_, at)| (now - *at).num_seconds() > STALE_SECS)
        .collect();
    let Some(oldest) = old.iter().map(|(_, at)| *at).min() else {
        return vec![];
    };
    let names: Vec<&str> = old
        .iter()
        .map(|(s, _)| s.name.as_deref().unwrap_or(&s.oevm[0]))
        .collect();
    vec![
        Issue::new(
            "source_stale",
            Severity::Soon,
            format!(
                "Charger statuses {} h old",
                ((now - oldest).num_minutes() as f64 / 60.0).round()
            ),
        )
        .detail(format!(
            "OEVM hasn't published newer statuses for {}. It refreshes hourly; the operator's feed or OEVM's refresh may be down.",
            names.join(", ")
        )),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::oevm::{Connector, LiveLocation, Location, Provenance};

    const KEY: &str = "0123456789abcdef";

    fn evse(uid: &str, status: &str, kw: f64) -> Evse {
        Evse {
            uid: Some(uid.into()),
            status: Some(status.into()),
            connectors: vec![Connector { max_kw: Some(kw) }],
        }
    }

    fn detail(evses: Vec<Evse>) -> Detail {
        Detail {
            fetched_at: Some("2026-12-12T06:00:00Z".into()),
            sent_copy: None,
            location: Some(Location {
                provenance: Some(Provenance {
                    source_id: Some("op".into()),
                }),
                evses,
            }),
        }
    }

    fn site() -> Site {
        Site {
            name: Some("Hub".into()),
            oevm: vec![KEY.into()],
            evses: vec![],
            min_kw: None,
        }
    }

    #[test]
    fn parses_sites() {
        let (sites, listed) = parse_sites(Some(
            r#"[{"name":"Hub","oevm":"0123456789ABCDEF","minKw":50},{"oevm":"nope"}]"#,
        ));
        assert_eq!(listed, Some(2));
        assert_eq!(sites.len(), 1);
        assert_eq!(
            (sites[0].oevm[0].as_str(), sites[0].min_kw),
            (KEY, Some(50.0))
        );
        assert_eq!(parse_sites(Some("not json")), (vec![], None));
    }

    #[test]
    fn counts_with_filters() {
        let d = detail(vec![
            evse("a", "available", 50.0),
            evse("b", "charging", 50.0),
            evse("c", "available", 7.0),
            evse("d", "planned", 50.0),
        ]);
        let s = summarise(
            &Site {
                min_kw: Some(22.0),
                ..site()
            },
            KEY,
            &d,
            None,
        );
        assert_eq!((s.free, s.total), (1, 2));
    }

    #[test]
    fn newer_live_statuses_win() {
        let d = detail(vec![
            evse("a", "charging", 50.0),
            evse("b", "charging", 50.0),
        ]);
        let live = Live {
            schema_version: Some(1),
            locations: HashMap::from([(
                KEY.to_owned(),
                LiveLocation {
                    operator: Some("op".into()),
                    fetched_at: Some("2026-12-12T09:00:00Z".into()),
                    evses: Some(vec![evse("a", "available", 50.0)]),
                },
            )]),
        };
        let s = summarise(&site(), KEY, &d, Some(&live));
        // a matches by its unique uid; b isn't in the refresh, so it's unknown (down).
        assert_eq!((s.free, s.total), (1, 2));
        assert_eq!(s.at, parse_time(Some("2026-12-12T09:00:00Z")));
    }

    #[test]
    fn says_which_sites_lost_locations() {
        let other = "fedcba9876543210";
        let street = Site {
            name: Some("Street".into()),
            oevm: vec![other.into(), "00112233445566ff".into()],
            ..site()
        };
        let mut c = Chargers {
            sites: vec![site(), street],
            ..Chargers::default()
        };
        assert!(gone_issues(&c).is_empty());
        c.gone = vec![other.into()];
        let issues = gone_issues(&c);
        assert_eq!(issues[0].title, "1 charger location not found");
        let detail = issues[0].detail.as_deref().unwrap();
        assert!(detail.contains("Street (1 of 2)") && !detail.contains("Hub"));
    }

    #[test]
    fn cell_says_free_or_stale() {
        let now = parse_time(Some("2026-12-12T10:00:00Z")).unwrap();
        let mut c = Chargers {
            sites: vec![site()],
            results: vec![None],
            gone: vec![],
        };
        assert_eq!(cell(&c, now).value, "…");
        c.results[0] = Some(Summary {
            free: 3,
            total: 4,
            at: Some(now),
        });
        let ok = cell(&c, now);
        assert_eq!(
            (ok.label.as_str(), ok.value.as_str(), ok.unit.as_str()),
            ("Chargers", "3", "free")
        );
        c.results[0] = Some(Summary {
            free: 3,
            total: 4,
            at: Some(now - chrono::TimeDelta::hours(4)),
        });
        assert!(cell(&c, now).label.starts_with("Stale "));
    }
}
