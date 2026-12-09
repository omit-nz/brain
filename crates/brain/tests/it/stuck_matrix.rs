//! The stuck work matrix: one case per reachable row in each domain's fixture file, with what a
//! case may say checked against the rule table.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use brain::stuck::item::{NeedFile, on_need, on_post, parse_item, put_item};
use brain::stuck::line::{holds_of, stall_line};
use brain::stuck::rules::{Limit, Move, RULES, Reason, Rule, To};
use brain::stuck::tick::tick;
use brain_index::activity::{Activity, Stuck};
use jiff::tz::TimeZone;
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
    /// A room post; its room is for the replay script, which posts through the binary.
    Post {
        at: f64,
        author: String,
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
    #[serde(rename = "room")]
    _room: String,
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
        other => {
            return Err(format!(
                "an event is one of put, post, need or read: {other:?}"
            ));
        }
    };
    let err = |e: serde_json::Error| format!("{kind}: {e}");
    Ok(match kind.as_str() {
        "put" => Event::Put { at, item: body },
        "post" => {
            let p: RawPost = serde_json::from_value(body).map_err(err)?;
            Event::Post {
                at,
                author: p.author,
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

#[test]
fn every_variant_runs_for_some_row() {
    for kind in KINDS {
        assert!(
            VARIANTS.iter().any(|(_, ks)| ks.contains(&kind)),
            "{kind:?} runs for no row"
        );
    }
    let rows: Vec<Reason> = VARIANTS.iter().map(|(r, _)| *r).collect();
    let reachable: Vec<Reason> = RULES
        .iter()
        .map(|r| r.reason)
        .filter(|r| *r != Reason::SourceSilent)
        .collect();
    assert_eq!(rows, reachable);
}

#[test]
fn every_row_passes_its_variants_in_every_domain() {
    let mut failed = Vec::new();
    for case in cases() {
        for kind in variants_of(case.row) {
            if let Err(e) = run_variant(&RULES, &case, *kind) {
                failed.push(format!("{} {:?} {kind:?}: {e}", case.domain, case.row));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A variant of a case, numbered as the spec numbers them (spec:183-196). Variant 8, the crash
/// between a raise and its post, runs through the binary in `scripts/stuck-replay.py`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    OnTime,
    SecondBefore,
    MovedBefore,
    StillEvent,
    Twice,
    OutOfOrder,
    Restart,
    MovedAfter,
    SecondReason,
    Private,
    ClaimedTwice,
}

use Kind::*;

pub const KINDS: [Kind; 11] = [
    OnTime,
    SecondBefore,
    MovedBefore,
    StillEvent,
    Twice,
    OutOfOrder,
    Restart,
    MovedAfter,
    SecondReason,
    Private,
    ClaimedTwice,
];

/// One item's case: nothing to take out of order (D5, Not Built: one item's own events, slice 2).
const ONE_ITEM: &[Kind] = &[
    OnTime,
    SecondBefore,
    MovedBefore,
    StillEvent,
    Twice,
    Restart,
    MovedAfter,
    SecondReason,
    Private,
    ClaimedTwice,
];

/// The plan's per-row table (D5): which variants run for each reachable row. A variant left out
/// would pass without testing anything; each is refused by the runner where that shows.
pub const VARIANTS: &[(Reason, &[Kind])] = &[
    (Reason::OwnerStopped, ONE_ITEM),
    (Reason::WaitsOnPerson, ONE_ITEM),
    // Due at its close, the last setup event: nothing comes before the raise.
    (
        Reason::AskWent,
        &[
            OnTime,
            StillEvent,
            Twice,
            OutOfOrder,
            MovedAfter,
            SecondReason,
            ClaimedTwice,
        ],
    ),
    (Reason::SetToMove, ONE_ITEM.split_at(9).0),
    (Reason::PastDate, ONE_ITEM.split_at(9).0),
    (
        Reason::Replaced,
        &[
            OnTime,
            SecondBefore,
            MovedBefore,
            StillEvent,
            Twice,
            OutOfOrder,
            Restart,
            MovedAfter,
            SecondReason,
            Private,
        ],
    ),
    (Reason::AskedLongAgo, ONE_ITEM.split_at(8).0),
];

pub fn variants_of(row: Reason) -> &'static [Kind] {
    VARIANTS
        .iter()
        .find(|(r, _)| *r == row)
        .map_or(&[], |(_, ks)| ks)
}

/// How long a session's last read keeps it the owner, as the daemon passes it.
const LIVE: SignedDuration = SignedDuration::from_hours(2);
const SECOND: SignedDuration = SignedDuration::from_secs(1);

/// A store on disk, with the sessions' read stamps the ticks see.
struct World {
    _dir: tempfile::TempDir,
    path: PathBuf,
    act: Activity,
    reads: RefCell<BTreeMap<String, Timestamp>>,
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(brain_index::files::ACTIVITY);
        let act = Activity::open(&path).unwrap();
        World {
            _dir: dir,
            path,
            act,
            reads: RefCell::new(BTreeMap::new()),
        }
    }

    fn reopen(&mut self) {
        self.act = Activity::open(&self.path).unwrap();
    }

    /// Applies `ev` at `now` as event `id`, then ticks at `now`.
    fn apply(&self, rules: &[Rule], ev: &Event, id: &str, now: Timestamp) -> Result<(), String> {
        let read = |name: &str| self.reads.borrow().get(name).copied();
        match ev {
            Event::Put { item, .. } => {
                let it = parse_item(&item.to_string()).map_err(err)?;
                put_item(&self.act, rules, &it, id, now).map_err(err)?;
            }
            Event::Post { author, text, .. } => {
                on_post(&self.act, rules, author, text, id, now, now, &read, LIVE).map_err(err)?;
            }
            Event::Need { stem, file, .. } => {
                let key = format!("need:{stem}");
                on_need(
                    &self.act,
                    rules,
                    &key,
                    Some(file.clone()),
                    id,
                    now,
                    &TimeZone::UTC,
                )
                .map_err(err)?;
            }
            Event::Read { reader, .. } => {
                self.reads.borrow_mut().insert(reader.clone(), now);
            }
        }
        self.tick(rules, now)
    }

    /// Each event at its own time, in the order given.
    fn run(&self, rules: &[Rule], events: &[(String, Event)]) -> Result<(), String> {
        events
            .iter()
            .try_for_each(|(id, ev)| self.apply(rules, ev, id, at_hours(ev.at())))
    }

    fn tick(&self, rules: &[Rule], now: Timestamp) -> Result<(), String> {
        let read = |name: &str| self.reads.borrow().get(name).copied();
        tick(&self.act, rules, now, &read).map(|_| ()).map_err(err)
    }

    fn open(&self) -> Vec<Stuck> {
        self.act.open_stuck().unwrap()
    }

    fn waits(&self, case: &Case) -> usize {
        self.act
            .waits(&case.row.name(), &source(case), 1_000)
            .unwrap()
            .len()
    }

    /// The stall `id` as stored, open or cleared: its `cleared_by`.
    fn cleared_by(&self, id: i64) -> Option<String> {
        rusqlite::Connection::open(&self.path)
            .unwrap()
            .query_row("SELECT cleared_by FROM stuck WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
    }
}

/// The key of the item the case's row holds: its first setup event's.
fn key(case: &Case) -> String {
    match &case.setup[0] {
        Event::Put { item, .. } => item["key"].as_str().unwrap().to_string(),
        Event::Need { stem, .. } => format!("need:{stem}"),
        other => panic!("a case starts with a put or a need: {other:?}"),
    }
}

fn source(case: &Case) -> String {
    match &case.setup[0] {
        Event::Put { item, .. } => item["source"].as_str().unwrap().to_string(),
        _ => "brain".to_string(),
    }
}

fn hours(t: Timestamp) -> f64 {
    t.duration_since(at_hours(0.0)).as_secs_f64() / 3600.0
}

/// `ev` moved to `now`.
fn retimed(ev: &Event, now: Timestamp) -> Event {
    let mut ev = ev.clone();
    let h = hours(now);
    match &mut ev {
        Event::Put { at, .. }
        | Event::Post { at, .. }
        | Event::Need { at, .. }
        | Event::Read { at, .. } => *at = h,
    }
    ev
}

fn labelled(label: &str, events: &[Event]) -> Vec<(String, Event)> {
    events
        .iter()
        .enumerate()
        .map(|(n, e)| (format!("{label}-{n}"), e.clone()))
        .collect()
}

/// The setup, with `more` in time order among it; an event at the same time as a setup event
/// comes after it.
fn with(case: &Case, more: Vec<(String, Event)>) -> Vec<(String, Event)> {
    let mut all = labelled("setup", &case.setup);
    all.extend(more);
    all.sort_by(|a, b| a.1.at().total_cmp(&b.1.at()));
    all
}

fn holding(s: &Stuck, (reason, key): &(String, String)) -> bool {
    s.holds.iter().any(|(r, k, _)| r == reason && k == key)
}

/// The one open stall, holding the case's row on its item.
fn one_stall(w: &World, case: &Case) -> Result<Stuck, String> {
    let open = w.open();
    let hold = (case.row.name(), key(case));
    match open.as_slice() {
        [s] if holding(s, &hold) => Ok(s.clone()),
        _ => Err(format!("want one stall holding {hold:?}, have {open:?}")),
    }
}

/// The one stall, raised at `due`.
fn stall_at(w: &World, case: &Case, due: Timestamp) -> Result<Stuck, String> {
    let s = one_stall(w, case)?;
    if s.at != due {
        return Err(format!("raised at {}, want {due}", s.at));
    }
    Ok(s)
}

fn none_holding(w: &World, case: &Case) -> Result<(), String> {
    let hold = (case.row.name(), key(case));
    let open = w.open();
    if open.iter().any(|s| holding(s, &hold)) {
        return Err(format!("want no stall holding {hold:?}, have {open:?}"));
    }
    Ok(())
}

/// The waits one moving event records: none for a read, which a tick takes as a stamp.
fn waits_for(kind: Move) -> usize {
    usize::from(kind != Move::Read)
}

/// The waits a moving event records before the row is due: none where the row is due at its
/// start, since a move before its start ends no wait (`item.rs` `moved`, `now >= start`).
fn waits_before(rule: &Rule, kind: Move) -> usize {
    match rule.limit {
        Limit::At => 0,
        Limit::Fixed(d) if d.is_zero() => 0,
        _ => waits_for(kind),
    }
}

/// Runs one variant of `case` over `rules`; what it expects comes from `RULES` (D3).
pub fn run_variant(rules: &[Rule], case: &Case, kind: Kind) -> Result<(), String> {
    let due = due(case);
    let rule = case.row.rule();
    match kind {
        OnTime => {
            let w = World::new();
            w.run(rules, &labelled("setup", &case.setup))?;
            w.tick(rules, due)?;
            let s = one_stall(&w, case)?;
            let got = (s.at, s.reason, s.raised_to, s.action);
            let want = (
                due,
                case.row.name(),
                rule.raised_to.name().to_string(),
                rule.action.to_string(),
            );
            if got != want {
                return Err(format!("raised as {got:?}, want {want:?}"));
            }
        }
        SecondBefore => {
            let w = World::new();
            if case.setup.iter().any(|e| at_hours(e.at()) >= due) {
                return Err("the setup reaches due: nothing to check before it".into());
            }
            w.run(rules, &labelled("setup", &case.setup))?;
            w.tick(rules, due - SECOND)?;
            none_holding(&w, case)?;
        }
        MovedBefore => {
            for (n, (m, ev)) in case.moving.iter().enumerate() {
                let w = World::new();
                let moved = (format!("moving-{n}"), retimed(ev, due - SECOND));
                w.run(rules, &with(case, Vec::new()))?;
                none_holding(&w, case).map_err(|e| format!("raised before the move: {e}"))?;
                let was = w.waits(case);
                w.apply(rules, &moved.1, &moved.0, due - SECOND)?;
                w.tick(rules, due)?;
                none_holding(&w, case).map_err(|e| format!("{m:?}: {e}"))?;
                let more = w.waits(case) - was;
                if more != waits_before(rule, *m) {
                    return Err(format!("{m:?}: {more} waits recorded"));
                }
            }
        }
        StillEvent => {
            let w = World::new();
            let still = ("still".to_string(), retimed(&case.still, due - SECOND));
            w.run(rules, &with(case, vec![still]))?;
            w.tick(rules, due)?;
            stall_at(&w, case, due)?;
        }
        Twice => {
            let w = World::new();
            let setup = labelled("setup", &case.setup);
            w.run(rules, &setup)?;
            w.tick(rules, due)?;
            let first = one_stall(&w, case)?;
            let start = case.setup.iter().map(Event::at).fold(f64::MAX, f64::min);
            let shift = hours(due) + 1.0 - start;
            // A file or an item line is a state: sent again, it is its last state again. An
            // earlier state sent again is a change back, a new event (`a_reopen_is_a_new_event`).
            let again: Vec<(String, Event)> = last_states(&setup)
                .iter()
                .map(|(id, e)| (id.clone(), retimed(e, at_hours(e.at() + shift))))
                .collect();
            w.run(rules, &again)?;
            let last = again.last().map_or(due, |(_, e)| at_hours(e.at()));
            w.tick(rules, last)?;
            let s = one_stall(&w, case)?;
            if s.id != first.id {
                return Err(format!("raised again: {} then {}", first.id, s.id));
            }
        }
        OutOfOrder => {
            let w = World::new();
            let setup = labelled("setup", &case.setup);
            if groups(&setup).len() < 2 {
                return Err("one item: nothing to take out of order".into());
            }
            w.run(rules, &out_of_order(&setup))?;
            w.tick(rules, due)?;
            stall_at(&w, case, due)?;
        }
        Restart => {
            let mut w = World::new();
            w.run(rules, &labelled("setup", &case.setup))?;
            none_holding(&w, case).map_err(|e| format!("raised before the restart: {e}"))?;
            w.reopen();
            w.tick(rules, due)?;
            stall_at(&w, case, due)?;
        }
        MovedAfter => {
            for (n, (m, ev)) in case.moving.iter().enumerate() {
                let w = World::new();
                w.run(rules, &labelled("setup", &case.setup))?;
                w.tick(rules, due)?;
                let s = one_stall(&w, case)?;
                let was = w.waits(case);
                let id = format!("moving-{n}");
                w.apply(rules, &retimed(ev, due + SECOND), &id, due + SECOND)?;
                // A read is a stamp, taken at the stall's recheck (tick.rs:46-56).
                let by = if *m == Move::Read {
                    let recheck = s.recheck_at.ok_or("a read with no recheck")?;
                    w.tick(rules, recheck)?;
                    "tick".to_string()
                } else {
                    id
                };
                let cleared = w.cleared_by(s.id);
                if cleared.as_deref() != Some(&by) {
                    return Err(format!("{m:?}: cleared by {cleared:?}, want {by}"));
                }
                let more = w.waits(case) - was;
                if more != waits_for(*m) {
                    return Err(format!("{m:?}: {more} waits recorded"));
                }
            }
        }
        SecondReason => {
            let w = World::new();
            w.run(rules, &with(case, labelled("second", &case.second)))?;
            w.tick(rules, due)?;
            // Late enough for any second row to be due: past the longest floor.
            w.tick(rules, due + SignedDuration::from_hours(24 * 8))?;
            let s = one_stall(&w, case)?;
            if !s.holds.iter().any(|(r, ..)| *r != case.row.name()) {
                return Err(format!("one reason only: {:?}", s.holds));
            }
        }
        Private => {
            let w = World::new();
            let private: Vec<Event> = case
                .setup
                .iter()
                .map(|e| match e {
                    Event::Put { at, item } => {
                        let mut item = item.clone();
                        item["no_ai"] = Value::Bool(true);
                        Event::Put { at: *at, item }
                    }
                    other => other.clone(),
                })
                .collect();
            w.run(rules, &labelled("setup", &private))?;
            w.tick(rules, due)?;
            let s = one_stall(&w, case)?;
            let holds = holds_of(&w.act, &s).map_err(err)?;
            let line = stall_line(&s, &holds, None, "robin", due);
            let private = format!("a private item from {}", source(case));
            if !line.contains(&private) {
                return Err(format!("not private: {line}"));
            }
            // Nothing the item says of itself: its key, names, why or the party it waits on.
            for e in &case.setup {
                let Event::Put { item, .. } = e else { continue };
                let names = item["names"].as_array().into_iter().flatten();
                let party = item["next"]
                    .as_str()
                    .filter(|n| !["owner", "person", "anyone"].contains(n));
                for said in std::iter::once(&item["key"])
                    .chain(names)
                    .chain(std::iter::once(&item["why"]))
                    .filter_map(Value::as_str)
                    .chain(party)
                {
                    if line.contains(said) {
                        return Err(format!("{said:?} said: {line}"));
                    }
                }
            }
        }
        ClaimedTwice => {
            let claimed = case.claimed.as_deref().ok_or("no claimed name")?;
            let w = World::new();
            // Before due where the setup leaves room, so a tie would stop the raise; else just
            // after it, so a tie would clear the stall.
            let last = case.setup.iter().map(Event::at).fold(f64::MIN, f64::max);
            let (from, check) = if at_hours(last) < due - SECOND * 2 {
                (due - SECOND * 2, due)
            } else {
                (due + SECOND, due + SECOND * 2)
            };
            let twin = Event::Put {
                at: hours(from),
                item: serde_json::json!({
                    "key": format!("{}-twin", key(case)), "source": source(case), "open": true,
                    "next": "owner", "names": [claimed],
                }),
            };
            let post = Event::Post {
                at: hours(from + SECOND),
                author: "session:ben".into(),
                text: format!("taking {claimed}"),
            };
            let need = Event::Need {
                at: hours(from + SECOND),
                stem: format!("{claimed}-twin"),
                file: NeedFile {
                    status: "open".into(),
                    said: Some("2026-12-01".into()),
                    text: format!("what about {claimed}"),
                    ..NeedFile::default()
                },
            };
            let more = vec![
                ("twin".to_string(), twin),
                ("post".to_string(), post),
                ("need".to_string(), need),
            ];
            w.run(rules, &with(case, more))?;
            w.tick(rules, check)?;
            one_stall(&w, case)?;
            let twin = format!("{}-twin", key(case));
            let tied = w.act.ties_of(&twin).map_err(err)?;
            let owner = w.act.work(&twin).map_err(err)?.and_then(|r| r.owner);
            if !tied.is_empty() || owner.is_some() {
                return Err(format!("the twin was taken: {tied:?}, owner {owner:?}"));
            }
        }
    }
    Ok(())
}

/// Each item's or file's last event, in the order those come.
fn last_states(events: &[(String, Event)]) -> Vec<(String, Event)> {
    let mut last: Vec<(String, Event)> = groups(events)
        .into_iter()
        .filter_map(|(_, g)| g.last().cloned())
        .collect();
    last.sort_by(|a, b| a.1.at().total_cmp(&b.1.at()));
    last
}

/// The setup with its items taken in the reverse order, each item's own events kept in theirs.
fn out_of_order(events: &[(String, Event)]) -> Vec<(String, Event)> {
    groups(events)
        .into_iter()
        .rev()
        .flat_map(|(_, g)| g)
        .collect()
}

/// The events grouped by the item or file they are about, in the order each first comes.
fn groups(events: &[(String, Event)]) -> Vec<(String, Vec<(String, Event)>)> {
    let of = |e: &Event| match e {
        Event::Put { item, .. } => item["key"].as_str().unwrap_or_default().to_string(),
        Event::Need { stem, .. } => format!("need:{stem}"),
        Event::Post { author, .. } => author.clone(),
        Event::Read { reader, .. } => reader.clone(),
    };
    let mut groups: Vec<(String, Vec<(String, Event)>)> = Vec::new();
    for e in events {
        let k = of(&e.1);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, g)) => g.push(e.clone()),
            None => groups.push((k, vec![e.clone()])),
        }
    }
    groups
}

/// Each D7 mutant of the rule table, named: a row's condition never holding, one of its moving
/// events taken out alone, or its limit loosened.
fn mutants() -> Vec<(String, Vec<Rule>)> {
    let table = |at: usize, mutant: Rule| -> Vec<Rule> {
        RULES
            .iter()
            .enumerate()
            .map(|(i, r)| {
                if i == at {
                    Rule { ..mutant }
                } else {
                    Rule { ..*r }
                }
            })
            .collect()
    };
    let mut out = Vec::new();
    for (i, r) in RULES.iter().enumerate() {
        let name = format!("{:?}", r.reason);
        out.push((
            format!("{name} when"),
            table(
                i,
                Rule {
                    when: |_, _| None,
                    ..*r
                },
            ),
        ));
        for m in r.moved_by {
            let left: Vec<Move> = r.moved_by.iter().copied().filter(|k| k != m).collect();
            let moved_by: &'static [Move] = Box::leak(left.into_boxed_slice());
            out.push((
                format!("{name} without {m:?}"),
                table(i, Rule { moved_by, ..*r }),
            ));
        }
        let limit = match r.limit {
            Limit::Learned(d) => Limit::Learned(d * 2),
            Limit::Fixed(d) => Limit::Fixed(d + SignedDuration::from_hours(1)),
            Limit::At => Limit::Fixed(SignedDuration::from_hours(1)),
        };
        out.push((format!("{name} limit"), table(i, Rule { limit, ..*r })));
        let raised_to = match r.raised_to {
            To::Owner => To::Person,
            To::Person | To::Next => To::Owner,
        };
        out.push((
            format!("{name} raised_to"),
            table(i, Rule { raised_to, ..*r }),
        ));
        out.push((
            format!("{name} action"),
            table(
                i,
                Rule {
                    action: "do nothing",
                    ..*r
                },
            ),
        ));
    }
    out
}

/// D7: every mutant of a reachable row turns some software variant red. The survivors are named,
/// each with why; any other survivor is a missing test, and a named one killed is a stale name.
#[test]
fn every_row_mutant_is_killed_by_the_matrix() {
    // SourceSilent has no case before slice 2 (D6), so nothing can kill its mutants.
    let silent = RULES
        .iter()
        .find(|r| r.reason == Reason::SourceSilent)
        .unwrap();
    let mut named: BTreeSet<String> = ["when", "limit", "raised_to", "action"]
        .iter()
        .map(|m| format!("SourceSilent {m}"))
        .chain(
            silent
                .moved_by
                .iter()
                .map(|m| format!("SourceSilent without {m:?}")),
        )
        .collect();
    // An answer always comes with its Close (item.rs on_need), so Close moves the row alone.
    named.insert("AskedLongAgo without Answer".into());
    let software: Vec<Case> = cases()
        .into_iter()
        .filter(|c| c.domain == "software")
        .collect();
    let survivors: BTreeSet<String> = mutants()
        .into_iter()
        .filter(|(_, rules)| {
            software.iter().all(|case| {
                variants_of(case.row)
                    .iter()
                    .all(|kind| run_variant(rules, case, *kind).is_ok())
            })
        })
        .map(|(name, _)| name)
        .collect();
    assert_eq!(survivors, named);
}
