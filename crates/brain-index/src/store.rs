//! brain's own store: vaults, sources, a record per note, what the person told brain about it,
//! and its history. It is never rebuilt, so it syncs every commit and is copied before a migration.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use brain_note::mark;
use brain_platform::fs::{FileId, create_dir_private, remove, rename_within};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};
use uuid::Uuid;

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
/// Every notice there is, in the order a door says them.
pub const NOTICES: [&str; 3] = [SILENT_SHARED, MOVED, DOUBT];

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

pub const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/store/0001_store.sql"),
    include_str!("../migrations/store/0002_shown.sql"),
    include_str!("../migrations/store/0003_people.sql"),
];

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

/// The gone records of `notes` (the store's table as `conn` names it) whose paths are kept.
pub(crate) fn gone(conn: &Connection, notes: &str) -> anyhow::Result<Vec<Gone>> {
    let mut st = conn.prepare(&format!(
        "SELECT n.id, n.path, n.gone_at, n.purge_owed_at IS NULL, n.confirmed IS NOT NULL,
                n.review IS NOT NULL, n.owner IS NOT NULL,
                EXISTS (SELECT 1 FROM supersessions s
                        WHERE s.from_note = n.id AND s.state = 'accepted'
                          AND s.kind IN ('corrects', 'supersedes'))
         FROM {notes} n
         WHERE n.here = 0 AND n.path_hashed = 0 AND n.gone_at IS NOT NULL
         ORDER BY n.path"
    ))?;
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
}

impl Store {
    /// Opens the store in `data`. Only the upgrade and setup make one, so a missing store is
    /// `Updating`, and nothing is made.
    pub fn open(data: &Path) -> anyhow::Result<Store> {
        let conn = db::open_existing(&data.join(files::STORE), MIGRATIONS, Durability::Full)?
            .ok_or(Updating)?;
        Ok(Store { conn })
    }

    /// The store as it is, for a caller that must neither make nor migrate it and cannot wait
    /// long: a missing one or one behind is `Updating`, and a lock held past `busy` is an error.
    pub fn open_current(data: &Path, busy: Duration) -> anyhow::Result<Store> {
        let conn = db::open_current(&data.join(files::STORE), MIGRATIONS, busy)?;
        Ok(Store { conn })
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
        tx.execute(
            "DELETE FROM meta WHERE key IN (?1, ?2)",
            [said_key(kind, Door::Status), said_key(kind, Door::Session)],
        )?;
        self.set_meta(&notice_key(kind), text)?;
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
            tx.execute(
                "UPDATE notes SET purge_owed_at = NULL WHERE id = ?1",
                [id.to_string()],
            )?;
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
        let tx = self.conn.unchecked_transaction()?;
        let due: Vec<Lost> = gone(&tx, "notes")?
            .into_iter()
            .filter(|g| g.purged && !g.named(now) && ids.contains(&g.lost.id))
            .map(|g| g.lost)
            .collect();
        for lost in &due {
            let id = lost.id.to_string();
            tx.execute(
                "UPDATE notes SET path = ?1, path_hashed = 1 WHERE id = ?2",
                params![hashed_path(&lost.path), id],
            )?;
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

/// How many daily copies are kept.
const KEPT: usize = 7;

/// A file that holds what cannot be rebuilt, so it is copied each day and comes back from a copy.
pub struct Kept {
    pub file: &'static str,
    /// The folder of its copies.
    pub copies: &'static str,
    pub migrations: &'static [&'static str],
}

const STORE: Kept = Kept {
    file: files::STORE,
    copies: files::COPIES,
    migrations: MIGRATIONS,
};

/// `Kept::copy_today` of the store.
pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool> {
    STORE
        .copy_today(data, today, || Ok(Store::open(data)?.conn))
        .context("copying brain's record of your notes")
}

impl Kept {
    /// Makes a copy of the file `open` opens, numbered one above the highest there, unless that one
    /// is dated `today`; then removes all but the `KEPT` highest numbered, and any a cut run left
    /// half made. `true` when it made one. The number orders them, so a clock set wrong deletes none.
    pub fn copy_today(
        &self,
        data: &Path,
        today: Date,
        open: impl FnOnce() -> anyhow::Result<Connection>,
    ) -> anyhow::Result<bool> {
        let dir = data.join(self.copies);
        create_dir_private(&dir)?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().contains(".tmp.") {
                remove(&entry.path())?;
            }
        }
        let newest = copies(&dir)?.into_iter().next();
        let made = !newest.as_ref().is_some_and(|c| c.day == today);
        if made {
            let number = newest.map_or(1, |c| c.number + 1);
            let to = dir.join(format!("{number}.{today}.db"));
            db::vacuum_into(&open()?, &to)?;
        }
        for old in copies(&dir)?.into_iter().skip(KEPT) {
            remove(&old.path)?;
        }
        Ok(made)
    }

    /// What the name of an unreadable file set aside starts with.
    fn aside_prefix(&self) -> String {
        format!("{}.unreadable-", self.file)
    }

    /// Renames the file, when SQLite cannot read it whole, with its `-wal` and `-shm`, to a name of its own, so
    /// a copy can take its place and nothing of it is lost.
    pub fn move_unreadable_aside(&self, data: &Path, now: Timestamp) -> anyhow::Result<()> {
        if !unreadable(&data.join(self.file)) {
            return Ok(());
        }
        // The logs go first: a log left beside a missing file is deleted when another takes its place.
        const ENDS: [&str; 3] = ["-wal", "-shm", ""];
        let mut second = now.as_second();
        let name = loop {
            let name = format!("{}{second}", self.aside_prefix());
            let taken = ENDS
                .iter()
                .any(|end| fs::symlink_metadata(data.join(format!("{name}{end}"))).is_ok());
            if !taken {
                break name;
            }
            second += 1;
        };
        for end in ENDS {
            let from = format!("{}{end}", self.file);
            let to = format!("{name}{end}");
            match rename_within(data, Path::new(&from), Path::new(&to)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                moved => moved.with_context(|| format!("setting {from} aside"))?,
            }
        }
        Ok(())
    }

    /// The unreadable ones set aside in `data`, by name.
    pub fn set_aside(&self, data: &Path) -> Vec<String> {
        let prefix = self.aside_prefix();
        let mut names: Vec<String> = fs::read_dir(data)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix(&prefix)
                    .is_some_and(|second| second.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        names.sort();
        names
    }

    /// Puts the highest numbered copy that reads whole in place of a lost file, migrated to this
    /// release's schema beside the file and never among its copies, once `ready` has changed what may
    /// not come back. `ready` is given the copy's day.
    pub fn restore(
        &self,
        data: &Path,
        ready: impl Fn(&Connection, Date) -> anyhow::Result<()>,
    ) -> anyhow::Result<Restored> {
        let built = data.join(files::building(self.file));
        for copy in copies(&data.join(self.copies))? {
            let Some(conn) = whole(&copy.path) else {
                continue;
            };
            db::clear(&built)?;
            db::vacuum_into(&conn, &built)?;
            drop(conn);
            let conn = db::open(&built, self.migrations, Durability::Full)?;
            ready(&conn, copy.day)?;
            db::seal(conn, &built, &data.join(self.file))?;
            let migrated = format!("{}.v", files::building(self.file));
            for entry in fs::read_dir(data)? {
                let entry = entry?;
                if entry.file_name().to_string_lossy().starts_with(&migrated) {
                    remove(&entry.path())?;
                }
            }
            return Ok(Restored::FromCopy(copy.day));
        }
        Ok(Restored::Fresh)
    }
}

/// A daily copy, named `<number>.<day>.db`.
struct Daily {
    number: u64,
    day: Date,
    path: PathBuf,
}

/// The copies in `dir`, the highest number first; none when there is no such folder.
fn copies(dir: &Path) -> anyhow::Result<Vec<Daily>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut found: Vec<Daily> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            let (number, day) = path
                .file_name()?
                .to_str()?
                .strip_suffix(".db")?
                .split_once('.')?;
            let (number, day) = (number.parse().ok()?, day.parse().ok()?);
            Some(Daily { number, day, path })
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse(c.number));
    Ok(found)
}

/// Where a lost store came back from.
#[derive(Debug)]
pub enum Restored {
    FromCopy(Date),
    /// No copy could be read.
    Fresh,
}

/// Whether SQLite says the file at `path` is not a database it can read whole. Any other failure
/// says nothing of what it holds, and is left to the open that follows.
fn unreadable(path: &Path) -> bool {
    match db::quick_check(path) {
        Ok(said) => said != "ok",
        Err(e) => matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        ),
    }
}

/// Renames a store SQLite cannot read whole to a name of its own.
pub(crate) fn move_unreadable_aside(data: &Path, now: Timestamp) -> anyhow::Result<()> {
    STORE.move_unreadable_aside(data, now)
}

/// The unreadable stores set aside in `data`, by name.
pub fn set_aside(data: &Path) -> Vec<String> {
    STORE.set_aside(data)
}

/// `Kept::restore` of a lost store, with no shared folder (spec: "never restored from a copy"). The
/// index is kept: a pass drops every row whose record the copy lacks.
pub fn restore(data: &Path, today: Date) -> anyhow::Result<Restored> {
    STORE.restore(data, |conn, copied| {
        conn.execute("UPDATE vaults SET shared_folder = NULL", [])?;
        conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![RESTORED_GAP, format!("{} {today}", copied)],
        )?;
        Ok(())
    })
}

/// A copy opened to read, when SQLite finds it whole. It finds one cut to nothing whole too, and
/// that one holds nothing.
fn whole(path: &Path) -> Option<Connection> {
    if fs::metadata(path).ok()?.len() == 0 {
        return None;
    }
    let conn = db::open_read_only(path).ok()??;
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .ok()?;
    (check == "ok").then_some(conn)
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

    use super::{MIGRATIONS, due_indexes_present, ensure_due_indexes};
    use crate::db::{self, Durability};
    use crate::files;

    #[test]
    fn a_read_only_store_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(files::STORE);
        drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
        let ro = db::open_read_only(&path).unwrap().unwrap();
        ensure_due_indexes(&ro);
        assert_eq!(due_indexes_present(&ro, "main"), Ok(false));
    }

    #[test]
    fn a_store_another_connection_is_writing_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(files::STORE);
        let conn = db::open(&path, MIGRATIONS, Durability::Full).unwrap();
        let writer = db::open(&path, MIGRATIONS, Durability::Full).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        ensure_due_indexes(&conn);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(due_indexes_present(&conn, "main"), Ok(false));
        writer.execute_batch("ROLLBACK").unwrap();
        ensure_due_indexes(&conn);
        assert_eq!(due_indexes_present(&conn, "main"), Ok(true));
    }

    #[test]
    fn a_full_store_is_left_without_the_due_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join(files::STORE), MIGRATIONS, Durability::Full).unwrap();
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
