//! Nodes closed by asking a program about something outside. Which program answers for a kind, and
//! running it, are the caller's: a node only names the kind and the reference.

use brain_index::records::{WriteError, Writer};
use rusqlite::{Connection, params};

use crate::applier::record_asked;
use crate::verbs::{self, Outcome};

/// What a program said of a reference, with what it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Done(String),
    NotYet,
    /// It will never be done.
    Never(String),
}

/// A node to ask about, as it stood when it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub node: String,
    pub version: i64,
    pub kind: String,
    pub reference: String,
    trouble: String,
}

#[derive(Debug)]
pub struct Settled {
    /// How the node was closed or given up, when it was.
    pub closed: Option<Outcome>,
    /// Why the asking settled nothing, when that is not what the last one left.
    pub trouble: Option<String>,
}

/// The nodes that may close now and were not asked about in the last `every_ms`, longest ago first.
/// A time still to come is a clock that was put back.
pub fn due(conn: &Connection, now_ms: i64, every_ms: i64) -> rusqlite::Result<Vec<Due>> {
    conn.prepare(
        "SELECT id, version, adapter_kind, adapter_ref, ask_trouble FROM work_nodes
          WHERE adapter_ref <> '' AND state IN ('locked', 'active')
            AND (asked_at IS NULL OR asked_at <= ?1 - ?2 OR asked_at > ?1)
          ORDER BY asked_at, id",
    )?
    .query_map(params![now_ms, every_ms], |r| {
        Ok(Due {
            node: r.get(0)?,
            version: r.get(1)?,
            kind: r.get(2)?,
            reference: r.get(3)?,
            trouble: r.get(4)?,
        })
    })?
    .collect()
}

/// Does what the answer about `due` calls for, against the version it was read at: a node changed
/// while its program ran is stale, stays as it is and is due again. An `Err` answer is why nobody
/// could tell; it closes nothing and is kept on the node.
pub fn settle(
    conn: &mut Connection,
    now_ms: i64,
    due: &Due,
    answer: Result<Answer, String>,
) -> Result<Settled, WriteError> {
    let evidence = |said: &str, read: &str| {
        format!("adapter:{}:{} said {said}: {read}", due.kind, due.reference)
    };
    let (id, version) = (&due.node, due.version);
    let closed = match &answer {
        Ok(Answer::Done(read)) => {
            let evidence = evidence("done", read);
            verbs::finish(conn, Writer::Daemon, now_ms, id, version, evidence, true).map(Some)
        }
        Ok(Answer::Never(read)) => {
            let evidence = evidence("never", read);
            verbs::give_up(conn, Writer::Daemon, now_ms, id, version, evidence).map(Some)
        }
        Ok(Answer::NotYet) | Err(_) => Ok(None),
    };
    let (closed, trouble) = match (closed, answer) {
        (Ok(closed @ Some(_)), _) => {
            return Ok(Settled {
                closed,
                trouble: None,
            });
        }
        (Ok(None), Err(why)) => (None, format!("could not tell: {why}")),
        (Ok(None), Ok(_)) => (None, String::new()),
        (Err(WriteError::Refused(why)), _) => (None, format!("it is settled, but {why}")),
        (Err(why), _) => return Err(why),
    };
    record_asked(conn, id, version, now_ms, &trouble)?;
    let new = !trouble.is_empty() && trouble != due.trouble;
    Ok(Settled {
        closed,
        trouble: new.then_some(trouble),
    })
}
