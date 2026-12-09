//! The stuck work matrix: one case per reachable row in each domain's fixture file, with what a
//! case may say checked against the rule table.

use std::collections::BTreeSet;

use brain::stuck::item::NeedFile;
use brain::stuck::rules::{Limit, Move, RULES, Reason};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::Value;

/// The fixture files under `tests/fixtures/stuck`, one per domain.
pub const DOMAINS: [&str; 5] = ["software", "quotes", "orders", "bookings", "hires"];

/// Fixture times are hours from here.
const ZERO: &str = "2026-12-01T00:00:00Z";

/// One row's case in one domain. Its due time, party and action are the rule table's, never the
/// fixture's.
#[derive(Clone, Debug)]
pub struct Case {
    pub domain: String,
    pub row: Reason,
    pub setup: Vec<Event>,
    pub due_from: f64,
    pub due_at: Option<f64>,
    /// One event per kind of move the row lists, each with its kind.
    pub moving: Vec<(Move, Event)>,
    pub still: Event,
    pub second: Vec<Event>,
    pub claimed: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Put {
        at: f64,
        item: Value,
    },
    Post {
        at: f64,
        author: String,
        room: String,
        text: String,
    },
    Need {
        at: f64,
        stem: String,
        file: NeedFile,
    },
    Read {
        at: f64,
        reader: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCase {
    row: String,
    setup: Vec<Value>,
    due_from: f64,
    due_at: Option<f64>,
    moving: Vec<Value>,
    still: Value,
    #[serde(default)]
    second: Vec<Value>,
    claimed: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPost {
    author: String,
    room: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNeed {
    stem: String,
    status: String,
    closed_by: Option<String>,
    closed_at: Option<String>,
    by: Option<String>,
    review: Option<String>,
    said: Option<String>,
    text: String,
}

/// The time `hours` after the fixtures' zero.
pub fn at_hours(hours: f64) -> Timestamp {
    ZERO.parse::<Timestamp>().unwrap() + SignedDuration::from_secs_f64(hours * 3600.0)
}

impl Event {
    pub fn at(&self) -> f64 {
        match self {
            Event::Put { at, .. }
            | Event::Post { at, .. }
            | Event::Need { at, .. }
            | Event::Read { at, .. } => *at,
        }
    }
}

/// When the case's row is due, from `RULES`: its start plus the row's floor, or `due_at` for a
/// row raised at its start.
pub fn due(case: &Case) -> Timestamp {
    match case.row.rule().limit {
        Limit::At => at_hours(case.due_at.expect("checked at load")),
        Limit::Learned(floor) | Limit::Fixed(floor) => at_hours(case.due_from) + floor,
    }
}

/// Every case of every domain's fixture file.
pub fn cases() -> Vec<Case> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stuck");
    DOMAINS
        .iter()
        .flat_map(|domain| {
            let path = dir.join(format!("{domain}.json"));
            let text = std::fs::read_to_string(&path).unwrap();
            load(domain, &text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        })
        .collect()
}

/// The cases in one domain's file. A case restating what the rule table decides, or missing a
/// move its row lists, is refused.
pub fn load(domain: &str, text: &str) -> Result<Vec<Case>, String> {
    let raw: Vec<RawCase> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    raw.into_iter()
        .enumerate()
        .map(|(n, c)| case(domain, c).map_err(|e| format!("case {}: {e}", n + 1)))
        .collect()
}

fn case(domain: &str, c: RawCase) -> Result<Case, String> {
    let row = Reason::parse(&c.row).ok_or_else(|| format!("no row {}", c.row))?;
    let rule = row.rule();
    if (rule.limit == Limit::At) != c.due_at.is_some() {
        return Err(format!(
            "{}: due_at is for a row raised at its start, and only for one",
            c.row
        ));
    }
    let mut moving = Vec::new();
    for v in c.moving {
        let mut v = v;
        let kind = v
            .as_object_mut()
            .and_then(|o| o.remove("move"))
            .and_then(|m| m.as_str().and_then(Move::parse))
            .ok_or_else(|| format!("a moving event names no move: {v}"))?;
        moving.push((kind, event(v)?));
    }
    let named: BTreeSet<Move> = moving.iter().map(|(m, _)| *m).collect();
    let listed: BTreeSet<Move> = rule.moved_by.iter().copied().collect();
    if named != listed || named.len() != moving.len() {
        return Err(format!(
            "{}: moving holds {:?}, the row lists {:?}, one event each",
            c.row,
            moving.iter().map(|(m, _)| m.name()).collect::<Vec<_>>(),
            rule.moved_by.iter().map(|m| m.name()).collect::<Vec<_>>(),
        ));
    }
    Ok(Case {
        domain: domain.to_string(),
        row,
        setup: c.setup.into_iter().map(event).collect::<Result<_, _>>()?,
        due_from: c.due_from,
        due_at: c.due_at,
        moving,
        still: event(c.still)?,
        second: c.second.into_iter().map(event).collect::<Result<_, _>>()?,
        claimed: c.claimed,
    })
}

/// One event: `{"at": h, "put" | "post" | "need" | "read": ...}`.
fn event(v: Value) -> Result<Event, String> {
    let Value::Object(mut o) = v else {
        return Err(format!("an event is an object: {v}"));
    };
    let at = o
        .remove("at")
        .and_then(|a| a.as_f64())
        .ok_or("an event has no at")?;
    let (kind, body) = match o.into_iter().collect::<Vec<_>>().as_slice() {
        [(k, b)] => (k.clone(), b.clone()),
        other => return Err(format!("an event is one of put, post, need or read: {other:?}")),
    };
    let err = |e: serde_json::Error| format!("{kind}: {e}");
    Ok(match kind.as_str() {
        "put" => Event::Put { at, item: body },
        "post" => {
            let p: RawPost = serde_json::from_value(body).map_err(err)?;
            Event::Post {
                at,
                author: p.author,
                room: p.room,
                text: p.text,
            }
        }
        "need" => {
            let n: RawNeed = serde_json::from_value(body).map_err(err)?;
            Event::Need {
                at,
                stem: n.stem,
                file: NeedFile {
                    status: n.status,
                    closed_by: n.closed_by,
                    closed_at: n.closed_at,
                    by: n.by,
                    review: n.review,
                    said: n.said,
                    text: n.text,
                },
            }
        }
        "read" => Event::Read {
            at,
            reader: body.as_str().ok_or("a read names its reader")?.to_string(),
        },
        other => return Err(format!("no event {other}")),
    })
}

#[test]
fn each_domain_has_a_case_for_every_reachable_row() {
    let reachable: Vec<Reason> = RULES
        .iter()
        .map(|r| r.reason)
        .filter(|r| *r != Reason::SourceSilent)
        .collect();
    let all = cases();
    for domain in DOMAINS {
        let rows: Vec<Reason> = all
            .iter()
            .filter(|c| c.domain == domain)
            .map(|c| c.row)
            .collect();
        assert_eq!(rows, reachable, "{domain}");
    }
}

#[test]
fn the_fixtures_cover_three_domains_beyond_software() {
    let mut domains: Vec<String> = cases().into_iter().map(|c| c.domain).collect();
    domains.dedup();
    let beyond = domains.iter().filter(|d| *d != "software").count();
    assert!(beyond >= 3, "{domains:?}");
    assert!(domains.iter().any(|d| d == "software"), "{domains:?}");
}

#[test]
fn a_fixture_naming_a_limit_party_or_action_is_refused() {
    let case = r#"{"row": "SetToMove", "setup": [{"at": 0, "put": {"key": "a", "source": "s", "open": true, "next": "anyone"}}],
        "due_from": 0, "moving": [], "still": {"at": 1, "read": "ana"}, "FIELD": 1}"#;
    for field in ["limit", "floor", "raised_to", "action"] {
        let text = format!("[{}]", case.replace("FIELD", field));
        let err = load("x", &text).unwrap_err();
        assert!(err.contains(field), "{field}: {err}");
    }
}

#[test]
fn a_case_missing_a_moving_event_is_refused() {
    let text = r#"[{"row": "SetToMove", "setup": [{"at": 0, "put": {"key": "a", "source": "s", "open": true, "next": "anyone"}}],
        "due_from": 0,
        "moving": [{"at": 1, "move": "Progress", "put": {"key": "a", "source": "s", "open": true, "next": "anyone", "progress": "2026-12-01T01:00:00Z"}},
                   {"at": 1, "move": "Close", "put": {"key": "a", "source": "s", "open": false, "next": "anyone"}}],
        "still": {"at": 1, "read": "ana"}}]"#;
    let err = load("x", text).unwrap_err();
    assert!(err.contains("SetToMove") && err.contains("Next"), "{err}");
}

#[test]
fn a_case_moving_twice_by_one_kind_is_refused() {
    let progress = r#"{"at": 1, "move": "Progress", "put": {"key": "a", "source": "s", "open": true, "next": "anyone", "progress": "2026-12-01T01:00:00Z"}}"#;
    let text = format!(
        r#"[{{"row": "SetToMove", "setup": [], "due_from": 0,
        "moving": [{progress}, {progress},
                   {{"at": 1, "move": "Next", "put": {{"key": "a", "source": "s", "open": true, "next": "owner"}}}},
                   {{"at": 1, "move": "Close", "put": {{"key": "a", "source": "s", "open": false, "next": "anyone"}}}}],
        "still": {{"at": 1, "read": "ana"}}}}]"#
    );
    let err = load("x", &text).unwrap_err();
    assert!(err.contains("one event each"), "{err}");
}

#[test]
fn due_at_is_given_for_a_row_raised_at_its_start_and_only_there() {
    let case = |row: &str, due_at: &str| {
        format!(
            r#"[{{"row": "{row}", "setup": [], "due_from": 0{due_at},
            "moving": [{{"at": 1, "move": "Close", "put": {{"key": "a", "source": "s", "open": false, "next": "owner"}}}}],
            "still": {{"at": 1, "read": "ana"}}}}]"#
        )
    };
    assert!(load("x", &case("Replaced", "")).is_ok());
    let err = load("x", &case("Replaced", r#", "due_at": 5"#)).unwrap_err();
    assert!(err.contains("due_at"), "{err}");
    let at = r#"[{"row": "PastDate", "setup": [], "due_from": 0,
        "moving": [{"at": 1, "move": "Close", "put": {"key": "a", "source": "s", "open": false, "next": "owner"}},
                   {"at": 1, "move": "By", "put": {"key": "a", "source": "s", "open": true, "next": "owner"}}],
        "still": {"at": 1, "read": "ana"}}]"#;
    let err = load("x", at).unwrap_err();
    assert!(err.contains("due_at"), "{err}");
    let with = at.replace(r#""due_from": 0,"#, r#""due_from": 0, "due_at": 5,"#);
    let case = &load("x", &with).unwrap()[0];
    assert_eq!(due(case), at_hours(5.0));
}
