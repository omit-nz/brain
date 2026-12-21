//! brain's own store: vaults, sources, a record per note, what the person told brain about it,
//! and its history. It is never rebuilt, so it syncs every commit and is copied before a migration.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use brain_note::mark;
use brain_platform::fs::FileId;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use uuid::Uuid;

pub use crate::copies::Restored;
use crate::copies::{self, Copied};
use crate::db::{self, Durability};
use crate::files;
use crate::identity::hashed_path;
use crate::reindex::new_vault;
use crate::vaults::{self, Recognised};

/// How often sharing has been turned off.
const SHARE_OFFS: &str = "share.offs";
/// The days a restored store never saw, as `<the copy's day> <the restore's day>`.
pub(crate) const RESTORED_GAP: &str = "restored.gap";
/// The notice the upgrade leaves of the notes a release before the shared folder shared only
/// because they said nothing.
pub const SILENT_SHARED: &str = "silent_shared";
/// The notice that the daemon followed the notes folder to a new place.
pub const MOVED: &str = "moved";
/// The notice that a pass cannot tell which folder is the vault, so no note is read until a
/// person says.
pub const DOUBT: &str = "doubt";
/// The notice that brain lost its record of hours and brought it back from a copy or anew.
pub const HOURS_RESTORED: &str = "hours_restored";
/// The notice that the upgrade could not read a file of an earlier release and set it aside.
pub const LEGACY_UNREADABLE: &str = "legacy_unreadable";
/// The notice that an earlier release ran again after the upgrade, and what it wrote was kept
/// out of brain's record.
pub const LEGACY_WRITTEN: &str = "legacy_written";
/// The notice that not all that keeps things from being read or recorded could be had from a
/// record brain lost or could not read. Nobody is recorded while it is there, until the person
/// answers it.
pub const FENCE_LOSS: &str = "fence_loss";
/// Every notice there is, in the order a door says them.
pub const NOTICES: [&str; 7] = [
    SILENT_SHARED,
    MOVED,
    DOUBT,
    HOURS_RESTORED,
    LEGACY_UNREADABLE,
    LEGACY_WRITTEN,
    FENCE_LOSS,
];

/// A place a notice is said, once at each.
#[derive(Debug, Clone, Copy)]
pub enum Door {
    Status,
    Session,
}

/// The `meta` key holding the text of the notice `kind`.
pub(crate) fn notice_key(kind: &str) -> String {
    format!("notice.{kind}")
}

/// The `meta` key that says `door` has said the notice `kind`.
pub(crate) fn said_key(kind: &str, door: Door) -> String {
    let door = match door {
        Door::Status => "status",
        Door::Session => "session",
    };
    format!("{}.said.{door}", notice_key(kind))
}

/// Forgets that either door said the notice `kind`, so each says it again.
pub(crate) fn unsay(conn: &Connection, kind: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM meta WHERE key IN (?1, ?2)",
        [Door::Status, Door::Session].map(|door| said_key(kind, door)),
    )?;
    Ok(())
}

/// Leaves the notice `kind` to be said once at each door, whatever was said of it before.
pub(crate) fn raise_anew(conn: &Connection, kind: &str, text: &str) -> rusqlite::Result<()> {
    unsay(conn, kind)?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
        [&notice_key(kind), text],
    )?;
    Ok(())
}

pub const MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "store",
    steps: &[
        (
            "0001_store",
            include_str!("../migrations/store/0001_store.sql"),
        ),
        (
            "0002_shown",
            include_str!("../migrations/store/0002_shown.sql"),
        ),
        (
            "0003_people",
            include_str!("../migrations/store/0003_people.sql"),
        ),
        (
            "0004_narrow_indexes",
            include_str!("../migrations/store/0004_narrow_indexes.sql"),
        ),
        (
            "0005_floors_callers_stamps",
            include_str!("../migrations/store/0005_floors_callers_stamps.sql"),
        ),
        (
            "0006_callers_tool",
            include_str!("../migrations/store/0006_callers_tool.sql"),
        ),
        (
            "0007_gone_times",
            include_str!("../migrations/store/0007_gone_times.sql"),
        ),
        (
            "0008_gone_has_a_time",
            include_str!("../migrations/store/0008_gone_has_a_time.sql"),
        ),
    ],
};

/// The step that mends the gone times earlier releases left, which the fold runs on its copy of
/// brain 0.9.0's store: `brain.db` refuses the rows as that release left them.
pub(crate) const GONE_TIMES: &str = MIGRATIONS.steps[6].1;

/// The steps of brain 0.9.0's own store: the first of `MIGRATIONS`, which a copy of one is
/// brought up to before it is folded.
pub const LEGACY_STORE_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: MIGRATIONS.namespace,
    steps: MIGRATIONS.steps.split_at(3).0,
};

/// Whether the two partial indexes `ensure_due_indexes` builds are in `schema`: `main` on the
/// store's own connection, `store` on an index connection that has it attached.
pub(crate) fn due_indexes_present(conn: &Connection, schema: &str) -> rusqlite::Result<bool> {
    debug_assert!(matches!(schema, "main" | "store"));
    let count: i64 = conn.query_row(
        &format!(
            "SELECT count(*) FROM {schema}.sqlite_master \
             WHERE type = 'index' AND name IN ('notes_review', 'notes_said')"
        ),
        [],
        |r| r.get(0),
    )?;
    Ok(count == 2)
}

/// Builds the partial indexes `due` and `written_since` search by, on the store's `notes`. They
/// are not a migration: a release that has the store at its schema version keeps reading it, and a
/// migration would lock it out. The names `notes_review` and `notes_said` are reserved outside
/// the migrations. Best effort, from the one writer's start: a store that is busy, read-only or
/// full is left without them, `brain status` says so, and the next start tries again.
pub(crate) fn ensure_due_indexes(conn: &Connection) {
    if due_indexes_present(conn, "main") == Ok(true) {
        return;
    }
    let _ = conn.busy_timeout(Duration::from_millis(100));
    let _ = Transaction::new_unchecked(conn, TransactionBehavior::Immediate).and_then(|tx| {
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS notes_review ON notes(review) WHERE review IS NOT NULL;
             CREATE INDEX IF NOT EXISTS notes_said ON notes(said) WHERE said IS NOT NULL;",
        )?;
        tx.commit()
    });
    let _ = conn.busy_timeout(Duration::from_millis(db::BUSY_MS));
}

/// The store does not exist yet: brain is still making it.
#[derive(Debug)]
pub struct Updating;

impl fmt::Display for Updating {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("brain is updating its record of your notes")
    }
}

impl std::error::Error for Updating {}

/// How long a gone note that held what the person told brain is named before its paths are
/// hashed.
pub const NAMED_FOR: SignedDuration = SignedDuration::from_hours(24 * 7);

/// A gone note that held what the person told brain, named until `NAMED_FOR` has passed.
#[derive(Debug)]
pub struct Lost {
    pub id: Uuid,
    pub path: String,
    /// What they told brain of it: "confirmed", "given a review date", "owned" or "used to
    /// correct another note".
    pub what: Vec<&'static str>,
    pub gone_at: Timestamp,
}

/// A gone record whose path is still kept.
pub(crate) struct Gone {
    pub lost: Lost,
    /// Whether the traces of it were purged.
    pub purged: bool,
}

impl Gone {
    pub(crate) fn named(&self, now: Timestamp) -> bool {
        !self.lost.what.is_empty() && now < self.lost.gone_at + NAMED_FOR
    }
}

/// A move of a note's record. A record is here, then missed once, then gone, and may come back from
/// either. Beside that it may owe a purge of its traces, here or gone, and a gone one that owes none
/// may have its path hashed.
pub(crate) enum Move<'a> {
    /// No pass saw its file: here, and not missed yet.
    Missed,
    /// Missed a second time: gone at this time, and owed a purge from then unless already owed.
    Gone(&'a str),
    /// Gives up its path, from any state, so another record can take it before this one has its
    /// next.
    Lifted,
    /// Lifted, and now here at this path. A purge it is owed stays owed: that is for the traces of
    /// what it was, and may be for a secret or for text that was shared.
    Here(&'a str),
    /// Gone and purged: its path becomes this hash.
    Hashed(&'a str),
    /// Its traces are owed a purge from this time. One already owed keeps its first time.
    Owed(&'a str),
    /// Its traces were purged. One owed nothing stays so.
    Purged,
}

/// Makes `to` of the record `id` in `notes` (the store's table as `conn` names it). It is the one
/// writer of `here`, `missed`, `gone_at`, `purge_owed_at`, `path` and `path_hashed` once a record is
/// made. A record in no state `to` is made from is left as it is and is an error, so the write it is
/// part of is taken back.
pub(crate) fn make(conn: &Connection, notes: &str, id: &str, to: &Move<'_>) -> anyhow::Result<()> {
    let (set, from, value) = match *to {
        Move::Missed => ("missed = 1", "here = 1 AND missed = 0", None),
        Move::Gone(at) => (
            "here = 0, missed = 0, gone_at = ?2, shown_under = NULL,
             purge_owed_at = coalesce(purge_owed_at, ?2)",
            "here = 1 AND missed = 1",
            Some(at),
        ),
        Move::Lifted => ("path = char(0) || id", "path <> char(0) || id", None),
        Move::Here(path) => (
            "path = ?2, path_hashed = 0, here = 1, missed = 0, gone_at = NULL",
            "path = char(0) || id",
            Some(path),
        ),
        Move::Hashed(path) => (
            "path = ?2, path_hashed = 1",
            "here = 0 AND path_hashed = 0 AND purge_owed_at IS NULL",
            Some(path),
        ),
        Move::Owed(at) => ("purge_owed_at = ?2", "purge_owed_at IS NULL", Some(at)),
        Move::Purged => ("purge_owed_at = NULL", "purge_owed_at IS NOT NULL", None),
    };
    let rows = conn.execute(
        &format!("UPDATE {notes} SET {set} WHERE id = ?1 AND {from}"),
        params_from_iter([Some(id), value].into_iter().flatten()),
    )?;
    let settled = matches!(to, Move::Owed(_) | Move::Purged);
    anyhow::ensure!(
        rows == 1 || settled,
        "the record {id} is not one where {from}"
    );
    Ok(())
}

/// `NOT INDEXED`: the path index would walk every record to return the few gone ones.
pub(crate) fn gone_sql(notes: &str) -> String {
    format!(
        "SELECT n.id, n.path, n.gone_at, n.purge_owed_at IS NULL, n.confirmed IS NOT NULL,
                n.review IS NOT NULL, n.owner IS NOT NULL,
                EXISTS (SELECT 1 FROM supersessions s
                        WHERE s.from_note = n.id AND s.state = 'accepted'
                          AND s.kind IN ('corrects', 'supersedes'))
         FROM {notes} n NOT INDEXED
         WHERE n.here = 0 AND n.path_hashed = 0 AND n.gone_at IS NOT NULL
         ORDER BY n.path"
    )
}

/// The gone records of `notes` (the store's table as `conn` names it) whose paths are kept.
pub(crate) fn gone(conn: &Connection, notes: &str) -> anyhow::Result<Vec<Gone>> {
    let mut st = conn.prepare(&gone_sql(notes))?;
    let rows = st.query_map([], |r| {
        let told: [bool; 4] = [r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?];
        let words = [
            "confirmed",
            "given a review date",
            "owned",
            "used to correct another note",
        ];
        Ok((
            crate::record_id(r, 0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, bool>(3)?,
            told.iter()
                .zip(words)
                .filter(|(t, _)| **t)
                .map(|(_, w)| w)
                .collect(),
        ))
    })?;
    rows.map(|row| {
        let (id, path, gone_at, purged, what) = row?;
        Ok(Gone {
            lost: Lost {
                id,
                path,
                what,
                gone_at: gone_at.parse()?,
            },
            purged,
        })
    })
    .collect()
}

pub struct Store {
    pub(crate) conn: Connection,
    pub(crate) data: PathBuf,
}

impl Store {
    /// Opens the store in `data`. Only the upgrade and setup make one, so a store not yet made
    /// here, or missing, is `Updating`, and nothing is made.
    pub fn open(data: &Path) -> anyhow::Result<Store> {
        if !data.join(files::BRAIN_MADE).exists() {
            return Err(Updating.into());
        }
        let conn = db::open_existing(&data.join(files::BRAIN), MIGRATIONS, Durability::Full)?
            .ok_or(Updating)?;
        Ok(Store {
            conn,
            data: data.to_path_buf(),
        })
    }

    /// The store as it is, for a caller that must neither make nor migrate it and cannot wait
    /// long: one not yet made here, missing or behind is `Updating`, and a lock held past `busy`
    /// is an error.
    pub fn open_current(data: &Path, busy: Duration) -> anyhow::Result<Store> {
        if !data.join(files::BRAIN_MADE).exists() {
            return Err(Updating.into());
        }
        let conn = db::open_current(&data.join(files::BRAIN), MIGRATIONS, Durability::Full, busy)?;
        Ok(Store {
            conn,
            data: data.to_path_buf(),
        })
    }

    /// SQLite's `synchronous` on this connection: 2 is a sync at every commit.
    #[doc(hidden)]
    pub fn synchronous_mode(&self) -> rusqlite::Result<i64> {
        self.conn.query_row("PRAGMA synchronous", [], |r| r.get(0))
    }

    /// The id of the vault row whose path is `root`, and whether brain made the folder.
    pub fn vault_at(&self, root: &Path) -> anyhow::Result<Option<(Uuid, bool)>> {
        let row: Option<(String, bool)> = self
            .conn
            .query_row(
                "SELECT id, made FROM vaults WHERE path = ?1",
                [root.to_string_lossy()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(id, made)| Ok((id.parse()?, made))).transpose()
    }

    /// Which of the vaults on record the folder at `root` is.
    pub fn recognise(&self, root: &Path) -> anyhow::Result<Recognised> {
        vaults::look(&self.conn, "main", root)
    }

    /// Points the vault `vault` at `root`, the very folder it was at, which has the folder
    /// identity `identity`, keeping where it was.
    pub fn follow_to(&self, vault: &str, root: &Path, identity: &str) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        vaults::rebind(&tx, "main", vault, root, Some(identity), false)?;
        tx.commit()?;
        Ok(())
    }

    /// Points the vault `vault` at the folder at `root` as it is now, reading its files again unless it is the
    /// very folder recorded.
    pub fn move_vault(&self, vault: &str, root: &Path) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        vaults::move_to(&tx, "main", vault, root)?;
        tx.commit()?;
        Ok(())
    }

    /// The folder identity every pass keeps for the vault `vault`, when the system gives one.
    pub fn vault_identity(&self, vault: &str) -> anyhow::Result<Option<String>> {
        Ok(self.conn.query_row(
            "SELECT fs_identity FROM vaults WHERE id = ?1",
            [vault],
            |r| r.get(0),
        )?)
    }

    /// Leaves the notice `kind` to be said once at each door, whatever was said of it before.
    pub fn notify(&self, kind: &str, text: &str) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        raise_anew(&tx, kind, text)?;
        tx.commit()?;
        Ok(())
    }

    /// Leaves the notice `kind` unless it already says `text`, so a pass that fails the same way
    /// every few seconds is said once.
    pub fn raise(&self, kind: &str, text: &str) -> anyhow::Result<()> {
        if self.meta(&notice_key(kind))?.as_deref() == Some(text) {
            return Ok(());
        }
        self.notify(kind, text)
    }

    /// Takes the notice `kind` back, said or not: what it told no longer holds.
    pub fn withdraw(&self, kind: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "DELETE FROM meta WHERE key IN (?1, ?2, ?3)",
            [
                notice_key(kind),
                said_key(kind, Door::Status),
                said_key(kind, Door::Session),
            ],
        )?;
        Ok(())
    }

    /// The id of the record of the vault at `root`: the one that records that very folder or is
    /// at that path, failing that the one its mark names, failing that the one that left the path
    /// last.
    pub fn vault_id(&self, root: &Path) -> anyhow::Result<Option<String>> {
        match self.vault_here(root)? {
            Some(id) => Ok(Some(id)),
            None => self.meta(&vaults::left_key(&root.to_string_lossy())),
        }
    }

    /// The vault the folder at `root` is by its identity, its path or its mark: a path a vault
    /// only left says nothing of a folder that is there now, and a copy carries its original's
    /// mark, so a mark answers only where `recognise` takes the folder for that vault.
    pub fn vault_here(&self, root: &Path) -> anyhow::Result<Option<String>> {
        if let Some(id) = vaults::by_folder(&self.conn, "main", root)? {
            return Ok(Some(id));
        }
        // Without a mark `recognise` may read every note under the folder.
        if matches!(mark::read(root), Ok(Some(_)))
            && let Recognised::Rebind(id) = self.recognise(root)?
        {
            return Ok(Some(id));
        }
        Ok(None)
    }

    /// The paths of the vault `id`: where it is, then every place it was at before.
    pub fn vault_paths(&self, id: &str) -> anyhow::Result<Vec<String>> {
        let at = self
            .conn
            .query_row("SELECT path FROM vaults WHERE id = ?1", [id], |r| r.get(0))?;
        let mut paths = vaults::was(&self.conn, "main", id)?;
        paths.retain(|p| *p != at);
        paths.insert(0, at);
        // A vault whose path another took is at none.
        paths.retain(|p: &String| !p.is_empty());
        Ok(paths)
    }

    /// Starts a record for the folder at `root`, which the person said is none brain holds.
    pub fn new_record(&self, root: &Path) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        new_vault(&tx, "main", root, None)?;
        tx.commit()?;
        Ok(())
    }

    /// The folder of the vault `id` that what an AI writes is saved in, relative to its root.
    pub fn save_folder(&self, id: &str) -> anyhow::Result<PathBuf> {
        let held: String =
            self.conn
                .query_row("SELECT save_folder FROM vaults WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
        Ok(held.into())
    }

    /// Shares `folder` of the vault `vault`, asked for when sharing had been turned off `offs`
    /// times: nothing, and `false`, when it has been turned off since. `kept` is written in the same
    /// commit, so a stop never leaves a grant with the window still open on record. A person's yes
    /// in a window is the one reason to, so the daemon is the one caller.
    pub fn grant_share(
        &self,
        vault: &str,
        folder: &str,
        offs: u64,
        kept: &[(&str, &str)],
    ) -> anyhow::Result<bool> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if self.share_offs()? != offs {
            return Ok(false);
        }
        let rows = tx.execute(
            "UPDATE vaults SET shared_folder = ?1 WHERE id = ?2",
            params![folder, vault],
        )?;
        anyhow::ensure!(rows == 1, "brain has no record of this vault");
        for (key, value) in kept {
            self.set_meta(key, value)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Shares nothing of any vault, and counts that it was asked: a count, so no clock decides
    /// whether a yes was asked for before it.
    pub fn clear_share(&self) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        tx.execute("UPDATE vaults SET shared_folder = NULL", [])?;
        self.set_meta(SHARE_OFFS, &(self.share_offs()? + 1).to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// How often sharing has been turned off.
    pub fn share_offs(&self) -> anyhow::Result<u64> {
        Ok(self
            .meta(SHARE_OFFS)?
            .map(|n| n.parse())
            .transpose()?
            .unwrap_or(0))
    }

    pub fn meta(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Sets several keys in one commit, so a stop leaves all of them or none.
    pub fn set_metas(&self, pairs: &[(&str, &str)]) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (key, value) in pairs {
            self.set_meta(key, value)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records that the traces of these notes were purged, so no later pass asks again.
    pub fn mark_purged(&self, ids: &[Uuid]) -> anyhow::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            make(&tx, "notes", &id.to_string(), &Move::Purged)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The gone records whose seven days of being named have passed, whose paths are due to be
    /// hashed once their traces are purged.
    pub fn due_for_hashing(&self, now: Timestamp) -> anyhow::Result<Vec<Uuid>> {
        Ok(gone(&self.conn, "notes")?
            .into_iter()
            .filter(|g| now >= g.lost.gone_at + NAMED_FOR)
            .map(|g| g.lost.id)
            .collect())
    }

    /// Replaces the paths of each of `ids` that is gone, purged and no longer named, in its record
    /// and its history, by their hashes, so it can still return by its bytes. How many.
    pub fn hash_gone_paths(&self, ids: &[Uuid], now: Timestamp) -> anyhow::Result<usize> {
        // It reads before it writes, so it takes the write first and waits its turn.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let due: Vec<Lost> = gone(&tx, "notes")?
            .into_iter()
            .filter(|g| g.purged && !g.named(now) && ids.contains(&g.lost.id))
            .map(|g| g.lost)
            .collect();
        for lost in &due {
            let id = lost.id.to_string();
            make(&tx, "notes", &id, &Move::Hashed(&hashed_path(&lost.path)))?;
            let paths: Vec<(i64, Option<String>, Option<String>)> = tx
                .prepare("SELECT id, old_path, new_path FROM history WHERE note = ?1")?
                .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            for (row, old, new) in paths {
                tx.execute(
                    "UPDATE history SET old_path = ?1, new_path = ?2 WHERE id = ?3",
                    params![old.as_deref().map(hashed), new.as_deref().map(hashed), row],
                )?;
            }
        }
        tx.commit()?;
        if !due.is_empty() {
            db::forget_wal(&self.conn, "main")?;
        }
        Ok(due.len())
    }
}

/// `path` hashed, unless it is one already: the history of a record that came back and went
/// again holds the hashes of its earlier paths.
fn hashed(path: &str) -> String {
    if path.starts_with("sha256:") {
        path.to_owned()
    } else {
        hashed_path(path)
    }
}

/// The store's daily copies.
const COPIED: Copied<'static> = Copied {
    file: files::BRAIN,
    dir: files::BRAIN_COPIES,
    label: "notes",
};

/// Makes today's copy of the store in its copies folder, as `copies::copy_today` does. `true`
/// when it made one. With no store it does nothing, so a lost one never rotates its copies away.
pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool> {
    if !data.join(files::BRAIN).is_file() {
        return Ok(false);
    }
    let open = || Ok(Store::open_current(data, Duration::from_secs(5))?.conn);
    // A change waits until the copy is in place, so it is in the copy or the copy is there for
    // its scrub to find: a removal never lands between the copy's read and its rename.
    let mut held = None;
    let made = copies::copy_today(data, &COPIED, today, || {
        let hold = open()?;
        hold.execute_batch("BEGIN IMMEDIATE")
            .context("copying brain's record of your notes")?;
        held = Some(hold);
        open()
    })?;
    drop(held);
    Ok(made)
}

/// Renames a store SQLite cannot read whole, with its `-wal` and `-shm`, to a name of its own, so
/// a copy can take its place and nothing of it is lost.
pub(crate) fn move_unreadable_aside(data: &Path, now: Timestamp) -> anyhow::Result<()> {
    copies::move_unreadable_aside(data, files::BRAIN, now)
}

/// The unreadable stores set aside in `data`, by name.
pub fn set_aside(data: &Path) -> Vec<String> {
    copies::set_aside(data, files::BRAIN)
}

/// Puts the highest numbered copy that reads whole in place of a lost store, migrated to this release's
/// schema beside the store and never in its copies folder, and with no shared folder (spec:
/// "never restored from a copy"). The index is kept: a pass drops every row whose record the copy
/// lacks. What keeps things from being read or recorded is put back as `fold::fail_closed` does,
/// before the file has its name, so no door and no writer's start sees it without.
pub fn restore(data: &Path, today: Date) -> anyhow::Result<Restored> {
    let sessions = crate::sessions::BRAIN_SESSIONS_MIGRATIONS;
    restore_with(data, today, &[MIGRATIONS, sessions])
}

/// `restore`, migrating the copy to each of `migrations` in turn: every namespace of the file.
pub(crate) fn restore_with(
    data: &Path,
    today: Date,
    migrations: &[&db::Migrations],
) -> anyhow::Result<Restored> {
    copies::restore(data, &COPIED, migrations, |conn, copy_day| {
        let tx = conn.unchecked_transaction()?;
        crate::fold::fail_closed(data, &tx, copy_day, today)?;
        Ok(tx.commit()?)
    })
}

/// What a record brought back from `copy_day` says before anything reads it: nothing is shared,
/// and the days up to `today` are ones it never saw, as are any it already said.
pub(crate) fn mark_restored(
    conn: &Connection,
    copy_day: Date,
    today: Date,
) -> rusqlite::Result<()> {
    stop_sharing(conn)?;
    let unseen = format!("{copy_day} {today}");
    conn.execute(
        "INSERT OR IGNORE INTO meta(key, value) VALUES (?1, ?2)",
        params![RESTORED_GAP, unseen],
    )?;
    widen_gap(conn, &unseen)
}

/// The days `brain.db` says it never saw, as `mark_restored` wrote them.
pub(crate) fn gap(conn: &Connection) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        [RESTORED_GAP],
        |r| r.get(0),
    )
    .optional()
}

/// Widens the gap there to also cover `other`.
pub(crate) fn widen_gap(conn: &Connection, other: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meta SET value = min(substr(value, 1, 10), substr(?2, 1, 10))
             || ' ' || max(substr(value, 12), substr(?2, 12))
         WHERE key = ?1",
        params![RESTORED_GAP, other],
    )?;
    Ok(())
}

/// Shares nothing of any vault.
pub(crate) fn stop_sharing(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("UPDATE vaults SET shared_folder = NULL", [])?;
    Ok(())
}

/// A file identity as the store's `volume`, `file_id` and `birth_ns` columns hold it: all three or
/// none. SQLite holds no unsigned or 128-bit integer, so the volume is its bits as an `i64`, the
/// file id 16 big-endian bytes, and a birth time beyond an `i64` of nanoseconds stores nothing.
pub fn file_columns(file: Option<FileId>) -> (Option<i64>, Option<Vec<u8>>, Option<i64>) {
    let Some((f, birth)) = file.and_then(|f| Some((f, i64::try_from(f.birth_ns).ok()?))) else {
        return (None, None, None);
    };
    (
        Some(f.volume as i64),
        Some(f.file.to_be_bytes().to_vec()),
        Some(birth),
    )
}

/// The file identity `file_columns` stored, or none.
pub fn file_from_columns(
    volume: Option<i64>,
    file: Option<Vec<u8>>,
    birth_ns: Option<i64>,
) -> Option<FileId> {
    Some(FileId {
        volume: volume? as u64,
        file: u128::from_be_bytes(file?.try_into().ok()?),
        birth_ns: birth_ns?.into(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rusqlite::Connection;

    use super::{MIGRATIONS, Move, due_indexes_present, ensure_due_indexes, make};
    use crate::db::{self, Durability};
    use crate::files;

    /// A store of one record, `n`, with `set` made true of it.
    fn one_record(set: &str) -> Connection {
        let conn = db::open_memory().unwrap();
        for (_, sql) in MIGRATIONS.steps {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute_batch(&format!(
            "INSERT INTO vaults VALUES ('v', '/v', NULL, 'saved', NULL, 0);
             INSERT INTO sources(id, vault, kind, name, path) VALUES (1, 'v', 'home', 'home', '');
             INSERT INTO notes(id, source, path, size, mtime_ns, file_hash, words_hash, here,
                               first_seen)
             VALUES ('n', 1, 'a.md', 1, 1, x'00', x'00', 1, '2026-01-01');
             UPDATE notes SET {set};"
        ))
        .unwrap();
        conn
    }

    /// The record's path, here, missed, gone time and purge owed, each after a space.
    fn state(conn: &Connection) -> String {
        conn.query_row(
            "SELECT path || ' ' || here || ' ' || missed || ' ' || ifnull(gone_at, '-') || ' '
                 || ifnull(purge_owed_at, '-') FROM notes",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn refused(set: &str, to: &Move<'_>) {
        let conn = one_record(set);
        let before = state(&conn);
        assert!(make(&conn, "notes", "n", to).is_err(), "{set}");
        assert_eq!(state(&conn), before, "{set}");
    }

    const MISSED: &str = "missed = 1";
    const GONE: &str = "here = 0, gone_at = 'went'";

    #[test]
    fn a_note_is_missed_then_gone_then_here_again() {
        let conn = one_record("size = 1");
        let mut states = Vec::new();
        for to in [
            Move::Missed,
            Move::Gone("t1"),
            Move::Lifted,
            Move::Here("b.md"),
            Move::Owed("t2"),
            Move::Purged,
            Move::Purged,
        ] {
            make(&conn, "notes", "n", &to).unwrap();
            states.push(state(&conn).replace('\0', "lifted:"));
        }
        assert_eq!(
            states,
            [
                "a.md 1 1 - -",
                "a.md 0 0 t1 t1",
                "lifted:n 0 0 t1 t1",
                "b.md 1 0 - t1",
                "b.md 1 0 - t1",
                "b.md 1 0 - -",
                "b.md 1 0 - -",
            ]
        );
    }

    #[test]
    fn a_note_never_missed_is_not_made_gone() {
        refused("size = 1", &Move::Gone("t"));
    }

    #[test]
    fn a_gone_note_is_not_made_gone_again() {
        refused(GONE, &Move::Gone("t"));
    }

    #[test]
    fn a_note_missed_once_is_not_missed_again() {
        refused(MISSED, &Move::Missed);
    }

    #[test]
    fn a_gone_note_is_not_made_missed() {
        refused(GONE, &Move::Missed);
    }

    #[test]
    fn a_note_that_kept_its_path_is_not_put_at_another() {
        refused(GONE, &Move::Here("b.md"));
    }

    #[test]
    fn a_note_that_is_here_never_has_its_path_hashed() {
        refused("size = 1", &Move::Hashed("sha256:x"));
    }

    #[test]
    fn a_gone_note_owed_a_purge_never_has_its_path_hashed() {
        refused(
            "here = 0, gone_at = 'went', purge_owed_at = 'went'",
            &Move::Hashed("sha256:x"),
        );
    }

    #[test]
    fn a_read_only_store_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(files::BRAIN);
        drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
        let ro = db::open_read_only(&path).unwrap().unwrap();
        ensure_due_indexes(&ro);
        assert_eq!(due_indexes_present(&ro, "main"), Ok(false));
    }

    #[test]
    fn a_store_another_connection_is_writing_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(files::BRAIN);
        let conn = db::open(&path, MIGRATIONS, Durability::Full).unwrap();
        let writer = db::open(&path, MIGRATIONS, Durability::Full).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        ensure_due_indexes(&conn);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(due_indexes_present(&conn, "main"), Ok(false));
        let wait: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(wait, db::BUSY_MS as i64);
        writer.execute_batch("ROLLBACK").unwrap();
        ensure_due_indexes(&conn);
        assert_eq!(due_indexes_present(&conn, "main"), Ok(true));
    }

    #[test]
    fn a_full_store_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join(files::BRAIN), MIGRATIONS, Durability::Full).unwrap();
        conn.execute_batch(
            "INSERT INTO vaults VALUES ('v', '/v', NULL, 'saved', NULL, 0);
             INSERT INTO sources(id, vault, kind, name, path) VALUES (1, 'v', 'home', 'home', '');
             WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 199)
             INSERT INTO notes(id, source, path, size, mtime_ns, file_hash, words_hash, here,
                               first_seen, review, said)
             SELECT 'n' || i, 1, 'p' || i, 1, 1, x'00', x'00', 1, '2026-01-01',
                    '2026-12-' || (10 + i % 15), '2026-11-' || (10 + i % 15)
             FROM n;
             VACUUM;",
        )
        .unwrap();
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        conn.pragma_update(None, "max_page_count", pages).unwrap();
        ensure_due_indexes(&conn);
        assert_eq!(due_indexes_present(&conn, "main"), Ok(false));
        conn.pragma_update(None, "max_page_count", pages + 100)
            .unwrap();
        ensure_due_indexes(&conn);
        assert_eq!(due_indexes_present(&conn, "main"), Ok(true));
    }
}
