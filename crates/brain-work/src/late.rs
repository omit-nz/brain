//! Open nodes past a date of their own, told in the one room the person names: each node once for
//! each date. With a [`Ring`], the owner's room is told first, and the named one only if the date
//! still stands [`RING_MS`] later. Each post is the caller's to make. The caller asks first whether an owed one was
//! made (`owed`), then looks, then posts what of each is `still` so.

use std::collections::BTreeMap;

use rusqlite::{Connection, Row, TransactionBehavior, params};
use uuid::Uuid;

use crate::store::Work;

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

    /// Whether `room` is some owner's, whoever owns its nodes by now.
    fn shaped(&self, room: &str) -> bool {
        self.shape.split_once("{owner}").is_some_and(|(a, b)| {
            room.len() > a.len() + b.len() && room.starts_with(a) && room.ends_with(b)
        })
    }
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
fn untold(conn: &Connection, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT * FROM ({PASSED}) p
          WHERE NOT EXISTS (SELECT 1 FROM work_late t WHERE t.node = p.node AND t.date = p.date)
          ORDER BY date, node"
    ))?
    .query_map([now_ms], late_node)?
    .collect()
}

/// What the post `id` tells of that is still so at `now_ms`.
fn told_by(conn: &Connection, id: &str, now_ms: i64) -> rusqlite::Result<Vec<LateNode>> {
    conn.prepare(&format!(
        "SELECT p.* FROM ({PASSED}) p JOIN work_late t ON t.node = p.node AND t.date = p.date
          WHERE t.post = ?2 ORDER BY p.date, p.node"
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

/// The posts of this vault not known to be made, but for those in an owner's room: each id with
/// its room.
fn owed_to_named(
    conn: &Connection,
    vault: &str,
    ring: Option<&Ring>,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut posts = conn
        .prepare("SELECT id, room FROM work_late_posts WHERE posted_at IS NULL AND vault = ?1")?
        .query_map([vault], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    posts.retain(|(_, at)| !ring.is_some_and(|ring| ring.shaped(at)));
    Ok(posts)
}

/// The dates an owner's room was owed or told [`RING_MS`] ago and that `room` has not been, that
/// are passed still.
fn unheeded(
    conn: &Connection,
    room: &str,
    vault: &str,
    ring: Option<&Ring>,
    now_ms: i64,
) -> rusqlite::Result<Vec<LateNode>> {
    let Some(ring) = ring else {
        return Ok(Vec::new());
    };
    let found = conn
        .prepare(&format!(
            "SELECT p.*, l.room FROM ({PASSED}) p
               JOIN work_late t ON t.node = p.node AND t.date = p.date
               JOIN work_late_posts l ON l.id = t.post
              WHERE l.room <> ?2 AND l.vault = ?3 AND l.at <= ?1 - {RING_MS}
              ORDER BY p.date, p.node"
        ))?
        .query_map(params![now_ms, room, vault], |r| {
            Ok((late_node(r)?, r.get::<_, String>("room")?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(found
        .into_iter()
        .filter(|(_, at)| ring.shaped(at))
        .map(|(node, _)| node)
        .collect())
}

/// Writes down the posts owed for the dates passed by `now_ms`: one in each owner's room `ring`
/// gives for those none tells of, and one in `room` for the rest of them and for those an owner's
/// room did not clear. What is owed in another room of this vault, named before, is told in this
/// one; what is owed in another vault waits for it. What is owed in this room is told in the new
/// post with the rest, but for the posts `unsure` names, which may be made already. Gives each node
/// left out for a listed name, with why. It takes no write lock when there is nothing to write.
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
    let (new, refused) = sift(untold(conn, now_ms)?);
    if new.is_empty()
        && sift(unheeded(conn, room, vault, ring, now_ms)?)
            .0
            .is_empty()
        && owed_to_named(conn, vault, ring)?
            .iter()
            .all(|(_, at)| at == room)
    {
        return Ok(refused);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (new, refused) = sift(untold(&tx, now_ms)?);
    let (again, _) = sift(unheeded(&tx, room, vault, ring, now_ms)?);
    let mut folded = owed_to_named(&tx, vault, ring)?;
    folded.retain(|(id, at)| at != room || !unsure.contains(id));
    // Each room's post, with the dates it is to tell of.
    let mut posts: BTreeMap<String, Vec<(String, i64)>> = BTreeMap::new();
    for node in new {
        let at = ring.and_then(|ring| ring.room(&node.owner));
        let at = at.unwrap_or_else(|| room.to_string());
        posts.entry(at).or_default().push((node.node, node.date));
    }
    let mut named: Vec<(String, i64)> = again.into_iter().map(|n| (n.node, n.date)).collect();
    for (id, _) in &folded {
        let dates = tx
            .prepare("SELECT node, date FROM work_late WHERE post = ?1")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        named.extend(dates);
    }
    if !named.is_empty() {
        posts.entry(room.to_string()).or_default().extend(named);
    }
    for (at, dates) in posts {
        let post = Uuid::now_v7().to_string();
        tx.execute(
            "INSERT INTO work_late_posts(id, room, vault, at) VALUES (?1, ?2, ?3, ?4)",
            params![post, at, vault, now_ms],
        )?;
        for (node, date) in dates {
            tx.execute(
                "INSERT INTO work_late(node, date, post) VALUES (?1, ?2, ?3)
                 ON CONFLICT(node, date) DO UPDATE SET post = excluded.post",
                params![node, date, post],
            )?;
        }
    }
    for (id, _) in folded {
        tx.execute("DELETE FROM work_late_posts WHERE id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(refused)
}

/// What the owed post `id` tells of, longest past first. What is no longer so, or has an owner
/// listed since, is let go before this is given, so the post says all it is kept as telling; with
/// nothing left, the post goes too. Ask just before each post.
pub fn still(work: &mut Work, id: &str, now_ms: i64) -> anyhow::Result<Vec<LateNode>> {
    let Work { conn, names, .. } = work;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut nodes = told_by(&tx, id, now_ms)?;
    nodes.retain(|n| names.refuse(&[&n.owner]).is_ok());
    let kept = serde_json::to_string(&nodes.iter().map(|n| (&n.node, n.date)).collect::<Vec<_>>())?;
    tx.execute(
        "DELETE FROM work_late WHERE post = ?1
            AND (node, date) NOT IN (SELECT value ->> 0, value ->> 1 FROM json_each(?2))",
        [id, &kept],
    )?;
    if nodes.is_empty() {
        tx.execute("DELETE FROM work_late_posts WHERE id = ?1", [id])?;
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
