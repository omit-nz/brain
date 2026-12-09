//! The tick: when the earliest `stuck_at` comes, read the owners of what is due, move forward
//! what a newer read moved, and raise each piece still stuck once.

use std::collections::BTreeSet;

use brain_index::activity::{Activity, NewStuck, WorkRow};
use jiff::Timestamp;

use super::limits::CEILING;
use super::piece::{self, dues, piece_of, recompute};
use super::rules::{Move, Next, Reason, Rule, To};

/// A stall just raised, and the session its post goes to, when it goes to one.
#[derive(Debug, PartialEq)]
pub struct Raised {
    pub id: i64,
    pub to: To,
    pub owner: Option<String>,
}

/// The session a raise of `to` on `row` is posted to: its owner, when the raise goes to the owner
/// and the owner is a session.
pub fn session_for(to: To, row: &WorkRow) -> Option<String> {
    let owner = row.owner.clone().filter(|o| o.starts_with("session:"));
    match to {
        To::Owner => owner,
        To::Person => None,
        To::Next => match Next::parse(&row.next) {
            Some(Next::Owner | Next::Anyone) => owner,
            _ => None,
        },
    }
}

/// Raises what is due at `now`. `read` gives a session's last read stamp by its name.
pub fn tick(
    act: &Activity,
    rules: &[Rule],
    now: Timestamp,
    read: &dyn Fn(&str) -> Option<Timestamp>,
) -> anyhow::Result<Vec<Raised>> {
    act.transaction(|act| {
        let anchors: BTreeSet<String> = act.due_work(now)?.into_iter().map(|w| w.anchor).collect();
        let mut raised = Vec::new();
        for anchor in anchors {
            take_reads(act, &anchor, now, read)?;
            for s in act.open_stuck()?.into_iter().filter(|s| s.anchor == anchor) {
                if s.recheck_at.is_some_and(|r| r <= now) {
                    let next = s
                        .limit
                        .checked_mul(1 << (s.rechecks + 1).min(16) as i32)
                        .unwrap_or(CEILING);
                    act.set_recheck(s.id, Some(now + next.min(CEILING)), s.rechecks + 1)?;
                }
            }
            recompute(act, rules, std::slice::from_ref(&anchor), "tick", now)?;
            let Some(anchor) = piece_of(act, &anchor)?.first().map(|r| r.anchor.clone()) else {
                continue;
            };
            raised.extend(raise_or_join(act, rules, &anchor, now)?);
            recompute(act, rules, &[anchor], "tick", now)?;
        }
        Ok(raised)
    })
}

/// Records as a `Read` move each owner's stamp newer than the one held, never one after `now`.
fn take_reads(
    act: &Activity,
    anchor: &str,
    now: Timestamp,
    read: &dyn Fn(&str) -> Option<Timestamp>,
) -> anyhow::Result<()> {
    for mut row in piece_of(act, anchor)? {
        let Some(stamp) = row
            .owner
            .as_deref()
            .and_then(|o| o.strip_prefix("session:"))
            .and_then(read)
        else {
            continue;
        };
        let read_at = row
            .moves
            .iter()
            .find(|(k, _)| *k == Move::Read.name())
            .map(|m| m.1);
        if read_at.is_none_or(|r| r < stamp) && stamp <= now {
            row.moves.retain(|(k, _)| *k != Move::Read.name());
            row.moves.push((Move::Read.name(), stamp));
            act.put_work(&row)?;
        }
    }
    Ok(())
}

/// Each row due on the piece at `anchor` that its open stall does not hold joins that stall, or
/// raises a new one when there is none.
fn raise_or_join(
    act: &Activity,
    rules: &[Rule],
    anchor: &str,
    now: Timestamp,
) -> anyhow::Result<Option<Raised>> {
    let open = act.open_stuck()?.into_iter().find(|s| s.anchor == anchor);
    let held = open.as_ref().map(|s| s.holds.clone()).unwrap_or_default();
    let mut new: Vec<(Reason, WorkRow, Timestamp, Timestamp)> = Vec::new();
    for d in dues(act, rules, piece_of(act, anchor)?)? {
        for (reason, start, due) in &d.rows {
            let this =
                |(r, k, _): &(String, String, Timestamp)| *r == reason.name() && *k == d.row.key;
            if *due <= now && !held.iter().any(this) {
                new.push((*reason, d.row.clone(), *start, *due));
            }
        }
    }
    new.sort_by(|a, b| (a.0, &a.1.key).cmp(&(b.0, &b.1.key)));
    let Some((top, top_row, start, due)) = new.first().cloned() else {
        return Ok(None);
    };
    let mut holds = held;
    holds.extend(
        new.iter()
            .map(|(r, w, start, _)| (r.name(), w.key.clone(), *start)),
    );
    let reads = |r: &Reason| r.rule_in(rules).moved_by.contains(&Move::Read);
    if let Some(s) = open {
        let was = Reason::parse(&s.reason).filter(|r| *r <= top);
        let joined = match was {
            Some(r) => piece::top(rules, r, s.limit),
            None => piece::top(rules, top, due.duration_since(start)),
        };
        act.set_holds(s.id, &joined, &holds)?;
        // A joining hold a read moves is looked at again, as one raised is.
        let read = new.iter().find(|(r, ..)| reads(r));
        if let (None, Some((_, _, start, due))) = (s.recheck_at, read) {
            let limit = due.duration_since(*start).min(CEILING);
            act.set_recheck(s.id, Some(now + limit), 0)?;
        }
        return Ok(None);
    }
    let rule = top.rule_in(rules);
    let new_stall = NewStuck {
        at: now,
        anchor: anchor.to_string(),
        reason: top.name(),
        holds,
        raised_to: rule.raised_to.name().to_string(),
        action: rule.action.to_string(),
        limit: due.duration_since(start),
        waited: now.duration_since(start),
    };
    let Some(id) = act.raise(&new_stall)? else {
        return Ok(None);
    };
    if reads(&top) {
        act.set_recheck(id, Some(now + new_stall.limit.min(CEILING)), 0)?;
    }
    let owner = session_for(rule.raised_to, &top_row);
    if owner.is_some() {
        act.mark_stuck_posting(id, Some(""))?;
    }
    Ok(Some(Raised {
        id,
        to: rule.raised_to,
        owner,
    }))
}
