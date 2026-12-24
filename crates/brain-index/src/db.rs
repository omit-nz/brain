//! The one place a connection to any of brain's databases opens: the store, the index, the
//! activity store and the sessions store; and the one place the store is attached to a connection.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail, ensure};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::{
    create_dir_private, ensure_private_file, remove, replace_file, tighten_private_file,
    wait_at_gate,
};
use brain_platform::shared_memory::system_calls;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::functions::FunctionFlags;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, ffi, params,
};

mod keyed;
pub use keyed::open_keyed;

/// A database's migrations: steps known by name within `namespace`, in the order they run. Each
/// step that has run is a row of `schema_migrations`, so several namespaces can share one file,
/// and a step merged in below one already run still runs.
pub struct Migrations<'a> {
    pub namespace: &'a str,
    /// `(id, sql)`.
    pub steps: &'a [(&'a str, &'a str)],
}

impl<'a> Migrations<'a> {
    /// The first `n` steps, as a brain that knew only those had them.
    pub fn first(&self, n: usize) -> Migrations<'a> {
        Migrations {
            namespace: self.namespace,
            steps: &self.steps[..n],
        }
    }
}

pub const INDEX_MIGRATIONS: &Migrations = &Migrations {
    namespace: "index",
    steps: &[
        (
            "0001_index",
            include_str!("../migrations/index2/0001_index.sql"),
        ),
        (
            "0002_drop_unscoped_view",
            include_str!("../migrations/index2/0002_drop_unscoped_view.sql"),
        ),
        (
            "0003_pending",
            include_str!("../migrations/index2/0003_pending.sql"),
        ),
        (
            "0004_stems",
            include_str!("../migrations/index2/0004_stems.sql"),
        ),
    ],
};

/// How hard a database holds what it is told. `Full` is for what brain cannot read again from
/// anywhere else: every commit is synced, and before a migration changes its schema a copy of it
/// is kept beside it, `<file>.v<n>` with `n` the steps run in it, until a later run opens it.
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
    migrations: &Migrations,
    durability: Durability,
) -> anyhow::Result<Connection> {
    settle(connect(path)?, path, migrations, durability)
}

/// The database at `path`, made if it is not there, owner-only either way.
fn connect(path: &Path) -> anyhow::Result<Connection> {
    LazyLock::force(&STARTED);
    let (dir, name) = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => (dir, name),
        _ => bail!("{} is not a file path", path.display()),
    };
    create_dir_private(dir)?;
    ensure_private_file(dir, Path::new(name))?;
    opened(open_file(path, OpenFlags::default()), path)
}

/// Has SQLite make brain's system calls (`brain_platform::shared_memory`), once a process. They
/// hold for every connection, one another crate opens too, as `traces.db` is.
///
/// SQLite writes its table of calls with no lock, so another thread inside SQLite meanwhile is a
/// data race. `brain`'s `main` calls this before it starts a thread or opens a database, so there is
/// none. A test binary has no such `main` and gets it at its first use of `db`: where its tests share
/// a process, one that opens a database some other way at that moment does race with it.
pub fn install_system_calls() {
    static INSTALLED: Mutex<bool> = Mutex::new(false);
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    if *installed {
        return;
    }
    for (name, call) in system_calls() {
        // SAFETY: a VFS SQLite returns lives as long as the process, and `name` is SQLite's own
        // name for a call of that shape. In `brain` no other thread is inside SQLite yet.
        let set = unsafe {
            let vfs = ffi::sqlite3_vfs_find(std::ptr::null());
            // No VFS: SQLite could not start. Nothing is recorded, so the next open tries again.
            let Some(methods) = vfs.as_ref() else { return };
            methods
                .xSetSystemCall
                .map(|set| set(vfs, name.as_ptr(), Some(call)))
        };
        assert_eq!(set, Some(ffi::SQLITE_OK), "SQLite has no call {name:?}");
    }
    *installed = true;
}

/// An open SQLite refused, with the thread's last error as it was straight after. SQLite's own
/// number for it went with the connection. This may be a later one, made by closing that, or an older
/// one, when no system call of the open failed: a hint.
struct Refused {
    error: rusqlite::Error,
    system: Option<i32>,
}

impl From<Refused> for rusqlite::Error {
    fn from(refused: Refused) -> Self {
        refused.error
    }
}

/// SQLite's own open of the file at `path`, once it makes the system calls brain answers for it.
fn open_file(path: &Path, flags: OpenFlags) -> Result<Connection, Refused> {
    install_system_calls();
    Connection::open_with_flags(path, flags).map_err(|error| Refused {
        system: std::io::Error::last_os_error().raw_os_error(),
        error,
    })
}

/// `result`, an open of `path`, its error naming the file and the thread's last error.
fn opened(result: Result<Connection, Refused>, path: &Path) -> anyhow::Result<Connection> {
    result.map_err(|Refused { error, system }| {
        failed(error.into(), "opening", path, "last system error", system)
    })
}

/// `result`, what `call` gave on `conn`, its error naming the call, the database at `path` and
/// the system's own error. SQLite's code alone says a truncate failed, not of which file or why.
pub(crate) fn named<T>(
    conn: &Connection,
    path: &Path,
    call: &str,
    result: rusqlite::Result<T>,
) -> anyhow::Result<T> {
    result.map_err(|e| failed_on(conn, path, call, e.into()))
}

/// `named`, for an error that may already say more than SQLite's own.
fn failed_on(conn: &Connection, path: &Path, call: &str, e: anyhow::Error) -> anyhow::Error {
    // SAFETY: the handle is `conn`'s own, open for as long as `conn` is borrowed.
    let system = unsafe { ffi::sqlite3_system_errno(conn.handle()) };
    failed(e, call, path, "system error", Some(system))
}

/// `e` under what failed on which file, and `system`, called `kind`, when there is one: 0 is none.
fn failed(
    e: anyhow::Error,
    call: &str,
    path: &Path,
    kind: &str,
    system: Option<i32>,
) -> anyhow::Error {
    let mut said = format!("{call} {}", path.display());
    let code = e
        .downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code);
    // SQLite keeps the system's error for these two alone; at any other it is an older one.
    let system = system.filter(|n| *n != 0);
    if let (Some(ErrorCode::SystemIoFailure | ErrorCode::CannotOpen), Some(system)) = (code, system)
    {
        said.push_str(&format!(" ({kind} {system})"));
    }
    e.context(said)
}

/// The pragmas `open` and `open_current` set.
fn set_pragmas(conn: &Connection, path: &Path, durability: Durability) -> anyhow::Result<()> {
    let set = |name: &str, value: &str| {
        let done = conn.pragma_update(None, name, value);
        named(conn, path, &format!("PRAGMA {name} on"), done)
    };
    set("synchronous", sync_mode(durability))?;
    set("foreign_keys", "ON")?;
    // Deleted rows are zeroed, not left in free pages; a database attached later takes this too.
    set("secure_delete", "ON")
}

/// What `open` does with a database it has open: pragmas, then the schema brought up to date.
fn settle(
    mut conn: Connection,
    path: &Path,
    migrations: &Migrations,
    durability: Durability,
) -> anyhow::Result<Connection> {
    conn.pragma_update(None, "busy_timeout", BUSY_MS as i64)?;
    use_wal(&conn, path)?;
    set_pragmas(&conn, path, durability)?;
    conn.create_scalar_function(
        "brain_stem",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(crate::recent::stem(&ctx.get::<String>(0)?)),
    )?;
    let copy = (durability == Durability::Full).then_some(path);
    if let Err(e) = migrate(&mut conn, migrations, copy) {
        return Err(failed_on(&conn, path, "migrating", e));
    }
    if let Some(path) = copy {
        drop_earlier_copies(path)?;
    }
    Ok(conn)
}

/// `open`, for a database that must already exist: `None`, and nothing made, when it does not.
/// SQLite is told not to make it, so one removed after the last look stays removed, and an empty
/// file, which SQLite would read as a new database and migrate, is not one.
pub fn open_existing(
    path: &Path,
    migrations: &Migrations,
    durability: Durability,
) -> anyhow::Result<Option<Connection>> {
    LazyLock::force(&STARTED);
    let Some(conn) = open_never_making(path)? else {
        return Ok(None);
    };
    // Empty, or cut to nothing since the look: reading it writes nothing.
    let pages = conn.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0));
    if named(&conn, path, "PRAGMA page_count on", pages)? == 0 {
        return Ok(None);
    }
    settle(conn, path, migrations, durability).map(Some)
}

/// The database at `path` opened read and write, never made: `None` only when the file is gone,
/// since on Windows one being deleted is not yet NotFound, so its open stays an error.
fn open_never_making(path: &Path) -> anyhow::Result<Option<Connection>> {
    // Owner-only before SQLite opens it, as `open` makes it: a read-only file would open
    // read-only, and leave its `-wal` and `-shm` read-only for every open after.
    if !tighten_private_file(path)
        .with_context(|| format!("making {} owner-only", path.display()))?
    {
        return Ok(None);
    }
    wait_at_gate(GATE);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match open_file(path, flags) {
        Err(e) if gone(&e.error, path) => Ok(None),
        result => opened(result, path).map(Some),
    }
}

/// The database at `path` with its write lock held until the connection drops, set to overwrite
/// what it deletes and to drop its tables with no foreign key in the way, neither of which SQLite
/// changes once a transaction has begun. `None` when there is no file.
pub(crate) fn hold(path: &Path) -> anyhow::Result<Option<Connection>> {
    let Some(conn) = open_never_making(path)? else {
        return Ok(None);
    };
    let held =
        conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA foreign_keys = OFF; BEGIN IMMEDIATE");
    named(&conn, path, "locking", held)?;
    Ok(Some(conn))
}

/// A stub larger than this still holds the pages of what it dropped.
const STUB_BYTES: u64 = 64 * 1024;

/// Gives the disk back what the stub at `path` no longer holds, its log with it. Best effort:
/// whatever keeps it from that now is met again by the next call.
pub(crate) fn shrink(path: &Path) {
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    if size(path) <= STUB_BYTES && size(Path::new(&log)) == 0 {
        return;
    }
    if let Ok(Some(conn)) = open_never_making(path) {
        let _ = conn.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE)");
    }
}

/// Opens the database at `path` read and write as it is: it is never made, migrated or switched
/// to WAL. A missing or empty one, or one behind `migrations`, is `Updating`, one from a newer
/// brain is `Newer`, and a lock held past `busy` is an error.
pub fn open_current(
    path: &Path,
    migrations: &Migrations,
    durability: Durability,
    busy: Duration,
) -> anyhow::Result<Connection> {
    current_there(path)?;
    wait_at_gate(GATE);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match open_file(path, flags) {
        Err(e) if gone(&e.error, path) => return Err(crate::store::Updating.into()),
        result => opened(result, path)?,
    };
    conn.busy_timeout(busy)?;
    set_pragmas(&conn, path, durability)?;
    if Applied::read_at(&conn, path, "main", migrations)?.behind() {
        return Err(crate::store::Updating.into());
    }
    Ok(conn)
}

/// `open_current`, for a file of the data folder `data` that a door may not use until a writer
/// has made the store there.
pub fn open_made(
    data: &Path,
    file: &str,
    migrations: &Migrations,
    durability: Durability,
    busy: Duration,
) -> anyhow::Result<Connection> {
    if !data.join(crate::files::BRAIN_MADE).exists() {
        return Err(crate::store::Updating.into());
    }
    open_current(&data.join(file), migrations, durability, busy)
}

/// Attaches the database at `path` to `conn` as `schema`, read and written with full sync. It is
/// never made or migrated here: a missing or empty one, or one behind `migrations`, is
/// `Updating`, since only a writer makes and migrates; one from a newer brain is `Newer`.
pub fn attach(
    conn: &Connection,
    path: &Path,
    schema: &str,
    migrations: &Migrations,
) -> anyhow::Result<()> {
    current_there(path)?;
    wait_at_gate(GATE);
    match conn.execute("ATTACH DATABASE ?1 AS ?2", [uri(path), schema.to_string()]) {
        Err(e) if gone(&e, path) => return Err(crate::store::Updating.into()),
        result => named(conn, path, "attaching", result)?,
    };
    let full = conn.pragma_update(Some(schema), "synchronous", "FULL");
    named(conn, path, "PRAGMA synchronous on", full)?;
    if Applied::read_at(conn, path, schema, migrations)?.behind() {
        return Err(crate::store::Updating.into());
    }
    Ok(())
}

/// A test removes or empties a database here, after an opener's look at it and before SQLite's.
const GATE: &str = "BRAIN_TEST_OPEN_EXISTING_GATE";

/// `Updating` unless `path` is a file with anything in it, since SQLite opens an empty file as a
/// new database. It is made owner-only first, as `open` makes it: one made unreadable since a
/// writer's start would otherwise shut every reader out.
fn current_there(path: &Path) -> anyhow::Result<()> {
    let there = tighten_private_file(path)
        .with_context(|| format!("making {} owner-only", path.display()))?;
    if !there || !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(crate::store::Updating.into());
    }
    Ok(())
}

/// Whether SQLite could not open `path` because it is gone, removed after the last look. On
/// Windows one being deleted is not yet NotFound, so its open stays an error.
fn gone(e: &rusqlite::Error, path: &Path) -> bool {
    e.sqlite_error_code() == Some(ErrorCode::CannotOpen)
        && std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn sync_mode(durability: Durability) -> &'static str {
    match durability {
        Durability::Normal => "NORMAL",
        Durability::Full => "FULL",
    }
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
    check(path, "PRAGMA quick_check")
}

/// `quick_check`, and every index against its table and its own uniqueness.
pub(crate) fn integrity_check(path: &Path) -> rusqlite::Result<String> {
    check(path, "PRAGMA integrity_check")
}

fn check(path: &Path, pragma: &str) -> rusqlite::Result<String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = open_file(path, flags)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    conn.query_row(pragma, [], first_text)
}

/// The first column as text, whatever bytes a damaged name in it holds.
pub(crate) fn first_text(row: &rusqlite::Row<'_>) -> rusqlite::Result<String> {
    Ok(String::from_utf8_lossy(row.get_ref(0)?.as_bytes()?).into_owned())
}

/// A database another release wrote, opened to read only: `None` when it is not there.
pub fn open_read_only(path: &Path) -> anyhow::Result<Option<Connection>> {
    match std::fs::metadata(path) {
        Ok(found) if found.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        // It may hold anything.
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    }
    wait_at_gate("BRAIN_TEST_READ_ONLY_GATE");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match open_file(path, flags) {
        Err(e) if gone(&e.error, path) => Ok(None),
        result => opened(result, path).map(Some),
    }
}

/// A daily copy opened to change in place, as it is: never made, migrated or switched to WAL,
/// with deletes overwritten and a removed row's children removed with it. A copy another holds
/// is waited for as long as rusqlite waits on any open, five seconds.
pub fn open_copy(path: &Path) -> rusqlite::Result<Connection> {
    let conn = open_file(path, COPY_FLAGS)?;
    conn.execute_batch(COPY_PRAGMAS)?;
    Ok(conn)
}

const COPY_FLAGS: OpenFlags =
    OpenFlags::SQLITE_OPEN_READ_WRITE.union(OpenFlags::SQLITE_OPEN_NO_MUTEX);
const COPY_PRAGMAS: &str = "PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;";

/// A file a scrub found where it looks for copies, as it can be scrubbed.
pub enum PlainTarget {
    /// Gone, a link, or not a file: nothing to scrub, and nothing followed out of the folder.
    Skip,
    /// Not a SQLite database by its first 16 bytes.
    InvalidHeader,
    Open(Connection),
}

/// Opens a copy or archived store at `path` as `open_copy` does, for a scrub after a change has
/// committed: never made, migrated or switched to WAL.
pub fn open_plain_for_scrub(path: &Path) -> anyhow::Result<PlainTarget> {
    let head = std::fs::symlink_metadata(path).and_then(|m| {
        if !m.is_file() {
            return Ok(None);
        }
        let mut head = Vec::with_capacity(16);
        std::fs::File::open(path)?.take(16).read_to_end(&mut head)?;
        Ok(Some(head))
    });
    match head {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(PlainTarget::Skip),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        Ok(None) => return Ok(PlainTarget::Skip),
        Ok(Some(head)) if head != b"SQLite format 3\0" => return Ok(PlainTarget::InvalidHeader),
        Ok(Some(_)) => {}
    }
    wait_at_gate(GATE);
    let conn = match open_file(path, COPY_FLAGS) {
        Err(e) if gone(&e.error, path) => return Ok(PlainTarget::Skip),
        result => opened(result, path)?,
    };
    let set = conn.execute_batch(COPY_PRAGMAS);
    named(&conn, path, "setting the pragmas of", set)?;
    Ok(PlainTarget::Open(conn))
}

/// A connection to no file, for a database to be attached to, which SQLite opens with the same
/// system calls.
pub fn open_memory() -> anyhow::Result<Connection> {
    install_system_calls();
    Ok(Connection::open_in_memory()?)
}

/// Puts the database `conn` built at `built` in place of `to`: everything written moves into the
/// file, the connection closes, and a log left beside either name goes first, since a stale log
/// beside a renamed-in database would be read as its own.
pub fn seal(conn: Connection, built: &Path, to: &Path) -> anyhow::Result<()> {
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    conn.close().map_err(|(_, e)| e)?;
    remove_logs(to)?;
    remove_logs(built)?;
    replace_file(built, to).with_context(|| format!("putting {} in place", to.display()))
}

/// Removes the database at `path` and the logs beside it.
pub fn clear(path: &Path) -> anyhow::Result<()> {
    remove(path)?;
    remove_logs(path)
}

/// Removes the `-wal`, `-shm` and rollback `-journal` beside `path`.
pub(crate) fn remove_logs(path: &Path) -> anyhow::Result<()> {
    for end in ["-wal", "-shm", "-journal"] {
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

/// Copies the database `conn` holds to `copy_of(path, version)`, and says where that is.
pub(crate) fn keep_copy(conn: &Connection, path: &Path, version: usize) -> anyhow::Result<PathBuf> {
    // Read before the copy is written, so this run never takes it for an earlier run's.
    LazyLock::force(&STARTED);
    let to = copy_of(path, version);
    vacuum_into(conn, &to)
        .with_context(|| format!("copying {} before changing it", path.display()))?;
    Ok(to)
}

/// Copies the database `conn` holds to `to`, through an owner-only file of this process's own:
/// `VACUUM INTO` writes into an empty file that exists, so the copy is never readable by others,
/// and refuses one that holds anything, so a leftover never blocks it.
pub(crate) fn vacuum_into(conn: &Connection, to: &Path) -> anyhow::Result<()> {
    beside(to, |tmp| {
        conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])?;
        Ok(())
    })
}

/// Copies the database at `path` to `to` page for page, its log with it, so an index that
/// disagrees with its table is copied as it is, which no `VACUUM` promises.
pub(crate) fn copy_pages(path: &Path, to: &Path) -> anyhow::Result<()> {
    let from = open_read_only(path)?.with_context(|| format!("{} is gone", path.display()))?;
    beside(to, |tmp| {
        let mut into = Connection::open(tmp)?;
        let step = Backup::new(&from, &mut into)?.step(-1)?;
        ensure!(step == StepResult::Done, "{} is held", path.display());
        Ok(())
    })
}

/// Has `write` fill a private file beside `to`, then puts it in `to`'s place. One that fails
/// takes its file away again; a start clears what a cut run left.
fn beside(to: &Path, write: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(format!(".tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let (dir, name) = (tmp.parent().unwrap_or(Path::new(".")), tmp.file_name());
    remove(&tmp)?;
    ensure_private_file(dir, Path::new(name.context("a database path has a name")?))?;
    let placed = write(&tmp).and_then(|()| Ok(replace_file(&tmp, to)?));
    if placed.is_err() {
        // The failure is the one to say.
        for end in ["", "-wal", "-shm", "-journal"] {
            let mut left = tmp.as_os_str().to_owned();
            left.push(end);
            let _ = remove(Path::new(&left));
        }
    }
    placed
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

/// The key of `meta` that says a log still holds what was removed.
const LOG_OWED: &str = "log_owed";

/// The file that says it for the database of `schema`, where its `meta` cannot: writing that needs
/// the write lock. None for one held in memory.
fn owed_file(conn: &Connection, schema: &str) -> rusqlite::Result<Option<PathBuf>> {
    let file: String = conn.query_row(
        "SELECT file FROM pragma_database_list WHERE name = ?1",
        [schema],
        |r| r.get(0),
    )?;
    Ok((!file.is_empty()).then(|| PathBuf::from(format!("{file}.log-owed"))))
}

/// `clear_log` of `schema`'s log, after rows were deleted with secure_delete; false when another
/// connection keeps it. That log is owed: its `meta` says so until a later call empties it, or
/// a file beside it where `meta` cannot be written. Neither failing stops what follows a removal.
pub fn forget_wal(conn: &Connection, schema: &str) -> anyhow::Result<bool> {
    let sql = format!("PRAGMA \"{schema}\".wal_checkpoint(TRUNCATE)");
    let file = owed_file(conn, schema)?;
    // What another call comes to owe from here on is not this one's to clear: only the mark and
    // the file seen before the log is emptied. There may be no `meta` to hold a mark.
    let seen: Option<String> = conn
        .query_row(
            &format!("SELECT value FROM \"{schema}\".meta WHERE key = ?1"),
            [LOG_OWED],
            |r| r.get(0),
        )
        .ok();
    let filed = file.as_ref().is_some_and(|file| file.exists());
    let emptied = truncate(conn, &sql)?;
    // A test has another call owe a log here.
    wait_at_gate("BRAIN_TEST_EMPTIED_GATE");
    let said = if emptied {
        conn.execute(
            &format!("DELETE FROM \"{schema}\".meta WHERE key = ?1 AND value IS ?2"),
            params![LOG_OWED, seen],
        )
    } else {
        eprintln!(
            "brain: another connection keeps a log, so what was removed may still be in it; a \
             later pass tries again"
        );
        // A value of its own, so a call that saw an earlier mark leaves this one.
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO \"{schema}\".meta(key, value)
                 VALUES (?1, hex(randomblob(8)))"
            ),
            [LOG_OWED],
        )
    };
    if let Some(file) = file {
        let noted = match &said {
            _ if emptied && filed => remove(&file),
            _ if emptied => Ok(()),
            Err(_) => ensure_private_file(
                file.parent().context("a database is in a folder")?,
                Path::new(file.file_name().context("a database has a name")?),
            ),
            Ok(_) => Ok(()),
        };
        if let Err(e) = noted {
            eprintln!("brain: could not record whether a log is owed: {e}");
        }
    }
    Ok(emptied)
}

/// Whether `forget_wal` left the log of `schema` holding what was removed.
pub(crate) fn log_owed(conn: &Connection, schema: &str) -> rusqlite::Result<bool> {
    if owed_file(conn, schema)?.is_some_and(|file| file.exists()) {
        return Ok(true);
    }
    // A file only other namespaces made has nowhere to have said it.
    let meta = format!("SELECT count(*) FROM \"{schema}\".sqlite_master WHERE name = 'meta'");
    if conn.query_row(&meta, [], |r| r.get::<_, i64>(0))? == 0 {
        return Ok(false);
    }
    conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM \"{schema}\".meta WHERE key = ?1)"),
        [LOG_OWED],
        |r| r.get(0),
    )
}

/// Folds the log into the file behind `conn` and empties it; false when another connection kept
/// it, and with it the pages of what was deleted. Nothing happens in rollback mode. While another
/// connection checkpoints, SQLite answers busy at once, past the busy handler, so it is asked
/// again until the connection's own busy timeout is spent.
pub fn clear_log(conn: &Connection) -> rusqlite::Result<bool> {
    truncate(conn, "PRAGMA wal_checkpoint(TRUNCATE)")
}

fn truncate(conn: &Connection, checkpoint: &str) -> rusqlite::Result<bool> {
    let waits: u32 = conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
    let until = Instant::now() + Duration::from_millis(waits.into());
    let emptied = loop {
        // The busy handler waits only what is left, so the two waits are not added up.
        conn.busy_timeout(until.saturating_duration_since(Instant::now()))?;
        match conn.query_row(checkpoint, [], |r| r.get::<_, i64>(0)) {
            Ok(busy) if busy != 0 && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            done => break done.map(|busy| busy == 0),
        }
    };
    conn.busy_timeout(Duration::from_millis(waits.into()))?;
    emptied
}

/// Switching to WAL takes an exclusive lock, and SQLite answers a second connection switching at
/// the same moment with SQLITE_BUSY at once rather than waiting. WAL is kept in the file, so that
/// connection only has to try again until the first has switched it.
fn use_wal(conn: &Connection, path: &Path) -> anyhow::Result<()> {
    const STEP_MS: u64 = 10;
    for _ in 0..BUSY_MS / STEP_MS {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode.eq_ignore_ascii_case("wal") => return Ok(()),
            Ok(mode) => bail!("this database cannot use WAL; SQLite kept it in {mode} mode"),
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                std::thread::sleep(std::time::Duration::from_millis(STEP_MS));
            }
            Err(e) => return named(conn, path, "PRAGMA journal_mode = WAL on", Err(e)),
        }
    }
    bail!("this database stayed locked for {BUSY_MS} ms while switching to WAL")
}

/// Which of a namespace's steps have run in a database, as one reading of it.
struct Applied {
    /// Whether the file names its steps; one from before names holds only a count in `meta`.
    named: bool,
    /// Per step of the namespace, in order, whether it has run.
    done: Vec<bool>,
    /// Every step run in the file, of every namespace: the count a brain from before names reads.
    total: usize,
}

impl Applied {
    /// Reads `schema`'s database. A step of the namespace this brain does not know, or a count
    /// from before names above its own, is from a newer brain and refused. Steps of another
    /// namespace are not this one's to judge.
    fn read(conn: &Connection, schema: &str, migrations: &Migrations) -> anyhow::Result<Applied> {
        let ours = migrations.steps.len();
        if !has_table_in(conn, schema, "schema_migrations")? {
            let found = counted(conn, schema)?;
            if found > ours {
                return Err(Newer(format!(
                    "has schema version {found}, newer than this brain's {ours}"
                ))
                .into());
            }
            return Ok(Applied {
                named: false,
                done: (0..ours).map(|i| i < found).collect(),
                total: found,
            });
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT id FROM \"{schema}\".schema_migrations WHERE namespace = ?1"
        ))?;
        let ran = stmt
            .query_map([migrations.namespace], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if let Some(id) = ran
            .iter()
            .find(|id| !migrations.steps.iter().any(|(ours, _)| ours == id))
        {
            return Err(Newer(format!(
                "has migration {id} of {}, which this brain does not know",
                migrations.namespace
            ))
            .into());
        }
        let total: i64 = conn.query_row(
            &format!("SELECT count(*) FROM \"{schema}\".schema_migrations"),
            [],
            |r| r.get(0),
        )?;
        Ok(Applied {
            named: true,
            done: migrations
                .steps
                .iter()
                .map(|(id, _)| ran.iter().any(|r| r == id))
                .collect(),
            total: total as usize,
        })
    }

    /// `read`, SQLite's own error naming `path`, the file `schema` is.
    fn read_at(
        conn: &Connection,
        path: &Path,
        schema: &str,
        migrations: &Migrations,
    ) -> anyhow::Result<Applied> {
        Applied::read(conn, schema, migrations).map_err(|e| {
            if e.is::<rusqlite::Error>() {
                failed_on(conn, path, "reading the schema of", e)
            } else {
                e
            }
        })
    }

    fn behind(&self) -> bool {
        self.done.contains(&false)
    }
}

/// Whether `conn`'s main database holds the table `name`.
pub fn has_table(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    has_table_in(conn, "main", name)
}

fn has_table_in(conn: &Connection, schema: &str, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!(
            "SELECT count(*) > 0 FROM \"{schema}\".sqlite_master WHERE type = 'table' AND name = ?1"
        ),
        [name],
        |r| r.get(0),
    )
}

/// The count of steps run that `meta` holds, as every brain has written it; none without `meta`.
fn counted(conn: &Connection, schema: &str) -> anyhow::Result<usize> {
    if !has_table_in(conn, schema, "meta")? {
        return Ok(0);
    }
    Ok(conn
        .query_row(
            &format!("SELECT value FROM \"{schema}\".meta WHERE key = 'schema_version'"),
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(|v| v.parse())
        .transpose()
        .context("schema_version is not a number")?
        .unwrap_or(0))
}

/// A database a newer brain wrote: refused, and nothing is wrong with it.
#[derive(Debug)]
pub struct Newer(String);

impl std::fmt::Display for Newer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this database {}; update brain", self.0)
    }
}

impl Newer {
    /// What the database holds that this brain does not know.
    pub fn reason(&self) -> &str {
        &self.0
    }
}

impl std::error::Error for Newer {}

/// Brings `conn`'s schema up to date with `migrations`, recording each step it runs by name.
/// A file from before names first gets the names of the steps its count says ran, which never
/// run again. With `copy`, a database with any step run is first copied beside it when a step is
/// to run. The count in `meta` stays every step run in the file, so a brain from before names
/// still refuses a newer file.
fn migrate(
    conn: &mut Connection,
    migrations: &Migrations,
    copy: Option<&Path>,
) -> anyhow::Result<()> {
    // A database already up to date is only read, so opening it never waits on a writer. A file
    // from before names is written once, to name its steps.
    let applied = Applied::read(conn, "main", migrations)?;
    if applied.named && !applied.behind() {
        return Ok(());
    }
    // Immediate: the write lock is taken before the steps are read again, so two openers never
    // both read the old state and race to upgrade.
    let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut applied = Applied::read(&tx, "main", migrations)?;
    if let Some(path) = copy
        && applied.total > 0
        && applied.behind()
    {
        // VACUUM cannot run inside a transaction, so the lock is let go for the copy and taken
        // again; another opener may have migrated meanwhile, which the second read sees.
        tx.rollback()?;
        keep_copy(conn, path, applied.total)?;
        tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        applied = Applied::read(&tx, "main", migrations)?;
    }
    if applied.named && !applied.behind() {
        return Ok(());
    }
    if !applied.named {
        tx.execute_batch(
            "CREATE TABLE schema_migrations (
                 namespace TEXT NOT NULL,
                 id TEXT NOT NULL,
                 applied_at TEXT NOT NULL,
                 PRIMARY KEY (namespace, id)
             )",
        )?;
    }
    for ((id, sql), done) in migrations.steps.iter().zip(applied.done) {
        if !done {
            tx.execute_batch(sql)?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations(namespace, id, applied_at)
             VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
            [migrations.namespace, id],
        )?;
    }
    if has_table_in(&tx, "main", "meta")? {
        tx.execute(
            "INSERT INTO meta(key, value)
             SELECT 'schema_version', count(*) FROM schema_migrations WHERE true
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write that fails leaves nothing beside where it was going.
    #[test]
    fn a_write_that_fails_leaves_no_file_beside() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("copy.db");

        assert!(beside(&to, |_| anyhow::bail!("cut short")).is_err());

        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// Nor one that cannot be put in place, nor what SQLite left beside one half written.
    #[test]
    fn a_copy_that_cannot_be_placed_leaves_no_file_beside() {
        let dir = tempfile::tempdir().unwrap();
        // A folder with something in it, which no rename replaces.
        let to = dir.path().join("copy.db");
        brain_platform::fs::create_dir_private(&to).unwrap();
        ensure_private_file(&to, Path::new("kept")).unwrap();

        assert!(beside(&to, |_| Ok(())).is_err());
        let half = beside(&dir.path().join("other.db"), |tmp| {
            let mut log = tmp.file_name().context("a name")?.to_owned();
            log.push("-journal");
            ensure_private_file(dir.path(), Path::new(&log))?;
            anyhow::bail!("cut short")
        });
        assert!(half.is_err());

        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["copy.db"]);
    }

    /// Another process drops a daily copy between the look at it and its open.
    #[test]
    fn a_database_gone_before_its_open_to_read_is_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.db");
        ensure_private_file(dir.path(), Path::new("copy.db")).unwrap();
        let gate = dir.path().join("gate");
        ensure_private_file(dir.path(), Path::new("gate")).unwrap();
        let _gate = brain_platform::fs::gate_this_thread("BRAIN_TEST_READ_ONLY_GATE", &gate);
        let (waiting, gone) = (gate.with_extension("waiting"), path.clone());
        let release = std::thread::spawn(move || {
            for _ in 0..1000 {
                if waiting.exists() {
                    remove(&gone).unwrap();
                    remove(&waiting).unwrap();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("no open met the gate");
        });

        let opened = open_read_only(&path);

        release.join().unwrap();
        assert!(matches!(opened, Ok(None)), "{:?}", opened.err());
    }

    #[test]
    fn a_system_error_of_none_is_not_said() {
        let refused =
            || rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_CANTOPEN), None);
        let said = |system| {
            let e = refused().into();
            failed(e, "opening", Path::new("t.db"), "system error", system)
        };
        assert_eq!(said(Some(0)).to_string(), "opening t.db");
        assert_eq!(said(Some(5)).to_string(), "opening t.db (system error 5)");
    }
}
