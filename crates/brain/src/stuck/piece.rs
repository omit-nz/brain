//! A piece of work: the items joined by `replaces` and need ties. Every event recomputes the
//! pieces it touches: their anchors and each item's `stuck_at`.

use std::collections::{BTreeMap, BTreeSet};

use brain_index::activity::{Activity, Stuck, Top, WorkRow};
use jiff::{SignedDuration, Timestamp};

use super::eval::{facts, item_of};
use super::limits;
use super::rules::{Item, Limit, Move, Reason, Rule, evaluate, held};
use super::ties;

/// The keys tied to `key`, it included, that the store keeps an item for.
pub fn piece_of(act: &Activity, key: &str) -> anyhow::Result<Vec<WorkRow>> {
    let mut seen = BTreeSet::from([key.to_string()]);
    let mut todo = vec![key.to_string()];
    let mut rows = Vec::new();
    while let Some(k) = todo.pop() {
        let Some(row) = act.work(&k)? else { continue };
        rows.push(row);
        for t in act.ties_of(&k)? {
            for next in [t.key, t.other] {
                if seen.insert(next.clone()) {
                    todo.push(next);
                }
            }
        }
    }
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(rows)
}

/// The keys `key` says it replaces.
pub fn replaces_of(act: &Activity, key: &str) -> anyhow::Result<Vec<String>> {
    Ok(act
        .ties_of(key)?
        .into_iter()
        .filter(|t| t.kind == "replaces" && t.key == key)
        .map(|t| t.other)
        .collect())
}

pub fn item(act: &Activity, row: &WorkRow) -> anyhow::Result<Item> {
    Ok(item_of(row, replaces_of(act, &row.key)?))
}

/// A row's current limit for `source`, learned from the newest waits kept.
pub fn limits_for(
    act: &Activity,
    rules: &[Rule],
    source: &str,
) -> anyhow::Result<BTreeMap<Reason, SignedDuration>> {
    let mut out = BTreeMap::new();
    for rule in rules {
        if let Limit::Learned(floor) = rule.limit {
            let waits = act.waits(&rule.reason.name(), source, limits::SEEN)?;
            out.insert(rule.reason, limits::limit(floor, &waits));
        }
    }
    Ok(out)
}

/// What holds on one item of a piece: each row whose condition holds, with its due time.
pub struct Due {
    pub row: WorkRow,
    pub rows: Vec<(Reason, Timestamp, Timestamp)>,
}

/// Each item of a piece with the rows holding on it: reason, start and due time.
pub fn dues(act: &Activity, rules: &[Rule], rows: Vec<WorkRow>) -> anyhow::Result<Vec<Due>> {
    let mut out = Vec::new();
    for row in rows {
        let it = item(act, &row)?;
        let f = facts(act, &it, None)?;
        let learned = limits_for(act, rules, &row.source)?;
        let starts = held(rules, &it, &f);
        let due = evaluate(rules, &it, &f, |r| learned[&r]);
        let rows = starts
            .into_iter()
            .zip(due)
            .map(|((rule, start), (_, due))| (rule.reason, start, due))
            .collect();
        out.push(Due { row, rows });
    }
    Ok(out)
}

/// Works out each touched piece's anchor, settles its open stall, and sets each item's
/// `stuck_at`: the earliest due time of a row its stall does not hold, or the stall's recheck.
pub fn recompute(
    act: &Activity,
    rules: &[Rule],
    keys: &[String],
    event: &str,
    now: Timestamp,
) -> anyhow::Result<()> {
    let mut done = BTreeSet::new();
    for key in keys {
        if done.contains(key) {
            continue;
        }
        let rows = piece_of(act, key)?;
        if rows.is_empty() {
            continue;
        }
        done.extend(rows.iter().map(|r| r.key.clone()));
        let firsts: Vec<(String, Timestamp)> =
            rows.iter().map(|r| (r.key.clone(), r.first_seen)).collect();
        let anchor = ties::anchor(&firsts);
        let dues = dues(act, rules, rows)?;
        let stall = settle(act, rules, &anchor, &dues, event, now)?;
        let holds = stall.as_ref().map(|s| s.holds.clone()).unwrap_or_default();
        for d in dues {
            let held = |r: &Reason| {
                holds
                    .iter()
                    .any(|(h, k, _)| *h == r.name() && *k == d.row.key)
            };
            let recheck = stall.as_ref().and_then(|s| s.recheck_at).filter(|_| {
                d.rows
                    .iter()
                    .any(|(r, _, _)| held(r) && r.rule_in(rules).moved_by.contains(&Move::Read))
            });
            let stuck_at = d
                .rows
                .iter()
                .filter(|(r, _, _)| !held(r))
                .map(|(_, _, due)| *due)
                .chain(recheck)
                .min();
            if d.row.anchor != anchor || d.row.stuck_at != stuck_at {
                act.put_work(&WorkRow {
                    anchor: anchor.clone(),
                    stuck_at,
                    ..d.row
                })?;
            }
        }
    }
    Ok(())
}

/// A stall's top: `reason` with its row's target and action in `rules`, and `limit`.
pub fn top(rules: &[Rule], reason: Reason, limit: SignedDuration) -> Top {
    let rule = reason.rule_in(rules);
    Top {
        reason: reason.name(),
        raised_to: rule.raised_to.name().to_string(),
        action: rule.action.to_string(),
        limit,
    }
}

/// The piece's one open stall after `event`: stalls of keys now in one piece join the one at its
/// anchor, taking the higher reason; a hold stays while its row is still due on a key of the
/// piece from the start it was held at, so a move its row lists, its condition ending, or its
/// start moving (a `by` or review day moved, even to another passed day) drops it. The stall clears when no
/// hold of its top reason is left on the piece after one drops; when the top reason's holds have
/// only left the piece, it takes its highest remaining hold. A stall left with no hold a read
/// moves is not looked at again.
fn settle(
    act: &Activity,
    rules: &[Rule],
    anchor: &str,
    dues: &[Due],
    event: &str,
    now: Timestamp,
) -> anyhow::Result<Option<Stuck>> {
    let members: BTreeSet<&str> = dues.iter().map(|d| d.row.key.as_str()).collect();
    let mut open: Vec<Stuck> = act
        .open_stuck()?
        .into_iter()
        .filter(|s| members.contains(s.anchor.as_str()))
        .collect();
    if open.is_empty() {
        return Ok(None);
    }
    let at = open.iter().position(|s| s.anchor == anchor).unwrap_or(0);
    let mut keep = open.remove(at);
    let mut holds = keep.holds.clone();
    // The stall's reason and limit as they stand: the higher of the joined stalls'.
    let (mut was, mut limit) = (keep.reason.clone(), keep.limit);
    for other in open {
        if Reason::parse(&other.reason) < Reason::parse(&was) {
            (was, limit) = (other.reason.clone(), other.limit);
        }
        holds.extend(other.holds);
        act.clear_stuck(other.id, now, &format!("joined {anchor}"))?;
    }
    if keep.anchor != anchor {
        act.rekey_stuck(&keep.anchor, anchor)?;
        keep.anchor = anchor.to_string();
    }
    // A hold's row still due from the start it was held at; a moved start is a new wait.
    let due = |reason: &str, key: &str, held: Timestamp| {
        dues.iter()
            .filter(|d| d.row.key == key)
            .flat_map(|d| &d.rows)
            .find(|(r, start, due)| r.name() == reason && *start == held && *due <= now)
            .map(|(_, start, due)| due.duration_since(*start))
    };
    let mut kept: Vec<(String, String, Timestamp)> = Vec::new();
    let mut dropped = false;
    for (reason, key, start) in holds {
        let again = kept.iter().any(|(r, k, _)| *r == reason && *k == key);
        if again || !members.contains(key.as_str()) {
            continue;
        }
        if due(&reason, &key, start).is_some() {
            kept.push((reason, key, start));
        } else if reason == was {
            dropped = true;
        }
    }
    let top_left = kept.iter().any(|(r, ..)| *r == was);
    let Some(reason) = kept
        .iter()
        .filter_map(|(r, ..)| Reason::parse(r))
        .min()
        .filter(|_| top_left || !dropped)
    else {
        act.clear_stuck(keep.id, now, event)?;
        return Ok(None);
    };
    if reason.name() != was {
        limit = kept
            .iter()
            .filter(|(r, ..)| *r == reason.name())
            .find_map(|(r, k, start)| due(r, k, *start))
            .unwrap_or(limit);
    }
    if kept != keep.holds || reason.name() != keep.reason || limit != keep.limit {
        let top = top(rules, reason, limit);
        act.set_holds(keep.id, &top, &kept)?;
        keep.holds = kept;
        (keep.reason, keep.raised_to, keep.action, keep.limit) =
            (top.reason, top.raised_to, top.action, top.limit);
    }
    let read = |(r, ..): &(String, String, Timestamp)| {
        Reason::parse(r).is_some_and(|r| r.rule_in(rules).moved_by.contains(&Move::Read))
    };
    if keep.recheck_at.is_some() && !keep.holds.iter().any(read) {
        act.set_recheck(keep.id, None, 0)?;
        (keep.recheck_at, keep.rechecks) = (None, 0);
    }
    Ok(Some(keep))
}
