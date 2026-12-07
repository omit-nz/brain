//! What every command that writes a note does once it has written: record it as brain's, and see
//! that search finds it before the command replies. A command indexes the note itself when
//! `writer.lock` is free and otherwise leaves it to the daemon, which it waits for briefly.

use std::time::{Duration, Instant};

use brain_index::Index;
use brain_index::Made;
use brain_index::store::{Store, Updating};
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::service;
use jiff::Timestamp;
use jiff::civil::Date;

use crate::daemon;

/// Where a save stands when the command replies.
pub enum Settled {
    /// Search finds it.
    Found,
    /// Brain has yet to index it; `daemon` says whether one runs to do so.
    Later { daemon: bool },
    /// The note is saved but brain could not record it as its own.
    Unrecorded(String),
}

impl Settled {
    /// What the command tells the person, none when search already finds the note.
    pub fn line(&self) -> Option<String> {
        match self {
            Settled::Found => None,
            Settled::Later { daemon: true } => {
                Some("Saved. Search will find it once brain has indexed it.".into())
            }
            Settled::Later { daemon: false } => Some(format!(
                "Saved. Search will find it once brain has indexed it. {}.",
                service::HOW_TO_START
            )),
            Settled::Unrecorded(why) => {
                Some(format!("Saved, but brain could not record it: {why}"))
            }
        }
    }
}

/// How long a save waits for the daemon's index row.
const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);

/// Records the note `made` and, when no one else is writing the index, indexes it. Never an
/// error: the note is on disk either way.
pub fn after_write(
    dirs: &Dirs,
    vault: &Vault,
    made: &Made<'_>,
    now: Timestamp,
    today: Date,
) -> Settled {
    let daemon = daemon::running(dirs);
    let later = || Settled::Later { daemon };
    let unrecorded = |e: anyhow::Error| match e.downcast_ref::<Updating>() {
        Some(_) => later(),
        None => Settled::Unrecorded(format!("{e:#}")),
    };
    let held = match Lock::try_acquire(&daemon::writer_lock(dirs)) {
        Ok(held) => held,
        Err(e) => return unrecorded(e.into()),
    };
    match held {
        Some(_held) => {
            let mut idx = match daemon::writer_index(dirs, vault, now) {
                Ok(idx) => idx,
                Err(e) => return unrecorded(e),
            };
            let mut store = match Store::open(&dirs.data) {
                Ok(store) => store,
                Err(e) => return unrecorded(e),
            };
            // A first command in a vault finds no record of it until a pass has made one.
            match store.vault_here(&vault.root) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    if let Err(e) = idx.reindex(vault, now) {
                        return unrecorded(e);
                    }
                }
                Err(e) => return unrecorded(e),
            }
            // Recorded before the pass, so identity matching never hands this new file to a
            // record that last held its path.
            if let Err(e) = store.saved(vault, made, now, today) {
                return unrecorded(e);
            }
            match idx.reindex(vault, now) {
                Ok(r) => {
                    daemon::forget(dirs, &r, now);
                    Settled::Found
                }
                Err(_) => later(),
            }
        }
        None => {
            let saved = Store::open(&dirs.data).and_then(|mut s| s.saved(vault, made, now, today));
            if let Err(e) = saved {
                return unrecorded(e);
            }
            if daemon && waited(dirs, made) {
                Settled::Found
            } else {
                later()
            }
        }
    }
}

/// Whether the daemon indexed the note as `made` wrote it, within the wait.
fn waited(dirs: &Dirs, made: &Made<'_>) -> bool {
    let wait = daemon::test_ms("BRAIN_TEST_SAVE_WAIT_MS").unwrap_or(WAIT);
    let Ok(idx) = Index::open(&dirs.data) else {
        return false;
    };
    let until = Instant::now() + wait;
    loop {
        if idx.holds(&made.id, &made.hash).unwrap_or(false) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(POLL);
    }
}
