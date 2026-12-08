//! The tick: when the earliest `stuck_at` comes, read the owners of what is due, move forward
//! what a newer read moved, and raise each piece still stuck once.

use std::collections::BTreeSet;

use brain_index::activity::{Activity, NewStuck, WorkRow};
use jiff::Timestamp;

use super::limits::CEILING;
use super::piece::{dues, piece_of, recompute};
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
fn session_for(to: To, row: &WorkRow) -> Option<String> {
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
            for mut row in piece_of(act, &anchor)? {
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
            let rows = piece_of(act, &anchor)?;
            let Some(anchor) = rows.first().map(|r| r.anchor.clone()) else {
                continue;
            };
            let open = act.open_stuck()?.into_iter().find(|s| s.anchor == anchor);
            let held = open.as_ref().map(|s| s.holds.clone()).unwrap_or_default();
            let mut new: Vec<(Reason, WorkRow, Timestamp, Timestamp)> = Vec::new();
            for d in dues(act, rules, rows)? {
                for (reason, start, due) in &d.rows {
                    if *due <= now && !held.contains(&(reason.name(), d.row.key.clone())) {
                        new.push((*reason, d.row.clone(), *start, *due));
                    }
                }
            }
            new.sort_by(|a, b| (a.0, &a.1.key).cmp(&(b.0, &b.1.key)));
            let Some((top, top_row, start, due)) = new.first().cloned() else {
                continue;
            };
            let mut holds = held;
            holds.extend(new.iter().map(|(r, w, _, _)| (r.name(), w.key.clone())));
            match open {
                Some(s) => {
                    let reason = Reason::parse(&s.reason).map_or(top, |r| r.min(top));
                    act.set_holds(s.id, &reason.name(), &holds)?;
                    // A joining hold a read moves is looked at again, as one raised is.
                    let read = new
                        .iter()
                        .find(|(r, ..)| r.rule().moved_by.contains(&Move::Read));
                    if let (None, Some((_, _, start, due))) = (s.recheck_at, read) {
                        let limit = due.duration_since(*start).min(CEILING);
                        act.set_recheck(s.id, Some(now + limit), 0)?;
                    }
                }
                None => {
                    let rule = top.rule();
                    let new_stall = NewStuck {
                        at: now,
                        anchor: anchor.clone(),
                        reason: top.name(),
                        holds,
                        raised_to: rule.raised_to.name().to_string(),
                        action: rule.action.to_string(),
                        limit: due.duration_since(start),
                        waited: now.duration_since(start),
                    };
                    if let Some(id) = act.raise(&new_stall)? {
                        if rule.moved_by.contains(&Move::Read) {
                            act.set_recheck(id, Some(now + new_stall.limit.min(CEILING)), 0)?;
                        }
                        let owner = session_for(rule.raised_to, &top_row);
                        if owner.is_some() {
                            act.mark_stuck_posting(id, Some(""))?;
                        }
                        raised.push(Raised {
                            id,
                            to: rule.raised_to,
                            owner,
                        });
                    }
                }
            }
            recompute(act, rules, &[anchor], "tick", now)?;
        }
        Ok(raised)
    })
}
