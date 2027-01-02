//! What is looked at before the first upgrade of a folder a release before `brain.db` wrote: a
//! folder that is not plainly healthy is left as it is, with a list of what is wrong. Nothing
//! here writes a record; a record's file mode is tightened, as every open of it does, and its logs'
//! with it.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::{copy_private, create_dir_private, remove_any, tighten_private_file};
use rusqlite::{Connection, ErrorCode, OptionalExtension};

use crate::db::beside;
use crate::fold::{self, Legacy};
use crate::{copies, db, files};

/// The work graph of a release before `brain.db`, which no upgrade takes yet.
const WORK: &str = "work.db";
const WORK_COPIES: &str = "work-copies";

/// The count of steps in a file an upgrade left a stub in.
const STUB_STEPS: usize = 999;

const UNTOUCHED: &str = "your notes and these files are left as they are";
const MOVE_IT_OUT: &str =
    "move that file out of the folder and brain starts, unless something else is named here";
const RUN_THE_OLD_RELEASE: &str =
    "install brain 0.14.1 again over this folder and let it start once: it restores the record";

const NO_COPY: &str = "there is no daily copy to restore it from; install brain 0.14.1 over this \
                       folder and let it start once: it starts a new record from the notes";
/// No notes hold hours, and 0.14.1 knows no marker of them.
const NO_HOURS_COPY: &str = "there is no daily copy to restore it from; move hours.made out of \
                             the folder and brain starts with no hours, unless something else is \
                             named here";

/// One thing that keeps a folder from being upgraded. Its evidence is counts and states, never
/// what a record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub name: &'static str,
    pub file: String,
    pub evidence: String,
    pub remedy: &'static str,
}

impl Fault {
    fn new(name: &'static str, file: &str, evidence: String) -> Fault {
        Fault {
            name,
            file: file.to_string(),
            evidence,
            remedy: UNTOUCHED,
        }
    }
}

/// A start refused for what `faults` found.
#[derive(Debug)]
pub struct Refused(pub Vec<Fault>);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "brain has not upgraded this folder and has changed nothing in it:"
        )?;
        for fault in &self.0 {
            write!(
                f,
                " {} in {} ({}; {}).",
                fault.name, fault.file, fault.evidence, fault.remedy
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for Refused {}

/// What keeps the data folder `data` from being upgraded, by the records `legacy` names and the
/// work graph. None in a folder with no upgrade ahead of it: one with `brain.db`, or that shows it
/// had one. An error when a file could not be looked at, which says nothing of what it holds.
pub fn faults(data: &Path, legacy: &[Legacy<'_>]) -> anyhow::Result<Vec<Fault>> {
    if has_or_had_brain(data) {
        return Ok(Vec::new());
    }
    let copies = data.join(files::LOOK_COPIES);
    let clear = || remove_any(&copies).with_context(|| format!("removing {}", copies.display()));
    // A cut run's.
    clear()?;
    let found = of_all(data, legacy);
    let cleared = clear();
    let found = found?;
    cleared?;
    Ok(found)
}

fn of_all(data: &Path, legacy: &[Legacy<'_>]) -> anyhow::Result<Vec<Fault>> {
    let mut found = Vec::new();
    for record in legacy {
        found.extend(of_record(data, record)?);
    }
    found.extend(of_work(data)?);
    Ok(found)
}

/// Whether `brain.db` is in `data` or was: a folder that shows either had its upgrade begun.
pub(crate) fn has_or_had_brain(data: &Path) -> bool {
    data.join(files::BRAIN).exists() || had_brain(data)
}

/// Whether `data` shows it had a `brain.db`, by its marker or its copies, whatever is there now.
pub(crate) fn had_brain(data: &Path) -> bool {
    data.join(files::BRAIN_MADE).exists() || copies::has_any(&data.join(files::BRAIN_COPIES))
}

/// Whether `data` has a record of a release before `brain.db`, or what one left beside it, by name
/// alone: what it holds is for a writer's start to look at.
pub(crate) fn awaits_upgrade(data: &Path) -> anyhow::Result<bool> {
    let named = entries(data)?.iter().any(|name| {
        files::TRUTH
            .iter()
            .chain(&fold::BESIDE)
            .chain(&[WORK, WORK_COPIES])
            .any(|known| name == known)
    });
    Ok(named || !copies::set_aside(data, WORK).is_empty())
}

/// What a file holds.
enum Held {
    /// No file, an empty one, or a database with no table.
    Nothing,
    Records {
        conn: Connection,
        steps: usize,
    },
    Stub,
    Faulty(Fault),
}

fn of_record(data: &Path, record: &Legacy<'_>) -> anyhow::Result<Option<Fault>> {
    let file = record.file;
    let (conn, steps) = match read_any(data, file)? {
        Held::Faulty(fault) => return Ok(Some(fault)),
        Held::Stub => return Ok(None),
        Held::Nothing => return gone(data, record),
        Held::Records { conn, steps: 0 } => {
            let count = tables(&conn).with_context(|| could_not_look(file))?.len();
            let evidence = format!("{count} tables");
            return Ok(Some(Fault::new("no-step-count", file, evidence)));
        }
        Held::Records { conn, steps } => (conn, steps),
    };
    let shipped = record.steps.steps.len();
    if steps > shipped {
        let evidence = format!("{steps} steps, the newest release shipped {shipped}");
        return Ok(Some(Fault::new("steps-newer", file, evidence)));
    }
    // A step put in below the newest leaves the count within what shipped.
    if let Err(e) = db::check_known(&conn, record.steps) {
        if !e.is::<db::Newer>() {
            return Err(e.context(could_not_look(file)));
        }
        let evidence = format!("{steps} steps, one of them unknown to this release");
        return Ok(Some(Fault::new("steps-newer", file, evidence)));
    }
    let made = db::open_memory()?;
    for (_, sql) in &record.steps.steps[..steps] {
        made.execute_batch(sql)?;
    }
    let mut missing = 0;
    for table in tables(&made)? {
        if !db::has_table(&conn, &table).with_context(|| could_not_look(file))? {
            missing += 1;
        }
    }
    Ok((missing > 0).then(|| {
        let evidence = format!("{steps} steps, {missing} tables missing");
        Fault::new("table-missing", file, evidence)
    }))
}

/// The fault of a record that holds nothing where its marker or its copies say there was one.
fn gone(data: &Path, record: &Legacy<'_>) -> anyhow::Result<Option<Fault>> {
    let marked = record.made.is_some_and(|m| data.join(m).exists());
    let copies = match record.copies {
        Some(dir) => daily(&data.join(dir))?.len(),
        None => 0,
    };
    if !marked && copies == 0 {
        return Ok(None);
    }
    let marker = if marked {
        "marked as made"
    } else {
        "no marker"
    };
    let mut fault = Fault::new(
        "record-gone",
        record.file,
        format!("no record, {marker}, {copies} daily copies"),
    );
    fault.remedy = match copies {
        0 if record.file == files::HOURS => NO_HOURS_COPY,
        0 => NO_COPY,
        _ => RUN_THE_OLD_RELEASE,
    };
    Ok(Some(fault))
}

/// The work graph holds a record once it has a node: in its file, in one set aside where that has
/// none, or, with no graph there to read, in a daily copy. A copy or a file set aside that cannot
/// be read may hold one.
fn of_work(data: &Path) -> anyhow::Result<Vec<Fault>> {
    let mut found = Vec::new();
    let mut in_copies = 0;
    match read_any(data, WORK)? {
        Held::Faulty(fault) => return Ok(vec![fault]),
        Held::Stub => return Ok(found),
        Held::Records { conn, .. } => {
            let rows = nodes(&conn, WORK)?;
            if rows > 0 {
                return Ok(vec![not_folded(WORK, rows)]);
            }
        }
        Held::Nothing => {
            for copy in daily(&data.join(WORK_COPIES))? {
                let name = format!("{WORK_COPIES}/{copy}");
                match read_any(data, &name)? {
                    Held::Records { conn, .. } => in_copies += nodes(&conn, &name)?,
                    Held::Faulty(fault) => found.push(fault),
                    Held::Nothing | Held::Stub => {}
                }
            }
        }
    }
    if in_copies > 0 {
        found.push(not_folded(WORK_COPIES, in_copies));
    }
    for name in copies::set_aside(data, WORK) {
        let mut fault = match read_any(data, &name)? {
            Held::Records { conn, .. } => match nodes(&conn, &name)? {
                0 => continue,
                rows => not_folded(&name, rows),
            },
            Held::Faulty(_) => {
                let evidence = "set aside, and it cannot be read, so it may hold work";
                Fault::new("work-not-folded", &name, evidence.to_string())
            }
            Held::Nothing | Held::Stub => continue,
        };
        fault.remedy = MOVE_IT_OUT;
        found.push(fault);
    }
    Ok(found)
}

fn not_folded(place: &str, rows: i64) -> Fault {
    let evidence = format!("{rows} nodes, which this release cannot take yet");
    Fault::new("work-not-folded", place, evidence)
}

fn nodes(conn: &Connection, file: &str) -> anyhow::Result<i64> {
    let there = db::has_table(conn, "work_nodes").with_context(|| could_not_look(file))?;
    if !there {
        return Ok(0);
    }
    conn.query_row("SELECT count(*) FROM work_nodes", [], |r| r.get(0))
        .with_context(|| could_not_look(file))
}

/// Reads `file` of `data` whole, every page and every index. A file with a log already there is
/// only read, which can leave a `-shm`, and that holds no data.
fn read_any(data: &Path, file: &str) -> anyhow::Result<Held> {
    let path = data.join(file);
    // Before its size: a link, even to nothing, is not taken for a missing file.
    if !tighten_private_file(&path).with_context(|| could_not_look(file))? {
        return Ok(Held::Nothing);
    }
    for end in db::LOGS {
        tighten_private_file(&beside(&path, end)).with_context(|| could_not_look(file))?;
    }
    let size = fs::metadata(&path)
        .with_context(|| could_not_look(file))?
        .len();
    if size == 0 {
        return Ok(Held::Nothing);
    }
    let held = match whole(&path, file) {
        // SQLite says so of a journal only when no process is writing.
        Err(e) if to_roll_back(&e, &path) => {
            let copy = rolled_back(data, &path).with_context(|| could_not_look(file))?;
            whole(&copy, file)
        }
        held => held,
    };
    match held {
        Ok(held) => Ok(held.unwrap_or(Held::Nothing)),
        Err(e) => match e.downcast_ref::<rusqlite::Error>().and_then(of_the_file) {
            Some(ErrorCode::NotADatabase) => Ok(Held::Faulty(Fault::new(
                "not-a-database",
                file,
                format!("{size} bytes"),
            ))),
            Some(_) => Ok(Held::Faulty(Fault::new(
                "file-damaged",
                file,
                "SQLite cannot read it".to_string(),
            ))),
            None => Err(e.context(could_not_look(file))),
        },
    }
}

/// Whether `e` says that the database at `path`, opened to read only, has a journal a cut write
/// left, which must be rolled back first.
fn to_roll_back(e: &anyhow::Error, path: &Path) -> bool {
    e.downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code)
        == Some(ErrorCode::ReadOnly)
        && beside(path, "-journal").exists()
}

/// A private copy of the database at `path` with the write its journal is of rolled back. The
/// file and its journal stay as they are, for the upgrade to roll back once the folder is taken.
fn rolled_back(data: &Path, path: &Path) -> anyhow::Result<PathBuf> {
    let dir = data.join(files::LOOK_COPIES);
    create_dir_private(&dir)?;
    let copy = dir.join(path.file_name().context("a database path has a name")?);
    for end in ["", "-wal", "-journal"] {
        let from = beside(path, end);
        if from.exists() {
            copy_private(&from, &beside(&copy, end))?;
        }
    }
    // Opens it to write, which is what rolls it back. What it says is asked again by the look.
    let _ = db::quick_check(&copy);
    Ok(copy)
}

/// What the database at `path` holds, a fault of it named as `file`'s. `None` when the file is gone
/// or holds no table.
fn whole(path: &Path, file: &str) -> anyhow::Result<Option<Held>> {
    let Some(conn) = db::open_to_look(path)? else {
        return Ok(None);
    };
    let said: Vec<String> = conn
        .prepare("PRAGMA integrity_check")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if said != ["ok"] {
        let evidence = format!("{} integrity check messages", said.len());
        return Ok(Some(Held::Faulty(Fault::new(
            "file-damaged",
            file,
            evidence,
        ))));
    }
    if tables(&conn)?.is_empty() {
        return Ok(None);
    }
    let steps = match db::has_table(&conn, "meta")? {
        true => steps_in(&conn)?.unwrap_or(0),
        false => 0,
    };
    Ok(Some(match steps {
        STUB_STEPS => Held::Stub,
        steps => Held::Records { conn, steps },
    }))
}

/// The count of steps `meta` says ran, when it says one.
fn steps_in(conn: &Connection) -> rusqlite::Result<Option<usize>> {
    let held: Option<String> = conn
        .query_row(
            "SELECT CAST(value AS TEXT) FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(held.and_then(|v| v.parse().ok()))
}

fn tables(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table'
         AND name NOT LIKE 'sqlite~_%' ESCAPE '~'",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

/// What SQLite says of the file itself. The rest say another holds it, or this process cannot
/// reach it or finish with it, which the next look may find changed.
fn of_the_file(e: &rusqlite::Error) -> Option<ErrorCode> {
    e.sqlite_error_code().filter(|code| {
        !matches!(
            code,
            ErrorCode::DatabaseBusy
                | ErrorCode::DatabaseLocked
                | ErrorCode::FileLockingProtocolFailed
                | ErrorCode::CannotOpen
                | ErrorCode::PermissionDenied
                | ErrorCode::ReadOnly
                | ErrorCode::DiskFull
                | ErrorCode::SystemIoFailure
                | ErrorCode::OutOfMemory
                | ErrorCode::OperationInterrupted
        )
    })
}

fn could_not_look(file: &str) -> String {
    format!("brain could not look at {file} and has changed nothing; it tries again")
}

/// The names of the daily copies in `dir`, in order: a log, a copy a cut run left half made or a
/// stray is none.
fn daily(dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut names = entries(dir)?;
    names.retain(|name| copies::named(name).is_some());
    names.sort();
    Ok(names)
}

/// The names in the folder `dir`; none when there is no such folder.
fn entries(dir: &Path) -> anyhow::Result<Vec<String>> {
    let found = match fs::read_dir(dir) {
        Ok(found) => found,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut names = Vec::new();
    for entry in found {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    Ok(names)
}
