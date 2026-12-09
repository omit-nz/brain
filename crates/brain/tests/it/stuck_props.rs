//! Stuck work's properties (spec:198-207): random event streams over random items, each checked
//! against invariants recomputed from the rule table, never from the columns under test.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use brain::stuck::eval::{facts, item_of};
use brain::stuck::item::{NeedFile, on_need, on_post, parse_item, put_item};
use brain::stuck::limits::{self, CEILING, SEEN};
use brain::stuck::rules::{Limit, Move, RULES, Reason, Start, held};
use brain::stuck::tick::tick;
use brain_index::activity::Activity;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;

const KEYS: [&str; 6] = ["pr:1", "quote:2", "order:3", "booking:4", "hire:5", "pr:6"];
const NAMES: [&str; 4] = ["n1", "n2", "n3", "n4"];
const NEXTS: [&str; 4] = ["owner", "person", "anyone", "timber-yard"];
const STEMS: [&str; 3] = ["a", "b", "c"];
const SESSIONS: [&str; 2] = ["ana", "ben"];

/// A stall's `(reason, key, start)`.
type Held = (String, String, Timestamp);

/// Live as the daemon passes it to a post.
const LIVE: SignedDuration = SignedDuration::from_hours(2);

#[derive(Clone, Debug)]
enum Op {
    Put {
        key: usize,
        open: bool,
        next: usize,
        owner: Option<usize>,
        by: Option<u32>,
        progress: Option<u32>,
        names: Vec<usize>,
        replaces: Option<usize>,
    },
    Post {
        author: usize,
        name: usize,
        lag: u32,
    },
    Need {
        stem: usize,
        open: bool,
        closed_day: Option<u32>,
        review_day: Option<u32>,
        name: usize,
        expired: bool,
    },
    NeedGone {
        stem: usize,
    },
    Read {
        reader: usize,
    },
    Tick,
}

/// Minutes from the zero; events come in any order of time.
type Stream = Vec<(u32, Op)>;

const MINUTES: u32 = 14 * 24 * 60;

fn at(minutes: u32) -> Timestamp {
    "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap()
        + SignedDuration::from_mins(i64::from(minutes))
}

fn day(n: u32) -> String {
    (at(0) + SignedDuration::from_hours(24 * i64::from(n)))
        .strftime("%Y-%m-%d")
        .to_string()
}

fn op(items: usize) -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (
            0..items,
            any::<bool>(),
            0..NEXTS.len(),
            proptest::option::of(0..SESSIONS.len()),
            proptest::option::of(0..MINUTES),
            proptest::option::of(0..MINUTES),
            proptest::collection::vec(0..NAMES.len(), 0..2),
            proptest::option::of(0..items),
        )
            .prop_map(|(key, open, next, owner, by, progress, names, replaces)| Op::Put {
                key,
                // Mostly open, so rows hold.
                open: open || key % 2 == 0,
                next,
                owner,
                by,
                progress,
                names,
                replaces,
            }),
        2 => (0..SESSIONS.len(), 0..NAMES.len(), 0..120u32)
            .prop_map(|(author, name, lag)| Op::Post { author, name, lag }),
        2 => (
            0..STEMS.len(),
            any::<bool>(),
            proptest::option::of(0..14u32),
            proptest::option::of(0..14u32),
            0..NAMES.len(),
            any::<bool>(),
        )
            .prop_map(|(stem, open, closed_day, review_day, name, expired)| Op::Need {
                stem,
                open,
                closed_day,
                review_day,
                name,
                expired,
            }),
        1 => (0..STEMS.len()).prop_map(|stem| Op::NeedGone { stem }),
        1 => (0..SESSIONS.len()).prop_map(|reader| Op::Read { reader }),
        2 => Just(Op::Tick),
    ]
}

fn stream() -> impl Strategy<Value = Stream> {
    (1..=6usize).prop_flat_map(|items| proptest::collection::vec((0..MINUTES, op(items)), 1..=30))
}

/// What a put said of an item, to find the next put's moves from the stream alone.
type Said = (bool, usize, Option<u32>, Option<u32>);

struct Store {
    act: Activity,
    reads: RefCell<BTreeMap<String, Timestamp>>,
    /// The last put of each key.
    said: RefCell<BTreeMap<usize, Said>>,
    /// The newest time the stream itself moved a key by a kind: a put changing `open`, `next`,
    /// `by` or `progress` from the key's last put. Not `owner`, which a post moves too.
    moved: RefCell<BTreeMap<(usize, String), Timestamp>>,
}

impl Store {
    fn new() -> Store {
        Store {
            act: Activity::open_memory().unwrap(),
            reads: RefCell::new(BTreeMap::new()),
            said: RefCell::new(BTreeMap::new()),
            moved: RefCell::new(BTreeMap::new()),
        }
    }

    /// Applies one event at its time as event `id`, then ticks at that time.
    fn apply(&self, id: usize, (minutes, op): &(u32, Op)) {
        let now = at(*minutes);
        let id = format!("e{id}");
        let read = |name: &str| self.reads.borrow().get(name).copied();
        match op {
            Op::Put {
                key,
                open,
                next,
                owner,
                by,
                progress,
                names,
                replaces,
            } => {
                let line = serde_json::json!({
                    "key": KEYS[*key],
                    "source": "gh",
                    "open": open,
                    "next": NEXTS[*next],
                    "owner": owner.map(|o| format!("session:{}", SESSIONS[o])),
                    "by": by.map(at),
                    "progress": progress.map(at),
                    "names": names.iter().map(|n| NAMES[*n]).collect::<Vec<_>>(),
                    "replaces": replaces.iter().map(|r| KEYS[*r]).collect::<Vec<_>>(),
                });
                let item = parse_item(&line.to_string()).unwrap();
                let mut said = self.said.borrow_mut();
                let was = said.get(key).copied();
                let now_said = (*open, *next, *by, *progress);
                if let Some(w) = was {
                    for (changed, kind) in [
                        (w.0 != now_said.0, Move::Close),
                        (w.1 != now_said.1, Move::Next),
                        (w.2 != now_said.2, Move::By),
                        (w.3 != now_said.3, Move::Progress),
                    ] {
                        if changed {
                            let m = &mut *self.moved.borrow_mut();
                            let t = m.entry((*key, kind.name())).or_insert(now);
                            *t = (*t).max(now);
                        }
                    }
                }
                said.insert(*key, now_said);
                drop(said);
                put_item(&self.act, &RULES, &item, &id, now).unwrap();
            }
            Op::Post { author, name, lag } => {
                let author = format!("session:{}", SESSIONS[*author]);
                let text = format!("taking {}", NAMES[*name]);
                on_post(
                    &self.act,
                    &RULES,
                    &author,
                    &text,
                    &id,
                    now - SignedDuration::from_mins(i64::from(*lag)),
                    now,
                    &read,
                    LIVE,
                )
                .unwrap();
            }
            Op::Need {
                stem,
                open,
                closed_day,
                review_day,
                name,
                expired,
            } => {
                let file = NeedFile {
                    status: if *open { "open" } else { "done" }.into(),
                    closed_by: (!open).then(|| if *expired { "expired" } else { "answer" }.into()),
                    closed_at: closed_day.filter(|_| !open).map(day),
                    review: review_day.map(day),
                    said: Some(day(0)),
                    text: format!("about {}", NAMES[*name]),
                    ..NeedFile::default()
                };
                let key = format!("need:{}", STEMS[*stem]);
                on_need(
                    &self.act,
                    &RULES,
                    &key,
                    Some(file),
                    &id,
                    now,
                    &TimeZone::UTC,
                )
                .unwrap();
            }
            Op::NeedGone { stem } => {
                let key = format!("need:{}", STEMS[*stem]);
                on_need(&self.act, &RULES, &key, None, &id, now, &TimeZone::UTC).unwrap();
            }
            Op::Read { reader } => {
                self.reads
                    .borrow_mut()
                    .insert(SESSIONS[*reader].to_string(), now);
            }
            Op::Tick => {}
        }
        tick(&self.act, &RULES, now, &read).unwrap();
    }

    /// Replays `stream` in its order, checking each hold as it first appears: a stall is raised,
    /// or a row joins one, only once the row's limit has passed (spec:202).
    fn replay(stream: &[(u32, Op)]) -> Result<Store, String> {
        let s = Store::new();
        let mut seen = BTreeSet::new();
        let mut stalls = BTreeSet::new();
        for (n, e) in stream.iter().enumerate() {
            s.apply(n, e);
            for o in s.act.open_stuck().unwrap() {
                // A stall raised by one row has waited out the limit it stores.
                let raised = stalls.insert(o.id) && o.holds.len() == 1;
                for hold in o.holds {
                    let (reason, key, start) = &hold;
                    let rule = RULES
                        .iter()
                        .find(|r| r.reason.name() == *reason)
                        .ok_or("no row")?;
                    let limit = if raised && *reason == o.reason {
                        o.limit
                    } else {
                        floor(rule.limit)
                    };
                    if !seen.contains(&hold) && *start + limit > at(e.0) {
                        return Err(format!("{reason} on {key} held before its limit at e{n}"));
                    }
                    seen.insert(hold);
                }
            }
        }
        Ok(s)
    }

    /// Every key a stream can make.
    fn rows(&self) -> Vec<brain_index::activity::WorkRow> {
        KEYS.iter()
            .map(|k| k.to_string())
            .chain(STEMS.iter().map(|s| format!("need:{s}")))
            .chain(SESSIONS.iter().map(|s| format!("session:{s}")))
            .filter_map(|k| self.act.work(&k).unwrap())
            .collect()
    }

    /// The open stalls as `(anchor, reason, holds)`, which a replay must give alike.
    fn stalls(&self) -> BTreeSet<(String, String, Vec<Held>)> {
        self.act
            .open_stuck()
            .unwrap()
            .into_iter()
            .map(|s| {
                let mut holds = s.holds;
                holds.sort();
                (s.anchor, s.reason, holds)
            })
            .collect()
    }
}

/// Checks every invariant on the store a stream left.
fn invariants(s: &Store) -> Result<(), String> {
    let open = s.act.open_stuck().unwrap();
    // No two open stalls share an anchor.
    let anchors: BTreeSet<&str> = open.iter().map(|o| o.anchor.as_str()).collect();
    if anchors.len() != open.len() {
        return Err(format!("two stalls share an anchor: {open:?}"));
    }
    let mut earliest: Option<Timestamp> = None;
    for row in s.rows().into_iter().filter(|r| r.open) {
        let item = item_of(&row);
        let f = facts(&s.act, &item, None).unwrap();
        let stall = open.iter().find(|o| o.anchor == row.anchor);
        let holds_row = |reason: &str| {
            stall.is_some_and(|o| o.holds.iter().any(|(r, k, _)| r == reason && *k == row.key))
        };
        for (rule, start) in held(&RULES, &item, &f) {
            let wait = match rule.limit {
                Limit::At => SignedDuration::ZERO,
                Limit::Fixed(d) => d,
                Limit::Learned(floor) => limits::limit(
                    floor,
                    &s.act
                        .waits(&rule.reason.name(), &item.source, SEEN)
                        .unwrap(),
                ),
            };
            if holds_row(&rule.reason.name()) {
                if rule.moved_by.contains(&Move::Read) {
                    earliest = earliest.min_some(stall.and_then(|o| o.recheck_at));
                }
            } else {
                earliest = earliest.min_some(Some(start + wait));
            }
        }
    }
    let stored = s.act.earliest_stuck_at().unwrap();
    if stored != earliest {
        return Err(format!(
            "earliest stuck_at {stored:?}, recomputed {earliest:?}"
        ));
    }
    for o in &open {
        for (reason, key, from) in &o.holds {
            let row = s.act.work(key).unwrap().ok_or("a hold on no item")?;
            let item = item_of(&row);
            let f = facts(&s.act, &item, None).unwrap();
            // A moving event for a held row clears it: every hold still holds.
            let Some((_, start)) = held(&RULES, &item, &f)
                .into_iter()
                .find(|(r, _)| r.reason.name() == *reason)
            else {
                return Err(format!("{reason} on {key} no longer holds: {o:?}"));
            };
            // A moved start is a new wait, never the one held.
            if start != *from {
                return Err(format!(
                    "{reason} on {key} held from {from}, starts {start}: {o:?}"
                ));
            }
            // A row that waits from its latest move starts no earlier than the stream's own
            // newest move of a kind it lists.
            let rule = RULES
                .iter()
                .find(|r| r.reason.name() == *reason)
                .ok_or("no row")?;
            if matches!((rule.when)(&item, &f), Some(Start::Moves))
                && let Some(i) = KEYS.iter().position(|k| k == key)
            {
                for kind in rule.moved_by {
                    let said = s.moved.borrow().get(&(i, kind.name())).copied();
                    if said.is_some_and(|m| *from < m) {
                        return Err(format!(
                            "{reason} on {key} held from {from}, moved by {kind:?} at {said:?}: {o:?}"
                        ));
                    }
                }
            }
        }
        // The stall's reason is the highest of its holds, so it changes only as its holds do.
        let top = o.holds.iter().filter_map(|(r, ..)| Reason::parse(r)).min();
        if top.map(Reason::name).as_deref() != Some(o.reason.as_str()) {
            return Err(format!("reason is not the top of its holds: {o:?}"));
        }
        // Every stored limit lies between its row's floor and the ceiling.
        let rule = RULES
            .iter()
            .find(|r| r.reason.name() == o.reason)
            .ok_or("no row")?;
        let floor = floor(rule.limit);
        if o.limit < floor || o.limit > CEILING.max(floor) {
            return Err(format!(
                "limit {} outside {floor}..{CEILING}: {o:?}",
                o.limit
            ));
        }
        // A row that waits a fixed time, or none, has exactly that limit, from whichever row the
        // stall last took its reason from.
        let exact = match rule.limit {
            Limit::At => Some(SignedDuration::ZERO),
            Limit::Fixed(d) => Some(d),
            Limit::Learned(_) => None,
        };
        if exact.is_some_and(|d| d != o.limit) {
            return Err(format!("limit {} is not {exact:?}: {o:?}", o.limit));
        }
    }
    Ok(())
}

/// The least a row's limit can be.
fn floor(limit: Limit) -> SignedDuration {
    match limit {
        Limit::At => SignedDuration::ZERO,
        Limit::Fixed(d) | Limit::Learned(d) => d,
    }
}

trait MinSome {
    fn min_some(self, other: Option<Timestamp>) -> Option<Timestamp>;
}

impl MinSome for Option<Timestamp> {
    fn min_some(self, other: Option<Timestamp>) -> Option<Timestamp> {
        match (self, other) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 10_000, ..ProptestConfig::default() })]

    #[test]
    fn random_streams_hold_the_invariants(stream in stream(), split in any::<prop::sample::Index>()) {
        if let Err(e) = Store::replay(&stream).and_then(|one| invariants(&one)) {
            prop_assert!(false, "{}", e);
        }
        // A restart: the prefix, its last post taken again as the start scan does, the rest.
        // Drawn in time order: a clock gone back across the restart is plan 1a's pinned case.
        let mut ordered: Vec<(usize, &(u32, Op))> = stream.iter().enumerate().collect();
        ordered.sort_by_key(|(_, (minutes, _))| *minutes);
        let whole = Store::new();
        for (n, e) in &ordered {
            whole.apply(*n, e);
        }
        let k = split.index(ordered.len() + 1);
        let two = Store::new();
        for (n, e) in &ordered[..k] {
            two.apply(*n, e);
        }
        if let Some((n, e)) = ordered[..k]
            .iter()
            .rev()
            .find(|(_, (_, op))| matches!(op, Op::Post { .. }))
        {
            two.apply(*n, e);
        }
        // The scan runs at the prefix's last time, as a start does, before the rest comes.
        if let Some((n, (minutes, _))) = ordered[..k].last() {
            two.apply(*n, &(*minutes, Op::Tick));
        }
        for (n, e) in &ordered[k..] {
            two.apply(*n, e);
        }
        prop_assert_eq!(whole.stalls(), two.stalls());
    }
}
