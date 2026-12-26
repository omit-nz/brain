//! Open nodes past a date of their own, told in the one room the person names: each node once for
//! each date. Each post is the caller's to make. The caller asks first whether an owed one was
//! made (`owed`), then looks, then posts what of each is `still` so.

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

/// The nodes whose owner is on no list, and each of the others with why. Each call of `refuse`
/// reads every list, under the write lock at times, so the owners are asked of at once, and one by
/// one only when that is refused: one owner's name must not keep the others from being told.
fn unlisted(names: &dyn Names, nodes: Vec<LateNode>) -> (Vec<LateNode>, Vec<(String, String)>) {
    let owners: Vec<&str> = nodes.iter().map(|n| n.owner.as_str()).collect();
    if owners.is_empty() || names.refuse(&owners).is_ok() {
        return (nodes, Vec::new());
    }
    let (mut told, mut refused) = (Vec::new(), Vec::new());
    for node in nodes {
        match names.refuse(&[&node.owner]) {
            Ok(()) => told.push(node),
            Err(why) => refused.push((node.node, format!("{why:#}"))),
        }
    }
    (told, refused)
}

/// Writes down one post in `room` for all the dates passed by `now_ms` that none tells of. What is
/// owed in another room of this vault, named before, is told in this one; what is owed in another
/// vault waits for it. What is owed in this room is told in the new post with the rest, but for the
/// posts `unsure` names, which may be made already. Gives each node left out for a listed
/// name, with why. It takes no write lock when there is nothing to write.
pub fn look(
    work: &mut Work,
    room: &str,
    unsure: &[String],
    now_ms: i64,
) -> anyhow::Result<Vec<(String, String)>> {
    let Work { conn, names, vault } = work;
    let vault = vault.as_str();
    // A list that cannot be read is said once here, not once for each node.
    names.refuse(&[room])?;
    let elsewhere = "posted_at IS NULL AND room <> ?1 AND vault = ?2";
    let left = format!("SELECT 1 FROM work_late_posts WHERE {elsewhere}");
    let (told, refused) = unlisted(&**names, untold(conn, now_ms)?);
    if told.is_empty() && !conn.prepare(&left)?.exists([room, vault])? {
        return Ok(refused);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let unsure = serde_json::to_string(unsure)?;
    let folded = "posted_at IS NULL AND vault = ?2
                  AND (room <> ?1 OR id NOT IN (SELECT value FROM json_each(?3)))";
    tx.execute(
        &format!(
            "DELETE FROM work_late
              WHERE post IN (SELECT id FROM work_late_posts WHERE {folded})"
        ),
        [room, vault, &unsure],
    )?;
    tx.execute(
        &format!("DELETE FROM work_late_posts WHERE {folded}"),
        [room, vault, &unsure],
    )?;
    let (told, refused) = unlisted(&**names, untold(&tx, now_ms)?);
    if !told.is_empty() {
        let post = Uuid::now_v7().to_string();
        tx.execute(
            "INSERT INTO work_late_posts(id, room, vault, at) VALUES (?1, ?2, ?3, ?4)",
            params![post, room, vault, now_ms],
        )?;
        for node in told {
            tx.execute(
                "INSERT INTO work_late(node, date, post) VALUES (?1, ?2, ?3)",
                params![node.node, node.date, post],
            )?;
        }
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
    let (nodes, _) = unlisted(&**names, told_by(&tx, id, now_ms)?);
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
