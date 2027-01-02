//! The only code that writes the `work_*` tables: what the write door asks to have each change of
//! a node made, and what it may not leave behind.

use brain_index::records::{Applier, Batch, BatchId, Change, RecordState, WriteError};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Transaction, params};
use serde_json::Value;
use uuid::Uuid;

use crate::store::{Names, Work};
use crate::wakes;

/// The `record_kind` of a node.
pub(crate) const KIND: &str = "work";

/// The blocker classes that name a node. The others give a reason.
pub(crate) const NODE_CLASSES: [&str; 3] = ["owner_decision", "external_wait", "dependency"];

/// What a verb was given beside the words it sets on a node.
#[derive(Default)]
pub(crate) struct Given {
    /// The far end of the edge a `link` or a `block` names.
    pub other: Option<String>,
    /// What closed the node a `done` was called on.
    pub evidence: String,
}

/// Holds one write: a verb makes a new one each time.
pub(crate) struct WorkApplier<'a> {
    names: &'a dyn Names,
    now_ms: i64,
    given: Given,
    /// Each node written and the version it was left at, none if it was removed, in write order.
    pub left: Vec<(String, Option<i64>)>,
    /// The held post of each node taken out of `blocked`.
    pub cancel_follow_ups: Vec<String>,
    /// Each node taken into `blocked`.
    pub blocked: Vec<String>,
}

/// A node with the edges and the wait that hang off it, as the log keeps it. What an adapter
/// stores on a node is not in it, and neither is the held post, which is no change to a node.
pub(crate) fn read(conn: &Connection, id: &str) -> rusqlite::Result<Option<RecordState>> {
    conn.query_row(
        "SELECT n.version, json_object(
                    'title', n.title, 'tier', n.tier, 'state', n.state, 'owner', n.owner,
                    'target', n.target, 'target_date', n.target_date, 'due', n.due,
                    'done_check', n.done_check, 'waits_on_text', n.waits_on,
                    'blocker_class', n.blocker_class,
                    'blocker_ref', n.blocker_ref, 'follow_up_at', n.follow_up_at,
                    'follow_up_room', n.follow_up_room, 'follow_up_vault', n.follow_up_vault,
                    'created_at', n.created_at,
                    'waits_on', json((SELECT json_object('room', c.room, 'author', c.author,
                                                         'since', c.since)
                                        FROM work_clears c WHERE c.node = n.id)),
                    'edges', json((SELECT json_group_array(
                                              json_object('id', e.id, 'from', e.from_node,
                                                          'to', e.to_node, 'kind', e.kind)
                                              ORDER BY e.id)
                                     FROM work_edges e
                                    WHERE e.from_node = n.id OR e.to_node = n.id)))
           FROM work_nodes n WHERE n.id = ?1",
        [id],
        |r| {
            Ok(RecordState {
                version: r.get(0)?,
                body: r.get(1)?,
            })
        },
    )
    .optional()
}

pub(crate) fn parse(body: &str) -> Result<Value, WriteError> {
    serde_json::from_str(body).map_err(|err| WriteError::Failed(err.into()))
}

/// Puts `node` in `state`, with nothing on it that only another state may hold.
pub(crate) fn move_to(node: &mut Value, state: &str) {
    node["state"] = state.into();
    if state != "blocked" {
        node["blocker_class"] = Value::Null;
        node["blocker_ref"] = "".into();
        node["follow_up_at"] = Value::Null;
        node["follow_up_room"] = "".into();
        node["follow_up_vault"] = "".into();
    }
    if state != "locked" {
        node["waits_on_text"] = "".into();
    }
    // An answer can close a node from these two alone.
    if state != "locked" && state != "active" {
        node["waits_on"] = Value::Null;
    }
}

/// The edges of `node` that `than` does not have.
fn edges_beyond<'a>(node: &'a Value, than: &'a Value) -> impl Iterator<Item = &'a Value> {
    let of = |v: &'a Value| v["edges"].as_array().into_iter().flatten();
    of(node).filter(move |edge| of(than).all(|e| e["id"] != edge["id"]))
}

/// A constraint of the tables, said as `why`.
fn refused(err: rusqlite::Error, why: impl FnOnce() -> String) -> WriteError {
    match err.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => WriteError::Refused(why()),
        _ => err.into(),
    }
}

/// Whether `wait` is something to read: it has a letter or a digit, and no control character but
/// those that space text out, so it holds no terminal codes and no reply prints it as nothing.
fn says_a_wait(wait: &str) -> bool {
    wait.chars().any(char::is_alphanumeric)
        && !wait.chars().any(|c| c.is_control() && !c.is_whitespace())
}

/// `text` of a node on one line, for a post: a node written before these had to be one line may
/// hold more.
pub(crate) fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

/// What the tables ask of `node` that it does not have.
fn lacks(id: &str, node: &Value) -> String {
    match node["state"].as_str().unwrap_or_default() {
        "queued" => "a tier is direct, brief or full".into(),
        "blocked" => "a node is blocked on a class of owner_decision, external_wait, dependency, \
                      missing_ruling, tooling_ci or tooling_access, with the node or reason it \
                      waits on"
            .into(),
        state => {
            format!("{id} is {state} only with an owner, a target and a done check")
        }
    }
}

impl<'a> WorkApplier<'a> {
    pub fn new(names: &'a dyn Names, now_ms: i64, given: Given) -> WorkApplier<'a> {
        WorkApplier {
            names,
            now_ms,
            given,
            left: Vec::new(),
            cancel_follow_ups: Vec::new(),
            blocked: Vec::new(),
        }
    }

    /// Refuses a listed name in the words this write sets on a node, or was given beside it. Words
    /// it leaves as they were are not asked: a name listed after they were written must not keep a
    /// node from being finished or dropped.
    fn refuse_names(&self, before: &Value, after: &Value) -> Result<(), WriteError> {
        let on_node = [
            "title",
            "owner",
            "target",
            "done_check",
            "blocker_ref",
            "follow_up_room",
            "waits_on_text",
        ]
        .map(|k| (&before[k], &after[k]));
        let waits_on = ["room", "author"].map(|k| (&before["waits_on"][k], &after["waits_on"][k]));
        let said: Vec<&str> = (on_node.into_iter().chain(waits_on))
            .filter(|(was, is)| was != is)
            .filter_map(|(_, is)| is.as_str())
            .chain([
                self.given.evidence.as_str(),
                // One that is no node is repeated in the refusal for that.
                self.given.other.as_deref().unwrap_or_default(),
            ])
            .collect();
        self.names
            .refuse(&said)
            .map_err(|why| WriteError::Refused(format!("{why:#}")))
    }

    /// Refuses the verb on the node it was called on, `node` before the change and `after` it.
    fn may(
        &self,
        tx: &Transaction,
        change: &Change,
        node: &Value,
        after: &Value,
    ) -> Result<(), WriteError> {
        let id = &change.record;
        let from: &[&str] = match change.verb.as_str() {
            "lock" => &["queued"],
            "release" => &["locked"],
            "start" => &["queued", "locked"],
            "block" => &["active"],
            "unblock" => &["blocked"],
            "done" | "await" => &["locked", "active"],
            "drop" | "link" => &["queued", "locked", "active", "blocked"],
            _ => return Ok(()),
        };
        let state = node["state"].as_str().unwrap_or_default();
        if !from.contains(&state) {
            return Err(WriteError::Refused(format!(
                "{id} is {state}, and {} takes a node that is {}",
                change.verb,
                from.join(" or ")
            )));
        }
        // Asked here and not of the table, which holds nodes locked before a wait was.
        if change.verb == "lock" && !after["waits_on_text"].as_str().is_some_and(says_a_wait) {
            return Err(WriteError::Refused(format!(
                "name what {id} waits for, in plain text, to lock it"
            )));
        }
        if let Some(other) = &self.given.other {
            let why = match read(tx, other)? {
                _ if other == id => format!("{id} cannot wait on itself or be part of itself"),
                None => format!("there is no node {other}"),
                Some(found) => match parse(&found.body)?["state"].as_str() {
                    Some(closed @ ("done" | "dropped")) => format!("{other} is {closed}"),
                    _ => return Ok(()),
                },
            };
            return Err(WriteError::Refused(why));
        }
        if change.verb == "await" && !node["waits_on"].is_null() {
            return Err(WriteError::Refused(format!(
                "{id} already waits for an answer"
            )));
        }
        if change.verb == "start" {
            let open = tx
                .prepare(
                    "WITH RECURSIVE ahead(node) AS (
                         SELECT from_node FROM work_edges WHERE to_node = ?1 AND kind = 'blocks'
                         UNION
                         SELECT e.from_node FROM ahead a
                           JOIN work_edges e ON e.to_node = a.node AND e.kind = 'blocks')
                     SELECT n.id FROM ahead a JOIN work_nodes n ON n.id = a.node
                      WHERE n.state NOT IN ('done', 'dropped') ORDER BY n.id",
                )?
                .query_map([id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            if !open.is_empty() {
                return Err(WriteError::Refused(format!(
                    "{id} cannot start before these are finished: {}",
                    open.join(", ")
                )));
            }
        }
        Ok(())
    }
}

impl Applier for WorkApplier<'_> {
    fn handles(&self, record_kind: &str) -> bool {
        record_kind == KIND
    }

    fn current(
        &self,
        tx: &Transaction,
        _record_kind: &str,
        record: &str,
    ) -> Result<Option<RecordState>, WriteError> {
        Ok(read(tx, record)?)
    }

    fn apply(
        &mut self,
        tx: &Transaction,
        batch: &Batch,
        change: &Change,
    ) -> Result<(), WriteError> {
        let id = &change.record;
        let held = |body: &Option<String>| body.as_deref().map_or(Ok(Value::Null), parse);
        let (before, after) = (held(&change.before)?, held(&change.after)?);
        self.refuse_names(&before, &after)?;
        // Both are in the posts about the node, which they must not add a line to.
        for word in ["owner", "blocker_ref"] {
            let said = after[word].as_str().unwrap_or_default();
            if after[word] != before[word] && said.contains(char::is_control) {
                return Err(WriteError::Refused(
                    "an owner, and what a node is blocked on, is one line with no control \
                     characters"
                        .into(),
                ));
            }
        }
        if batch.undoes.is_none() && self.left.is_empty() {
            self.may(tx, change, &before, &after)?;
        }
        if before["state"] == "blocked" && after["state"] != "blocked" {
            let post: String = tx.query_row(
                "SELECT follow_up_post FROM work_nodes WHERE id = ?1",
                [id],
                |r| r.get(0),
            )?;
            if !post.is_empty() {
                self.cancel_follow_ups.push(post);
            }
        }
        if before["state"] != "blocked" && after["state"] == "blocked" {
            self.blocked.push(id.clone());
        }

        // What hangs off the node goes before the node can.
        if after["waits_on"].is_null() {
            tx.execute("DELETE FROM work_clears WHERE node = ?1", [id])?;
        }
        for edge in edges_beyond(&before, &after) {
            tx.execute(
                "DELETE FROM work_edges WHERE id = ?1",
                [edge["id"].as_str()],
            )?;
        }
        if change.after.is_none() {
            tx.execute("DELETE FROM work_late WHERE node = ?1", [id])?;
        }
        if let Some(BatchId(undone)) = &batch.undoes {
            tx.execute(
                "DELETE FROM work_wakes WHERE node = ?1 AND batch = ?2",
                [id, undone],
            )?;
            tx.execute(
                "DELETE FROM work_moves WHERE node = ?1 AND batch = ?2",
                [id, undone],
            )?;
        }

        let version = change.expect_version.map_or(0, |v| v + 1);
        let written = match (&change.before, &change.after) {
            // New, or removed at the version it expects and put back above it.
            (None, body) => tx.execute(
                "INSERT INTO work_nodes(id, title, tier, state, owner, target, target_date, due,
                                        done_check, waits_on, blocker_class, blocker_ref,
                                        follow_up_at, follow_up_room, follow_up_vault,
                                        version, created_at)
                 VALUES (?1, ?2 ->> 'title', ?2 ->> 'tier', ?2 ->> 'state', ?2 ->> 'owner',
                         ?2 ->> 'target', ?2 ->> 'target_date', ?2 ->> 'due',
                         ?2 ->> 'done_check', ?2 ->> 'waits_on_text',
                         ?2 ->> 'blocker_class', ?2 ->> 'blocker_ref',
                         ?2 ->> 'follow_up_at', coalesce(?2 ->> 'follow_up_room', ''),
                         coalesce(?2 ->> 'follow_up_vault', ''), ?3, ?2 ->> 'created_at')",
                params![id, body, version],
            ),
            // A held post outlives any change that leaves the node blocked, and no other.
            (Some(_), Some(body)) => tx.execute(
                "UPDATE work_nodes
                    SET state = ?3 ->> 'state', owner = ?3 ->> 'owner', target = ?3 ->> 'target',
                        target_date = ?3 ->> 'target_date', done_check = ?3 ->> 'done_check',
                        -- A body logged before waits were kept names none.
                        waits_on = coalesce(?3 ->> 'waits_on_text', ''),
                        blocker_class = ?3 ->> 'blocker_class',
                        blocker_ref = ?3 ->> 'blocker_ref',
                        follow_up_at = ?3 ->> 'follow_up_at',
                        follow_up_room = coalesce(?3 ->> 'follow_up_room', ''),
                        follow_up_vault = coalesce(?3 ->> 'follow_up_vault', ''),
                        follow_up_post = iif(state = 'blocked' AND ?3 ->> 'state' = 'blocked',
                                             follow_up_post, ''),
                        version = version + 1
                  WHERE id = ?1 AND version = ?2",
                params![id, change.expect_version, body],
            ),
            (Some(_), None) => tx.execute(
                "DELETE FROM work_nodes WHERE id = ?1 AND version = ?2",
                params![id, change.expect_version],
            ),
        }
        .map_err(|err| refused(err, || lacks(id, &after)))?;
        if written == 0 {
            return Err(WriteError::Stale {
                record_kind: KIND.into(),
                record: id.clone(),
                current: read(tx, id)?,
            });
        }

        if before["waits_on"].is_null() && !after["waits_on"].is_null() {
            tx.execute(
                "INSERT INTO work_clears(node, room, author, since)
                 VALUES (?1, ?2 ->> 'room', ?2 ->> 'author', ?2 ->> 'since')",
                [id, &after["waits_on"].to_string()],
            )?;
        }
        for edge in edges_beyond(&after, &before) {
            // The change of its other end may have written it.
            tx.execute(
                "INSERT INTO work_edges(id, from_node, to_node, kind)
                 VALUES (?1 ->> 'id', ?1 ->> 'from', ?1 ->> 'to', ?1 ->> 'kind')
                 ON CONFLICT(id) DO NOTHING",
                [edge.to_string()],
            )
            .map_err(|err| {
                refused(err, || {
                    "an edge is serves or blocks, and there is one of a kind from a node to another"
                        .into()
                })
            })?;
        }
        if batch.undoes.is_none() && !before.is_null() && before["state"] != after["state"] {
            let closed = after["state"] == "done";
            tx.execute(
                "INSERT INTO work_moves(id, node, from_state, to_state, blocker_class, at,
                                        evidence, batch)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    Uuid::now_v7().to_string(),
                    id,
                    before["state"].as_str(),
                    after["state"].as_str(),
                    before["blocker_class"].as_str(),
                    self.now_ms,
                    if closed {
                        self.given.evidence.as_str()
                    } else {
                        ""
                    },
                    batch.id.0,
                ],
            )?;
        }
        // Only a node its blocker's `done` sets free: whoever unblocks one by hand knows it is.
        if batch.undoes.is_none()
            && change.verb == "done"
            && before["state"] == "blocked"
            && after["state"] == "active"
        {
            let room = before["follow_up_room"].as_str().unwrap_or_default();
            // One listed since the block is not written again. The node is free all the same, and a
            // wake with no room is said and not posted.
            let room = self.names.refuse(&[room]).map_or("", |()| room);
            tx.execute(
                "INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, batch)
                 VALUES (?1, ?2, ?3, 'done', ?4, ?5, ?6, ?7)",
                params![
                    Uuid::now_v7().to_string(),
                    id,
                    before["blocker_ref"].as_str(),
                    room,
                    before["follow_up_vault"].as_str().unwrap_or_default(),
                    self.now_ms,
                    batch.id.0,
                ],
            )?;
        }
        self.left
            .push((id.clone(), change.after.is_some().then_some(version)));
        Ok(())
    }

    fn check(&self, tx: &Transaction) -> Result<(), WriteError> {
        let round: Option<String> = tx
            .query_row(
                "WITH RECURSIVE reach(start, node) AS (
                     SELECT from_node, to_node FROM work_edges
                     UNION
                     SELECT r.start, e.to_node FROM reach r
                       JOIN work_edges e ON e.from_node = r.node)
                 SELECT start FROM reach WHERE start = node ORDER BY start LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(node) = round {
            return Err(WriteError::Refused(format!(
                "that would lead from {node} back to itself"
            )));
        }
        let open = tx
            .prepare(
                "WITH RECURSIVE ahead(closed, node) AS (
                     SELECT n.id, e.from_node FROM work_nodes n
                       JOIN work_edges e ON e.to_node = n.id
                      WHERE n.state = 'done'
                     UNION
                     SELECT a.closed, e.from_node FROM ahead a
                       JOIN work_edges e ON e.to_node = a.node)
                 SELECT a.closed, n.id FROM ahead a JOIN work_nodes n ON n.id = a.node
                  WHERE n.state NOT IN ('done', 'dropped') ORDER BY a.closed, n.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        if let Some((closed, _)) = open.first() {
            let ahead: Vec<&str> = open
                .iter()
                .filter(|(into, _)| into == closed)
                .map(|(_, node)| node.as_str())
                .collect();
            return Err(WriteError::Refused(format!(
                "{closed} cannot be done while these that lead into it are open: {}",
                ahead.join(", ")
            )));
        }
        let answered = tx
            .prepare(
                "SELECT n.id, n.blocker_class, b.id FROM work_nodes n
                   JOIN work_nodes b ON b.id = n.blocker_ref AND b.state = 'done'
                  WHERE n.state = 'blocked' ORDER BY n.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<(String, String, String)>, _>>()?;
        match answered
            .iter()
            .find(|(_, class, _)| NODE_CLASSES.contains(&class.as_str()))
        {
            Some((node, _, blocker)) => Err(WriteError::Refused(format!(
                "{node} cannot be blocked on {blocker}, which is done"
            ))),
            None => Ok(()),
        }
    }

    fn invert(&self, change: &Change) -> Change {
        let mut after = change.before.clone();
        // An answer that ended the wait must not close the node again: `await` arms it anew.
        let left = change.after.as_deref().and_then(|b| parse(b).ok());
        if left.is_none_or(|node| node["waits_on"].is_null())
            && let Some(mut node) = after.as_deref().and_then(|b| parse(b).ok())
        {
            node["waits_on"] = Value::Null;
            after = Some(node.to_string());
        }
        Change {
            before: change.after.clone(),
            after,
            ..change.clone()
        }
    }
}

/// Takes a cancelled post off the node that held it, so it reads as not scheduled. Like the
/// record of one, it makes no batch and leaves the version.
pub fn drop_follow_up_post(conn: &Connection, post_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE work_nodes SET follow_up_post = '' WHERE follow_up_post = ?1",
        [post_id],
    )?;
    Ok(())
}

/// Records where the nudge of a node blocked at `version` is held. It is no change to the node:
/// it makes no batch and leaves the version, so the block can still be undone. An error means
/// the node has moved since or has a post held already, and this one is the caller's to cancel.
pub fn set_follow_up_post(
    conn: &Connection,
    id: &str,
    version: i64,
    post_id: &str,
) -> Result<(), WriteError> {
    let stored = conn.execute(
        "UPDATE work_nodes SET follow_up_post = ?3
          WHERE id = ?1 AND state = 'blocked' AND version = ?2 AND follow_up_post = ''",
        params![id, version, post_id],
    )?;
    if stored == 0 {
        return Err(WriteError::Stale {
            record_kind: KIND.into(),
            record: id.to_string(),
            current: read(conn, id)?,
        });
    }
    Ok(())
}

/// Writes down each wake `wakes` finds owed at `now_ms`, and lets go of each owed one that no
/// longer holds. Neither is a change to a node. Gives each node whose wake may not be written, as
/// its room holds a listed name, with why. It takes no write lock when there is nothing to write.
/// One written as its node moves on no longer holds, so it is not posted and goes at the next look.
pub(crate) fn owe(work: &Work, now_ms: i64) -> rusqlite::Result<Vec<(String, String)>> {
    let conn = &work.conn;
    let mut refused = Vec::new();
    for owed in wakes::unwritten(conn)? {
        if let Err(why) = work.names.refuse(&[&owed.room]) {
            refused.push((owed.node, format!("{why:#}")));
            continue;
        }
        conn.execute(
            "INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, passed)
             VALUES (?1, ?2, ?3, 'dropped', ?4, ?5, ?6, ?7) ON CONFLICT DO NOTHING",
            params![
                Uuid::now_v7().to_string(),
                owed.node,
                owed.blocker,
                owed.room,
                owed.vault,
                now_ms,
                owed.passed,
            ],
        )?;
    }
    let stale = wakes::stale_sql();
    if conn.prepare(&stale)?.exists([])? {
        // Judged again as it is deleted: an undo may have made it hold meanwhile.
        conn.execute(&format!("DELETE FROM work_wakes WHERE id IN ({stale})"), [])?;
    }
    Ok(refused)
}

/// Records that the post of the wake `id` is made.
pub fn set_wake_posted(conn: &Connection, id: &str, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE work_wakes SET posted_at = ?2 WHERE id = ?1",
        params![id, now_ms],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use brain_index::db::{self, Durability};

    use super::*;
    use crate::BRAIN_WORK_MIGRATIONS;

    struct AnyName;

    impl Names for AnyName {
        fn refuse(&self, _: &[&str]) -> anyhow::Result<()> {
            Ok(())
        }
    }

    fn applier() -> WorkApplier<'static> {
        WorkApplier::new(&AnyName, 0, Given::default())
    }

    /// Only `add` and an undo insert a node, each with a whole body, so a direct call is what
    /// reaches this: a body with no wait is not read as one that waits for nothing.
    #[test]
    fn a_node_put_in_names_its_wait() {
        let data = tempfile::tempdir().unwrap();
        let brain = data.path().join("brain.db");
        let mut conn = db::open(&brain, BRAIN_WORK_MIGRATIONS, Durability::Full).unwrap();
        let tx = conn.transaction().unwrap();
        let batch = Batch {
            id: BatchId("b".into()),
            undoes: None,
        };
        let mut body = serde_json::json!({
            "title": "a node", "tier": "brief", "state": "queued", "owner": "", "target": "",
            "target_date": null, "due": null, "done_check": "", "blocker_class": null,
            "blocker_ref": "", "follow_up_at": null, "created_at": 1, "waits_on": null,
            "edges": [],
        });
        let add = |id: &str, body: &Value| Change {
            record_kind: KIND.into(),
            record: id.into(),
            verb: "add".into(),
            expect_version: None,
            before: None,
            after: Some(body.to_string()),
        };
        let mut applier = applier();
        let done = applier.apply(&tx, &batch, &add("unnamed", &body));
        assert!(matches!(done, Err(WriteError::Refused(_))), "{done:?}");
        assert_eq!(read(&tx, "unnamed").unwrap(), None);
        body["waits_on_text"] = "".into();
        applier.apply(&tx, &batch, &add("named", &body)).unwrap();
        assert!(read(&tx, "named").unwrap().is_some());
    }

    /// The update reads a body with no wait as one that waits for nothing, as a body logged
    /// before waits were kept must read. So a lock is asked for its words before it gets there.
    #[test]
    fn a_lock_that_names_no_wait_is_refused() {
        let data = tempfile::tempdir().unwrap();
        let brain = data.path().join("brain.db");
        let mut conn = db::open(&brain, BRAIN_WORK_MIGRATIONS, Durability::Full).unwrap();
        conn.execute(
            "INSERT INTO work_nodes(id, title, owner, target, done_check, created_at)
             VALUES ('n', 'a node', 'sam', 'the oven', 'it is hot', 1)",
            [],
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        let before = read(&tx, "n").unwrap().unwrap();
        let batch = Batch {
            id: BatchId("b".into()),
            undoes: None,
        };
        let lock = |wait: Option<Value>| {
            let mut after = parse(&before.body).unwrap();
            after["state"] = "locked".into();
            let held = after.as_object_mut().unwrap();
            held.remove("waits_on_text");
            held.extend(wait.map(|wait| ("waits_on_text".to_string(), wait)));
            Change {
                record_kind: KIND.into(),
                record: "n".into(),
                verb: "lock".into(),
                expect_version: Some(0),
                before: Some(before.body.clone()),
                after: Some(after.to_string()),
            }
        };
        for wait in [
            None,
            Some(Value::Null),
            Some(5.into()),
            Some("".into()),
            Some(" \n ".into()),
            Some("\u{b}".into()),
        ] {
            let done = applier().apply(&tx, &batch, &lock(wait.clone()));
            let Err(WriteError::Refused(said)) = done else {
                panic!("{wait:?}: {done:?}");
            };
            let asked = "name what n waits for, in plain text, to lock it";
            assert_eq!(said, asked, "{wait:?}");
            assert_eq!(read(&tx, "n").unwrap().as_ref(), Some(&before));
        }
        let named = lock(Some("the proof".into()));
        applier().apply(&tx, &batch, &named).unwrap();
    }

    /// The door compares versions before it calls `apply`, so only a direct call reaches these.
    #[test]
    fn apply_from_an_old_version_is_stale_and_writes_nothing() {
        let data = tempfile::tempdir().unwrap();
        let brain = data.path().join("brain.db");
        let mut conn = db::open(&brain, BRAIN_WORK_MIGRATIONS, Durability::Full).unwrap();
        conn.execute(
            "INSERT INTO work_nodes(id, title, version, created_at) VALUES ('n', 'a node', 1, 1)",
            [],
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        let now = read(&tx, "n").unwrap().unwrap();
        let batch = Batch {
            id: BatchId("b".into()),
            undoes: None,
        };
        for after in [Some(now.body.clone()), None] {
            let change = Change {
                record_kind: KIND.into(),
                record: "n".into(),
                verb: "edit".into(),
                expect_version: Some(0),
                before: Some(now.body.clone()),
                after,
            };
            let mut applier = applier();
            let done = applier.apply(&tx, &batch, &change);
            let Err(WriteError::Stale {
                record, current, ..
            }) = done
            else {
                panic!("{:?}: {done:?}", change.after);
            };
            assert_eq!((record.as_str(), current.as_ref()), ("n", Some(&now)));
            assert_eq!(read(&tx, "n").unwrap().as_ref(), Some(&now));
            assert_eq!(applier.left, []);
        }
    }
}
