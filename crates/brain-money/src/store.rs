//! The money namespace of `brain.db`: the switch, the records and their removal.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::{files, scrub};
use rusqlite::{Connection, OptionalExtension, params};

/// The money namespace of `files::BRAIN`.
pub const BRAIN_MONEY_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "money",
    steps: &[(
        "0001_money",
        include_str!("../migrations/brain_money/0001_money.sql"),
    )],
};

/// How long a change waits for another, as a writer's open does.
const BUSY: Duration = Duration::from_secs(5);

const SWITCH: &str = "money";

/// Folders a file sync or a cloud drive keeps, by the start of a name in their path, in any case,
/// once links are followed. A guard on names, not a wall: a sync tool that keeps a folder of
/// another name is not seen.
const SYNCED: &str = "Mobile Documents|CloudStorage|Dropbox|Google Drive|iCloudDrive|OneDrive";

pub struct Money {
    pub(crate) conn: Connection,
    data: PathBuf,
}

/// What a removal did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub records: usize,
    /// The live write ahead log was emptied. False while another reader holds it open: the
    /// removed rows' old pages stay in it until a later removal or checkpoint empties it.
    pub log_emptied: bool,
}

/// Whether money is kept: never asked, or the person's last answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Unasked,
    On,
    Off,
}

/// Money is not on: nothing was read or written.
#[derive(Debug)]
pub struct Off;

impl fmt::Display for Off {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("money is off: it is kept only after your yes in a window (brain money on)")
    }
}

impl std::error::Error for Off {}

impl Money {
    /// Never made here: until a writer has made and migrated the store, `store::Updating`.
    pub fn open(data: &Path) -> anyhow::Result<Money> {
        let conn = db::open_made(
            data,
            files::BRAIN,
            BRAIN_MONEY_MIGRATIONS,
            Durability::Full,
            BUSY,
        )?;
        Ok(Money {
            conn,
            data: data.to_path_buf(),
        })
    }

    /// Runs `work` as one change, taken at the start: all of it is kept, or none.
    pub(crate) fn transaction<T>(
        &self,
        work: impl FnOnce() -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let done = work().and_then(|out| {
            self.conn.execute_batch("COMMIT")?;
            Ok(out)
        });
        if done.is_err() {
            // The failure that brought us here is the one to say.
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        done
    }

    pub fn switch(&self) -> anyhow::Result<Switch> {
        let said: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM money_settings WHERE key = ?1",
                [SWITCH],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match said.as_deref() {
            Some("on") => Switch::On,
            Some(_) => Switch::Off,
            None => Switch::Unasked,
        })
    }

    /// Refuses with `Off` unless the person said yes, and in a synced folder.
    pub(crate) fn must_be_on(&self) -> anyhow::Result<()> {
        if self.switch()? != Switch::On {
            return Err(Off.into());
        }
        self.must_not_sync()
    }

    /// Refuses when brain's data folder is inside a folder that is synced off this computer,
    /// by its path or by where a link in it leads.
    fn must_not_sync(&self) -> anyhow::Result<()> {
        let real = std::fs::canonicalize(&self.data).unwrap_or_else(|_| self.data.clone());
        for part in self.data.components().chain(real.components()) {
            let name = part.as_os_str().to_string_lossy().to_lowercase();
            let synced = SYNCED
                .split('|')
                .find(|s| name.starts_with(&s.to_lowercase()));
            if let Some(sync) = synced {
                anyhow::bail!(
                    "brain's data folder is inside {sync}, which is synced off this computer: \
                     money records stay on it, so set BRAIN_HOME to a folder outside it first"
                );
            }
        }
        Ok(())
    }

    /// Keeps the person's answer. Off reaches every copy too, so a restored record never turns
    /// money back on. What was imported stays until it is removed.
    pub fn set_switch(&self, switch: Switch) -> anyhow::Result<()> {
        if switch == Switch::On {
            self.must_not_sync()?;
        }
        let value = match switch {
            Switch::Unasked => None,
            Switch::On => Some("on"),
            Switch::Off => Some("off"),
        };
        match value {
            None => self
                .conn
                .execute("DELETE FROM money_settings WHERE key = ?1", [SWITCH])?,
            Some(value) => self.conn.execute(
                "INSERT INTO money_settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![SWITCH, value],
            )?,
        };
        if switch == Switch::Off {
            self.in_every_copy("money_settings", |copy| {
                copy.execute(
                    "INSERT INTO money_settings(key, value) VALUES (?1, 'off')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [SWITCH],
                )
            })?;
        }
        Ok(())
    }

    /// Removes the records of `account`, or every record with `None`, here, from the live
    /// write ahead log, and then in every daily copy and archived store. Rules and mappings hold
    /// no figure and stay.
    pub fn remove(&self, account: Option<&str>) -> anyhow::Result<Removed> {
        let account = account.map(account_label).transpose()?;
        let account = account.as_deref();
        let records = self.transaction(|| Ok(remove_in(&self.conn, account)?))?;
        let log_emptied = db::wal_emptied(&self.conn, "main")?;
        self.in_every_copy("money_transactions", |copy| remove_in(copy, account))?;
        Ok(Removed {
            records,
            log_emptied,
        })
    }

    /// Runs `work` in every copy and archived store holding `table`, after the live change
    /// committed, so one brought back never undoes it.
    fn in_every_copy(
        &self,
        table: &str,
        work: impl Fn(&Connection) -> rusqlite::Result<usize>,
    ) -> anyhow::Result<usize> {
        let outcome = scrub::in_every_target(&self.data, |conn| {
            if !db::has_table(conn, table)? {
                return Ok(0);
            }
            let change = conn.unchecked_transaction()?;
            let changed = work(&change)?;
            change.commit()?;
            Ok(changed)
        })?;
        Ok(outcome.changed)
    }
}

/// An account label as records are kept under it: lower case, one space between words, so
/// `Everyday` and `everyday ` are one account. A blank label is refused.
pub fn account_label(said: &str) -> anyhow::Result<String> {
    let label = said.split_whitespace().collect::<Vec<_>>().join(" ");
    anyhow::ensure!(!label.is_empty(), "an account label cannot be blank");
    Ok(label.to_lowercase())
}

fn remove_in(conn: &Connection, account: Option<&str>) -> rusqlite::Result<usize> {
    match account {
        Some(account) => conn.execute(
            "DELETE FROM money_transactions WHERE account = ?1",
            [account],
        ),
        None => conn.execute("DELETE FROM money_transactions", []),
    }
}
