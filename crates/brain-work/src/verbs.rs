//! What a caller may do to the graph. Each verb is one write through the door, against the
//! version of the node its caller read, and can be undone as one. The words a caller gives are
//! stored trimmed.

use brain_index::records::{self, BatchId, Change, RecordState, WriteError, Writer};
use rusqlite::{Connection, Transaction};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::applier::{KIND, NODE_CLASSES, WorkApplier, move_to, parse, read};

/// What a write did. The node is the one the verb was called on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub batch: BatchId,
    pub node: String,
    /// `None` when an undo removed the node.
    pub version: Option<i64>,
    /// The held posts that nudge for a node no longer blocked, for the caller to cancel.
    pub cancel_follow_ups: Vec<String>,
    /// The post a block asks its caller to hold, and then to record with `set_follow_up_post`.
    pub followup: Option<Followup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followup {
    pub at_ms: i64,
    pub node: String,
    pub room: String,
    pub text: String,
}

/// Who has the work, on what, by when, and how done is told. What is not given stays as it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Claim<'a> {
    pub owner: Option<&'a str>,
    pub target: Option<&'a str>,
    pub target_date: Option<i64>,
    pub done_check: Option<&'a str>,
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

/// A node to add.
#[derive(Debug, Clone, Copy, Default)]
pub struct New<'a> {
    pub title: &'a str,
    pub tier: Option<&'a str>,
    pub due: Option<i64>,
    pub closes_on: Option<ClosesOn<'a>>,
    pub claim: Claim<'a>,
}

/// What brain asks to know that a node is done: the program a person named for `kind`, about
/// `reference`. A node has it from the start or never, so no change and no undo takes it off.
#[derive(Debug, Clone, Copy)]
pub struct ClosesOn<'a> {
    pub kind: &'a str,
    pub reference: &'a str,
}

pub fn add(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    new: New,
) -> Result<Outcome, WriteError> {
    let title = new.title.trim();
    if title.is_empty() {
        return Err(WriteError::Refused("a node has a title".into()));
    }
    let (kind, reference) = match new.closes_on {
        Some(on) => on.checked()?,
        None => ("", ""),
    };
    let mut node = json!({
        "title": title,
        "tier": new.tier.unwrap_or("brief"),
        "due": new.due,
        "owner": "",
        "target": "",
        "target_date": null,
        "done_check": "",
        "created_at": now_ms,
        "adapter_kind": kind,
        "adapter_ref": reference,
        "edges": [],
    });
    move_to(&mut node, "queued");
    new.claim.put(&mut node);
    let id = Uuid::now_v7().to_string();
    write(conn, writer, "add", at(now_ms), |_| {
        Ok(vec![change("add", &id, None, &node)])
    })
}

pub fn lock(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    claim: Claim,
) -> Result<Outcome, WriteError> {
    set(conn, writer, now_ms, "lock", id, expect_version, |node| {
        move_to(node, "locked");
        claim.put(node);
    })
}

/// Gives a locked node back. It stays its owner's, with its target, date and done check.
pub fn release(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    set(
        conn,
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
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    claim: Claim,
) -> Result<Outcome, WriteError> {
    write(conn, writer, "start", at(now_ms), |tx| {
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
    conn: &mut Connection,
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
    let applier = WorkApplier {
        other: by_node.then(|| on.by.to_string()),
        ..at(now_ms)
    };
    let mut text = String::new();
    let mut outcome = write(conn, writer, "block", applier, |tx| {
        let (_, before) = node(tx, id)?;
        let mut after = before.clone();
        move_to(&mut after, "blocked");
        after["blocker_class"] = on.class.into();
        after["blocker_ref"] = on.by.into();
        after["follow_up_at"] = follow_up.at_ms.into();
        let named = if by_node { "work:" } else { "" };
        text = format!(
            "For {}: ask again about work:{id}, blocked on {} {named}{}.",
            before["owner"].as_str().unwrap_or_default(),
            on.class,
            on.by,
        );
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
    outcome.followup = Some(Followup {
        at_ms: follow_up.at_ms,
        node: id.to_string(),
        room: follow_up.room.to_string(),
        text,
    });
    Ok(outcome)
}

/// Sets a blocked node going again. The `blocks` edge from its blocker goes, however it was made,
/// or a blocker worked around would keep the node from being done.
pub fn unblock(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    write(conn, writer, "unblock", at(now_ms), |tx| {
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
    conn: &mut Connection,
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
    set(conn, writer, now_ms, "await", id, expect_version, |node| {
        node["waits_on"] = json!({"room": room, "author": author, "since": now_ms / 1000});
    })
}

/// The one spelling of the line that answers a node.
pub fn answer_line(id: &str) -> String {
    format!("answered work:{id}")
}

/// Closes a node, and sets each node blocked on it going again. `evidence` is what closed it:
/// `room:<post id>`, `adapter:<name>:<ref>` or `hand:<session id>`.
pub fn done(
    conn: &mut Connection,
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
        return Err(WriteError::Refused(format!(
            "evidence is room:<post id>, adapter:<name>:<ref> or hand:<session id>, not {evidence:?}"
        )));
    }
    finish(
        conn,
        writer,
        now_ms,
        id,
        expect_version,
        evidence.into(),
        false,
    )
}

/// `done`, with evidence already whole. `asked` when it is what the node's program just said.
pub(crate) fn finish(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    evidence: String,
    asked: bool,
) -> Result<Outcome, WriteError> {
    let applier = WorkApplier {
        evidence,
        asked,
        ..at(now_ms)
    };
    write(conn, writer, "done", applier, |tx| {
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
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
) -> Result<Outcome, WriteError> {
    give_up(conn, writer, now_ms, id, expect_version, String::new())
}

/// `drop_node`, with what says the node will never be done.
pub(crate) fn give_up(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    evidence: String,
) -> Result<Outcome, WriteError> {
    let applier = WorkApplier {
        evidence,
        ..at(now_ms)
    };
    set_by(conn, writer, applier, "drop", id, expect_version, |node| {
        move_to(node, "dropped")
    })
}

/// Joins `id` to `to`: it `serves` that node, or `blocks` it.
pub fn link(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    kind: &str,
    to: &str,
) -> Result<Outcome, WriteError> {
    let applier = WorkApplier {
        other: Some(to.to_string()),
        ..at(now_ms)
    };
    write(conn, writer, "link", applier, |tx| {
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

/// Takes a batch back, by the door's rule of who may. The node is the one its verb was called on.
pub fn undo(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    batch: &BatchId,
) -> Result<Outcome, WriteError> {
    let mut applier = at(now_ms);
    let undone = records::undo(conn, &mut applier, now_ms, batch, writer)?;
    // The first change of a batch is taken back last.
    let first = applier.left.last().map(|(node, _)| node.clone());
    outcome(undone, applier, first)
}

impl<'a> ClosesOn<'a> {
    /// The two, trimmed. The reference is an argument of a program, so it is one line and never
    /// reads as an option.
    fn checked(&self) -> Result<(&'a str, &'a str), WriteError> {
        let (kind, reference) = (self.kind.trim(), self.reference.trim());
        let bad = |c: char| c == ':' || c.is_whitespace() || c.is_control();
        let why = if kind.is_empty() || kind.contains(bad) {
            "a kind is one word with no colon"
        } else if reference.is_empty() || reference.starts_with('-') {
            "a reference is not empty and does not start with -"
        } else if reference.contains(char::is_control) {
            "a reference is one line"
        } else {
            return Ok((kind, reference));
        };
        Err(WriteError::Refused(why.into()))
    }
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

fn at(now_ms: i64) -> WorkApplier {
    WorkApplier {
        now_ms,
        ..WorkApplier::default()
    }
}

fn write(
    conn: &mut Connection,
    writer: Writer,
    verb: &str,
    mut applier: WorkApplier,
    changes: impl FnOnce(&Transaction) -> Result<Vec<Change>, WriteError>,
) -> Result<Outcome, WriteError> {
    let now_ms = applier.now_ms;
    let batch = records::write(conn, &mut applier, now_ms, writer, verb, changes)?;
    let first = applier.left.first().map(|(node, _)| node.clone());
    outcome(batch, applier, first)
}

/// A write of one change, `edit`, to one node.
fn set(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    verb: &str,
    id: &str,
    expect_version: i64,
    edit: impl FnOnce(&mut Value),
) -> Result<Outcome, WriteError> {
    set_by(conn, writer, at(now_ms), verb, id, expect_version, edit)
}

fn set_by(
    conn: &mut Connection,
    writer: Writer,
    applier: WorkApplier,
    verb: &str,
    id: &str,
    expect_version: i64,
    edit: impl FnOnce(&mut Value),
) -> Result<Outcome, WriteError> {
    write(conn, writer, verb, applier, |tx| {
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
        followup: None,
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
