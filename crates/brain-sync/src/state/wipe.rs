//! The person's yes to a wipe, and the wipe in progress.

use anyhow::{Result, ensure};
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

    /// Records that a wipe of `log` has started, for the removal at `removal_seq`. The wipe of that
    /// removal already running is left as it is. It is refused while another removal's wipe runs,
    /// and once a wipe has finished for that removal or a later one: a finished removal never
    /// starts again.
    pub fn start_wipe(&self, log: Id, removal_seq: u64) -> Result<()> {
        let started = self.conn.execute(
            "INSERT INTO wipes(log, removal_seq, phase) VALUES (?1, ?2, 'Running')
             ON CONFLICT(log) DO UPDATE SET
                 removal_seq = excluded.removal_seq, phase = excluded.phase,
                 deleted = excluded.deleted, \"left\" = excluded.\"left\", waiting = excluded.waiting
             WHERE phase = 'Finished' AND excluded.removal_seq > removal_seq",
            params![log.hex(), int(removal_seq)?],
        )?;
        ensure!(
            started == 1
                || self
                    .wipe(log)?
                    .is_some_and(|running| running.removal_seq == removal_seq),
            "a wipe of this log has finished for this removal, or runs for another"
        );
        Ok(())
    }

    /// Replaces the counts and deleted paths of the running wipe of `record.removal_seq`, and is
    /// refused when that wipe is not running.
    pub fn save_wipe(&self, record: &WipeRecord) -> Result<()> {
        self.write(|tx| {
            let log = record.log.hex();
            let saved = tx.execute(
                "UPDATE wipes SET deleted = ?3, \"left\" = ?4, waiting = ?5
                 WHERE log = ?1 AND removal_seq = ?2 AND phase = 'Running'",
                params![
                    log,
                    int(record.removal_seq)?,
                    record.deleted,
                    record.left,
                    record.waiting
                ],
            )?;
            ensure!(saved == 1, "no wipe runs for this removal to save");
            tx.execute("DELETE FROM wiped_paths WHERE log = ?1", [&log])?;
            let mut put = tx.prepare("INSERT INTO wiped_paths(log, path) VALUES (?1, ?2)")?;
            for path in &record.paths {
                put.execute([&log, path])?;
            }
            Ok(())
        })
    }

    /// The wipe of `log` that is running, none once it has finished.
    pub fn wipe(&self, log: Id) -> Result<Option<WipeRecord>> {
        let head: Option<(i64, u32, u32, u32)> = self
            .conn
            .query_row(
                "SELECT removal_seq, deleted, \"left\", waiting FROM wipes
                 WHERE log = ?1 AND phase = 'Running'",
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
        let mut stmt = self
            .conn
            .prepare("SELECT log FROM wipes WHERE phase = 'Running' ORDER BY log")?;
        let logs: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        logs.iter()
            .filter_map(|log| id(log).and_then(|log| self.wipe(log)).transpose())
            .collect()
    }

    /// One file a wipe has dealt with, in one transaction: a deleted one is counted with its path,
    /// and either way its row and merge base are dropped, so a wipe cut short never counts a file
    /// twice. Refused when no wipe of `log` is running.
    pub fn wiped_file(&self, log: Id, file: Id, deleted: Option<&str>) -> Result<()> {
        self.write(|tx| {
            let counted = tx.execute(
                "UPDATE wipes SET deleted = deleted + ?2 WHERE log = ?1 AND phase = 'Running'",
                params![log.hex(), deleted.is_some()],
            )?;
            ensure!(counted == 1, "no wipe of this log runs to count");
            if let Some(path) = deleted {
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
        let set = self.conn.execute(
            "UPDATE wipes SET \"left\" = ?2, waiting = ?3 WHERE log = ?1 AND phase = 'Running'",
            params![log.hex(), left, waiting],
        )?;
        ensure!(set == 1, "no wipe of this log runs to count");
        Ok(())
    }

    /// Finishes the running wipe of `removal_seq`, once the relay has taken its receipt: its paths
    /// are dropped, and its row stays so that the removal cannot start again. Refused when that
    /// wipe is not running.
    pub fn finish_wipe(&self, log: Id, removal_seq: u64) -> Result<()> {
        self.write(|tx| {
            let finished = tx.execute(
                "UPDATE wipes SET phase = 'Finished'
                 WHERE log = ?1 AND removal_seq = ?2 AND phase = 'Running'",
                params![log.hex(), int(removal_seq)?],
            )?;
            ensure!(finished == 1, "no wipe runs for this removal to finish");
            tx.execute("DELETE FROM wiped_paths WHERE log = ?1", [log.hex()])?;
            Ok(())
        })
    }
}
