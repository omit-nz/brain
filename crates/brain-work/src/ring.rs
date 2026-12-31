//! A ring: a node that asks a person one question, locked until they answer in `ROOM`. It is
//! open while its wait row in `ROOM` stands, and the person asked is that row's author, as the
//! daemon reads it. Its adapter kind says it is a ring and whether it is posted; its adapter ref,
//! who asked.

use brain_index::records::{WriteError, Writer};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;
use uuid::Uuid;

use crate::applier::{move_to, says_a_wait};
use crate::verbs::{at, change, write};

pub use crate::applier::set_ring_posted as set_posted;

/// Where a ring is posted, and the one room its answer is read from.
pub const ROOM: &str = "rings";

/// The adapter kinds of a ring: before its question is posted, and after.
pub(crate) const UNPOSTED: &str = "ring";
pub(crate) const POSTED: &str = "ring posted";

#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub person: &'a str,
    pub question: &'a str,
    /// What cannot go on until it is answered.
    pub waits: &'a str,
    /// Empty where there is none.
    pub session: &'a str,
    pub asker: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    pub node: String,
    pub version: i64,
    pub person: String,
    pub asker: Option<String>,
    /// An answer counts from the second after this one.
    pub since_s: i64,
    pub posted: bool,
    pub open: bool,
}

/// The ring `id`, none when there is no node or it was not rung.
pub fn find(conn: &Connection, id: &str) -> rusqlite::Result<Option<Ring>> {
    conn.query_row(
        // Closing and releasing take the wait row away, and `await` can move it to another room.
        "SELECT n.id, n.version, coalesce(c.author, n.owner), n.adapter_ref ->> '$.asker',
                coalesce(c.since, 0), n.adapter_kind = ?4, c.node IS NOT NULL
           FROM work_nodes n LEFT JOIN work_clears c ON c.node = n.id AND c.room = ?2
          WHERE n.id = ?1 AND n.adapter_kind IN (?3, ?4)",
        params![id, ROOM, UNPOSTED, POSTED],
        |r| {
            Ok(Ring {
                node: r.get(0)?,
                version: r.get(1)?,
                person: r.get(2)?,
                asker: r.get(3)?,
                since_s: r.get(4)?,
                posted: r.get(5)?,
                open: r.get(6)?,
            })
        },
    )
    .optional()
}

/// Makes the node of an ask, or gives the open one this session already rang for it: the same
/// person, question, wait and asker.
pub fn ring(
    conn: &mut Connection,
    writer: Writer,
    now_ms: i64,
    ask: Ask,
) -> Result<Ring, WriteError> {
    let (person, question, waits) = (ask.person.trim(), ask.question.trim(), ask.waits.trim());
    if person.is_empty() || !says_a_wait(question) || waits.is_empty() {
        return Err(WriteError::Refused(
            "a ring says who, the question and what waits on it".into(),
        ));
    }
    let id = Uuid::now_v7().to_string();
    let queued = {
        let mut node = json!({
            "title": question, "tier": "brief", "due": null, "owner": person, "target": waits,
            "target_date": null, "done_check": "answered", "created_at": now_ms, "edges": [],
        });
        move_to(&mut node, "queued");
        node
    };
    let mut locked = queued.clone();
    move_to(&mut locked, "locked");
    locked["waits_on_text"] = waits.into();
    locked["waits_on"] = json!({"room": ROOM, "author": person, "since": now_ms / 1000});
    let mut applier = at(now_ms);
    let asker = ask.asker.map(str::trim).filter(|a| !a.is_empty());
    applier.ring = Some(json!({"session": ask.session, "asker": asker}).to_string());
    // Looked for inside the write, so two calls at once make one node.
    let mut already = None;
    let wrote = write(conn, writer, "ring", applier, |tx| {
        already = tx
            .query_row(
                "SELECT n.id FROM work_nodes n JOIN work_clears c ON c.node = n.id
                  WHERE c.room = ?6 AND c.author = ?1 AND n.title = ?2 AND n.target = ?3
                    AND n.adapter_kind IN (?7, ?8)
                    AND iif(json_valid(n.adapter_ref),
                            n.adapter_ref ->> '$.session' = ?4 AND n.adapter_ref ->> '$.asker' IS ?5,
                            0)",
                params![
                    person,
                    question,
                    waits,
                    ask.session,
                    asker,
                    ROOM,
                    UNPOSTED,
                    POSTED
                ],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if already.is_some() {
            return Err(WriteError::Refused("already rung".into()));
        }
        Ok(vec![
            change("add", &id, None, &queued),
            change("lock", &id, Some((0, &queued)), &locked),
        ])
    });
    let node = match (already, wrote) {
        (Some(open), _) => open,
        (None, wrote) => wrote?.node,
    };
    find(conn, &node)
        .map_err(|why| WriteError::Failed(why.into()))?
        .ok_or_else(|| WriteError::Refused(format!("{node} no longer waits for an answer")))
}
