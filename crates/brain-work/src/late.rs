//! Open nodes past a date of their own, told in the one room the person names: each node once for
//! each date. Each post is the caller's to make. The caller asks first whether an owed one was
//! made (`owed`), then looks, then posts what `next` gives.

use rusqlite::{Connection, Row};

use crate::applier;
use crate::store::Work;

/// A post owed, with the nodes it tells of as they are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatePost {
    pub owed: Owed,
    /// Longest past first, never none.
    pub nodes: Vec<LateNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    /// The id the post is made with, so one already made is known by it.
    pub id: String,
    pub room: String,
    /// Since when it is owed.
    pub at_ms: i64,
}

/// An open node and one date it has passed. It holds no title and no other words of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateNode {
    pub node: String,
    /// Empty when it has none.
    pub owner: String,
    pub date: i64,
    /// Whether `date` is its target date, and whether it is its due date. It can be both.
    pub is_target: bool,
    pub is_due: bool,
}

/// Each date an open node has passed by `?1`.
const PASSED: &str = "SELECT n.id AS node, n.owner, d.date,
                             d.date IS n.target_date AS is_target, d.date IS n.due AS is_due
                        FROM (SELECT id, target_date AS date FROM work_nodes
                               WHERE state NOT IN ('done', 'dropped') AND target_date < ?1
                              UNION
                              SELECT id, due FROM work_nodes
                               WHERE state NOT IN ('done', 'dropped') AND due < ?1) d
                        JOIN work_nodes n ON n.id = d.id";

fn late_node(r: &Row) -> rusqlite::Result<LateNode> {
    let owner: String = r.get("owner")?;
    Ok(LateNode {
        node: r.get("node")?,
        owner: owner.trim().to_string(),
        date: r.get("date")?,
        is_target: r.get("is_target")?,
        is_due: r.get("is_due")?,
    })
}

/// The dates passed by `now_ms` that no post tells of, longest past first.
pub(crate) fn untold(conn: &Connection, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT * FROM ({PASSED}) p
          WHERE NOT EXISTS (SELECT 1 FROM work_late t WHERE t.node = p.node AND t.date = p.date)
          ORDER BY date, node"
    ))?
    .query_map([now_ms], late_node)?
    .collect()
}

/// What the post `id` tells of that is still so at `now_ms`.
pub(crate) fn told_by(conn: &Connection, id: &str, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT p.* FROM ({PASSED}) p JOIN work_late t ON t.node = p.node AND t.date = p.date
          WHERE t.post = ?2 ORDER BY p.date, p.node"
    ))?
    .query_map(rusqlite::params![now_ms, id], late_node)?
    .collect()
}

/// The posts not known to be made, oldest first.
pub fn owed(work: &Work) -> rusqlite::Result<Vec<Owed>> {
    work.conn
        .prepare("SELECT id, room, at FROM work_late_posts WHERE posted_at IS NULL ORDER BY id")?
        .query_map([], |r| {
            Ok(Owed {
                id: r.get(0)?,
                room: r.get(1)?,
                at_ms: r.get(2)?,
            })
        })?
        .collect()
}

/// Writes down a post in `room` for each date passed by `now_ms` that none tells of, or, when the
/// room was not the one named at the last look, one post for them all. What is owed then in the
/// room before is told in this one. Gives each node left out for a listed name, with why.
pub fn look(work: &mut Work, room: &str, now_ms: i64) -> anyhow::Result<Vec<(String, String)>> {
    applier::owe_late(work, room, now_ms)
}

/// No room is named, so the next one named is told in one post what is late by then.
pub fn no_room(work: &Work) -> rusqlite::Result<()> {
    applier::forget_late_room(work)
}

/// The oldest post owed after the one `after` names, '' for the first. What it would say that is no
/// longer so is let go before it is given, so it says all it is kept as telling. Read it just
/// before each post.
pub fn next(work: &mut Work, after: &str, now_ms: i64) -> anyhow::Result<Option<LatePost>> {
    for owed in owed(work)? {
        if owed.id.as_str() <= after {
            continue;
        }
        let nodes = applier::let_go_late(work, &owed.id, now_ms)?;
        if !nodes.is_empty() {
            return Ok(Some(LatePost { owed, nodes }));
        }
    }
    Ok(None)
}
