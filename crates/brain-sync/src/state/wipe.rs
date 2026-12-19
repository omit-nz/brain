//! The person's yes to a wipe, and the wipe in progress.

use anyhow::Result;
use brain_wire::Id;
use rusqlite::{OptionalExtension, params};

use super::{State, count, id, int};

/// A wipe of one log: counts for its receipt, and the paths it deleted until the relay takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WipeRecord {
    pub log: Id,
    pub removal_seq: u64,
    pub deleted: u32,
    pub left: u32,
    pub waiting: u32,
    pub paths: Vec<String>,
}

impl State {
    /// Records when the person first said yes for `log`; a later yes changes nothing.
    pub fn record_consent(&self, log: Id, accepted_ms: u64) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO consent(log, accepted_ms) VALUES (?1, ?2)",
            params![log.hex(), int(accepted_ms)?],
        )?;
        Ok(())
    }

    pub fn consent(&self, log: Id) -> Result<Option<u64>> {
        self.conn
            .query_row(
                "SELECT accepted_ms FROM consent WHERE log = ?1",
                [log.hex()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(count)
            .transpose()
    }

    /// Records that a wipe of `log` has started, for the removal at `removal_seq`. A wipe already
    /// recorded is left as it is.
    pub fn start_wipe(&self, log: Id, removal_seq: u64) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO wipes(log, removal_seq) VALUES (?1, ?2)",
            params![log.hex(), int(removal_seq)?],
        )?;
        Ok(())
    }

    /// Replaces a wipe's counts and deleted paths.
    pub fn save_wipe(&self, record: &WipeRecord) -> Result<()> {
        self.write(|tx| {
            let log = record.log.hex();
            tx.execute(
                "INSERT OR REPLACE INTO wipes(log, removal_seq, deleted, \"left\", waiting)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    log,
                    int(record.removal_seq)?,
                    record.deleted,
                    record.left,
                    record.waiting
                ],
            )?;
            tx.execute("DELETE FROM wiped_paths WHERE log = ?1", [&log])?;
            let mut put = tx.prepare("INSERT INTO wiped_paths(log, path) VALUES (?1, ?2)")?;
            for path in &record.paths {
                put.execute([&log, path])?;
            }
            Ok(())
        })
    }

    pub fn wipe(&self, log: Id) -> Result<Option<WipeRecord>> {
        let head: Option<(i64, u32, u32, u32)> = self
            .conn
            .query_row(
                "SELECT removal_seq, deleted, \"left\", waiting FROM wipes WHERE log = ?1",
                [log.hex()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((removal_seq, deleted, left, waiting)) = head else {
            return Ok(None);
        };
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM wiped_paths WHERE log = ?1 ORDER BY path")?;
        let paths = stmt
            .query_map([log.hex()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(WipeRecord {
            log,
            removal_seq: count(removal_seq)?,
            deleted,
            left,
            waiting,
            paths,
        }))
    }

    /// Every wipe not yet finished.
    pub fn wipes(&self) -> Result<Vec<WipeRecord>> {
        let mut stmt = self.conn.prepare("SELECT log FROM wipes ORDER BY log")?;
        let logs: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        logs.iter()
            .filter_map(|log| id(log).and_then(|log| self.wipe(log)).transpose())
            .collect()
    }

    /// One file a wipe has dealt with, in one transaction: a deleted one is counted with its path,
    /// and either way its row and merge base are dropped, so a wipe cut short never counts a file
    /// twice.
    pub fn wiped_file(&self, log: Id, file: Id, deleted: Option<&str>) -> Result<()> {
        self.write(|tx| {
            if let Some(path) = deleted {
                tx.execute(
                    "UPDATE wipes SET deleted = deleted + 1 WHERE log = ?1",
                    [log.hex()],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO wiped_paths(log, path) VALUES (?1, ?2)",
                    params![log.hex(), path],
                )?;
            }
            tx.execute(
                "DELETE FROM files WHERE log = ?1 AND file = ?2",
                [log.hex(), file.hex()],
            )?;
            Ok(())
        })
    }

    /// Sets what a wipe left and what waits on a folder that is away, as the pass found them.
    pub fn wipe_counts(&self, log: Id, left: u32, waiting: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE wipes SET \"left\" = ?2, waiting = ?3 WHERE log = ?1",
            params![log.hex(), left, waiting],
        )?;
        Ok(())
    }

    /// Drops a wipe's record, once the relay has taken its receipt.
    pub fn finish_wipe(&self, log: Id) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM wiped_paths WHERE log = ?1", [log.hex()])?;
            tx.execute("DELETE FROM wipes WHERE log = ?1", [log.hex()])?;
            Ok(())
        })
    }
}
