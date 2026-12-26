//! What the owner of a blocked node is owed about its blocker: that it is done and set the node
//! free, that it was dropped, or that its date passed. Each wake is one room post, the caller's
//! to make. `done` is written with the change that frees the node, since nothing left on the node
//! says it was; the other two are read off nodes that are still blocked.

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::applier::{self, NODE_CLASSES, one_line};
use crate::store::Work;

/// A post owed, in the words that hold now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wake {
    /// The id the post is made with, so one already made is known by it.
    pub id: String,
    /// The node whose owner it tells.
    pub node: String,
    /// '' when none is kept for it: such a wake is said and not posted.
    pub room: String,
    /// The id of the vault the room is in, '' when it was not known.
    pub vault: String,
    /// Since when it is owed.
    pub at_ms: i64,
    /// Ids and the owner's name, and nothing else of a node.
    pub text: String,
}

/// A wake of a node still blocked, not yet written down.
pub(crate) struct Unwritten {
    pub node: String,
    pub blocker: String,
    pub room: String,
    pub vault: String,
    /// `dropped` or `late`.
    pub kind: String,
    /// When the blocker was dropped, or its date that passed.
    pub passed: i64,
}

/// When `b` was dropped.
const DROPPED: &str = "(SELECT max(at) FROM work_moves WHERE node = b.id AND to_state = 'dropped')";

fn classes() -> String {
    NODE_CLASSES.map(|class| format!("'{class}'")).join(", ")
}

/// The wakes not yet posted. `holds` is whether one still says what is so.
fn owed_sql() -> String {
    format!(
        "SELECT w.id, w.kind, w.room, w.vault, w.at, n.id AS node, n.owner, b.id AS blocker,
                CASE w.kind
                    WHEN 'done' THEN n.state = 'active'
                    ELSE n.state = 'blocked' AND n.blocker_ref = b.id
                         AND n.blocker_class IN ({})
                         AND iif(b.state = 'dropped',
                                 w.kind = 'dropped' AND w.passed IS {DROPPED},
                                 w.kind = 'late'
                                 AND (w.passed IS b.target_date OR w.passed IS b.due))
                END AS holds
           FROM work_wakes w
           JOIN work_nodes n ON n.id = w.node
           JOIN work_nodes b ON b.id = w.blocker
          WHERE w.posted_at IS NULL",
        classes()
    )
}

/// The oldest wake owed after the one `after` names, '' for the first. Read it again just before
/// each post, so what was undone meanwhile is not posted.
pub fn next(work: &Work, after: &str) -> rusqlite::Result<Option<Wake>> {
    work.conn
        .query_row(
            &format!(
                "SELECT id, kind, room, vault, at, node, owner, blocker FROM ({})
              WHERE holds AND id > ?1 ORDER BY id LIMIT 1",
                owed_sql()
            ),
            [after],
            wake,
        )
        .optional()
}

fn wake(r: &Row) -> rusqlite::Result<Wake> {
    let (node, blocker): (String, String) = (r.get("node")?, r.get("blocker")?);
    let said = match r.get::<_, String>("kind")?.as_str() {
        "done" => format!("work:{node} is free because work:{blocker} is done."),
        "dropped" => format!(
            "work:{node} is still blocked on work:{blocker}, which was dropped, so no answer is \
             coming."
        ),
        _ => {
            format!("work:{node} is still blocked on work:{blocker}, which has passed its date.")
        }
    };
    let text = one_line(&format!("For {}: {said}", r.get::<_, String>("owner")?));
    Ok(Wake {
        id: r.get("id")?,
        node,
        room: r.get("room")?,
        vault: r.get("vault")?,
        at_ms: r.get("at")?,
        text,
    })
}

/// Writes down what is owed at `now_ms` of nodes still blocked, and lets go of what was owed and
/// no longer holds. Gives each node whose wake is refused for a listed name, with why.
pub fn look(work: &Work, now_ms: i64) -> rusqlite::Result<Vec<(String, String)>> {
    applier::owe(work, now_ms)
}

/// The ids of the owed wakes that no longer hold.
pub(crate) fn stale_sql() -> String {
    format!("SELECT id FROM ({}) WHERE NOT holds", owed_sql())
}

/// Each node blocked on a dropped node, or on an open one with a date that passed since the node
/// was blocked, that has no wake for it. Of two dates passed by one look, the later is told.
pub(crate) fn unwritten(conn: &Connection, now_ms: i64) -> rusqlite::Result<Vec<Unwritten>> {
    conn.prepare(&format!(
        "WITH waiting AS (
             SELECT n.id AS node, b.id AS blocker, n.follow_up_room AS room,
                    n.follow_up_vault AS vault,
                    iif(b.state = 'dropped', {DROPPED}, NULL) AS dropped,
                    b.target_date, b.due,
                    (SELECT max(at) FROM work_moves
                      WHERE node = n.id AND to_state = 'blocked') AS since
               FROM work_nodes n JOIN work_nodes b ON b.id = n.blocker_ref
              WHERE n.state = 'blocked' AND n.blocker_class IN ({})),
         dates AS (
             SELECT node, target_date AS date FROM waiting UNION ALL
             SELECT node, due FROM waiting),
         owed AS (
             SELECT node, blocker, room, vault, 'dropped' AS kind, dropped AS passed
               FROM waiting WHERE dropped IS NOT NULL
             UNION ALL
             SELECT w.node, w.blocker, w.room, w.vault, 'late', max(d.date)
               FROM waiting w JOIN dates d ON d.node = w.node
              WHERE w.dropped IS NULL AND d.date >= w.since AND d.date < ?1
              GROUP BY w.node)
         SELECT node, blocker, room, vault, kind, passed FROM owed o
          WHERE NOT EXISTS (
                SELECT 1 FROM work_wakes t
                 WHERE t.node = o.node AND t.blocker = o.blocker AND t.kind = o.kind
                   AND t.passed = o.passed)
          ORDER BY node",
        classes()
    ))?
    .query_map(params![now_ms], |r| {
        Ok(Unwritten {
            node: r.get(0)?,
            blocker: r.get(1)?,
            room: r.get(2)?,
            vault: r.get(3)?,
            kind: r.get(4)?,
            passed: r.get(5)?,
        })
    })?
    .collect()
}
