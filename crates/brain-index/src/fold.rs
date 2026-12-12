//! Stage A of the upgrade: the records of a release before `brain.db`, folded into it. Each file
//! is locked and copied into the archive, its newest copy is brought up to that release's last
//! step and moved in one transaction, and every row is checked to have arrived. What either side
//! holds against reading or recording is never replaced.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_platform::fs::{create_dir_private, remove};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, params_from_iter};
use sha2::{Digest, Sha256};

use crate::db::{self, Durability};
use crate::reindex::abort_at;
use crate::{activity, copies, files, sessions, store};

/// A file a release before `brain.db` kept, and what `brain.db` takes of it.
#[derive(Clone, Copy)]
pub struct Legacy<'a> {
    pub file: &'a str,
    /// The steps that release ran on it, by which a copy of it is brought up to date.
    pub steps: &'a db::Migrations<'a>,
    /// Its daily copies folder, when it had one.
    pub copies: Option<&'a str>,
    /// The marker that says it was made, when it had one.
    pub made: Option<&'a str>,
    /// Each table `brain.db` takes, by its name there and its name in the file.
    pub tables: &'a [(&'a str, &'a str)],
}

/// brain 0.9.0's store.
pub const STORE: Legacy<'static> = Legacy {
    file: files::STORE,
    steps: store::LEGACY_STORE_MIGRATIONS,
    copies: Some(files::COPIES),
    made: Some(files::MADE),
    tables: &[
        ("meta", "meta"),
        ("vaults", "vaults"),
        ("sources", "sources"),
        ("notes", "notes"),
        ("ids", "ids"),
        ("history", "history"),
        ("confirmed_words", "confirmed_words"),
        ("supersessions", "supersessions"),
        ("people", "people"),
        ("person_names", "person_names"),
        ("person_facts", "person_facts"),
    ],
};

/// What past sessions' file kept that cannot be made again; its words go to `cache.db`.
pub const TRANSCRIPTS: Legacy<'static> = Legacy {
    file: files::TRANSCRIPTS,
    steps: sessions::LEGACY_SESSIONS_MIGRATIONS,
    copies: None,
    made: None,
    tables: &[
        ("session_meta", "meta"),
        ("session_tombstones", "tombstones"),
        ("session_skips", "skips"),
        ("session_buried", "buried"),
    ],
};

/// brain 0.9.0's activity record.
pub const ACTIVITY: Legacy<'static> = Legacy {
    file: files::ACTIVITY,
    steps: activity::LEGACY_ACTIVITY_MIGRATIONS,
    copies: None,
    made: None,
    tables: &[
        ("activity_meta", "meta"),
        ("activity_counts", "counts"),
        ("gaps", "gaps"),
        ("activity_sends", "sends"),
        ("misses", "misses"),
        ("slips", "slips"),
        ("room_shown", "shown"),
    ],
};

/// What a fold read; empty when there was nothing to fold.
#[derive(Debug, Default)]
pub struct Held {
    pub read: Vec<Read>,
}

#[derive(Debug)]
pub struct Read {
    pub file: String,
    /// The write lock of the file itself, still held for its stub; none when what was read is a
    /// copy of a file already stubbed.
    pub lock: Option<Connection>,
}

/// Folds what `legacy` names in the data folder `data` into `brain.db`, whose namespaces are
/// `brain`. A file is read unless `brain.made` is there and `brain.db` says its name is folded;
/// then only what it holds against reading or recording is taken. A stub's newest copy is read
/// only when `brain.db` does not say so, which is a `brain.db` that was lost. Called only by the
/// holder of `writer.lock`. A fold that fails before its commit takes no row into `brain.db` and
/// leaves every earlier release's file as it was.
pub fn truth(
    data: &Path,
    now: Timestamp,
    brain: &[&db::Migrations],
    legacy: &[Legacy<'_>],
) -> anyhow::Result<Held> {
    // What this run writes, removed when it fails before anything is folded.
    let mut written = Vec::new();
    let held = fold(data, now, brain, legacy, &mut written);
    if held.is_err() {
        for path in &written {
            // The failure that led here is the one to say.
            let _ = db::clear(path);
        }
    }
    let swept = sweep(data, legacy);
    let held = held?;
    swept?;
    Ok(held)
}

fn fold(
    data: &Path,
    now: Timestamp,
    brain: &[&db::Migrations],
    legacy: &[Legacy<'_>],
    written: &mut Vec<PathBuf>,
) -> anyhow::Result<Held> {
    let brain_db = data.join(files::BRAIN);
    let archive = data.join(files::LEGACY_ARCHIVE);
    let upgraded = data.join(files::BRAIN_MADE).exists();
    let folded = folded(&brain_db)?;

    // Every lock is taken before the first copy, so a busy file leaves nothing behind.
    let mut sources = Vec::new();
    let mut unreadable = Vec::new();
    for l in legacy {
        let path = data.join(l.file);
        if copies::unreadable(&path) {
            if l.copies.is_some_and(|dir| copies::has_any(&data.join(dir))) {
                bail!(
                    "{} cannot be read; it is restored from its daily copies before it is folded",
                    path.display()
                );
            }
            unreadable.push(l.file);
            continue;
        }
        let Some(conn) = db::hold(&path)? else {
            continue;
        };
        match found(&conn).with_context(|| format!("reading {}", path.display()))? {
            Found::Records => sources.push((l, Some(conn))),
            Found::Stub
                if !folded.iter().any(|f| f == l.file) && newest(&archive, l.file)?.is_some() =>
            {
                sources.push((l, None));
            }
            Found::Stub | Found::Nothing => {}
        }
    }
    if sources.is_empty() && unreadable.is_empty() {
        return Ok(Held::default());
    }

    create_dir_private(&archive)?;
    for (l, _) in sources.iter().filter(|(_, lock)| lock.is_some()) {
        let number = newest(&archive, l.file)?.map_or(1, |(n, _)| n + 1);
        let to = archive.join(format!("{}.{number}", l.file));
        let from = db::open_read_only(&data.join(l.file))?
            .with_context(|| format!("{} is gone", l.file))?;
        db::vacuum_into(&from, &to).with_context(|| format!("copying {}", l.file))?;
        written.push(to);
    }

    // The newest copy of each is what is folded, brought up to its release's last step beside it.
    let mut upgrading = Vec::new();
    for (l, _) in &sources {
        let (_, copy) = newest(&archive, l.file)?.context("a file read has a copy")?;
        let whole = copies::whole(&copy)
            .with_context(|| format!("the copy {} does not read whole", copy.display()))?;
        let to = data.join(format!("{}.upgrading", l.file));
        // A log a cut run left would be read as the new file's own.
        db::clear(&to)?;
        db::vacuum_into(&whole, &to)?;
        drop(db::open(&to, l.steps, Durability::Normal)?);
        upgrading.push(to);
    }

    // A copy of brain.db as it was, kept first; a new one is removed if the fold fails.
    if fs::metadata(&brain_db).is_ok_and(|m| m.len() > 0) {
        let as_is = db::open_copy(&brain_db)?;
        let steps: i64 =
            as_is.query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))?;
        written.push(db::keep_copy(&as_is, &brain_db, steps as usize)?);
    } else {
        written.push(brain_db.clone());
    }
    // With that copy kept, no step needs one of its own.
    for migrations in brain {
        drop(db::open(&brain_db, migrations, Durability::Normal)?);
    }
    let mut conn = db::open(&brain_db, store::MIGRATIONS, Durability::Full)?;
    // Whole tables are replaced, in any order.
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    for (i, ((l, _), path)) in sources.iter().zip(&upgrading).enumerate() {
        db::attach(&conn, path, &schema(i), l.steps)?;
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Taken before any table is replaced, and put back after all are.
    let mut kept = fences(&tx, |fence| {
        Ok(db::has_table(&tx, fence.table)?.then(|| fence.table.to_string()))
    })?;
    for (i, (l, _)) in sources.iter().enumerate() {
        if upgraded && folded.iter().any(|f| f == l.file) {
            // An earlier release ran again: its rows stay in the archive.
            kept.extend(fences(&tx, |fence| {
                Ok(l.tables
                    .iter()
                    .find(|(new, _)| *new == fence.table)
                    .map(|(_, old)| format!("{}.{old}", schema(i))))
            })?);
        } else {
            replace(&tx, &schema(i), l)?;
        }
    }
    put(&tx, kept)?;
    mark_folded(&tx, "main")?;
    if !unreadable.is_empty() {
        say_unreadable(&tx, &unreadable)?;
    }
    let today = now.to_zoned(TimeZone::system()).date();
    let lost = sources.iter().any(|(_, lock)| lock.is_none())
        || !copies::set_aside(data, files::BRAIN).is_empty();
    if lost {
        fail_closed(
            data,
            &tx,
            copied_on(&archive, legacy)?.unwrap_or(today),
            today,
        )?;
    } else if upgraded {
        // What an earlier release said since may be a no.
        store::stop_sharing(&tx)?;
    }
    // As every change to a fence does, so a mirror without what was added never counts as whole.
    // A cache that is missing or cannot be written is left to the writer start that rechecks it.
    if let Ok(cache) = db::open_copy(&data.join(files::CACHE)) {
        let _ = sessions::unmark(&cache);
    }
    abort_at("fold-before-commit");
    tx.commit()?;
    written.clear();
    abort_at("fold-committed");
    for file in unreadable {
        copies::move_aside_existing(data, file, now)?;
    }
    Ok(Held {
        read: sources
            .into_iter()
            .map(|(l, lock)| Read {
                file: l.file.to_string(),
                lock,
            })
            .collect(),
    })
}

/// The name the `i`th file read is attached under.
fn schema(i: usize) -> String {
    format!("legacy{i}")
}

/// What a file under a legacy name holds.
enum Found {
    Nothing,
    /// What an upgrade leaves there, which every release refuses.
    Stub,
    Records,
}

/// A database is an earlier release's when its `meta` says how many steps it ran.
fn found(conn: &Connection) -> rusqlite::Result<Found> {
    if !db::has_table(conn, "meta")? {
        return Ok(Found::Nothing);
    }
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match version.as_deref() {
        None => Found::Nothing,
        Some("999") => Found::Stub,
        Some(_) => Found::Records,
    })
}

/// Whether nothing was ever kept at `path`: no file, or one that is no release's.
pub(crate) fn never_used(path: &Path) -> bool {
    db::open_read_only(path)
        .is_ok_and(|c| c.is_none_or(|c| matches!(found(&c), Ok(Found::Nothing))))
}

/// Writes that `schema`'s `brain.db` has taken what it will take from every legacy name.
pub(crate) fn mark_folded(conn: &Connection, schema: &str) -> rusqlite::Result<()> {
    for file in files::TRUTH {
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO {schema}.meta(key, value) VALUES ('folded:' || ?1, '1')"
            ),
            [file],
        )?;
    }
    Ok(())
}

/// The legacy names `brain.db` says are folded; none with no `brain.db`.
fn folded(brain_db: &Path) -> anyhow::Result<Vec<String>> {
    let Some(conn) = db::open_read_only(brain_db)? else {
        return Ok(Vec::new());
    };
    if !db::has_table(&conn, "meta")? {
        return Ok(Vec::new());
    }
    let mut st = conn.prepare("SELECT substr(key, 8) FROM meta WHERE key LIKE 'folded:%'")?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The names in the folder `dir`; none when there is no such folder.
fn names(dir: &Path) -> anyhow::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    Ok(entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect())
}

/// The numbered copies of `file` in the archive, each with its number.
fn numbered(archive: &Path, file: &str) -> anyhow::Result<Vec<(u64, PathBuf)>> {
    Ok(names(archive)?
        .into_iter()
        .filter_map(|name| {
            let number = name.strip_prefix(file)?.strip_prefix('.')?.parse().ok()?;
            Some((number, archive.join(name)))
        })
        .collect())
}

fn newest(archive: &Path, file: &str) -> anyhow::Result<Option<(u64, PathBuf)>> {
    Ok(numbered(archive, file)?.into_iter().max())
}

/// The day of the oldest copy in the archive: from then on the files and `brain.db` may have
/// parted.
fn copied_on(archive: &Path, legacy: &[Legacy<'_>]) -> anyhow::Result<Option<Date>> {
    let mut oldest = None;
    for l in legacy {
        for (_, path) in numbered(archive, l.file)? {
            let at = Timestamp::try_from(fs::metadata(&path)?.modified()?)?;
            oldest = Some(oldest.map_or(at, |held: Timestamp| held.min(at)));
        }
    }
    Ok(oldest.map(|at| at.to_zoned(TimeZone::system()).date()))
}

/// Removes the temporary copies of this run and of a cut one, which hold what the files hold.
fn sweep(data: &Path, legacy: &[Legacy<'_>]) -> anyhow::Result<()> {
    let archive = data.join(files::LEGACY_ARCHIVE);
    for l in legacy {
        let upgrading = format!("{}.upgrading", l.file);
        for name in names(data)? {
            if name.starts_with(&upgrading) {
                remove(&data.join(name))?;
            }
        }
        let copy = format!("{}.", l.file);
        for name in names(&archive)? {
            if name.starts_with(&copy) && name.contains(".tmp.") {
                remove(&archive.join(name))?;
            }
        }
    }
    Ok(())
}

/// Replaces the tables `legacy` gives `brain.db` with those of its copy, attached as `schema`,
/// and checks that every row arrived. `meta` is shared with `brain.db`'s own keys, so it is
/// merged by key.
fn replace(conn: &Connection, schema: &str, legacy: &Legacy<'_>) -> anyhow::Result<()> {
    for &(new, old) in legacy.tables {
        // The key's columns first, so ordering by them all is the key's order.
        let columns: Vec<String> = conn
            .prepare(
                "SELECT '\"' || name || '\"' FROM pragma_table_info(?1, ?2)
                 ORDER BY pk = 0, pk, cid",
            )?
            .query_map([old, schema], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let columns = columns.join(", ");
        // A file's count of its own steps is not a row to keep.
        let rows = match old {
            "meta" => " WHERE key IS NOT 'schema_version'",
            _ => "",
        };
        let from = format!("SELECT {columns} FROM {schema}.\"{old}\"{rows}");
        let mut to = format!("SELECT {columns} FROM main.\"{new}\"");
        if new == "meta" {
            to += &format!(" WHERE key IN (SELECT key FROM ({from}))");
        } else {
            conn.execute(&format!("DELETE FROM main.\"{new}\""), [])?;
        }
        conn.execute(
            &format!("INSERT OR REPLACE INTO main.\"{new}\"({columns}) {from}"),
            [],
        )?;
        let order = format!(" ORDER BY {columns}");
        ensure!(
            digest(conn, &(from + &order))? == digest(conn, &(to + &order))?,
            "the rows of {new} did not arrive as {} holds them",
            legacy.file
        );
    }
    Ok(())
}

/// How many rows `sql` gives, and a hash of them in order, each value told apart by its type and
/// length.
fn digest(conn: &Connection, sql: &str) -> rusqlite::Result<(usize, [u8; 32])> {
    let mut st = conn.prepare(sql)?;
    let columns = st.column_count();
    let mut rows = st.query([])?;
    let mut hash = Sha256::new();
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        for i in 0..columns {
            let (kind, bytes) = match row.get_ref(i)? {
                ValueRef::Null => (0, Vec::new()),
                ValueRef::Integer(v) => (1, v.to_le_bytes().to_vec()),
                ValueRef::Real(v) => (2, v.to_le_bytes().to_vec()),
                ValueRef::Text(v) => (3, v.to_vec()),
                ValueRef::Blob(v) => (4, v.to_vec()),
            };
            hash.update([kind]);
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    Ok((count, hash.finalize().into()))
}

/// A table of `brain.db` whose rows can keep something from being read or recorded.
struct Fence {
    table: &'static str,
    /// Its copy beside the words in `cache.db`, when it has one.
    mirror: Option<&'static str>,
    columns: &'static str,
    /// Which of its rows do; `{facts}` is the same source's `person_facts`.
    rows: &'static str,
    /// What a row already there with its key gives way to.
    clash: &'static str,
}

const FACTS: &str = "person_facts";

/// Parents before their children.
const FENCES: [Fence; 8] = [
    Fence {
        table: "session_meta",
        mirror: Some("fence_meta"),
        columns: "key, value",
        rows: "(key = 'switch' AND value = 'off') OR (key = 'paused' AND value = '1')",
        clash: "REPLACE",
    },
    Fence {
        table: "session_tombstones",
        mirror: Some("fence_session_tombstones"),
        columns: "kind, value, last, folder, made",
        rows: "1",
        clash: "IGNORE",
    },
    Fence {
        table: "session_skips",
        mirror: Some("fence_session_skips"),
        columns: "folder",
        rows: "1",
        clash: "IGNORE",
    },
    Fence {
        table: "session_buried",
        mirror: Some("fence_session_buried"),
        columns: "file, size, mtime_ns",
        rows: "1",
        clash: "IGNORE",
    },
    Fence {
        table: "people",
        mirror: Some("fence_declined_people"),
        columns: "id, display_name, kind, made_by, created_at",
        rows: "id IN (SELECT person FROM {facts} WHERE state = 'declined')",
        clash: "IGNORE",
    },
    Fence {
        table: "person_names",
        mirror: Some("fence_declined_person_names"),
        columns: "id, person, name, folded, origin",
        rows: "person IN (SELECT person FROM {facts} WHERE state = 'declined')",
        clash: "IGNORE",
    },
    Fence {
        table: FACTS,
        mirror: Some("fence_declined_person_facts"),
        columns: "id, person, scope, source, state, at, evidence_key",
        rows: "state = 'declined'",
        clash: "IGNORE",
    },
    Fence {
        table: "settings",
        mirror: None,
        columns: "key, value",
        rows: "key = 'hours' AND value = 'off'",
        clash: "REPLACE",
    },
];

type Fenced = Vec<(&'static Fence, Vec<Value>)>;

/// The fences one source holds; `name` gives its name for a table, `None` where it has none.
fn fences(
    from: &Connection,
    name: impl Fn(&Fence) -> rusqlite::Result<Option<String>>,
) -> rusqlite::Result<Fenced> {
    let facts = FENCES.iter().find(|f| f.table == FACTS).map(&name);
    let facts = facts.transpose()?.flatten().unwrap_or_default();
    let mut out = Vec::new();
    for fence in &FENCES {
        let Some(table) = name(fence)? else {
            continue;
        };
        let rows = fence.rows.replace("{facts}", &facts);
        let mut st = from.prepare(&format!(
            "SELECT {} FROM {table} WHERE {rows}",
            fence.columns
        ))?;
        let columns = st.column_count();
        let mut found = st.query([])?;
        while let Some(row) = found.next()? {
            let values = (0..columns).map(|i| row.get(i)).collect::<Result<_, _>>()?;
            out.push((fence, values));
        }
    }
    Ok(out)
}

/// Adds `fences` to the `brain.db` `into`; nothing there is taken away.
fn put(into: &Connection, fences: Fenced) -> rusqlite::Result<()> {
    for (fence, values) in fences {
        let slots = vec!["?"; values.len()].join(", ");
        into.execute(
            &format!(
                "INSERT OR {} INTO {}({}) VALUES ({slots})",
                fence.clash, fence.table, fence.columns
            ),
            params_from_iter(values),
        )?;
    }
    Ok(())
}

/// What a `brain.db` brought back from `copy_day` does before anything reads it: nothing is
/// shared, the days it never saw are written down, and the fences a set aside `brain.db` and the
/// copy beside the words still hold go back in. With neither of them whole, past sessions are
/// paused.
pub(crate) fn fail_closed(
    data: &Path,
    conn: &Connection,
    copy_day: Date,
    today: Date,
) -> anyhow::Result<()> {
    store::mark_restored(conn, copy_day, today)?;
    if !union_lost(data, conn)? {
        conn.execute(
            "INSERT OR REPLACE INTO session_meta(key, value) VALUES (?1, ?2)",
            params!["paused", "1"],
        )?;
    }
    Ok(())
}

/// Adds the fences a lost `brain.db` left behind. Whether one of the places was whole: a set
/// aside file whose fence tables all read, or a mirror marked complete in a sound `cache.db`.
fn union_lost(data: &Path, into: &Connection) -> anyhow::Result<bool> {
    let mut whole = false;
    for name in copies::set_aside(data, files::BRAIN) {
        let held = db::open_read_only(&data.join(name)).ok().flatten();
        let read = held.and_then(|c| fences(&c, |f| Ok(Some(f.table.to_string()))).ok());
        if let Some(read) = read {
            put(into, read)?;
            whole = true;
        }
    }
    if let Some(cache) = copies::whole(&data.join(files::CACHE))
        && let Ok(read) = fences(&cache, |f| Ok(f.mirror.map(str::to_string)))
    {
        put(into, read)?;
        whole |= sessions::marked(&cache)?;
    }
    Ok(whole)
}

/// Leaves the notice that `unreadable` were set aside and the rest folded.
fn say_unreadable(conn: &Connection, unreadable: &[&str]) -> rusqlite::Result<()> {
    let text = unreadable
        .iter()
        .map(|file| {
            format!(
                "brain could not read {file}, which an earlier release wrote. It kept it in its \
                 data folder as a file whose name starts {file}.unreadable- and upgraded the rest."
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
        [store::notice_key(store::LEGACY_UNREADABLE), text],
    )?;
    Ok(())
}
