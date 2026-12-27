//! What a caller may do to the graph. Each verb is one write through the door, against the
//! version of the node its caller read, and can be undone as one. The words a caller gives are
//! stored trimmed.

use brain_index::records::{self, BatchId, Change, RecordState, WriteError, Writer};
use rusqlite::Transaction;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::applier::{Given, KIND, NODE_CLASSES, WorkApplier, move_to, one_line, parse, read};
use crate::store::Work;

/// What a write did. The node is the one the verb was called on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub batch: BatchId,
    pub node: String,
    /// `None` when an undo removed the node.
    pub version: Option<i64>,
    /// The held posts that nudge for a node no longer blocked, for the caller to cancel.
    pub cancel_follow_ups: Vec<String>,
    /// A post for each node a block or an undo left blocked with none held, for the caller to hold
    /// and then to record with `set_follow_up_post`.
    pub followups: Vec<Followup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followup {
    pub at_ms: i64,
    pub node: String,
    /// The node's version, which it is recorded at.
    pub version: i64,
    pub room: String,
    /// The id of the vault the room is in, '' when it was not known.
    pub vault: String,
    pub text: String,
}

/// Who has the work, on what, how done is told, and any date it was given. What is not given stays
/// as it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Claim<'a> {
    pub owner: Option<&'a str>,
    pub target: Option<&'a str>,
    pub target_date: Option<i64>,
    pub done_check: Option<&'a str>,
}

/// Changes to a queued node. Omitted fields keep their values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refresh<'a> {
    pub title: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub done_check: Option<&'a str>,
    pub due: Option<i64>,
}

/// What a node is blocked on: `by` is the blocking node's id for `owner_decision`,
/// `external_wait` and `dependency`, else a reason.
#[derive(Debug, Clone, Copy)]
pub struct Blocker<'a> {
    pub class: &'a str,
    pub by: &'a str,
}

/// When to ask again, and the room to ask in.
#[derive(Debug, Clone, Copy)]
pub struct FollowUp<'a> {
    pub at_ms: i64,
    pub room: &'a str,
}

fn checked_title(title: &str) -> Result<&str, WriteError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(WriteError::Refused("a node has a title".into()));
    }
    Ok(title)
}

pub fn add(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    title: &str,
    tier: Option<&str>,
    due: Option<i64>,
    claim: Claim,
) -> Result<Outcome, WriteError> {
    let title = checked_title(title)?;
    let mut node = json!({
        "title": title,
        "tier": tier.unwrap_or("brief"),
        "due": due,
        "owner": "",
        "target": "",
        "target_date": null,
        "done_check": "",
        "created_at": now_ms,
        "edges": [],
    });
    move_to(&mut node, "queued");
    claim.put(&mut node);
    let id = Uuid::now_v7().to_string();
    write(work, writer, "add", now_ms, Given::default(), |_| {
        Ok(vec![change("add", &id, None, &node)])
    })
}

/// Updates a queued node in place, without recording a state change.
pub fn refresh(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    fields: Refresh,
) -> Result<Outcome, WriteError> {
    if fields == Refresh::default() {
        return Err(WriteError::Refused(
            "give a title, owner, done check or due date".into(),
        ));
    }
    let title = fields.title.map(checked_title).transpose()?;
    set(
        work,
        writer,
        now_ms,
        "refresh",
        id,
        expect_version,
        |node| {
            if let Some(title) = title {
                node["title"] = title.into();
            }
            if let Some(due) = fields.due {
                node["due"] = due.into();
            }
            Claim {
                owner: fields.owner,
                done_check: fields.done_check,
                ..Claim::default()
            }
            .put(node);
        },
    )
}

/// Claims a queued node, which says in `waits_for` what it waits for.
pub fn lock(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    claim: Claim,
    waits_for: &str,
) -> Result<Outcome, WriteError> {
    set(work, writer, now_ms, "lock", id, expect_version, |node| {
        move_to(node, "locked");
        claim.put(node);
        node["waits_on_text"] = waits_for.trim().into();
    })
}

/// Gives a locked node back. It stays its owner's, with its target, done check and any date.
pub fn release(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    set(
        work,
        writer,
        now_ms,
        "release",
        id,
        expect_version,
        |node| move_to(node, "queued"),
    )
}

/// Locks a queued node on the way, so every node that ran has a `locked` move.
pub fn start(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    claim: Claim,
) -> Result<Outcome, WriteError> {
    write(work, writer, "start", now_ms, Given::default(), |tx| {
        let (_, before) = node(tx, id)?;
        let mut claimed = before.clone();
        claim.put(&mut claimed);
        let mut active = claimed.clone();
        move_to(&mut active, "active");
        if before["state"] != "queued" {
            return Ok(vec![change(
                "start",
                id,
                Some((expect_version, &before)),
                &active,
            )]);
        }
        move_to(&mut claimed, "locked");
        Ok(vec![
            change("start", id, Some((expect_version, &before)), &claimed),
            change("start", id, Some((expect_version + 1, &claimed)), &active),
        ])
    })
}

/// Blocks an active node. A blocking node is written too, so a `done` of it made from before
/// this is stale.
pub fn block(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    on: Blocker,
    follow_up: FollowUp,
) -> Result<Outcome, WriteError> {
    if follow_up.at_ms <= now_ms {
        return Err(WriteError::Refused(
            "a follow-up is set for a time still to come".into(),
        ));
    }
    let follow_up = FollowUp {
        room: follow_up.room.trim(),
        ..follow_up
    };
    if follow_up.room.is_empty() {
        return Err(WriteError::Refused(
            "a follow-up is posted in a room".into(),
        ));
    }
    let on = Blocker {
        by: on.by.trim(),
        ..on
    };
    let by_node = NODE_CLASSES.contains(&on.class);
    let vault = work.vault.clone();
    let given = Given {
        other: by_node.then(|| on.by.to_string()),
        ..Given::default()
    };
    let mut outcome = write(work, writer, "block", now_ms, given, |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        move_to(&mut after, "blocked");
        after["blocker_class"] = on.class.into();
        after["blocker_ref"] = on.by.into();
        after["follow_up_at"] = follow_up.at_ms.into();
        after["follow_up_room"] = follow_up.room.into();
        after["follow_up_vault"] = vault.as_str().into();
        let mut changes = Vec::new();
        if by_node && let Some((version, blocker)) = found(tx, on.by)? {
            let mut blocking = blocker.clone();
            let kept = before["edges"].as_array().is_some_and(|edges| {
                edges
                    .iter()
                    .any(|e| e["from"] == on.by && e["kind"] == "blocks")
            });
            if !kept {
                join(on.by, "blocks", id, [&mut after, &mut blocking]);
            }
            changes.push(change("block", on.by, Some((version, &blocker)), &blocking));
        }
        changes.insert(
            0,
            change("block", id, Some((expect_version, &before)), &after),
        );
        Ok(changes)
    })?;
    outcome.followups = unasked(work, &[id.to_string()])?;
    Ok(outcome)
}

/// Sets a blocked node going again. The `blocks` edge from its blocker goes, however it was made,
/// or a blocker worked around would keep the node from being done.
pub fn unblock(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    write(work, writer, "unblock", now_ms, Given::default(), |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        move_to(&mut after, "active");
        let mut changes = Vec::new();
        let by = before["blocker_ref"].as_str().unwrap_or_default();
        if on_a_node(&before)
            && let Some((version, blocker)) = found(tx, by)?
        {
            let mut freed = blocker.clone();
            for end in [&mut after, &mut freed] {
                if let Some(edges) = end["edges"].as_array_mut() {
                    edges.retain(|e| e["from"] != by || e["to"] != id || e["kind"] != "blocks");
                }
            }
            changes.push(change("unblock", by, Some((version, &blocker)), &freed));
        }
        changes.insert(
            0,
            change("unblock", id, Some((expect_version, &before)), &after),
        );
        Ok(changes)
    })
}

/// `work await`: lets a post by `author` in `room`, made after now and holding the node's
/// `answer_line`, close the node.
pub fn wait_for(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    room: &str,
    author: &str,
) -> Result<Outcome, WriteError> {
    let (room, author) = (room.trim(), author.trim());
    if room.is_empty() || author.is_empty() {
        return Err(WriteError::Refused(
            "a node waits on a room and an author".into(),
        ));
    }
    set(work, writer, now_ms, "await", id, expect_version, |node| {
        node["waits_on"] = json!({"room": room, "author": author, "since": now_ms / 1000});
    })
}

/// The one spelling of the line that answers a node.
pub fn answer_line(id: &str) -> String {
    format!("answered work:{id}")
}

/// Closes a node, and sets each node blocked on it going again, with a wake owed to its owner
/// (`wakes`). `evidence` is what closed it: `room:<post id>`, `adapter:<name>:<ref>` or
/// `hand:<session id>`.
pub fn done(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    evidence: &str,
) -> Result<Outcome, WriteError> {
    let said = |s: &str| !s.trim().is_empty();
    let whole = match evidence.split_once(':') {
        Some(("room" | "hand", what)) => said(what),
        Some(("adapter", what)) => what
            .split_once(':')
            .is_some_and(|(name, by)| said(name) && said(by)),
        _ => false,
    };
    if !whole {
        // Not repeated: it is refused before anything asks whether it holds a listed name.
        return Err(WriteError::Refused(
            "evidence is room:<post id>, adapter:<name>:<ref> or hand:<session id>".into(),
        ));
    }
    let given = Given {
        evidence: evidence.to_string(),
        ..Given::default()
    };
    write(work, writer, "done", now_ms, given, |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        move_to(&mut after, "done");
        let mut changes = vec![change("done", id, Some((expect_version, &before)), &after)];
        let blocked = tx
            .prepare(
                "SELECT id FROM work_nodes WHERE state = 'blocked' AND blocker_ref = ?1 ORDER BY id",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        for waiting in blocked {
            let (version, before) = node(tx, &waiting)?;
            if on_a_node(&before) {
                let mut after = before.clone();
                move_to(&mut after, "active");
                changes.push(change("done", &waiting, Some((version, &before)), &after));
            }
        }
        Ok(changes)
    })
}

/// Gives a node up. What was blocked on it stays blocked, since no answer is coming.
pub fn drop_node(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    set(work, writer, now_ms, "drop", id, expect_version, |node| {
        move_to(node, "dropped")
    })
}

/// Joins `id` to `to`: it `serves` that node, or `blocks` it.
pub fn link(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    kind: &str,
    to: &str,
) -> Result<Outcome, WriteError> {
    let given = Given {
        other: Some(to.to_string()),
        ..Given::default()
    };
    write(work, writer, "link", now_ms, given, |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        let far = found(tx, to)?;
        let mut far_after = far.as_ref().map_or(Value::Null, |(_, node)| node.clone());
        if far.is_some() {
            join(id, kind, to, [&mut after, &mut far_after]);
        }
        let mut changes = vec![change("link", id, Some((expect_version, &before)), &after)];
        if let Some((version, before)) = far {
            changes.push(change("link", to, Some((version, &before)), &far_after));
        }
        Ok(changes)
    })
}

/// The post each of `ids` that is blocked with none held asks again with, in order and each once.
fn unasked(work: &Work, ids: &[String]) -> Result<Vec<Followup>, WriteError> {
    let mut asked = Vec::new();
    for (at, id) in ids.iter().enumerate() {
        let none_held = "SELECT 1 FROM work_nodes
                          WHERE id = ?1 AND state = 'blocked' AND follow_up_post = ''";
        if ids[..at].contains(id) || !work.conn.prepare(none_held)?.exists([id])? {
            continue;
        }
        let Some(RecordState { version, body }) = read(&work.conn, id)? else {
            continue;
        };
        let node = parse(&body)?;
        let word = |key: &str| node[key].as_str().unwrap_or_default();
        let named = if on_a_node(&node) { "work:" } else { "" };
        asked.push(Followup {
            at_ms: node["follow_up_at"].as_i64().unwrap_or_default(),
            node: id.clone(),
            version,
            room: word("follow_up_room").to_string(),
            vault: word("follow_up_vault").to_string(),
            text: one_line(&format!(
                "For {}: ask again about work:{id}, blocked on {} {named}{}.",
                word("owner"),
                word("blocker_class"),
                word("blocker_ref"),
            )),
        });
    }
    Ok(asked)
}

/// Takes a batch back, by the door's rule of who may. The node is the one its verb was called on.
pub fn undo(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    batch: &BatchId,
) -> Result<Outcome, WriteError> {
    let Work { conn, names, .. } = work;
    let mut applier = WorkApplier::new(&**names, now_ms, Given::default());
    let undone = records::undo(conn, &mut applier, now_ms, batch, writer)?;
    // The first change of a batch is taken back last.
    let first = applier.left.last().map(|(node, _)| node.clone());
    // Only what this undo blocked again: a post cancelled on a node it merely wrote stays cancelled.
    let blocked = std::mem::take(&mut applier.blocked);
    let mut outcome = outcome(undone, applier, first)?;
    outcome.followups = unasked(work, &blocked)?;
    Ok(outcome)
}

impl Claim<'_> {
    fn put(&self, node: &mut Value) {
        if let Some(owner) = self.owner {
            node["owner"] = owner.trim().into();
        }
        if let Some(target) = self.target {
            node["target"] = target.trim().into();
        }
        if let Some(date) = self.target_date {
            node["target_date"] = date.into();
        }
        if let Some(check) = self.done_check {
            node["done_check"] = check.trim().into();
        }
    }
}

fn write(
    work: &mut Work,
    writer: Writer,
    verb: &str,
    now_ms: i64,
    given: Given,
    changes: impl FnOnce(&Transaction) -> Result<Vec<Change>, WriteError>,
) -> Result<Outcome, WriteError> {
    let Work { conn, names, .. } = work;
    let mut applier = WorkApplier::new(&**names, now_ms, given);
    let batch = records::write(conn, &mut applier, now_ms, writer, verb, changes)?;
    let first = applier.left.first().map(|(node, _)| node.clone());
    outcome(batch, applier, first)
}

/// A write of one change, `edit`, to one node.
fn set(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    verb: &str,
    id: &str,
    expect_version: i64,
    edit: impl FnOnce(&mut Value),
) -> Result<Outcome, WriteError> {
    write(work, writer, verb, now_ms, Given::default(), |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        edit(&mut after);
        Ok(vec![change(
            verb,
            id,
            Some((expect_version, &before)),
            &after,
        )])
    })
}

fn outcome(
    batch: BatchId,
    applier: WorkApplier,
    node: Option<String>,
) -> Result<Outcome, WriteError> {
    let node = node.ok_or_else(|| WriteError::Refused("nothing was written".into()))?;
    let version = applier
        .left
        .iter()
        .rfind(|(left, _)| *left == node)
        .and_then(|(_, version)| *version);
    Ok(Outcome {
        batch,
        node,
        version,
        cancel_follow_ups: applier.cancel_follow_ups,
        followups: Vec::new(),
    })
}

fn found(tx: &Transaction, id: &str) -> Result<Option<(i64, Value)>, WriteError> {
    match read(tx, id)? {
        Some(RecordState { version, body }) => Ok(Some((version, parse(&body)?))),
        None => Ok(None),
    }
}

/// A node that must be there. One that is not is stale, as the door says of it.
fn node(tx: &Transaction, id: &str) -> Result<(i64, Value), WriteError> {
    found(tx, id)?.ok_or_else(|| WriteError::Stale {
        record_kind: KIND.into(),
        record: id.to_string(),
        current: None,
    })
}

/// Whether `node` is blocked on another. A reason may spell a node's id.
fn on_a_node(node: &Value) -> bool {
    NODE_CLASSES.iter().any(|c| node["blocker_class"] == *c)
}

/// Adds one new edge to both its ends.
fn join(from: &str, kind: &str, to: &str, ends: [&mut Value; 2]) {
    let edge = json!({"id": Uuid::now_v7().to_string(), "from": from, "to": to, "kind": kind});
    for end in ends {
        if let Some(edges) = end["edges"].as_array_mut() {
            edges.push(edge.clone());
        }
    }
}

/// `from` is the node and its version before the change, none for a new one.
fn change(verb: &str, id: &str, from: Option<(i64, &Value)>, after: &Value) -> Change {
    Change {
        record_kind: KIND.into(),
        record: id.into(),
        verb: verb.into(),
        expect_version: from.map(|(version, _)| version),
        before: from.map(|(_, before)| before.to_string()),
        after: Some(after.to_string()),
    }
}
