//! Stage A of the upgrade: the records of a release before `brain.db`, folded into it. Each file
//! is locked and copied into the archive, its newest copy is brought up to that release's last
//! step and moved in one transaction, and every row is checked to have arrived. What either side
//! holds against reading or recording is never replaced, and a `brain.db` that holds nothing is
//! built beside its name, so it never exists without its rows.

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
use crate::sessions::{FACTS, FENCES, Fence};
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
/// only when `brain.db` does not say so, which is a `brain.db` that was lost, as is one that
/// holds nothing once `brain.made` is there. Called only by the holder of `writer.lock`. A fold
/// that fails before its rows are in `brain.db` leaves it, and every earlier release's file, as
/// they were.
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
    let new = folded.is_none();
    let folded = folded.unwrap_or_default();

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
            unreadable.push(l);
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

    // One that holds nothing is built beside its name and put in place with its rows, so no door
    // opens it half made. Else a copy of it as it was is kept first.
    let target = if new {
        let building = data.join(files::building(files::BRAIN));
        // A cut run's.
        db::clear(&building)?;
        written.push(building.clone());
        building
    } else {
        let as_is = db::open_copy(&brain_db)?;
        let steps: i64 =
            as_is.query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))?;
        written.push(db::keep_copy(&as_is, &brain_db, steps as usize)?);
        brain_db.clone()
    };
    // With that copy kept, no step needs one of its own.
    for migrations in brain {
        drop(db::open(&target, migrations, Durability::Normal)?);
    }
    let mut conn = db::open(&target, store::MIGRATIONS, Durability::Full)?;
    // Whole tables are replaced, in any order.
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    for (i, ((l, _), path)) in sources.iter().zip(&upgrading).enumerate() {
        db::attach(&conn, path, &schema(i), l.steps)?;
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Taken before any table is replaced, and put back after all are.
    let (mut kept, all) = fences(&tx, |fence| {
        Ok(db::has_table(&tx, fence.table)?.then(|| fence.table.to_string()))
    });
    all?;
    // A file's `meta` and a restore each write the gap over the one there.
    let was = store::gap(&tx)?;
    for (i, (l, _)) in sources.iter().enumerate() {
        if upgraded && folded.iter().any(|f| f == l.file) {
            // An earlier release ran again: its rows stay in the archive.
            let (read, all) = fences(&tx, |fence| {
                Ok(old_name(l, fence).map(|old| format!("{}.{old}", schema(i))))
            });
            all?;
            kept.extend(read);
        } else {
            replace(&tx, &schema(i), l)?;
        }
    }
    let mut read_whole = true;
    for l in &unreadable {
        // All there is of it: what still reads is taken before it is set aside.
        let (read, all) = salvage(&data.join(l.file), |fence| old_name(l, fence))?;
        kept.extend(read);
        read_whole &= all;
    }
    let merged = store::gap(&tx)?;
    put(&tx, kept)?;
    mark_folded(&tx, "main")?;
    if !unreadable.is_empty() {
        say_unreadable(&tx, &unreadable)?;
    }
    if !read_whole {
        pause(&tx)?;
    }
    let today = now.to_zoned(TimeZone::system()).date();
    let lost = (upgraded && new)
        || sources.iter().any(|(_, lock)| lock.is_none())
        || !not_taken(data, &tx)?.is_empty();
    if lost {
        fail_closed(
            data,
            &tx,
            copied_on(&archive, legacy)?.unwrap_or(today),
            today,
        )?;
    } else if upgraded || !copies::set_aside(data, files::BRAIN).is_empty() {
        // What an earlier release said since may be a no. And until `brain.made` is there a cut
        // fold takes the vaults from their file again, sharing what they shared before whatever
        // the set aside `brain.db` recorded.
        store::stop_sharing(&tx)?;
    }
    for gap in [was, merged].iter().flatten() {
        store::widen_gap(&tx, gap)?;
    }
    // As every change to a fence does, so a mirror without what was added never counts as whole.
    // A cache that is missing or cannot be written is left to the writer start that rechecks it.
    if let Ok(cache) = db::open_copy(&data.join(files::CACHE)) {
        let _ = sessions::unmark(&cache);
    }
    abort_at("fold-before-commit");
    tx.commit()?;
    if new {
        abort_at("fold-before-seal");
        db::seal(conn, &target, &brain_db)?;
    }
    written.clear();
    abort_at("fold-committed");
    for l in unreadable {
        copies::move_aside_existing(data, l.file, now)?;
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

/// The legacy names `brain.db` says are folded. `None` when it holds nothing: it is not there, or
/// no migration of it ever committed, as a run cut while it was first made leaves it.
fn folded(brain_db: &Path) -> anyhow::Result<Option<Vec<String>>> {
    let Some(conn) = db::open_read_only(brain_db)? else {
        return Ok(None);
    };
    if !db::has_table(&conn, "schema_migrations")? {
        return Ok(None);
    }
    if !db::has_table(&conn, "meta")? {
        return Ok(Some(Vec::new()));
    }
    let mut st = conn.prepare("SELECT substr(key, 8) FROM meta WHERE key LIKE 'folded:%'")?;
    let rows = st.query_map([], |r| r.get(0))?;
    Ok(Some(rows.collect::<Result<_, _>>()?))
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

type Fenced = Vec<(&'static Fence, Vec<Value>)>;

/// The name `legacy`'s file has for the table of `fence`, when it gives `brain.db` that table.
fn old_name(legacy: &Legacy<'_>, fence: &Fence) -> Option<String> {
    let found = legacy.tables.iter().find(|(new, _)| *new == fence.table);
    found.map(|(_, old)| (*old).to_string())
}

/// The fences one source holds, and the first failure to read one of its tables, after which the
/// others are still read. `name` gives its name for a table, `None` where it has none.
fn fences(
    from: &Connection,
    name: impl Fn(&Fence) -> rusqlite::Result<Option<String>>,
) -> (Fenced, rusqlite::Result<()>) {
    let facts = FENCES.iter().find(|f| f.table == FACTS);
    let facts = facts
        .and_then(|f| name(f).ok().flatten())
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut all = Ok(());
    for fence in &FENCES {
        let read = name(fence).and_then(|table| match table {
            Some(table) => read_fence(from, fence, &table, &facts, &mut out),
            None => Ok(()),
        });
        all = all.and(read);
    }
    (out, all)
}

/// Adds to `out` the rows of `fence` that `table` holds.
fn read_fence(
    from: &Connection,
    fence: &'static Fence,
    table: &str,
    facts: &str,
    out: &mut Fenced,
) -> rusqlite::Result<()> {
    let rows = fence.rows.replace("{facts}", facts);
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
    Ok(())
}

/// What still reads of the fences in the database at `path`, which may be damaged, and whether
/// every table `name` gives did.
fn salvage(path: &Path, name: impl Fn(&Fence) -> Option<String>) -> anyhow::Result<(Fenced, bool)> {
    // One that cannot be opened reads as one with no table.
    let from = match db::open_read_only(path) {
        Ok(Some(conn)) => conn,
        _ => db::open_memory()?,
    };
    let (read, all) = fences(&from, |fence| Ok(name(fence)));
    Ok((read, all.is_ok()))
}

/// Adds `fences` to the `brain.db` `into`; nothing there is taken away.
fn put(into: &Connection, fences: Fenced) -> rusqlite::Result<()> {
    for (fence, values) in fences {
        let slots = vec!["?"; values.len()].join(", ");
        // The copy beside the words checks its keys, so a name or a fact whose person did not
        // read would stop every copy after it.
        let rows = if fence.of_a_person {
            format!("SELECT {slots} WHERE EXISTS (SELECT 1 FROM people WHERE id = ?2)")
        } else {
            format!("VALUES ({slots})")
        };
        into.execute(
            &format!(
                "INSERT OR {} INTO {}({}) {rows}",
                fence.clash, fence.table, fence.columns
            ),
            params_from_iter(values),
        )?;
    }
    Ok(())
}

fn pause(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO session_meta(key, value) VALUES (?1, ?2)",
        params!["paused", "1"],
    )?;
    Ok(())
}

/// The key of `brain.db`'s `meta` that says the set aside `brain.db` named `name` gave every
/// fence it had.
fn taken(name: &str) -> String {
    format!("taken:{name}")
}

/// The `brain.db`s set aside in `data` whose fences `brain` has not taken whole.
fn not_taken(data: &Path, brain: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut names = Vec::new();
    for name in copies::set_aside(data, files::BRAIN) {
        let has: bool = brain.query_row(
            "SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1)",
            [taken(&name)],
            |r| r.get(0),
        )?;
        if !has {
            names.push(name);
        }
    }
    Ok(names)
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
        pause(conn)?;
    }
    Ok(())
}

/// Adds the fences a lost `brain.db` left behind, every table that reads. Whether one of the
/// places was whole: the set aside files, when the fence tables of every one not yet taken read,
/// or a mirror marked complete in a sound `cache.db`, all of whose tables read.
fn union_lost(data: &Path, into: &Connection) -> anyhow::Result<bool> {
    let aside = not_taken(data, into)?;
    let mut whole = !aside.is_empty();
    for name in aside {
        let (read, all) = salvage(&data.join(&name), |f| Some(f.table.to_string()))?;
        put(into, read)?;
        whole &= all;
        if all {
            into.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, '1')",
                [taken(&name)],
            )?;
        }
    }
    let cache = data.join(files::CACHE);
    let (read, all) = salvage(&cache, |f| f.mirror.map(str::to_string))?;
    put(into, read)?;
    if all && let Some(sound) = copies::whole(&cache) {
        whole |= sessions::marked(&sound)?;
    }
    Ok(whole)
}

/// Leaves the notice that `unreadable` were set aside and the rest folded.
fn say_unreadable(conn: &Connection, unreadable: &[&Legacy<'_>]) -> rusqlite::Result<()> {
    let text = unreadable
        .iter()
        .map(|Legacy { file, .. }| {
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
