//! What is looked at before the first upgrade of a folder a release before `brain.db` wrote: a
//! folder that is not plainly healthy is left as it is, with a list of what is wrong. Nothing
//! here writes a record; a record's file mode is tightened, as every open of it does.

use std::fs;
use std::path::Path;

use anyhow::Context;
use brain_platform::fs::tighten_private_file;
use rusqlite::{Connection, ErrorCode, OptionalExtension};

use crate::fold::{self, Legacy};
use crate::{copies, db, files};

/// The work graph of a release before `brain.db`, which no upgrade takes yet.
const WORK: &str = "work.db";
const WORK_COPIES: &str = "work-copies";

/// The count of steps in a file an upgrade left a stub in.
const STUB_STEPS: usize = 999;

const UNTOUCHED: &str = "your notes and these files are left as they are";
const RUN_THE_OLD_RELEASE: &str =
    "install brain 0.14.1 again over this folder and let it start once: it restores the record";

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
    let aside = work_aside();
    Ok(entries(data)?.iter().any(|name| {
        files::TRUTH
            .iter()
            .chain(&fold::BESIDE)
            .chain(&[WORK, WORK_COPIES])
            .any(|known| name == known)
            || name.starts_with(&aside)
    }))
}

/// What the name of a work graph set aside as unreadable starts with.
fn work_aside() -> String {
    format!("{WORK}.unreadable-")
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
    let (conn, steps) = match read(data, file)? {
        Held::Faulty(fault) => return Ok(Some(fault)),
        Held::Stub => return Ok(None),
        Held::Records { conn, steps } if steps > 0 => (conn, steps),
        Held::Nothing | Held::Records { .. } => return gone(data, record),
    };
    let shipped = record.steps.steps.len();
    if steps > shipped {
        let evidence = format!("{steps} steps, the newest release shipped {shipped}");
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
        Some(dir) => entries(&data.join(dir))?.len(),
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
    fault.remedy = RUN_THE_OLD_RELEASE;
    Ok(Some(fault))
}

/// The work graph holds a record once it has a node, in its file or, with no graph there to read,
/// in what stands in for it. A copy that cannot be read may hold one, so it is a fault of its own.
fn of_work(data: &Path) -> anyhow::Result<Vec<Fault>> {
    let mut found = Vec::new();
    let (rows, place) = match read_any(data, WORK)? {
        Held::Faulty(fault) => return Ok(vec![fault]),
        Held::Records { conn, .. } => (nodes(&conn, WORK)?, WORK.to_string()),
        Held::Stub => return Ok(found),
        Held::Nothing => {
            let mut rows = 0;
            for copy in entries(&data.join(WORK_COPIES))? {
                let name = format!("{WORK_COPIES}/{copy}");
                match read_any(data, &name)? {
                    Held::Records { conn, .. } => rows += nodes(&conn, &name)?,
                    // Another name is no copy: a log, one a cut run left half made, or a stray.
                    Held::Faulty(fault) if copies::named(&copy).is_some() => {
                        found.push(Fault {
                            file: name,
                            ..fault
                        });
                    }
                    Held::Faulty(_) | Held::Nothing | Held::Stub => {}
                }
            }
            let aside = work_aside();
            let aside = entries(data)?
                .iter()
                .filter(|n| n.starts_with(&aside) && !n.ends_with("-wal") && !n.ends_with("-shm"))
                .count();
            if aside > 0 {
                let evidence = format!("no graph, {aside} set aside, {rows} nodes in copies");
                found.push(Fault::new("work-not-folded", WORK, evidence));
                return Ok(found);
            }
            (rows, WORK_COPIES.to_string())
        }
    };
    if rows > 0 {
        let evidence = format!("{rows} nodes, which this release cannot take yet");
        found.push(Fault::new("work-not-folded", &place, evidence));
    }
    Ok(found)
}

fn nodes(conn: &Connection, file: &str) -> anyhow::Result<i64> {
    let there = db::has_table(conn, "work_nodes").with_context(|| could_not_look(file))?;
    if !there {
        return Ok(0);
    }
    conn.query_row("SELECT count(*) FROM work_nodes", [], |r| r.get(0))
        .with_context(|| could_not_look(file))
}

/// `read_any`, for a record: one with tables and no count of steps is a fault.
fn read(data: &Path, file: &str) -> anyhow::Result<Held> {
    Ok(match read_any(data, file)? {
        Held::Records { conn, steps: 0 } => {
            let count = tables(&conn).with_context(|| could_not_look(file))?.len();
            let has_meta = db::has_table(&conn, "meta").with_context(|| could_not_look(file))?;
            let version = has_meta
                .then(|| steps_in(&conn))
                .transpose()
                .with_context(|| could_not_look(file))?
                .flatten();
            match version {
                Some(_) => Held::Records { conn, steps: 0 },
                None => {
                    let evidence = format!("{count} tables");
                    Held::Faulty(Fault::new("no-step-count", file, evidence))
                }
            }
        }
        held => held,
    })
}

/// Reads `file` of `data` whole, every page and every index, and leaves no log of its own.
fn read_any(data: &Path, file: &str) -> anyhow::Result<Held> {
    let path = data.join(file);
    let size = match fs::metadata(&path) {
        Ok(found) => found.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Held::Nothing),
        Err(e) => return Err(e).with_context(|| could_not_look(file)),
    };
    if size == 0 {
        return Ok(Held::Nothing);
    }
    tighten_private_file(&path).with_context(|| could_not_look(file))?;
    match whole(&path) {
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

/// `None` when the file is gone or holds no table.
fn whole(path: &Path) -> anyhow::Result<Option<Held>> {
    let Some(conn) = db::open_to_look(path)? else {
        return Ok(None);
    };
    let said: Vec<String> = conn
        .prepare("PRAGMA integrity_check")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if said != ["ok"] {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let evidence = format!("{} integrity check messages", said.len());
        return Ok(Some(Held::Faulty(Fault::new(
            "file-damaged",
            &name,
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
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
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
