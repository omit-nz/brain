//! The money namespace of `brain.db`: the switch, the records and their removal.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::{files, scrub};
use rusqlite::{Connection, OptionalExtension};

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
/// Whether the person's assistant may read money's totals: a yes of its own.
const ASSISTANT: &str = "assistant";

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

/// Whether money is kept: never turned on or off, or which it was last. A no in the window that
/// asks is not kept.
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

    /// How long a change, or emptying the live log, waits for another brain process.
    pub fn set_busy(&self, wait: Duration) -> anyhow::Result<()> {
        Ok(self.conn.busy_timeout(wait)?)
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

    fn setting(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM money_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn switch(&self) -> anyhow::Result<Switch> {
        let said = self.setting(SWITCH)?;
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
    /// by its path or by where a link in it leads. Asked before a window too, so nobody says yes
    /// to what is then refused; the write asks again.
    pub fn must_not_sync(&self) -> anyhow::Result<()> {
        let real = std::fs::canonicalize(&self.data).unwrap_or_else(|_| self.data.clone());
        for part in self.data.components().chain(real.components()) {
            let name = part.as_os_str().to_string_lossy().to_lowercase();
            let synced = SYNCED
                .split('|')
                .find(|s| name.starts_with(&s.to_lowercase()));
            if let Some(sync) = synced {
                anyhow::bail!(
                    "brain's data folder is inside {sync}, which is synced off this computer: \
                     money records stay on it, so set BRAIN_HOME to a folder outside it"
                );
            }
        }
        Ok(())
    }

    /// Whether the live record holds any transaction, in any account. The daily copies and kept
    /// stores are not looked at.
    pub fn holds_records(&self) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM money_transactions)", [], |r| {
                r.get(0)
            })?)
    }

    /// Whether the person's assistant may read money's totals: only on its own yes, and only
    /// while money is on.
    pub fn assistant(&self) -> anyhow::Result<bool> {
        Ok(self.switch()? == Switch::On && self.setting(ASSISTANT)?.as_deref() == Some("on"))
    }

    /// Keeps the person's answer on the assistant reading totals. A yes is refused unless
    /// money is on, checked in the same change that keeps it, so an off between the window and
    /// the yes wins. Off holds after a restore, as `set_switch` says.
    pub fn set_assistant(&self, on: bool) -> anyhow::Result<()> {
        if !on {
            return self.off(&[ASSISTANT]);
        }
        self.transaction(|| {
            self.must_be_on()?;
            self.conn.execute(
                "INSERT INTO money_settings(key, value) VALUES (?1, 'on')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [ASSISTANT],
            )?;
            Ok(())
        })
    }

    /// Writes each of `keys` off in one statement here, then in one pass over every copy and
    /// archived store: one that cannot be changed does not keep the rest from it.
    fn off(&self, keys: &[&str]) -> anyhow::Result<()> {
        let sql = format!(
            "INSERT INTO money_settings(key, value) VALUES {}
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            vec!["(?, 'off')"; keys.len()].join(", ")
        );
        self.conn.execute(&sql, rusqlite::params_from_iter(keys))?;
        self.in_every_copy("money_settings", |copy| {
            copy.execute(&sql, rusqlite::params_from_iter(keys))
        })
        .map_err(|e| {
            e.context(
                "it is off here, but a copy or kept store could not be checked or changed and may \
                 still say on; run this again to finish",
            )
        })?;
        Ok(())
    }

    /// Keeps the person's answer. Off takes the assistant's yes with it, in one statement, so
    /// money on again does not bring it back, and both reach every copy. A record restored from a
    /// copy takes them from the lost record, and waits for a new yes to each where that does not
    /// read whole or is gone. What was imported stays until it is removed.
    pub fn set_switch(&self, on: bool) -> anyhow::Result<()> {
        if !on {
            return self.off(&[SWITCH, ASSISTANT]);
        }
        self.must_not_sync()?;
        self.conn.execute(
            "INSERT INTO money_settings(key, value) VALUES (?1, 'on')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [SWITCH],
        )?;
        Ok(())
    }

    /// Removes the records of `account`, or every record with `None`, here, from the live
    /// write ahead log, and then in every daily copy and archived store. Rules and mappings hold
    /// no figure and stay.
    pub fn remove(&self, account: Option<&str>) -> anyhow::Result<Removed> {
        self.remove_with(account, |conn| db::wal_emptied(conn, "main"))
    }

    /// `remove`, with `empty_log` emptying the live log. Once the live rows are gone, the log
    /// and the copies are both tried, whichever fails, and what was not done is said after.
    /// Public for a test that makes the log fail; nothing else calls it.
    #[doc(hidden)]
    pub fn remove_with(
        &self,
        account: Option<&str>,
        empty_log: impl FnOnce(&Connection) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Removed> {
        let account = account.map(account_label).transpose()?;
        let account = account.as_deref();
        let records = self.transaction(|| Ok(remove_in(&self.conn, account)?))?;
        let log = empty_log(&self.conn);
        let copies = self.in_every_copy("money_transactions", |copy| remove_in(copy, account));
        let mut not_done = Vec::new();
        match &log {
            Err(e) => not_done.push(format!("brain could not empty its live log ({e:#})")),
            Ok(false) => not_done.push(
                "old pages of removed records are still in its live log while another brain \
                 process reads it"
                    .into(),
            ),
            Ok(true) => {}
        }
        if let Err(e) = &copies {
            not_done.push(format!(
                "a copy or kept store could not be checked or changed and may still hold \
                 records ({e:#})"
            ));
        }
        if copies.is_err() || log.is_err() {
            anyhow::bail!(
                "{records} records were removed here, but {}; run this again to finish",
                not_done.join(", and ")
            );
        }
        Ok(Removed {
            records,
            log_emptied: log?,
        })
    }

    /// Runs `work` in every copy and archived store holding `table`, after the live change
    /// committed, so one brought back never undoes it.
    fn in_every_copy(
        &self,
        table: &str,
        work: impl Fn(&Connection) -> rusqlite::Result<usize>,
    ) -> anyhow::Result<usize> {
        let outcome = scrub::in_every_target(&self.data, &[table], |conn| {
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

/// Removes the records, and the mark that a layout of theirs was warned about, so a layout
/// read again is warned about again.
fn remove_in(conn: &Connection, account: Option<&str>) -> rusqlite::Result<usize> {
    match account {
        Some(account) => {
            conn.execute(
                "UPDATE money_layouts SET warned = 0 WHERE account = ?1",
                [account],
            )?;
            conn.execute(
                "DELETE FROM money_transactions WHERE account = ?1",
                [account],
            )
        }
        None => {
            conn.execute("UPDATE money_layouts SET warned = 0", [])?;
            conn.execute("DELETE FROM money_transactions", [])
        }
    }
}
