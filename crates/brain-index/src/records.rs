//! The write door to the records of `brain.db` that keep a version: one transaction that checks
//! each change against the version it was made from, logs it in a batch, and can undo that batch.
//! It never touches a record's own table; the crate that owns one gives it an `Applier`.

use std::fmt;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

/// What reads and writes the tables of the record kinds it handles, inside the door's transaction.
pub trait Applier {
    fn handles(&self, record_kind: &str) -> bool;
    /// The record as it is now, or none when there is no such record. Two kinds may share an id.
    fn current(
        &self,
        tx: &Transaction,
        record_kind: &str,
        record: &str,
    ) -> Result<Option<RecordState>, WriteError>;
    /// Makes `change`. A record it keeps is left one version higher, by an inverse too: a version
    /// is never restored. It raises the version of no record but `change.record`: each record a
    /// write raises needs a change of its own, or the log and an undo would miss it.
    fn apply(&mut self, tx: &Transaction, batch: &Batch, change: &Change)
    -> Result<(), WriteError>;
    /// Refuses what the batch as a whole may not leave behind; asked once, after its last change.
    fn check(&self, tx: &Transaction) -> Result<(), WriteError>;
    /// The change that takes `change` back, to the same record; of a create, one that removes it.
    /// `change` is as the log holds it, with no `expect_version`, and the door sets the inverse's.
    fn invert(&self, change: &Change) -> Change;
}

/// A batch's id, a UUID v7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchId(pub String);

/// The batch a change is applied in.
#[derive(Debug, Clone)]
pub struct Batch {
    pub id: BatchId,
    pub undoes: Option<BatchId>,
}

#[derive(Debug, Clone)]
pub enum Writer {
    Person,
    /// An agent by its session id; one with none may undo nothing.
    Agent(Option<String>),
    /// A bridge by its name; one with none may undo nothing.
    Bridge(String),
    Import,
    Daemon,
}

impl Writer {
    /// The `writer_kind` and `writer` of this writer's batches.
    fn columns(&self) -> (&'static str, &str) {
        match self {
            Writer::Person => ("person", ""),
            Writer::Agent(session) => ("agent", session.as_deref().unwrap_or_default()),
            Writer::Bridge(name) => ("bridge", name),
            Writer::Import => ("import", ""),
            Writer::Daemon => ("daemon", ""),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordState {
    pub version: i64,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct Change {
    pub record_kind: String,
    pub record: String,
    pub verb: String,
    /// The version the change was made from; none only for a create.
    pub expect_version: Option<i64>,
    pub before: Option<String>,
    /// The record as the change leaves it; none only when the change removes the record.
    pub after: Option<String>,
}

#[derive(Debug)]
pub enum WriteError {
    /// The record is not at the version the change names; `current` is the record as it is.
    Stale {
        record: String,
        current: Option<RecordState>,
    },
    /// A batch after the one to undo changed this record.
    LaterBatchTouched {
        record: String,
    },
    Refused(String),
    Failed(anyhow::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Stale {
                record,
                current: Some(now),
            } => write!(
                f,
                "{record} has changed since; it is now at version {}: {}",
                now.version, now.body
            ),
            WriteError::Stale {
                record,
                current: None,
            } => write!(f, "there is no record {record}"),
            WriteError::LaterBatchTouched { record } => {
                write!(f, "a later batch changed {record}")
            }
            WriteError::Refused(why) => f.write_str(why),
            WriteError::Failed(err) => write!(f, "{err:#}"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<anyhow::Error> for WriteError {
    fn from(err: anyhow::Error) -> WriteError {
        WriteError::Failed(err)
    }
}

impl From<rusqlite::Error> for WriteError {
    fn from(err: rusqlite::Error) -> WriteError {
        WriteError::Failed(err.into())
    }
}

/// Writes what `changes` gives as one batch, or nothing. `changes` runs inside the write's
/// transaction, so what it reads there cannot move before it is written. An empty list is refused.
pub fn write(
    conn: &mut Connection,
    applier: &mut dyn Applier,
    now_ms: i64,
    writer: Writer,
    label: &str,
    changes: impl FnOnce(&Transaction) -> Result<Vec<Change>, WriteError>,
) -> Result<BatchId, WriteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changes = changes(&tx)?;
    if changes.is_empty() {
        return Err(WriteError::Refused("a write needs a change".into()));
    }
    refuse_unhandled(applier, &changes)?;
    let batch = open_batch(&tx, now_ms, &writer, label, None)?;
    for change in &changes {
        let current = applier.current(&tx, &change.record_kind, &change.record)?;
        if current.as_ref().map(|c| c.version) != change.expect_version {
            return Err(WriteError::Stale {
                record: change.record.clone(),
                current,
            });
        }
        apply(&tx, applier, &batch, change)?;
    }
    applier.check(&tx)?;
    tx.commit()?;
    Ok(batch.id)
}

/// Takes `batch` back with a new batch of its inverses, last change first. The person may undo any
/// batch and any other writer only its own. An undo is not itself undone.
pub fn undo(
    conn: &mut Connection,
    applier: &mut dyn Applier,
    now_ms: i64,
    batch: &BatchId,
    by: Writer,
) -> Result<BatchId, WriteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (seq, kind, name, is_undo): (i64, String, String, bool) = tx
        .query_row(
            "SELECT seq, writer_kind, writer, undoes IS NOT NULL FROM batches WHERE id = ?1",
            [&batch.0],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or_else(|| WriteError::Refused(format!("there is no batch {}", batch.0)))?;
    let may = match by.columns() {
        ("person", _) => true,
        ("agent" | "bridge", "") => false,
        own => own == (kind.as_str(), name.as_str()),
    };
    if !may {
        return Err(WriteError::Refused(format!(
            "batch {} is another writer's to undo",
            batch.0
        )));
    }
    if is_undo {
        return Err(WriteError::Refused(format!(
            "batch {} is an undo, which cannot be undone",
            batch.0
        )));
    }
    let changes = changes_of(&tx, batch)?;
    if changes.is_empty() {
        return Err(WriteError::Refused(format!(
            "batch {} has no changes to undo",
            batch.0
        )));
    }
    refuse_unhandled(applier, &changes)?;
    let touched: Option<String> = tx
        .query_row(
            "SELECT mine.record FROM changes mine
             JOIN changes later ON later.record_kind = mine.record_kind
                               AND later.record = mine.record
             JOIN batches b ON b.id = later.batch
             WHERE mine.batch = ?1 AND b.seq > ?2
             ORDER BY mine.id LIMIT 1",
            params![batch.0, seq],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(record) = touched {
        return Err(WriteError::LaterBatchTouched { record });
    }
    let undoing = open_batch(&tx, now_ms, &by, "undo", Some(batch))?;
    for change in changes.iter().rev() {
        // No later batch touched the record, so unless something wrote past the door it stands
        // where this one left it.
        let current = applier.current(&tx, &change.record_kind, &change.record)?;
        let stands = match (&current, &change.after) {
            (None, Some(_)) => Some(("gone", "left there")),
            (Some(_), None) => Some(("there", "removed")),
            _ => None,
        };
        if let Some((is, was)) = stands {
            return Err(WriteError::Refused(format!(
                "{} is {is}, which batch {} {was}",
                change.record, batch.0
            )));
        }
        let mut inverse = applier.invert(change);
        // Its kind is then one the applier handles, as the change's is.
        if (&inverse.record_kind, &inverse.record) != (&change.record_kind, &change.record) {
            return Err(WriteError::Refused(format!(
                "the inverse of a change to {} is to another record, {} {}",
                change.record, inverse.record_kind, inverse.record
            )));
        }
        inverse.expect_version = current.map(|c| c.version);
        apply(&tx, applier, &undoing, &inverse)?;
    }
    applier.check(&tx)?;
    tx.commit()?;
    Ok(undoing.id)
}

fn refuse_unhandled(applier: &dyn Applier, changes: &[Change]) -> Result<(), WriteError> {
    match changes.iter().find(|c| !applier.handles(&c.record_kind)) {
        Some(c) => Err(WriteError::Refused(format!(
            "{} is a {} record, which is not written here",
            c.record, c.record_kind
        ))),
        None => Ok(()),
    }
}

fn open_batch(
    tx: &Transaction,
    now_ms: i64,
    writer: &Writer,
    label: &str,
    undoes: Option<&BatchId>,
) -> Result<Batch, WriteError> {
    let batch = Batch {
        id: BatchId(Uuid::now_v7().to_string()),
        undoes: undoes.cloned(),
    };
    let (kind, name) = writer.columns();
    tx.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label, undoes)
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM batches), ?2, ?3, ?4, ?5, ?6)",
        params![batch.id.0, kind, name, now_ms, label, undoes.map(|u| &u.0)],
    )?;
    Ok(batch)
}

/// Applies `change` and logs it.
fn apply(
    tx: &Transaction,
    applier: &mut dyn Applier,
    batch: &Batch,
    change: &Change,
) -> Result<(), WriteError> {
    applier.apply(tx, batch, change)?;
    tx.execute(
        "INSERT INTO changes(batch, record_kind, record, verb, before, after)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            batch.id.0,
            change.record_kind,
            change.record,
            change.verb,
            change.before,
            change.after
        ],
    )?;
    Ok(())
}

/// The changes of `batch` in write order, as the log holds them.
fn changes_of(tx: &Transaction, batch: &BatchId) -> Result<Vec<Change>, WriteError> {
    let mut stmt = tx.prepare(
        "SELECT record_kind, record, verb, before, after FROM changes
         WHERE batch = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([&batch.0], |r| {
        Ok(Change {
            record_kind: r.get(0)?,
            record: r.get(1)?,
            verb: r.get(2)?,
            expect_version: None,
            before: r.get(3)?,
            after: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
