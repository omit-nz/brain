//! The one place a connection to any of brain's databases opens: the store, the index, the
//! activity store and the sessions store; and the one place the store is attached to a connection.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::{create_dir_private, ensure_private_file, remove, replace_file};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

/// The index's migrations in order; a database's schema version is how many have run.
pub const INDEX_MIGRATIONS: &[&str] = &[
    include_str!("../migrations/index2/0001_index.sql"),
    include_str!("../migrations/index2/0002_drop_unscoped_view.sql"),
    include_str!("../migrations/index2/0003_items.sql"),
];

/// How hard a database holds what it is told. `Full` is for what brain cannot read again from
/// anywhere else: every commit is synced, and before a migration changes its schema a copy of it
/// is kept beside it, `<file>.v<version>`, until a later run opens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    Normal,
    Full,
}

/// When this process started, as far as a database knows: a migration copy written before it is
/// from an earlier run, and one written since is this run's own.
static STARTED: LazyLock<SystemTime> = LazyLock::new(|| SystemClock.now().into());

/// Opens the database at `path`, making it owner-only whether it is new or not, and brings its
/// schema up to date with `migrations`. SQLite creates the WAL and shared-memory files with the
/// database file's mode, so they stay private too. Processes opening the same database at once
/// share one file and one migration. A database from a newer brain is refused rather than read
/// wrong.
pub fn open(
    path: &Path,
    migrations: &[&str],
    durability: Durability,
) -> anyhow::Result<Connection> {
    LazyLock::force(&STARTED);
    let (dir, name) = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => (dir, name),
        _ => bail!("{} is not a file path", path.display()),
    };
    create_dir_private(dir)?;
    ensure_private_file(dir, Path::new(name))?;
    let mut conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.pragma_update(None, "busy_timeout", busy_ms() as i64)?;
    use_wal(&conn)?;
    let sync = match durability {
        Durability::Normal => "NORMAL",
        Durability::Full => "FULL",
    };
    conn.pragma_update(None, "synchronous", sync)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // Deleted rows are zeroed, not left in free pages; a database attached later takes this too.
    conn.pragma_update(None, "secure_delete", "ON")?;
    let copy = (durability == Durability::Full).then_some(path);
    migrate(&mut conn, migrations, copy)
        .with_context(|| format!("migrating {}", path.display()))?;
    if let Some(path) = copy {
        drop_earlier_copies(path)?;
    }
    Ok(conn)
}

/// `open`, for a database that must already exist: `None`, and nothing made, when it does not.
pub fn open_existing(
    path: &Path,
    migrations: &[&str],
    durability: Durability,
) -> anyhow::Result<Option<Connection>> {
    if !path.is_file() {
        return Ok(None);
    }
    open(path, migrations, durability).map(Some)
}

/// Opens the database at `path` read and write as it is: it is never made, migrated or switched
/// to WAL. A missing one or one behind `migrations` is `Updating`, one from a newer brain is
/// `Newer`, and a lock held past `busy` is an error.
pub fn open_current(
    path: &Path,
    migrations: &[&str],
    busy: Duration,
) -> anyhow::Result<Connection> {
    if !path.is_file() {
        return Err(crate::store::Updating.into());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)
        .with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(busy)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    if version(&conn, migrations)? < migrations.len() {
        return Err(crate::store::Updating.into());
    }
    Ok(conn)
}

/// Attaches the database at `path` to `conn` as `schema`, read and written with full sync. It is
/// never made or migrated here: a missing one, or one behind `migrations`, is `Updating`, since
/// only a writer migrates; one from a newer brain is `Newer`.
pub fn attach(
    conn: &Connection,
    path: &Path,
    schema: &str,
    migrations: &[&str],
) -> anyhow::Result<()> {
    if !path.is_file() {
        return Err(crate::store::Updating.into());
    }
    conn.execute("ATTACH DATABASE ?1 AS ?2", [uri(path), schema.to_string()])
        .with_context(|| format!("attaching {}", path.display()))?;
    conn.pragma_update(Some(schema), "synchronous", "FULL")?;
    let found: Option<String> = conn
        .query_row(
            &format!("SELECT value FROM \"{schema}\".meta WHERE key = 'schema_version'"),
            [],
            |r| r.get(0),
        )
        .optional()?;
    let found: usize = found.map(|v| v.parse()).transpose()?.unwrap_or(0);
    if found > migrations.len() {
        return Err(Newer {
            found,
            ours: migrations.len(),
        }
        .into());
    }
    if found < migrations.len() {
        return Err(crate::store::Updating.into());
    }
    Ok(())
}

/// A `file:` URI for `path` that opens it read and write and never makes it. Every byte but
/// `A-Za-z0-9-._~/:` is percent-encoded, so a folder named with `#`, `?` or `%` names that folder.
fn uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    // Windows' verbatim forms, `\\?\C:\...` and `\\?\UNC\server\...`, in their plain spelling.
    let text = match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(unc), _) => format!(r"\\{unc}"),
        (None, Some(local)) => local.to_owned(),
        (None, None) => text.into_owned(),
    }
    .replace('\\', "/");
    // The authority is always empty, so the path is all of it: `/a` is `file:///a`, a share
    // `//server/a` is `file:////server/a`, and `C:/a` takes its own slash, `file:///C:/a`.
    let lead = if text.starts_with('/') { "//" } else { "///" };
    let mut out = format!("file:{lead}");
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) || b == b':' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("?mode=rw");
    out
}

/// What SQLite's `quick_check` says of the database at `path`, opened as it is: nothing is made or
/// migrated, and a log beside it stays as it was found.
pub(crate) fn quick_check(path: &Path) -> rusqlite::Result<String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.query_row("PRAGMA quick_check", [], |r| r.get(0))
}

/// A database another release wrote, opened to read only: `None` when it is not there.
pub fn open_read_only(path: &Path) -> anyhow::Result<Option<Connection>> {
    if !path.is_file() {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Some(Connection::open_with_flags(path, flags)?))
}

/// A connection to no file, for a database to be attached to.
pub fn open_memory() -> anyhow::Result<Connection> {
    Ok(Connection::open_in_memory()?)
}

/// Puts the database `conn` built at `built` in place of `to`: everything written moves into the
/// file, the connection closes, and a `-wal` or `-shm` left beside either name goes first, since a
/// stale log beside a renamed-in database would be read as its own.
pub fn seal(conn: Connection, built: &Path, to: &Path) -> anyhow::Result<()> {
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    conn.close().map_err(|(_, e)| e)?;
    remove_logs(to)?;
    remove_logs(built)?;
    replace_file(built, to).with_context(|| format!("putting {} in place", to.display()))
}

/// Removes the database at `path` and the `-wal` and `-shm` beside it.
pub fn clear(path: &Path) -> anyhow::Result<()> {
    remove(path)?;
    remove_logs(path)
}

/// Removes the `-wal` and `-shm` beside `path`.
fn remove_logs(path: &Path) -> anyhow::Result<()> {
    for end in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        remove(Path::new(&name))?;
    }
    Ok(())
}

/// The copy of `path` kept before the migration from `version`.
fn copy_of(path: &Path, version: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".v{version}"));
    PathBuf::from(name)
}

/// Copies the database `conn` holds to `copy_of(path, version)`.
fn keep_copy(conn: &Connection, path: &Path, version: usize) -> anyhow::Result<()> {
    vacuum_into(conn, &copy_of(path, version))
        .with_context(|| format!("copying {} before migrating it", path.display()))
}

/// Copies the database `conn` holds to `to`, through an owner-only file of this process's own:
/// `VACUUM INTO` writes into an empty file that exists, so the copy is never readable by others,
/// and refuses one that holds anything, so a leftover never blocks it.
pub(crate) fn vacuum_into(conn: &Connection, to: &Path) -> anyhow::Result<()> {
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(format!(".tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let (dir, name) = (tmp.parent().unwrap_or(Path::new(".")), tmp.file_name());
    remove(&tmp)?;
    ensure_private_file(dir, Path::new(name.context("a database path has a name")?))?;
    conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
    replace_file(&tmp, to)?;
    Ok(())
}

/// Removes the migration copies of `path` written before this process started, half ones too:
/// the migrations they were kept for have committed since.
fn drop_earlier_copies(path: &Path) -> anyhow::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let prefix = format!("{}.v", name.to_string_lossy());
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && entry.metadata()?.modified()? < *STARTED {
            remove(&entry.path())?;
        }
    }
    Ok(())
}

pub(crate) const BUSY_MS: u64 = 5000;

/// The milliseconds a lock is waited for: `BUSY_MS`, or in a debug build what a test sets
/// `BRAIN_TEST_BUSY_MS` to, so one that holds a reader on a log does not wait out five seconds at
/// each forget.
pub(crate) fn busy_ms() -> u64 {
    cfg!(debug_assertions)
        .then(|| std::env::var("BRAIN_TEST_BUSY_MS").ok()?.parse().ok())
        .flatten()
        .unwrap_or(BUSY_MS)
}

/// Writes `schema`'s WAL into its database and empties it, so rows deleted with secure_delete
/// leave no copy in it. A reader still holding an older snapshot keeps the WAL past the busy
/// timeout, which SQLite reports in the first column rather than as an error: it is an error
/// here, [`LogKept`], so the caller tries again or says what the log still holds.
pub fn forget_wal(conn: &Connection, schema: &str) -> anyhow::Result<()> {
    let busy: i64 = conn.query_row(
        &format!("PRAGMA \"{schema}\".wal_checkpoint(TRUNCATE)"),
        [],
        |r| r.get(0),
    )?;
    if busy != 0 {
        bail!(LogKept(schema.to_owned()));
    }
    Ok(())
}

/// Set in a database's `meta` while a commit's deletes may still be in the logs of `schemas`,
/// until `forget_owed` has emptied them.
const FORGET_OWED: &str = "log.forget_owed";

/// Owes the logs a forget, in the commit of `conn`'s `main` that deletes the words: whatever
/// follows the commit, a stop or a reader keeping a log, leaves the forget for `forget_owed`.
pub fn owe_forget(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO main.meta(key, value) VALUES (?1, '')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [FORGET_OWED],
    )?;
    Ok(())
}

/// Empties the logs of `schemas` when a commit still owes them, and then owes nothing. Each is
/// tried whichever a reader keeps, and the first error is returned with the forget still owed.
pub fn forget_owed(conn: &Connection, schemas: &[&str]) -> anyhow::Result<()> {
    let owed: Option<String> = conn
        .query_row(
            "SELECT value FROM main.meta WHERE key = ?1",
            [FORGET_OWED],
            |r| r.get(0),
        )
        .optional()?;
    if owed.is_none() {
        return Ok(());
    }
    let forgot: Vec<_> = schemas.iter().map(|s| forget_wal(conn, s)).collect();
    forgot.into_iter().collect::<anyhow::Result<()>>()?;
    conn.execute("DELETE FROM main.meta WHERE key = ?1", [FORGET_OWED])?;
    Ok(())
}

/// A log a reader kept: what was deleted is gone from the schema's tables and still in its log.
#[derive(Debug)]
pub struct LogKept(pub String);

impl std::fmt::Display for LogKept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a reader kept the log of {}, so what was deleted is still in it",
            self.0
        )
    }
}

impl std::error::Error for LogKept {}

/// Switching to WAL takes an exclusive lock, and SQLite answers a second connection switching at
/// the same moment with SQLITE_BUSY at once rather than waiting. WAL is kept in the file, so that
/// connection only has to try again until the first has switched it.
fn use_wal(conn: &Connection) -> anyhow::Result<()> {
    const STEP_MS: u64 = 10;
    for _ in 0..BUSY_MS / STEP_MS {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode.eq_ignore_ascii_case("wal") => return Ok(()),
            Ok(mode) => bail!("this database cannot use WAL; SQLite kept it in {mode} mode"),
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                std::thread::sleep(std::time::Duration::from_millis(STEP_MS));
            }
            Err(e) => return Err(e.into()),
        }
    }
    bail!("this database stayed locked for {BUSY_MS} ms while switching to WAL")
}

/// How many of `migrations` have run on `conn`'s database; one from a newer brain is refused.
fn version(conn: &Connection, migrations: &[&str]) -> anyhow::Result<usize> {
    let has_meta: bool = conn.query_row(
        "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
        [],
        |r| r.get(0),
    )?;
    let version: usize = if has_meta {
        conn.query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(|v| v.parse())
        .transpose()
        .context("schema_version is not a number")?
        .unwrap_or(0)
    } else {
        0
    };
    if version > migrations.len() {
        return Err(Newer {
            found: version,
            ours: migrations.len(),
        }
        .into());
    }
    Ok(version)
}

/// A database a newer brain wrote: refused, and nothing is wrong with it.
#[derive(Debug)]
pub struct Newer {
    found: usize,
    ours: usize,
}

impl std::fmt::Display for Newer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this database has schema version {}, newer than this brain's {}; update brain",
            self.found, self.ours
        )
    }
}

impl std::error::Error for Newer {}

/// Brings `conn`'s schema up to date. With `copy`, a database at version 1 or more is first
/// copied beside it.
fn migrate(conn: &mut Connection, migrations: &[&str], copy: Option<&Path>) -> anyhow::Result<()> {
    // A database already up to date is only read, so opening it never waits on a writer.
    if version(conn, migrations)? == migrations.len() {
        return Ok(());
    }
    // Immediate: the write lock is taken before the version is read again, so two openers never
    // both read the old version and race to upgrade.
    let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut version = version(&tx, migrations)?;
    if let Some(path) = copy
        && version > 0
    {
        // VACUUM cannot run inside a transaction, so the lock is let go for the copy and taken
        // again; another opener may have migrated meanwhile, which the second read sees.
        tx.rollback()?;
        keep_copy(conn, path, version)?;
        tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        version = self::version(&tx, migrations)?;
    }
    for sql in &migrations[version..] {
        tx.execute_batch(sql)?;
    }
    tx.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [migrations.len().to_string()],
    )?;
    tx.commit()?;
    Ok(())
}
