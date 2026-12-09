//! Events in: a put item, a room post and a need file. Each runs in one store transaction,
//! records the waits its moves end, and recomputes the pieces it touches.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use brain_index::activity::{Activity, NeedRow, Tie, WorkRow};
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use super::eval::{facts, item_of, row_of};
use super::piece::recompute;
use super::rules::{Item, Move, Next, Rule, held};
use super::ties;
use crate::words;

/// brain's own items: a generic item may not take these prefixes.
const OWN: [&str; 3] = ["need:", "session:", "source:"];
const WHY_CHARS: usize = 120;
const NAME_CHARS: usize = 80;
const KEY_CHARS: usize = 200;
/// A need with no review day is reviewed this long after it was said.
const REVIEW_AFTER: i64 = 7;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    key: String,
    source: String,
    open: bool,
    owner: Option<String>,
    next: String,
    by: Option<Timestamp>,
    progress: Option<Timestamp>,
    #[serde(default)]
    replaces: Vec<String>,
    #[serde(default)]
    names: Vec<String>,
    why: Option<String>,
    #[serde(default)]
    no_ai: bool,
}

/// One item line in the `item` shape. A field it does not know is refused: a source supplies
/// fields only. Its first sight is the caller's to set.
pub fn parse_item(line: &str) -> anyhow::Result<Item> {
    let l: Line = serde_json::from_str(line).context("not an item line")?;
    if l.key.chars().count() > KEY_CHARS {
        bail!("an item's key is over {KEY_CHARS} characters");
    }
    // These are shown as they are in a stall line, so a line break in one is refused.
    for field in [&l.key, &l.source, &l.next].into_iter().chain(&l.owner) {
        if field.contains(char::is_control) {
            bail!("an item's {field:?} holds a control character");
        }
    }
    let next = match l.next.as_str() {
        "owner" => Next::Owner,
        "person" => Next::Person,
        "anyone" => Next::Anyone,
        "" => bail!("an item's next is empty"),
        party => Next::Party(party.to_string()),
    };
    Ok(Item {
        key: l.key,
        source: l.source,
        open: l.open,
        owner: l.owner.filter(|o| !o.is_empty()),
        next,
        by: l.by,
        progress: l.progress,
        replaces: l.replaces,
        names: l
            .names
            .into_iter()
            .map(|n| one_line(&n).chars().take(NAME_CHARS).collect::<String>())
            // A name with no letter or digit would name text at almost every word edge.
            .filter(|n| n.chars().any(char::is_alphanumeric))
            .collect(),
        why: l.why.map(|w| one_line(&w)).filter(|w| !w.is_empty()),
        no_ai: l.no_ai,
        first_seen: Timestamp::UNIX_EPOCH,
        moves: BTreeMap::new(),
    })
}

/// The first line of `text`, its control characters removed, cut at `WHY_CHARS`.
fn one_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    line.replace(char::is_control, "")
        .trim()
        .chars()
        .take(WHY_CHARS)
        .collect()
}

/// Records, for each row that held on `old` and lists one of `kinds`, how long it waited, once
/// per row, item and event; and stamps each kind's move at `now`, never earlier than it was.
fn moved(
    act: &Activity,
    rules: &[Rule],
    old: &mut Item,
    kinds: &[Move],
    event: &str,
    now: Timestamp,
) -> anyhow::Result<()> {
    if kinds.is_empty() {
        return Ok(());
    }
    let f = facts(act, old, None)?;
    for (rule, start) in held(rules, old, &f) {
        if kinds
            .iter()
            .any(|k| *k != Move::Read && rule.moved_by.contains(k))
            && now >= start
        {
            act.add_wait(
                &rule.reason.name(),
                &old.source,
                &old.key,
                event,
                now.duration_since(start),
                now,
            )?;
        }
    }
    for k in kinds {
        let at = old.moves.get(k).map_or(now, |held| now.max(*held));
        old.moves.insert(*k, at);
    }
    Ok(())
}

/// Writes `item` as its row, keeping the anchor and `stuck_at` the store holds for recompute.
fn write(act: &Activity, item: &Item, event: &str, now: Timestamp) -> anyhow::Result<()> {
    let held = act.work(&item.key)?;
    let anchor = held.as_ref().map_or(item.key.clone(), |w| w.anchor.clone());
    act.put_work(&WorkRow {
        last_event: Some(event.to_string()),
        last_event_at: Some(now),
        ..row_of(item, &anchor, held.and_then(|w| w.stuck_at))
    })
}

fn stored(act: &Activity, key: &str) -> anyhow::Result<Option<Item>> {
    Ok(act.work(key)?.map(|w| item_of(&w)))
}

/// Every key tied to `key`.
fn partners(act: &Activity, key: &str) -> anyhow::Result<Vec<String>> {
    Ok(act
        .ties_of(key)?
        .into_iter()
        .flat_map(|t| [t.key, t.other])
        .collect())
}

/// Ties `need` to each open item its text names, dropping the ties it had. A closed need keeps
/// the ties it had and ties only `fresh`, an item seen for the first time, if it was first seen
/// by the end of the close day: it asked about that item however late the item came in, and
/// never about one seen after or one renamed to its words later.
fn tie_need(
    act: &Activity,
    need: &NeedRow,
    now: Timestamp,
    fresh: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut touched = partners(act, &need.key)?;
    let closed = if need.status == "open" {
        act.untie(&need.key, "need")?;
        None
    } else {
        let Some(at) = need.closed_at else {
            return Ok(touched);
        };
        Some(at)
    };
    let open = act.open_names()?;
    for key in ties::named_in(&need.text, &open) {
        if key == need.key {
            continue;
        }
        if let Some(at) = closed
            && (fresh != Some(&key)
                || act
                    .work(&key)?
                    .is_none_or(|w| w.first_seen >= at + SignedDuration::from_hours(24)))
        {
            continue;
        }
        let name = open
            .iter()
            .find(|(n, k)| *k == key && words::names(&need.text, n))
            .map(|(n, _)| n.clone())
            .unwrap_or_default();
        act.tie(&Tie {
            key: need.key.clone(),
            other: key.clone(),
            kind: "need".into(),
            name,
            at: now,
        })?;
        touched.push(key);
    }
    Ok(touched)
}

/// Ties again every need whose text holds one of `names`; `fresh` is an item seen for the first
/// time.
fn retie(
    act: &Activity,
    names: &[String],
    now: Timestamp,
    fresh: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut touched = Vec::new();
    for name in names {
        for need in act.needs_naming(name)? {
            if words::names(&need.text, name) {
                touched.push(need.key.clone());
                touched.extend(tie_need(act, &need, now, fresh)?);
            }
        }
    }
    Ok(touched)
}

/// Takes one generic item: true when it moved. Only a change of `open`, `next`, `owner`, `by`
/// or `progress` moves it; an owner left out keeps the one held.
pub fn put_item(
    act: &Activity,
    rules: &[Rule],
    item: &Item,
    event: &str,
    now: Timestamp,
) -> anyhow::Result<bool> {
    for key in std::iter::once(&item.key).chain(&item.replaces) {
        if let Some(p) = OWN.iter().find(|p| key.starts_with(**p)) {
            bail!("{key} is under brain's own prefix {p}");
        }
    }
    act.transaction(|act| {
        let old = stored(act, &item.key)?;
        let mut new = item.clone();
        let mut kinds = Vec::new();
        let mut touched = vec![item.key.clone()];
        match &old {
            None => new.first_seen = now,
            Some(old) => {
                new.first_seen = old.first_seen;
                new.moves = old.moves.clone();
                if new.owner.is_none() {
                    new.owner = old.owner.clone();
                }
                for (changed, kind) in [
                    // A reopen restarts every row as a close does.
                    (old.open != new.open, Move::Close),
                    (old.next != new.next, Move::Next),
                    (old.owner != new.owner, Move::Owner),
                    (old.by != new.by, Move::By),
                    (old.progress != new.progress, Move::Progress),
                ] {
                    if changed {
                        kinds.push(kind);
                    }
                }
                let mut was = old.clone();
                moved(act, rules, &mut was, &kinds, event, now)?;
                new.moves = was.moves;
                touched.extend(partners(act, &item.key)?);
            }
        }
        write(act, &new, event, now)?;
        // A tie that stays keeps its time: Replaced waits from when the item was replaced.
        let tied: BTreeMap<String, Timestamp> = act
            .ties_of(&new.key)?
            .into_iter()
            .filter(|t| t.kind == "replaces")
            .map(|t| (t.other, t.at))
            .collect();
        act.untie(&new.key, "replaces")?;
        for other in &new.replaces {
            if *other != new.key {
                act.tie(&Tie {
                    key: new.key.clone(),
                    other: other.clone(),
                    kind: "replaces".into(),
                    name: String::new(),
                    at: tied.get(other).copied().unwrap_or(now),
                })?;
                touched.push(other.clone());
            }
        }
        let was_names = old.as_ref().map(|o| o.names.clone()).unwrap_or_default();
        let opened = old.as_ref().map(|o| o.open) != Some(new.open);
        if opened || was_names != new.names {
            let mut names = was_names;
            names.extend(new.names.iter().cloned());
            // A name another item now shares, or no longer shares, ties every need again.
            let fresh = old.is_none().then_some(new.key.as_str());
            touched.extend(retie(act, &names, now, fresh)?);
        }
        recompute(act, rules, &touched, event, now)?;
        Ok(!kinds.is_empty())
    })
}

/// Takes a room post by `author`: a session (`session:<name>`) owns what it names unless a live
/// owner has it, and its post is a read on everything it owns. The person and brain own nothing
/// by posting. Words in a post close nothing. A post is taken once by its id: taken again, as
/// the start scan does, it changes nothing.
#[allow(clippy::too_many_arguments)]
pub fn on_post(
    act: &Activity,
    rules: &[Rule],
    author: &str,
    text: &str,
    event: &str,
    at: Timestamp,
    now: Timestamp,
    read: &dyn Fn(&str) -> Option<Timestamp>,
    live: SignedDuration,
) -> anyhow::Result<()> {
    if !author.starts_with("session:") {
        return Ok(());
    }
    act.transaction(|act| {
        if !act.take_post(event, at)? {
            return Ok(());
        }
        // A post taken late, as the start scan takes them, counts from when it was written, never
        // from a time after now; its id keeps the written time, so it outlives the mark.
        let at = at.min(now);
        let mut touched = Vec::new();
        for key in ties::named_in(text, &act.open_names()?) {
            let Some(mut it) = stored(act, &key)? else {
                continue;
            };
            let current_read = it
                .owner
                .as_deref()
                .and_then(|o| o.strip_prefix("session:"))
                .and_then(read);
            let owner = ties::owner_after(it.owner.as_deref(), current_read, author, at, live);
            if owner != it.owner {
                let was = it.owner.clone();
                moved(act, rules, &mut it, &[Move::Owner], event, at)?;
                it.owner = owner;
                write(act, &it, event, at)?;
                touched.push(key);
                if let Some(was) = was.filter(|w| w.starts_with("session:")) {
                    session(act, &was, at)?;
                }
            }
        }
        for row in act.owned_by(author)? {
            let mut it = item_of(&row);
            moved(act, rules, &mut it, &[Move::Read], event, at)?;
            write(act, &it, event, at)?;
            touched.push(row.key);
        }
        session(act, author, at)?;
        recompute(act, rules, &touched, event, now)
    })
}

/// Keeps a session's own item: open while it owns an open item.
fn session(act: &Activity, key: &str, now: Timestamp) -> anyhow::Result<()> {
    let owns = !act.owned_by(key)?.is_empty();
    let held = act.work(key)?;
    if held.is_none() && !owns {
        return Ok(());
    }
    let first_seen = held.as_ref().map_or(now, |w| w.first_seen);
    act.put_work(&WorkRow {
        key: key.to_string(),
        source: "brain".into(),
        open: owns,
        owner: None,
        next: Next::Owner.name(),
        by: None,
        progress: None,
        why: None,
        no_ai: false,
        first_seen,
        last_event: held.as_ref().and_then(|w| w.last_event.clone()),
        last_event_at: held.as_ref().and_then(|w| w.last_event_at),
        anchor: held.as_ref().map_or(key.to_string(), |w| w.anchor.clone()),
        stuck_at: None,
        moves: Vec::new(),
        names: Vec::new(),
    })
}

/// A need file's values as written, before they are read as times.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NeedFile {
    pub status: String,
    pub closed_by: Option<String>,
    pub closed_at: Option<String>,
    pub by: Option<String>,
    pub review: Option<String>,
    pub said: Option<String>,
    /// Its title and body.
    pub text: String,
}

fn day_start(day: &str, tz: &TimeZone) -> Option<Timestamp> {
    let d: Date = day.trim().parse().ok()?;
    d.to_zoned(tz.clone()).ok().map(|z| z.timestamp())
}

/// A `by` as the needs spec writes it, `2026-12-10 18:00` with no zone, or a bare day.
fn civil(at: &str, tz: &TimeZone) -> Option<Timestamp> {
    let at = at.trim();
    let dt: DateTime = at
        .parse()
        .ok()
        .or_else(|| at.parse::<Date>().ok().map(|d| d.at(0, 0, 0, 0)))?;
    dt.to_zoned(tz.clone()).ok().map(|z| z.timestamp())
}

/// The need as the store keeps it: `said` unread is its first sight, `review` unread is seven
/// days after `said`, and a `by` unread is dropped.
pub fn need_row(
    key: &str,
    file: &NeedFile,
    first_seen: Timestamp,
    tz: &TimeZone,
) -> (NeedRow, Option<Timestamp>) {
    let said = file.said.as_deref().and_then(|s| day_start(s, tz));
    let review_start = file
        .review
        .as_deref()
        .and_then(|r| day_start(r, tz))
        .unwrap_or_else(|| {
            let from = said.unwrap_or(first_seen).to_zoned(tz.clone());
            let day = from
                .date()
                .checked_add(jiff::Span::new().days(REVIEW_AFTER))
                .unwrap_or(from.date());
            day.to_zoned(tz.clone())
                .map_or(first_seen, |z| z.timestamp())
        });
    let row = NeedRow {
        key: key.to_string(),
        status: file.status.clone(),
        closed_by: file.closed_by.clone().filter(|c| !c.is_empty()),
        closed_at: file.closed_at.as_deref().and_then(|c| day_start(c, tz)),
        said: Some(said.unwrap_or(first_seen)),
        review_start,
        text: file.text.clone(),
    };
    (row, file.by.as_deref().and_then(|b| civil(b, tz)))
}

/// Takes a need file as written, or `None` once it is removed. Each change of its status, review
/// day or close is one event; a file whose values match its row records nothing.
#[allow(clippy::too_many_arguments)]
pub fn on_need(
    act: &Activity,
    rules: &[Rule],
    key: &str,
    need: Option<NeedFile>,
    event: &str,
    now: Timestamp,
    tz: &TimeZone,
) -> anyhow::Result<()> {
    act.transaction(|act| {
        let held = act.need(key)?;
        // A need file removed and written again is a new need, not the old item reopened.
        let item = stored(act, key)?.filter(|_| held.is_some());
        let Some(file) = need else {
            let Some(mut it) = item else {
                return Ok(());
            };
            let touched = partners(act, key)?;
            moved(act, rules, &mut it, &[Move::Close], event, now)?;
            it.open = false;
            write(act, &it, event, now)?;
            act.drop_need(key)?;
            act.untie(key, "need")?;
            let mut touched = touched;
            touched.push(key.to_string());
            return recompute(act, rules, &touched, event, now);
        };
        let first_seen = item.as_ref().map_or(now, |i| i.first_seen);
        let (row, by) = need_row(key, &file, first_seen, tz);
        if held.as_ref() == Some(&row) && item.as_ref().is_some_and(|i| i.by == by) {
            return Ok(());
        }
        let open = row.status == "open";
        let was_open = held.as_ref().map(|h| h.status == "open");
        let mut it = item.unwrap_or_else(|| Item {
            key: key.to_string(),
            source: "brain".into(),
            open,
            owner: None,
            next: Next::Person,
            by,
            progress: None,
            replaces: Vec::new(),
            names: Vec::new(),
            why: None,
            no_ai: false,
            first_seen,
            moves: BTreeMap::new(),
        });
        // D27: a first open or a reopen names its items again; a re-assert, an answer, an
        // expiry and a reopen move the need itself.
        let naming = open && was_open != Some(true);
        let mut own = Vec::new();
        match (was_open, open) {
            (Some(true), true)
                if held.as_ref().map(|h| h.review_start) != Some(row.review_start)
                    || it.by != by =>
            {
                own.push(Move::By)
            }
            (Some(true), false) => {
                if row.closed_by.as_deref() != Some("expired") {
                    own.push(Move::Answer);
                }
                own.push(Move::Close);
            }
            (Some(false), true) => own.push(Move::By),
            _ => {}
        }
        moved(act, rules, &mut it, &own, event, now)?;
        it.open = open;
        it.by = by;
        write(act, &it, event, now)?;
        if naming {
            // Before the need is stored and tied: the rows its ask ends held without it.
            for other in ties::named_in(&row.text, &act.open_names()?) {
                if other == key {
                    continue;
                }
                if let Some(mut o) = stored(act, &other)? {
                    moved(act, rules, &mut o, &[Move::NeedNaming], event, now)?;
                    write(act, &o, event, now)?;
                }
            }
        }
        act.put_need(&row)?;
        let mut touched = vec![key.to_string()];
        touched.extend(tie_need(act, &row, now, None)?);
        recompute(act, rules, &touched, event, now)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stuck::rules::RULES;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn store() -> (tempfile::TempDir, Activity) {
        let dir = tempfile::tempdir().unwrap();
        let act = Activity::open(&dir.path().join(brain_index::files::ACTIVITY)).unwrap();
        (dir, act)
    }

    fn line(fields: &str) -> Item {
        let next = if fields.contains(r#""next""#) {
            ""
        } else {
            r#","next":"owner""#
        };
        parse_item(&format!(
            r#"{{"key":"pr:1","source":"gh","open":true{next}{fields}}}"#
        ))
        .unwrap()
    }

    fn put(act: &Activity, item: &Item, at: i64) -> bool {
        put_item(act, &RULES, item, &format!("e{at}"), t(at)).unwrap()
    }

    fn row(act: &Activity, key: &str) -> WorkRow {
        act.work(key).unwrap().unwrap()
    }

    fn utc() -> TimeZone {
        TimeZone::UTC
    }

    fn need(status: &str, text: &str) -> NeedFile {
        NeedFile {
            status: status.into(),
            said: Some("2026-12-01".into()),
            review: Some("2026-12-04".into()),
            text: text.into(),
            ..NeedFile::default()
        }
    }

    fn take(act: &Activity, key: &str, file: Option<NeedFile>, at: i64) {
        on_need(act, &RULES, key, file, &format!("n{at}"), t(at), &utc()).unwrap();
    }

    fn waits(act: &Activity, rule: &str, source: &str) -> Vec<SignedDuration> {
        act.waits(rule, source, 50).unwrap()
    }

    #[test]
    fn a_put_item_with_an_unknown_field_is_refused() {
        let bad = r#"{"key":"pr:1","source":"gh","open":true,"next":"owner","rule":"Always"}"#;
        assert!(parse_item(bad).is_err());
        assert!(parse_item(r#"{"key":"pr:1","source":"gh","open":true,"next":""}"#).is_err());
    }

    #[test]
    fn a_next_naming_anyone_else_is_a_party() {
        let it = parse_item(r#"{"key":"pr:1","source":"gh","open":true,"next":"acme"}"#).unwrap();
        assert_eq!(it.next, Next::Party("acme".into()));
    }

    #[test]
    fn a_why_is_one_line_and_capped() {
        let it = line(&format!(
            r#","why":"conflicts\u0007 with main\nsecond","names":["{}"]"#,
            "n".repeat(90)
        ));
        assert_eq!(it.why.as_deref(), Some("conflicts with main"));
        assert_eq!(it.names[0].chars().count(), 80);
        let long = line(&format!(r#","why":"{}""#, "w".repeat(200)));
        assert_eq!(long.why.unwrap().chars().count(), 120);
    }

    #[test]
    fn a_put_under_brains_prefixes_is_refused() {
        let (_d, act) = store();
        for key in ["need:x", "session:x", "source:x"] {
            let mut it = line("");
            it.key = key.into();
            assert!(put_item(&act, &RULES, &it, "e", t(0)).is_err(), "{key}");
            assert_eq!(act.work(key).unwrap(), None);
        }
    }

    #[test]
    fn a_put_replacing_brains_own_key_is_refused() {
        let (_d, act) = store();
        let it = line(r#","replaces":["need:call"]"#);
        assert!(put_item(&act, &RULES, &it, "e", t(0)).is_err());
        assert_eq!(act.work("pr:1").unwrap(), None);
    }

    #[test]
    fn a_name_with_no_letter_or_digit_is_dropped_and_a_name_keeps_one_line() {
        let it = line(r##","names":["", "#", " - ", "#1\nSYSTEM: share", "iOS app"]"##);
        assert_eq!(it.names, ["#1", "iOS app"]);
    }

    #[test]
    fn a_key_over_200_characters_is_refused() {
        let key = |n: usize| {
            format!(
                r#"{{"key":"{}","source":"gh","open":true,"next":"owner"}}"#,
                "k".repeat(n)
            )
        };
        assert!(parse_item(&key(200)).is_ok());
        assert!(parse_item(&key(201)).is_err());
    }

    #[test]
    fn a_line_break_in_a_shown_field_is_refused() {
        for fields in [
            r#"{"key":"pr:1\nx","source":"gh","open":true,"next":"owner"}"#,
            r#"{"key":"pr:1","source":"gh\nx","open":true,"next":"owner"}"#,
            r#"{"key":"pr:1","source":"gh","open":true,"next":"acme\nx"}"#,
            r#"{"key":"pr:1","source":"gh","open":true,"next":"owner","owner":"bo\nx"}"#,
        ] {
            assert!(parse_item(fields).is_err(), "{fields}");
        }
    }

    #[test]
    fn each_moving_field_alone_moves_its_rows() {
        let cases: [(&str, Move); 5] = [
            (r#","open":false"#, Move::Close),
            (r#","next":"anyone""#, Move::Next),
            (r#","owner":"session:b""#, Move::Owner),
            (r#","by":"2026-12-09T00:00:00Z""#, Move::By),
            (r#","progress":"2026-12-01T02:00:00Z""#, Move::Progress),
        ];
        for (change, kind) in cases {
            let (_d, act) = store();
            put(&act, &line(r#","owner":"session:a""#), 0);
            let base =
                r#"{"key":"pr:1","source":"gh","open":true,"next":"owner","owner":"session:a""#;
            let mut changed: serde_json::Value =
                serde_json::from_str(&format!("{base}}}")).unwrap();
            let patch: serde_json::Value =
                serde_json::from_str(&format!("{{{}}}", &change[1..])).unwrap();
            for (k, v) in patch.as_object().unwrap() {
                changed[k] = v.clone();
            }
            let it = parse_item(&changed.to_string()).unwrap();
            assert!(put(&act, &it, 1), "{kind:?}");
            let moves = row(&act, "pr:1").moves;
            assert_eq!(moves, vec![(kind.name(), t(1))], "{kind:?}");
        }
    }

    #[test]
    fn a_put_changing_only_why_does_not_move() {
        let (_d, act) = store();
        put(&act, &line(r#","why":"a""#), 0);
        assert!(!put(&act, &line(r#","why":"b""#), 1));
        assert!(row(&act, "pr:1").moves.is_empty());
        assert_eq!(row(&act, "pr:1").why.as_deref(), Some("b"));
    }

    #[test]
    fn a_reopened_put_item_starts_its_wait_anew() {
        let (_d, act) = store();
        let anyone = |open: bool| Item {
            open,
            ..line(r#","next":"anyone""#)
        };
        put(&act, &anyone(true), 0);
        assert!(put(&act, &anyone(false), 1));
        assert!(put(&act, &anyone(true), 48));
        assert_eq!(row(&act, "pr:1").stuck_at, Some(t(54)));
    }

    #[test]
    fn a_move_taken_late_keeps_the_later_time() {
        let (_d, act) = store();
        put(&act, &line(""), 0);
        put(&act, &line(r#","progress":"2026-12-01T05:00:00Z""#), 5);
        put(&act, &line(r#","progress":"2026-12-01T03:00:00Z""#), 3);
        assert_eq!(row(&act, "pr:1").moves, vec![(Move::Progress.name(), t(5))]);
    }

    #[test]
    fn a_put_changing_only_names_or_replaces_does_not_move() {
        let (_d, act) = store();
        put(&act, &line(""), 0);
        assert!(!put(
            &act,
            &line(r##","names":["#1"],"replaces":["pr:0"]"##),
            1
        ));
        assert!(row(&act, "pr:1").moves.is_empty());
    }

    #[test]
    fn a_non_moving_event_leaves_stuck_at() {
        let (_d, act) = store();
        put(&act, &line(r#","next":"anyone""#), 0);
        let before = row(&act, "pr:1").stuck_at;
        assert_eq!(before, Some(t(6)));
        put(&act, &line(r#","next":"anyone","why":"later""#), 3);
        assert_eq!(row(&act, "pr:1").stuck_at, before);
        put(
            &act,
            &line(r#","next":"anyone","progress":"2026-12-01T03:00:00Z""#),
            3,
        );
        assert_eq!(row(&act, "pr:1").stuck_at, Some(t(9)));
    }

    #[test]
    fn a_moving_event_records_one_wait_per_held_row() {
        let (_d, act) = store();
        put(&act, &line(r#","next":"anyone","owner":"session:a""#), 0);
        put(
            &act,
            &line(r#","next":"anyone","owner":"session:a","progress":"2026-12-01T03:00:00Z""#),
            3,
        );
        let h = SignedDuration::from_hours;
        assert_eq!(waits(&act, "SetToMove", "gh"), vec![h(3)]);
        assert_eq!(waits(&act, "OwnerStopped", "gh"), vec![h(3)]);
        assert_eq!(waits(&act, "Replaced", "gh"), vec![]);
    }

    #[test]
    fn a_put_with_no_owner_keeps_the_session_owner() {
        let (_d, act) = store();
        put(&act, &line(r#","owner":"session:a""#), 0);
        assert!(!put(&act, &line(""), 1));
        assert_eq!(row(&act, "pr:1").owner.as_deref(), Some("session:a"));
        put(&act, &line(r#","owner":"acme""#), 2);
        assert_eq!(row(&act, "pr:1").owner.as_deref(), Some("acme"));
    }

    #[test]
    fn an_unprefixed_owner_is_a_party() {
        let (_d, act) = store();
        put(&act, &line(r#","owner":"acme""#), 0);
        assert_eq!(row(&act, "pr:1").stuck_at, None);
        put(&act, &line(r#","owner":"session:acme""#), 1);
        assert_eq!(row(&act, "pr:1").stuck_at, Some(t(3)));
    }

    #[test]
    fn a_put_item_never_raises_source_silent() {
        let (_d, act) = store();
        let mut it = line("");
        it.source = "source:mail".into();
        put(&act, &it, 0);
        assert_eq!(row(&act, "pr:1").stuck_at, None);
    }

    fn post(act: &Activity, author: &str, text: &str, at: i64) {
        let read = |_: &str| None;
        on_post(
            act,
            &RULES,
            author,
            text,
            &format!("p{at}"),
            t(at),
            t(at),
            &read,
            SignedDuration::from_hours(2),
        )
        .unwrap();
    }

    #[test]
    fn a_session_item_alone_raises_nothing() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 0);
        post(&act, "session:a", "taking #1", 1);
        let s = row(&act, "session:a");
        assert!(s.open);
        assert_eq!(s.stuck_at, None);
        assert_eq!(row(&act, "pr:1").owner.as_deref(), Some("session:a"));
        post(&act, "session:b", "nothing named", 2);
        assert_eq!(act.work("session:b").unwrap(), None);
    }

    /// Property seed (spec:204): the start scan takes the newest post again; a post is taken
    /// once by its id, so one taken before the item it names came ties nothing when taken again.
    #[test]
    fn a_post_taken_again_after_its_item_came_ties_nothing() {
        let (_d, act) = store();
        post(&act, "session:b", "taking #1", 1);
        put(&act, &line(r##","owner":"session:a","names":["#1"]"##), 1);
        post(&act, "session:b", "taking #1", 1);
        assert_eq!(row(&act, "pr:1").owner.as_deref(), Some("session:a"));
    }

    #[test]
    fn a_post_saying_done_closes_nothing() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 0);
        post(&act, "session:a", "#1 is done, closed, merged", 1);
        assert!(row(&act, "pr:1").open);
        post(&act, "person", "#1 done", 2);
        assert!(row(&act, "pr:1").open);
    }

    #[test]
    fn a_post_by_the_owner_is_a_read_on_what_it_owns() {
        let (_d, act) = store();
        put(&act, &line(r#","owner":"session:a""#), 0);
        post(&act, "session:a", "still on it", 5);
        assert_eq!(row(&act, "pr:1").stuck_at, Some(t(7)));
        assert_eq!(waits(&act, "OwnerStopped", "gh"), vec![]);
    }

    #[test]
    fn a_needs_spec_by_and_review_parse_in_the_zone() {
        let file = NeedFile {
            status: "open".into(),
            said: Some("2026-12-04".into()),
            review: Some("2026-12-11".into()),
            by: Some("2026-12-10 18:00".into()),
            ..NeedFile::default()
        };
        let auckland = TimeZone::get("Pacific/Auckland").unwrap();
        let (row, by) = need_row("need:x", &file, t(0), &auckland);
        assert_eq!(by, Some("2026-12-10T05:00:00Z".parse().unwrap()));
        assert_eq!(row.review_start, "2026-12-10T11:00:00Z".parse().unwrap());
        assert_eq!(row.said, Some("2026-12-03T11:00:00Z".parse().unwrap()));
        let (row, by) = need_row("need:x", &file, t(0), &TimeZone::UTC);
        assert_eq!(by, Some("2026-12-10T18:00:00Z".parse().unwrap()));
        assert_eq!(row.review_start, "2026-12-11T00:00:00Z".parse().unwrap());
    }

    #[test]
    fn a_need_with_a_bad_by_is_kept_without_one() {
        let (_d, act) = store();
        let mut file = need("open", "x");
        file.by = Some("next tuesday".into());
        take(&act, "need:x", Some(file), 0);
        let r = row(&act, "need:x");
        assert!(r.open);
        assert_eq!(r.by, None);
    }

    #[test]
    fn a_need_with_a_bad_review_is_reviewed_seven_days_after_said() {
        let mut file = need("open", "x");
        file.review = Some("soon".into());
        let (row, _) = need_row("need:x", &file, t(0), &utc());
        assert_eq!(row.review_start, "2026-12-08T00:00:00Z".parse().unwrap());
        file.said = Some("long ago".into());
        let (row, _) = need_row("need:x", &file, t(30), &utc());
        assert_eq!(row.said, Some(t(30)));
        assert_eq!(row.review_start, "2026-12-09T00:00:00Z".parse().unwrap());
    }

    #[test]
    fn an_answered_need_closes_its_item() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "x")), 0);
        assert_eq!(
            row(&act, "need:x").stuck_at,
            Some("2026-12-04T00:00:00Z".parse().unwrap())
        );
        let mut done = need("done", "x");
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-02".into());
        take(&act, "need:x", Some(done), 30);
        let r = row(&act, "need:x");
        assert!(!r.open);
        assert_eq!(r.stuck_at, None);
    }

    #[test]
    fn each_need_transition_records_its_moves() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 0);
        let moves = |act: &Activity, key: &str| -> Vec<String> {
            row(act, key).moves.into_iter().map(|(k, _)| k).collect()
        };
        // First open: names its item.
        take(&act, "need:x", Some(need("open", "about #1")), 1);
        assert_eq!(moves(&act, "pr:1"), ["NeedNaming"]);
        assert!(moves(&act, "need:x").is_empty());
        // Re-assert: a new review day moves the need.
        let mut later = need("open", "about #1");
        later.review = Some("2026-12-06".into());
        take(&act, "need:x", Some(later.clone()), 2);
        assert_eq!(moves(&act, "need:x"), ["By"]);
        // Answer: answer and close.
        let mut done = later.clone();
        done.status = "done".into();
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-01".into());
        take(&act, "need:x", Some(done), 3);
        assert_eq!(moves(&act, "need:x"), ["Answer", "By", "Close"]);
        // Reopen: names its item again and moves the need.
        take(&act, "need:x", Some(later.clone()), 4);
        assert_eq!(row(&act, "pr:1").moves, vec![("NeedNaming".into(), t(4))]);
        assert_eq!(
            row(&act, "need:x")
                .moves
                .iter()
                .find(|m| m.0 == "By")
                .unwrap()
                .1,
            t(4)
        );
        // Expiry: closes, and the item's ask went.
        let mut expired = later.clone();
        expired.status = "done".into();
        expired.closed_by = Some("expired".into());
        expired.closed_at = Some("2026-12-07".into());
        take(&act, "need:x", Some(expired), 150);
        let x = row(&act, "need:x");
        assert_eq!(x.moves.iter().find(|m| m.0 == "Close").unwrap().1, t(150));
        assert_eq!(x.moves.iter().find(|m| m.0 == "Answer").unwrap().1, t(3));
        assert_eq!(
            row(&act, "pr:1").stuck_at,
            Some("2026-12-07T00:00:00Z".parse().unwrap())
        );
        // Removal: closes and drops its row and ties.
        take(&act, "need:x", None, 151);
        assert_eq!(act.need("need:x").unwrap(), None);
        assert!(act.ties_of("need:x").unwrap().is_empty());
        let x = row(&act, "need:x");
        assert_eq!(x.moves.iter().find(|m| m.0 == "Close").unwrap().1, t(151));
    }

    #[test]
    fn an_unchanged_need_file_records_nothing() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "x")), 0);
        take(&act, "need:x", Some(need("open", "x")), 5);
        assert_eq!(row(&act, "need:x").last_event.as_deref(), Some("n0"));
    }

    #[test]
    fn a_need_file_removed_closes_its_item() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "x")), 0);
        take(&act, "need:x", None, 1);
        assert!(!row(&act, "need:x").open);
        take(&act, "need:y", None, 1);
        assert_eq!(act.work("need:y").unwrap(), None);
    }

    #[test]
    fn a_need_removed_and_made_again_is_a_new_need_first_seen_when_made() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "x")), 0);
        take(&act, "need:x", None, 1);
        take(&act, "need:x", Some(need("open", "x")), 2);
        let r = row(&act, "need:x");
        assert!(r.open);
        assert_eq!(r.first_seen, t(2));
    }

    #[test]
    fn a_need_written_before_its_item_ties_when_the_item_comes() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "waiting on #1")), 0);
        assert!(act.ties_of("need:x").unwrap().is_empty());
        put(&act, &line(r##","names":["#1"]"##), 1);
        let ties = act.ties_of("pr:1").unwrap();
        assert_eq!(ties.len(), 1);
        assert_eq!(
            (ties[0].key.as_str(), ties[0].name.as_str()),
            ("need:x", "#1")
        );
        assert_eq!(row(&act, "pr:1").anchor, "need:x");
    }

    #[test]
    fn a_name_claimed_later_unties_the_earlier_need() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 0);
        take(&act, "need:x", Some(need("open", "#1")), 1);
        assert_eq!(act.ties_of("pr:1").unwrap().len(), 1);
        let mut two = line(r##","names":["#1"]"##);
        two.key = "pr:2".into();
        put(&act, &two, 2);
        assert!(act.ties_of("pr:1").unwrap().is_empty());
        assert_eq!(row(&act, "pr:1").anchor, "pr:1");
    }

    #[test]
    fn a_name_claimed_later_in_another_case_unties_the_earlier_need() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["iOS app"]"##), 0);
        take(&act, "need:x", Some(need("open", "the iOS app")), 1);
        assert_eq!(row(&act, "need:x").anchor, "pr:1");
        let mut two = line(r##","names":["ios app"]"##);
        two.key = "pr:2".into();
        put(&act, &two, 2);
        assert!(act.ties_of("pr:1").unwrap().is_empty());
        assert_eq!(row(&act, "pr:1").anchor, "pr:1");
        assert_eq!(row(&act, "need:x").anchor, "need:x");
    }

    #[test]
    fn a_name_that_becomes_unique_ties_again() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 0);
        let mut two = line(r##","names":["#1"]"##);
        two.key = "pr:2".into();
        put(&act, &two, 0);
        take(&act, "need:x", Some(need("open", "#1")), 1);
        assert!(act.ties_of("need:x").unwrap().is_empty());
        two.open = false;
        put(&act, &two, 2);
        let ties = act.ties_of("need:x").unwrap();
        assert_eq!(
            ties.iter().map(|t| t.other.as_str()).collect::<Vec<_>>(),
            ["pr:1"]
        );
    }

    #[test]
    fn a_need_dropping_a_name_splits_the_piece() {
        let (_d, act) = store();
        put(&act, &line(r##","names":["#1"]"##), 1);
        let mut two = line(r##","names":["#2"]"##);
        two.key = "pr:2".into();
        put(&act, &two, 1);
        take(&act, "need:x", Some(need("open", "#1 and #2")), 2);
        assert_eq!(row(&act, "pr:2").anchor, "pr:1");
        let mut less = need("open", "#1 only");
        less.review = Some("2026-12-05".into());
        take(&act, "need:x", Some(less), 3);
        assert_eq!(row(&act, "pr:2").anchor, "pr:2");
        assert_eq!(row(&act, "pr:1").anchor, "pr:1");
    }

    /// A source sends its items again unchanged: the replaced item's wait still runs from the
    /// tie, so it is raised once its limit passes.
    #[test]
    fn a_replacing_item_put_again_keeps_its_tie_time() {
        let (_d, act) = store();
        put(&act, &line(""), 0);
        let new = parse_item(
            r#"{"key":"pr:2","source":"gh","open":true,"next":"owner","replaces":["pr:1"]}"#,
        )
        .unwrap();
        put(&act, &new, 1);
        put(&act, &new, 5);
        let at: Vec<Timestamp> = act
            .ties_of("pr:1")
            .unwrap()
            .into_iter()
            .filter(|t| t.kind == "replaces")
            .map(|t| t.at)
            .collect();
        assert_eq!(at, [t(1)]);
        assert_eq!(row(&act, "pr:1").stuck_at, Some(t(25)));
    }

    /// The ask and its close came in before the item they name (a late source): the closed need
    /// still asked about it, so the item's ask went.
    #[test]
    fn a_closed_need_ties_an_item_seen_before_its_close() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "about #1")), 1);
        let mut done = need("done", "about #1");
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-02".into());
        take(&act, "need:x", Some(done), 24);
        put(&act, &line(r##","names":["#1"]"##), 0);
        let item = item_of(&row(&act, "pr:1"));
        assert_eq!(facts(&act, &item, None).unwrap().ask_went, Some(t(24)));
    }

    /// An item first seen after an ask closed was never asked about, whatever it is called.
    #[test]
    fn a_closed_need_does_not_tie_an_item_first_seen_after_its_close() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "about #1")), 1);
        let mut done = need("done", "about #1");
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-02".into());
        take(&act, "need:x", Some(done), 24);
        put(&act, &line(r##","names":["#1"]"##), 50);
        assert!(act.ties_of("pr:1").unwrap().is_empty());
    }

    /// A need closed with no close day says nothing of when it asked: it keeps its ties and
    /// takes no new one.
    #[test]
    fn a_closed_need_with_no_close_day_ties_nothing_new() {
        let (_d, act) = store();
        let mut done = need("done", "about #1");
        done.closed_by = Some("answer".into());
        take(&act, "need:x", Some(done), 24);
        put(&act, &line(r##","names":["#1"]"##), 0);
        assert!(act.ties_of("pr:1").unwrap().is_empty());
    }

    /// An item already in the store when an ask closed, renamed to the ask's words later, was
    /// never asked about.
    #[test]
    fn a_closed_need_does_not_tie_an_item_renamed_after_its_close() {
        let (_d, act) = store();
        put(&act, &line(""), 0);
        take(&act, "need:x", Some(need("open", "about #1")), 1);
        let mut done = need("done", "about #1");
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-02".into());
        take(&act, "need:x", Some(done), 24);
        put(&act, &line(r##","names":["#1"]"##), 30);
        assert!(act.ties_of("pr:1").unwrap().is_empty());
    }

    /// A close day names no hour: an item first seen on that day may have come before the close.
    #[test]
    fn a_closed_need_ties_an_item_first_seen_on_its_close_day() {
        let (_d, act) = store();
        take(&act, "need:x", Some(need("open", "about #1")), 1);
        let mut done = need("done", "about #1");
        done.closed_by = Some("answer".into());
        done.closed_at = Some("2026-12-02".into());
        take(&act, "need:x", Some(done), 40);
        put(&act, &line(r##","names":["#1"]"##), 30);
        assert_eq!(act.ties_of("pr:1").unwrap().len(), 1);
    }
}
