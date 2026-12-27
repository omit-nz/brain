//! Open nodes past a date of their own, or within [`SOON_MS`] of one, told in the one room the
//! person names: each node once ahead of each date and once after it. With a [`Ring`], the owner's
//! room is told first, and the named one only if a date passed still stands [`RING_MS`] later, or a
//! notice ahead is still not made then. Each post is the caller's to make. The caller asks first
//! whether an owed one was made (`owed`), then looks, then posts what of each is `still` so.

use std::collections::BTreeMap;

use rusqlite::{Connection, Row, TransactionBehavior, params};
use uuid::Uuid;

use crate::store::{Names, Work};

/// A post not known to be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    /// The id the post is made with, so one already made is known by it.
    pub id: String,
    pub room: String,
    /// The id of the vault the room is in.
    pub vault: String,
    /// Since when it is owed.
    pub at_ms: i64,
}

/// How long an owner has before the named room is told.
pub const RING_MS: i64 = 3_600_000;

/// How long before a date a node is told of as coming to it.
const SOON_MS: i64 = 86_400_000;

/// The rooms owners are told in first.
pub struct Ring<'a> {
    /// A room name with `{owner}` in it.
    pub shape: &'a str,
    /// Whether a room of this name is there to be read.
    pub open: &'a dyn Fn(&str) -> bool,
}

impl Ring<'_> {
    /// `owner` in lowercase with dashes for spaces, in the shape, when that room is open.
    fn room(&self, owner: &str) -> Option<String> {
        let owner = owner.to_lowercase().replace(' ', "-");
        let room = self.shape.replace("{owner}", &owner);
        (!owner.is_empty() && (self.open)(&room)).then_some(room)
    }
}

/// Where each date told of is kept: passed ones, then those still to come.
const TABLES: [&str; 2] = ["work_late", "work_soon"];

/// The two as one, each row saying which it came from.
const TOLD: &str = "(SELECT node, date, post, 0 AS soon FROM work_late
                     UNION ALL
                     SELECT node, date, post, 1 FROM work_soon)";

/// An open node and one date it has passed or is soon to. It holds no title and no other words of
/// the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateNode {
    pub node: String,
    /// Empty when it has none.
    pub owner: String,
    pub date: i64,
    /// Whether `date` is still to come.
    pub soon: bool,
    /// Whether `date` is its target date, and whether it is its due date. It can be both.
    pub is_target: bool,
    pub is_due: bool,
}

/// Each date an open node has passed by `?1`, or is within [`SOON_MS`] of.
fn dates() -> String {
    format!(
        "SELECT n.id AS node, n.owner, d.date, d.date >= ?1 AS soon,
                d.date IS n.target_date AS is_target, d.date IS n.due AS is_due
           FROM (SELECT id, target_date AS date FROM work_nodes
                  WHERE state NOT IN ('done', 'dropped') AND target_date <= ?1 + {SOON_MS}
                 UNION
                 SELECT id, due FROM work_nodes
                  WHERE state NOT IN ('done', 'dropped') AND due <= ?1 + {SOON_MS}) d
           JOIN work_nodes n ON n.id = d.id"
    )
}

fn late_node(r: &Row) -> rusqlite::Result<LateNode> {
    let owner: String = r.get("owner")?;
    Ok(LateNode {
        node: r.get("node")?,
        owner: owner.trim().to_string(),
        date: r.get("date")?,
        soon: r.get("soon")?,
        is_target: r.get("is_target")?,
        is_due: r.get("is_due")?,
    })
}

/// The dates passed or soon at `now_ms` that no post tells of as such, earliest first.
fn untold(conn: &Connection, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT * FROM ({}) p
          WHERE NOT EXISTS (SELECT 1 FROM {TOLD} t
                             WHERE t.node = p.node AND t.date = p.date AND t.soon = p.soon)
          ORDER BY date, node",
        dates()
    ))?
    .query_map([now_ms], late_node)?
    .collect()
}

/// What the post `id` tells of that is still so at `now_ms`.
fn told_by(conn: &Connection, id: &str, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT p.* FROM ({}) p
           JOIN {TOLD} t ON t.node = p.node AND t.date = p.date AND t.soon = p.soon
          WHERE t.post = ?2 ORDER BY p.date, p.node",
        dates()
    ))?
    .query_map(params![now_ms, id], late_node)?
    .collect()
}

/// The posts not known to be made, oldest first.
pub fn owed(work: &Work) -> rusqlite::Result<Vec<Owed>> {
    work.conn
        .prepare(
            "SELECT id, room, vault, at FROM work_late_posts WHERE posted_at IS NULL ORDER BY id",
        )?
        .query_map([], |r| {
            Ok(Owed {
                id: r.get(0)?,
                room: r.get(1)?,
                vault: r.get(2)?,
                at_ms: r.get(3)?,
            })
        })?
        .collect()
}

/// The `meta` key that marks a post as made to an owner: what it tells of is owed to the named
/// room too. The mark, not the room's name, says so, whatever `work.toml` says by then.
const RUNG: &str = "late-rung:";

/// The posts of this vault not known to be made that the named room is to take over: all but those
/// for owners whose room, as `rings` gives it now, is still the post's.
fn owed_to_named(
    conn: &Connection,
    vault: &str,
    rings: &dyn Fn(&str) -> Option<String>,
) -> rusqlite::Result<Vec<(String, String)>> {
    let posts = conn
        .prepare(&format!(
            "SELECT id, room, EXISTS(SELECT 1 FROM meta WHERE key = '{RUNG}' || id)
               FROM work_late_posts WHERE posted_at IS NULL AND vault = ?1"
        ))?
        .query_map([vault], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, bool)>>>()?;
    let mut owners = conn.prepare(&format!(
        "SELECT n.owner FROM {TOLD} t JOIN work_nodes n ON n.id = t.node WHERE t.post = ?1"
    ))?;
    let mut over = Vec::new();
    for (id, at, rung) in posts {
        let theirs = rung
            && owners
                .query_map([&id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .all(|owner| rings(owner.trim()).as_ref() == Some(&at));
        if !theirs {
            over.push((id, at));
        }
    }
    Ok(over)
}

/// The dates an owner was told [`RING_MS`] ago, or has been owed that long and never told, in a
/// room that is not the named `room`, and that are passed still. A date still to come is among them
/// only when never told: a node open before its date is as it should be.
fn unheeded(
    conn: &Connection,
    vault: &str,
    room: &str,
    now_ms: i64,
) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT p.* FROM ({}) p
           JOIN {TOLD} t ON t.node = p.node AND t.date = p.date AND t.soon = p.soon
           JOIN work_late_posts l ON l.id = t.post
           JOIN meta m ON m.key = '{RUNG}' || l.id
          WHERE l.vault = ?2 AND l.room <> ?3 AND coalesce(l.posted_at, l.at) <= ?1 - {RING_MS}
            AND (NOT p.soon OR l.posted_at IS NULL)
          ORDER BY p.date, p.node",
        dates()
    ))?
    .query_map(params![now_ms, vault, room], late_node)?
    .collect()
}

/// Writes down the posts owed for the dates passed or soon at `now_ms`: one in each owner's room
/// `ring` gives for those none tells of, and one in `room` for the rest of them and for those an
/// owner's room did not clear. What is owed in another room of this vault, named before, is told in
/// this one; what is owed in another vault waits for it. What is owed in this room keeps its post,
/// id and time, until the room has a date more: it is then told in the new post with the rest, but
/// for the posts `unsure` names, which may be made already. An owner's post moves here when the
/// room is no longer theirs, `unsure` or not. Gives each node left out for a listed name, with why.
/// It takes no write lock when there is nothing to write.
pub fn look(
    work: &mut Work,
    room: &str,
    ring: Option<&Ring>,
    unsure: &[String],
    now_ms: i64,
) -> anyhow::Result<Vec<(String, String)>> {
    let Work { conn, names, vault } = work;
    let vault = vault.as_str();
    // A list that cannot be read is said once here, not once for each node.
    names.refuse(&[room])?;
    let sift = |found: Vec<LateNode>| {
        let (mut told, mut refused) = (Vec::new(), Vec::new());
        for node in found {
            // One owner's name must not keep the others from being told.
            match names.refuse(&[&node.owner]) {
                Ok(()) => told.push(node),
                Err(why) => refused.push((node.node, format!("{why:#}"))),
            }
        }
        (told, refused)
    };
    // The room `ring` gives `owner`, unless its name is listed.
    let rings = |owner: &str| {
        ring.and_then(|ring| ring.room(owner))
            .filter(|at| names.refuse(&[at]).is_ok())
    };
    let (new, mut refused) = sift(untold(conn, now_ms)?);
    let (again, unsaid) = sift(unheeded(conn, vault, room, now_ms)?);
    if new.is_empty()
        && again.is_empty()
        && owed_to_named(conn, vault, &rings)?
            .iter()
            .all(|(_, at)| at == room)
    {
        refused.extend(unsaid);
        return Ok(refused);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (new, mut refused) = sift(untold(&tx, now_ms)?);
    let (again, unsaid) = sift(unheeded(&tx, vault, room, now_ms)?);
    refused.extend(unsaid);
    let mut folded = owed_to_named(&tx, vault, &rings)?;
    folded.retain(|(id, at)| at != room || !unsure.contains(id));
    // Each room's post, with the dates it is to tell of.
    let mut posts: BTreeMap<String, Vec<(String, i64, bool)>> = BTreeMap::new();
    for node in new {
        let at = rings(&node.owner).unwrap_or_else(|| room.to_string());
        let told = (node.node, node.date, node.soon);
        posts.entry(at).or_default().push(told);
    }
    // What an owed post carries over is asked what a new date is: so still, its owner not listed.
    let carried = |from: &[(String, String)]| -> rusqlite::Result<_> {
        let mut all = Vec::new();
        for (id, _) in from {
            all.extend(told_by(&tx, id, now_ms)?);
        }
        Ok(sift(all))
    };
    let (own, mut folded): (Vec<_>, Vec<_>) = folded.into_iter().partition(|(_, at)| at == room);
    let mut named = again;
    let (moved, unsaid) = carried(&folded)?;
    named.extend(moved);
    refused.extend(unsaid);
    // The named room's own posts are made anew only for a date more.
    if !named.is_empty() || posts.contains_key(room) {
        let (kept, unsaid) = carried(&own)?;
        named.extend(kept);
        refused.extend(unsaid);
        folded.extend(own);
    }
    if !named.is_empty() {
        let dates = named.into_iter().map(|n| (n.node, n.date, n.soon));
        posts.entry(room.to_string()).or_default().extend(dates);
    }
    for (at, dates) in posts {
        let post = Uuid::now_v7().to_string();
        tx.execute(
            "INSERT INTO work_late_posts(id, room, vault, at) VALUES (?1, ?2, ?3, ?4)",
            params![post, at, vault, now_ms],
        )?;
        if at != room {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES (?1, '')",
                [format!("{RUNG}{post}")],
            )?;
        }
        for (node, date, soon) in dates {
            let table = TABLES[usize::from(soon)];
            tx.execute(
                &format!(
                    "INSERT INTO {table}(node, date, post) VALUES (?1, ?2, ?3)
                     ON CONFLICT(node, date) DO UPDATE SET post = excluded.post"
                ),
                params![node, date, post],
            )?;
        }
    }
    // A post whose every date has moved to another tells of nothing.
    let emptied = tx
        .prepare(&format!(
            "SELECT id FROM work_late_posts
              WHERE posted_at IS NULL AND id NOT IN (SELECT post FROM {TOLD})"
        ))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for id in folded.into_iter().map(|(id, _)| id).chain(emptied) {
        forget(&tx, &id)?;
    }
    tx.commit()?;
    Ok(refused)
}

/// Lets go what was told of the node `id`, which is being removed.
pub(crate) fn forget_node(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    for table in TABLES {
        conn.execute(&format!("DELETE FROM {table} WHERE node = ?1"), [id])?;
    }
    Ok(())
}

/// Lets the owed post `id` go, and with it the dates it still holds, to be told if so again.
fn forget(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    for table in TABLES {
        conn.execute(&format!("DELETE FROM {table} WHERE post = ?1"), [id])?;
    }
    conn.execute("DELETE FROM work_late_posts WHERE id = ?1", [id])?;
    conn.execute("DELETE FROM meta WHERE key = ?1", [format!("{RUNG}{id}")])?;
    Ok(())
}

/// What the post `id` tells of that is still so, but for an owner listed since.
fn tellable(
    conn: &Connection,
    names: &dyn Names,
    id: &str,
    now_ms: i64,
) -> rusqlite::Result<Vec<LateNode>> {
    let mut nodes = told_by(conn, id, now_ms)?;
    nodes.retain(|n| names.refuse(&[&n.owner]).is_ok());
    Ok(nodes)
}

/// Whether [`still`] would give the owed post `id` anything. It changes nothing.
pub fn any_still(work: &Work, id: &str, now_ms: i64) -> rusqlite::Result<bool> {
    Ok(!tellable(&work.conn, work.names.as_ref(), id, now_ms)?.is_empty())
}

/// What the owed post `id` tells of, earliest date first. What is no longer so, or has an owner
/// listed since, is let go before this is given, so the post says all it is kept as telling; with
/// nothing left, the post goes too. Ask just before each post.
pub fn still(work: &mut Work, id: &str, now_ms: i64) -> anyhow::Result<Vec<LateNode>> {
    let Work { conn, names, .. } = work;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let nodes = tellable(&tx, names.as_ref(), id, now_ms)?;
    let kept = serde_json::to_string(&nodes.iter().map(|n| (&n.node, n.date)).collect::<Vec<_>>())?;
    // A post tells of a date as passed or as to come, never both, so node and date name its row.
    for table in TABLES {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE post = ?1
                    AND (node, date) NOT IN (SELECT value ->> 0, value ->> 1 FROM json_each(?2))"
            ),
            [id, &kept],
        )?;
    }
    if nodes.is_empty() {
        forget(&tx, id)?;
    }
    tx.commit()?;
    Ok(nodes)
}

/// Records that the post `id` is made.
pub fn set_late_posted(work: &Work, id: &str, now_ms: i64) -> rusqlite::Result<()> {
    work.conn.execute(
        "UPDATE work_late_posts SET posted_at = ?2 WHERE id = ?1",
        params![id, now_ms],
    )?;
    Ok(())
}
