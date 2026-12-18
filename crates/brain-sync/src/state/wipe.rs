//! The person's yes to a wipe, and the wipe in progress.

#![allow(unused)]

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
        let _ = (log, accepted_ms);
        todo!("Task 14")
    }

    pub fn consent(&self, log: Id) -> Result<Option<u64>> {
        let _ = (log);
        todo!("Task 14")
    }

    /// Records that a wipe of `log` has started, for the removal at `removal_seq`. A wipe already
    /// recorded is left as it is.
    pub fn start_wipe(&self, log: Id, removal_seq: u64) -> Result<()> {
        let _ = (log, removal_seq);
        todo!("Task 14")
    }

    /// Replaces a wipe's counts and deleted paths.
    pub fn save_wipe(&self, record: &WipeRecord) -> Result<()> {
        let _ = (record);
        todo!("Task 14")
    }

    pub fn wipe(&self, log: Id) -> Result<Option<WipeRecord>> {
        let _ = (log);
        todo!("Task 14")
    }

    /// Every wipe not yet finished.
    pub fn wipes(&self) -> Result<Vec<WipeRecord>> {
        todo!("Task 14")
    }

    /// Drops a wipe's record, once the relay has taken its receipt.
    pub fn finish_wipe(&self, log: Id) -> Result<()> {
        let _ = (log);
        todo!("Task 14")
    }
}
