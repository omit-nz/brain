//! The write door to records that keep a version: one transaction that checks
//! each change against the version it was made from, logs it in a batch, and can undo that batch.
//! It never touches a record's own table; the crate that owns one gives it an `Applier`.

use std::fmt;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

/// The door's own log. The crate that owns the records makes these tables in the file it keeps them
/// in, as one of that file's steps.
pub const TABLES: &str = include_str!("../migrations/records/0001_batches.sql");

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
    /// is never restored. An inverse with an `expect_version` and no `before` puts a removed record
    /// back, one version above that one, and the undo is refused if it does not. It raises the
    /// version of no record but `change.record`: each record a write raises needs a change of its
    /// own, or the log and an undo would miss it.
    fn apply(&mut self, tx: &Transaction, batch: &Batch, change: &Change)
    -> Result<(), WriteError>;
    /// Refuses what the batch as a whole may not leave behind; asked once, after its last change.
    fn check(&self, tx: &Transaction) -> Result<(), WriteError>;
    /// The change that takes `change` back, to the same record; of a create, one that removes it.
    /// Its `before` is the change's `after`, and it has an `after` when the change had a `before`:
    /// what that says is the applier's, which may leave out what must not come back. The door sets
    /// the inverse's `expect_version`.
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
            Writer::Agent(session) => ("agent", named(session.as_deref().unwrap_or_default())),
            Writer::Bridge(name) => ("bridge", named(name)),
            Writer::Import => ("import", ""),
            Writer::Daemon => ("daemon", ""),
        }
    }
}

/// A writer's name, empty when it is only spaces.
fn named(name: &str) -> &str {
    if name.trim().is_empty() { "" } else { name }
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
    /// The version the change was made from; none only for a create. Of a change that puts a
    /// removed record back, the version it was removed at.
    pub expect_version: Option<i64>,
    /// The record as the change found it; none when there was no record.
    pub before: Option<String>,
    /// The record as the change leaves it; none only when the change removes the record.
    pub after: Option<String>,
}

#[derive(Debug)]
pub enum WriteError {
    /// The record is not at the version the change names; `current` is the record as it is.
    Stale {
        record_kind: String,
        record: String,
        current: Option<RecordState>,
    },
    /// A batch after the one to undo changed this record.
    LaterBatchTouched {
        record_kind: String,
        record: String,
    },
    Refused(String),
    Failed(anyhow::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Stale {
                record_kind,
                record,
                current: Some(now),
            } => write!(
                f,
                "{record_kind} {record} has changed since; it is now at version {}: {}",
                now.version, now.body
            ),
            WriteError::Stale {
                record_kind,
                record,
                current: None,
            } => write!(f, "there is no {record_kind} record {record}"),
            WriteError::LaterBatchTouched {
                record_kind,
                record,
            } => write!(f, "a later batch changed {record_kind} {record}"),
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
/// transaction, so what it reads there cannot move before it is written. An empty list is refused,
/// and so is a change that says it found a record and names no version, or the other way round:
/// `undo` could not take it back.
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
    // One that finds nothing and leaves nothing is no change either.
    let lame = |c: &&Change| {
        c.expect_version.is_some() != c.before.is_some()
            || (c.before.is_none() && c.after.is_none())
    };
    if let Some(c) = changes.iter().find(lame) {
        return Err(WriteError::Refused(format!(
            "the {} of {} {} could not be undone: a change has a version and a before, or neither \
             and an after",
            c.verb, c.record_kind, c.record
        )));
    }
    let batch = open_batch(&tx, now_ms, &writer, label, None)?;
    for change in &changes {
        let current = applier.current(&tx, &change.record_kind, &change.record)?;
        if current.as_ref().map(|c| c.version) != change.expect_version {
            return Err(WriteError::Stale {
                record_kind: change.record_kind.clone(),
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
    let touched: Option<(String, String)> = tx
        .query_row(
            "SELECT mine.record_kind, mine.record FROM changes mine
             JOIN changes later ON later.record_kind = mine.record_kind
                               AND later.record = mine.record
             JOIN batches b ON b.id = later.batch
             WHERE mine.batch = ?1 AND b.seq > ?2
             ORDER BY mine.id LIMIT 1",
            params![batch.0, seq],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((record_kind, record)) = touched {
        return Err(WriteError::LaterBatchTouched {
            record_kind,
            record,
        });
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
        if inverse.before != change.after || inverse.after.is_some() != change.before.is_some() {
            return Err(WriteError::Refused(format!(
                "the inverse of the {} of {} does not turn it round",
                change.verb, change.record
            )));
        }
        // With no record there the batch removed it, and it goes back above the version it had, or
        // a writer still holding that one would write over it.
        let gone = current.is_none();
        let removed_at = change.expect_version.filter(|_| gone);
        inverse.expect_version = current.map(|c| c.version).or(removed_at);
        apply(&tx, applier, &undoing, &inverse)?;
        if gone {
            let now = applier.current(&tx, &change.record_kind, &change.record)?;
            let Some(now) = now else {
                return Err(WriteError::Refused(format!(
                    "{} is still gone after its undo",
                    change.record
                )));
            };
            if let Some(was) = removed_at.filter(|was| now.version <= *was) {
                return Err(WriteError::Refused(format!(
                    "{} is back at version {}, and it was removed at {was}",
                    change.record, now.version
                )));
            }
        }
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
        "INSERT INTO changes(batch, record_kind, record, verb, version, before, after)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            batch.id.0,
            change.record_kind,
            change.record,
            change.verb,
            change.expect_version,
            change.before,
            change.after
        ],
    )?;
    Ok(())
}

/// The changes of `batch` in write order, as the log holds them.
fn changes_of(tx: &Transaction, batch: &BatchId) -> Result<Vec<Change>, WriteError> {
    let mut stmt = tx.prepare(
        "SELECT record_kind, record, verb, version, before, after FROM changes
         WHERE batch = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([&batch.0], |r| {
        Ok(Change {
            record_kind: r.get(0)?,
            record: r.get(1)?,
            verb: r.get(2)?,
            expect_version: r.get(3)?,
            before: r.get(4)?,
            after: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
