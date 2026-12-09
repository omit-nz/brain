//! What every command that writes a note does once it has written: record it as brain's, and see
//! that search finds it before the command replies. A command indexes the note itself when
//! `writer.lock` is free and otherwise leaves it to the daemon, which it waits for briefly.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use sha2::{Digest, Sha256};

use brain_index::store::{Store, Updating};
use brain_index::{Index, Noted};
use brain_index::{Link, Made};
use brain_note::{Note, Status, Vault};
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
                "Saved. Search will find it once brain has indexed it; {}.",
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
            // Recorded before the pass, so identity matching never hands this new file to a
            // record that last held its path.
            let recorded =
                Store::open(&dirs.data).and_then(|mut s| s.saved(vault, made, now, today));
            let indexed = idx.reindex(vault, now);
            if let Ok(r) = &indexed {
                daemon::forget(dirs, r, now);
            }
            match (recorded, indexed) {
                (Err(e), _) => unrecorded(e),
                (Ok(()), Ok(_)) => Settled::Found,
                (Ok(()), Err(_)) => later(),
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

/// Marks the note `target` names open or done in the record, whoever made it; the file is not
/// touched, and a status it already holds writes nothing.
pub fn close(
    dirs: &Dirs,
    vault: &Vault,
    target: &str,
    status: Status,
    today: Date,
    now: Timestamp,
) -> anyhow::Result<Noted> {
    let Fresh { noted, .. } = fresh(dirs, vault, target, now)?;
    Store::open(&dirs.data)?.set_status(&noted.note, status, today, now)?;
    Ok(noted)
}

/// Records that the note `from` names repeats, corrects or replaces the one `to` names; neither
/// file is touched. A row is what a correction means from then on, so before its first `corrects`
/// row a note's own `corrects:` line is recorded as one, and its mark is not lost.
#[allow(clippy::too_many_arguments)]
pub fn link(
    dirs: &Dirs,
    vault: &Vault,
    from: &str,
    kind: Link,
    to: &str,
    refuse: bool,
    today: Date,
    now: Timestamp,
) -> anyhow::Result<(Noted, Noted)> {
    anyhow::ensure!(
        !refuse || kind == Link::Supersedes,
        "refuse answers whether one note supersedes another, so its kind is supersedes"
    );
    let from = fresh(dirs, vault, from, now)?;
    let to = fresh(dirs, vault, to, now)?.noted;
    anyhow::ensure!(
        from.noted.note != to.note,
        "{} cannot be linked to itself",
        to.path
    );
    let mut store = Store::open(&dirs.data)?;
    if refuse {
        let index = Index::open(&dirs.data)?;
        for (over, target) in [(&from.noted, &to), (&to, &from.noted)] {
            anyhow::ensure!(
                !index.overtakes(&over.note, &target.note, today)?,
                "{} already overtakes {} by a line in a file, a correction or a copy, which a refusal cannot undo; change that instead",
                over.path,
                target.path
            );
        }
        store.refuse(&from.noted.note, &to.note, now)?;
        return Ok((from.noted, to));
    }
    if kind == Link::Corrects {
        let index = Index::open(&dirs.data)?;
        let told = index
            .links_told()?
            .iter()
            .any(|(f, k, _)| *f == from.noted.note && *k == Link::Corrects);
        let rel = Path::new(&from.noted.path);
        let line = Note::parse(rel, &from.bytes, vault.layout.place(rel)).corrects;
        if !told
            && let Some(named) = line
                .map(|l| index.corrected(&l, today))
                .transpose()?
                .flatten()
            && named != from.noted.note
        {
            store.link(&from.noted.note, Link::Corrects, &named, now)?;
        }
    }
    store.link(&from.noted.note, kind, &to.note, now)?;
    Ok((from.noted, to))
}

/// A note the person named, as brain has read it just now.
pub struct Fresh {
    pub noted: Noted,
    /// The file's text, which the index row holds.
    pub bytes: String,
}

/// The note `target` names, read after brain has: a command that acts on a note's words first
/// indexes it when `writer.lock` is free, and otherwise waits for the daemon to.
pub fn fresh(dirs: &Dirs, vault: &Vault, target: &str, now: Timestamp) -> anyhow::Result<Fresh> {
    if let Some(_held) = Lock::try_acquire(&daemon::writer_lock(dirs))? {
        let mut idx = daemon::writer_index(dirs, vault, now)?;
        let r = idx.reindex(vault, now)?;
        daemon::forget(dirs, &r, now);
    }
    let index = Index::open(&dirs.data)?;
    index.check(&vault.root)?;
    let noted = index
        .lookup(target)?
        .with_context(|| format!("no note is {target}"))?;
    let bytes = vault
        .read(Path::new(&noted.path))
        .map_err(|why| anyhow::anyhow!("{}: {}", noted.path, why.describe()))?;
    let hash: [u8; 32] = Sha256::digest(bytes.as_bytes()).into();
    let until = Instant::now() + daemon::test_ms("BRAIN_TEST_SAVE_WAIT_MS").unwrap_or(WAIT);
    while !index.holds(&noted.note, &hash)? {
        anyhow::ensure!(
            Instant::now() < until,
            "brain has not read the latest changes to {} yet; try again in a moment",
            noted.path
        );
        std::thread::sleep(POLL);
    }
    Ok(Fresh { noted, bytes })
}
