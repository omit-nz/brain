//! What is open, and one node with what hangs off it, read from current rows.

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::applier::NODE_CLASSES;

/// The open nodes, oldest moved first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenList {
    pub nodes: Vec<OpenNode>,
    pub oldest_moved: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenNode {
    pub id: String,
    pub version: i64,
    pub owner: String,
    pub title: String,
    pub state: String,
    pub blocker_class: Option<String>,
    /// The blocking node's id for the three node classes, else a reason.
    pub blocker_ref: String,
    /// The blocking node's state, `None` when `blocker_ref` is a reason.
    pub blocker_state: Option<String>,
    pub waits_on: Option<WaitsOn>,
    pub asks: Option<Asks>,
    /// The newest move, or when the node was made if it never moved.
    pub last_moved: i64,
    pub past_date: bool,
    pub follow_up_at: Option<i64>,
    pub follow_up_scheduled: bool,
    pub follow_up_due: bool,
}

/// Whose post in which room closes the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitsOn {
    pub room: String,
    pub author: String,
}

/// What brain asks to close the node, and how the last asking went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asks {
    pub kind: String,
    pub reference: String,
    pub asked_at: Option<i64>,
    /// Why it settled nothing, empty when the answer was not yet.
    pub trouble: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeView {
    pub node: OpenNode,
    pub tier: String,
    pub target: String,
    pub target_date: Option<i64>,
    pub due: Option<i64>,
    pub done_check: String,
    /// Every edge into or out of the node.
    pub edges: Vec<Edge>,
    /// What the node serves, and what that serves, nearest first and each once.
    pub chain: Vec<ChainNode>,
}

/// `title` and `state` are those of the other end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub kind: String,
    pub from: String,
    pub to: String,
    pub title: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainNode {
    pub id: String,
    pub title: String,
    pub state: String,
}

/// A node as `open_node` and then `show` read it, at the time `?1`.
fn select_node() -> String {
    let classes = NODE_CLASSES.map(|class| format!("'{class}'")).join(", ");
    format!(
        "SELECT n.id, n.version, n.owner, n.title, n.state, n.blocker_class, n.blocker_ref,
           b.state AS blocker_state, c.room, c.author,
           coalesce((SELECT max(at) FROM work_moves WHERE node = n.id), n.created_at) AS last_moved,
           coalesce(n.target_date < ?1, 0) AS past_date,
           n.follow_up_at, n.follow_up_post <> '' AS follow_up_scheduled,
           coalesce(n.follow_up_at <= ?1, 0) AS follow_up_due,
           n.tier, n.target, n.target_date, n.due, n.done_check,
           n.adapter_kind, n.adapter_ref, n.asked_at, n.ask_trouble
      FROM work_nodes n
      LEFT JOIN work_nodes b ON b.id = n.blocker_ref
           AND n.blocker_class IN ({classes})
      LEFT JOIN work_clears c ON c.node = n.id"
    )
}

fn open_node(r: &Row) -> rusqlite::Result<OpenNode> {
    let room: Option<String> = r.get("room")?;
    let waits_on = match room {
        Some(room) => Some(WaitsOn {
            room,
            author: r.get("author")?,
        }),
        None => None,
    };
    let reference: String = r.get("adapter_ref")?;
    let asks = match reference.is_empty() {
        true => None,
        false => Some(Asks {
            kind: r.get("adapter_kind")?,
            reference,
            asked_at: r.get("asked_at")?,
            trouble: r.get("ask_trouble")?,
        }),
    };
    Ok(OpenNode {
        id: r.get("id")?,
        version: r.get("version")?,
        owner: r.get("owner")?,
        title: r.get("title")?,
        state: r.get("state")?,
        blocker_class: r.get("blocker_class")?,
        blocker_ref: r.get("blocker_ref")?,
        blocker_state: r.get("blocker_state")?,
        waits_on,
        asks,
        last_moved: r.get("last_moved")?,
        past_date: r.get("past_date")?,
        follow_up_at: r.get("follow_up_at")?,
        follow_up_scheduled: r.get("follow_up_scheduled")?,
        follow_up_due: r.get("follow_up_due")?,
    })
}

/// Named so a test can ask how it is read. An owner is `?2`, compared plainly: with an `OR` for
/// everyone's the index would be scanned and not searched.
fn open_sql(owned: bool) -> String {
    let owner = if owned { "AND n.owner = ?2" } else { "" };
    format!(
        "{} WHERE n.state NOT IN ('done', 'dropped') {owner}
         ORDER BY last_moved, n.id",
        select_node()
    )
}

/// Every node of `owner`, or of everyone, that is neither done nor dropped.
pub fn open_for(conn: &Connection, owner: Option<&str>, now_ms: i64) -> anyhow::Result<OpenList> {
    let mut open = conn.prepare(&open_sql(owner.is_some()))?;
    let nodes = match owner {
        Some(owner) => open.query_map(params![now_ms, owner], open_node)?,
        None => open.query_map([now_ms], open_node)?,
    }
    .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(OpenList {
        oldest_moved: nodes.first().map(|n| n.last_moved),
        nodes,
    })
}

/// Who closed a node that is `done` or `dropped`, in words. No writer proves a person, so none
/// reads as one. `None` while the node is open.
pub fn closed_by(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    let Some(close) = close(conn, id)? else {
        return Ok(None);
    };
    if close.kind == "agent" && decision(conn, id)? {
        return Ok(Some(UNANSWERED.into()));
    }
    Ok(Some(match close.kind.as_str() {
        "agent" if close.writer.is_empty() => "closed by an agent with no session".into(),
        "agent" => "closed by an agent session".into(),
        "person" => "closed by a terminal".into(),
        // The daemon alone writes one that starts so, from what a program just told it.
        "daemon" => match (close.evidence.strip_prefix("adapter:"), close.author) {
            (Some(said), _) => format!("closed when brain asked: {said}"),
            (None, Some(author)) => format!("closed by a post under the name {author}"),
            (None, None) => "closed by a room post".into(),
        },
        "bridge" => format!("closed by the bridge {}", close.writer),
        _ => "closed by an import".into(),
    }))
}

/// How a decision an agent closed reads.
pub const UNANSWERED: &str = "closed by an agent, not answered by you";

/// The decisions an agent closed that `id` was blocked on.
pub fn unanswered(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let blockers = conn
        .prepare(
            "SELECT e.from_node FROM work_edges e
              WHERE e.to_node = ?1 AND e.kind = 'blocks'
                AND EXISTS (SELECT 1 FROM work_moves m
                             WHERE m.node = e.to_node AND m.blocker_class = 'owner_decision')
              ORDER BY e.id",
        )?
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut unanswered = Vec::new();
    for blocker in blockers {
        if close(conn, &blocker)?.is_some_and(|c| c.kind == "agent") {
            unanswered.push(blocker);
        }
    }
    Ok(unanswered)
}

/// Whether a node was ever asked of its owner as a decision.
fn decision(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM work_edges e
                          JOIN work_moves m ON m.node = e.to_node
                         WHERE e.from_node = ?1 AND e.kind = 'blocks'
                           AND m.blocker_class = 'owner_decision')",
        [id],
        |r| r.get(0),
    )
}

struct Close {
    kind: String,
    writer: String,
    /// Whose post was waited on, for a close by one.
    author: Option<String>,
    evidence: String,
}

/// The batch that closed `id`, while it is closed.
fn close(conn: &Connection, id: &str) -> rusqlite::Result<Option<Close>> {
    conn.query_row(
        "SELECT b.writer_kind, b.writer,
                (SELECT c.before ->> '$.waits_on.author' FROM changes c
                  WHERE c.batch = b.id AND c.record_kind = 'work' AND c.record = m.node),
                m.evidence
           FROM work_moves m
           JOIN work_nodes n ON n.id = m.node AND n.state IN ('done', 'dropped')
           JOIN batches b ON b.id = m.batch
          WHERE m.node = ?1 AND m.to_state IN ('done', 'dropped')
          ORDER BY b.seq DESC
          LIMIT 1",
        [id],
        |r| {
            Ok(Close {
                kind: r.get(0)?,
                writer: r.get(1)?,
                author: r.get(2)?,
                evidence: r.get(3)?,
            })
        },
    )
    .optional()
}

/// One node in any state, `None` when there is none by that id. Its edges and chain are of the
/// same moment as the node.
pub fn show(conn: &Connection, id: &str, now_ms: i64) -> anyhow::Result<Option<NodeView>> {
    conn.execute_batch("SAVEPOINT work_show")?;
    let view = view(conn, id, now_ms);
    let released = conn.execute_batch("RELEASE work_show");
    let view = view?;
    released?;
    Ok(view)
}

fn view(conn: &Connection, id: &str, now_ms: i64) -> rusqlite::Result<Option<NodeView>> {
    let found = conn
        .query_row(
            &format!("{} WHERE n.id = ?2", select_node()),
            params![now_ms, id],
            |r| {
                Ok(NodeView {
                    node: open_node(r)?,
                    tier: r.get("tier")?,
                    target: r.get("target")?,
                    target_date: r.get("target_date")?,
                    due: r.get("due")?,
                    done_check: r.get("done_check")?,
                    edges: Vec::new(),
                    chain: Vec::new(),
                })
            },
        )
        .optional()?;
    let Some(mut view) = found else {
        return Ok(None);
    };
    view.edges = edges(conn, id)?;
    view.chain = chain(conn, id)?;
    Ok(Some(view))
}

fn edges(conn: &Connection, id: &str) -> rusqlite::Result<Vec<Edge>> {
    conn.prepare(
        "SELECT e.kind, e.from_node, e.to_node, o.title, o.state
           FROM work_edges e
           JOIN work_nodes o ON o.id = iif(e.from_node = ?1, e.to_node, e.from_node)
          WHERE e.from_node = ?1 OR e.to_node = ?1
          ORDER BY e.id",
    )?
    .query_map([id], |r| {
        Ok(Edge {
            kind: r.get(0)?,
            from: r.get(1)?,
            to: r.get(2)?,
            title: r.get(3)?,
            state: r.get(4)?,
        })
    })?
    .collect()
}

fn chain(conn: &Connection, id: &str) -> rusqlite::Result<Vec<ChainNode>> {
    let mut up = conn.prepare(
        "SELECT o.id, o.title, o.state
           FROM work_edges e JOIN work_nodes o ON o.id = e.to_node
          WHERE e.from_node = ?1 AND e.kind = 'serves'
          ORDER BY e.id",
    )?;
    let mut chain: Vec<ChainNode> = Vec::new();
    let mut from = id.to_string();
    // Each node found is followed in turn, so the list is in order of distance.
    for next in 0.. {
        let served = up.query_map([&from], |r| {
            Ok(ChainNode {
                id: r.get(0)?,
                title: r.get(1)?,
                state: r.get(2)?,
            })
        })?;
        for node in served {
            let node = node?;
            if node.id != id && !chain.iter().any(|n| n.id == node.id) {
                chain.push(node);
            }
        }
        match chain.get(next) {
            Some(node) => from.clone_from(&node.id),
            None => break,
        }
    }
    Ok(chain)
}

#[cfg(test)]
mod tests {
    use brain_index::db::{self, Durability};

    use super::*;
    use crate::BRAIN_WORK_MIGRATIONS;

    fn plan(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Vec<String> {
        conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(params, |r| r.get("detail"))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Closed nodes only grow in number, and the open list is read again and again.
    #[test]
    fn open_nodes_are_read_without_the_closed_ones() {
        let data = tempfile::tempdir().unwrap();
        let brain = data.path().join("brain.db");
        let conn = db::open(&brain, BRAIN_WORK_MIGRATIONS, Durability::Full).unwrap();
        let everyone = plan(&conn, &open_sql(false), [1]);
        let one = plan(&conn, &open_sql(true), params![1, "sam"]);
        for (plan, read) in [
            (everyone, "SCAN n USING INDEX work_nodes_open"),
            (one, "SEARCH n USING INDEX work_nodes_open (owner=?)"),
        ] {
            assert!(plan.iter().any(|step| step == read), "{read}: {plan:?}");
        }
    }

    /// An undo takes back the moves its batch added.
    #[test]
    fn the_moves_of_a_batch_are_found_by_an_index() {
        let data = tempfile::tempdir().unwrap();
        let brain = data.path().join("brain.db");
        let conn = db::open(&brain, BRAIN_WORK_MIGRATIONS, Durability::Full).unwrap();
        let plan = plan(&conn, "SELECT id FROM work_moves WHERE batch = ?1", ["b"]);
        assert_eq!(
            plan,
            ["SEARCH work_moves USING INDEX work_moves_batch (batch=?)"]
        );
    }
}
