//! The upgrade from the files a release before `brain.db` kept. `truth` folds their records into
//! it: each file is locked and copied into the archive, its newest copy is brought up to that
//! release's last step and moved in one transaction, and every row is checked to have arrived.
//! What either side holds against reading or recording is never replaced, and a `brain.db` that
//! holds nothing is built beside its name, so it never exists without its rows. `retire` then
//! leaves under each old name a stub every release refuses, and `cache` makes `cache.db` with
//! what the copies of the old caches hold.

use std::fs;
use std::io::ErrorKind;
use std::iter::once;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_note::Vault;
use brain_platform::fs::{
    Privacy, create_dir_private, create_new, is_folder, remove, rename_within, wait_at_gate,
};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, TransactionBehavior, params, params_from_iter,
};
use sha2::{Digest, Sha256};

use crate::db::{self, Durability};
use crate::reindex::abort_at;
use crate::sessions::{FACTS, FENCES, Fence};
use crate::store;
use crate::upgrade::{self, ExtraFold};
use crate::{Index, activity, copies, files, scrub, sessions};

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

/// What past sessions' file said, which `cache.db` takes.
const SAID: Legacy<'static> = Legacy {
    tables: &[
        ("session_exchanges", "exchanges"),
        ("session_records", "records"),
        ("session_seen", "seen"),
        ("session_titles", "titles"),
        ("session_reads", "reads"),
    ],
    ..TRANSCRIPTS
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
/// holds nothing once `brain.made` is there. A record `files::lost` marks fails the fold closed.
/// Called only by the holder of `writer.lock`. A fold that fails before its rows are in `brain.db`
/// leaves it, and every earlier release's file, as they were.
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
    let swept = clear_temporary(data);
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
    // Folded and stubbed by an earlier run: the newest copy of the words is the current one.
    let mut words_stubbed = false;
    for l in legacy {
        let path = data.join(l.file);
        if damaged(data, &path)? {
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
                if !folded.iter().any(|f| f == l.file) && has_records(&archive, l.file)? =>
            {
                sources.push((l, None));
            }
            Found::Stub => {
                words_stubbed |= l.file == files::TRANSCRIPTS && folded.iter().any(|f| f == l.file);
            }
            Found::Nothing => {}
        }
    }
    // In an upgraded folder only an earlier release, or a hand, leaves anything but the stub at
    // the words' name, nothing included: a reset cut short there leaves no file at all.
    let ran = upgraded && archive.is_dir() && !is_stub(&data.join(files::TRANSCRIPTS));
    // A record found gone, whether or not a copy took its place.
    let gone = legacy
        .iter()
        .any(|l| data.join(files::lost(l.file)).exists());
    if sources.is_empty() && unreadable.is_empty() && !gone && !ran {
        return Ok(Held::default());
    }

    create_dir_private(&archive)?;
    for (l, _) in sources.iter().filter(|(_, lock)| lock.is_some()) {
        written.push(keep(data, l.file)?);
    }

    // The newest copy of each is what is folded, brought up to its release's last step beside it.
    let mut upgrading = Vec::new();
    // The number of each and a hash of what it holds.
    let mut holdings = Vec::new();
    for (l, _) in &sources {
        let (number, copy) = newest(&archive, l.file)?.context("a file read has a copy")?;
        let whole = read_whole_copy(&copy)?;
        holdings.push((number, contents(&whole)?));
        upgrading.push(bring_up(data, l, &whole)?);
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
    // A file's `meta` writes its gap over the one there.
    let was = store::gap(&tx)?;
    for (i, ((l, _), (number, holds))) in sources.iter().zip(&holdings).enumerate() {
        let read = format!("read:{}", l.file);
        if upgraded && folded.iter().any(|f| f == l.file) {
            // Its rows stay in the archive.
            let (read_fences, all) = fences(&tx, |fence| {
                Ok(old_name(l, fence).map(|old| format!("{}.{old}", schema(i))))
            });
            all?;
            kept.extend(read_fences);
            // Unless it holds what was folded, as a run cut before its stub leaves it, an
            // earlier release ran again.
            if meta(&tx, &read)?.as_ref() != Some(holds) {
                say_written(&tx, l.file, *number)?;
            }
        } else {
            take(&tx, &schema(i), l, false)?;
            if l.file == files::ACTIVITY {
                activity::backfill(&tx)?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
                [&read, holds],
            )?;
        }
    }
    let mut all_read = true;
    for l in &unreadable {
        // All there is of it: what still reads is taken before it is set aside.
        let path = data.join(l.file);
        let (read, all) = salvage(&path, |fence| old_name(l, fence))?;
        kept.extend(read);
        // The rows of a record SQLite reads and still faults disagree, so what reads of them is
        // not taken for all there was.
        all_read &= all && copies::unreadable(&path);
    }
    // A file set aside for an older copy may still read what was said against recording since.
    for l in legacy
        .iter()
        .filter(|l| data.join(files::lost(l.file)).exists())
    {
        for name in copies::set_aside(data, l.file) {
            kept.extend(salvage(&data.join(name), |fence| old_name(l, fence))?.0);
        }
    }
    put(&tx, kept)?;
    mark_folded(&tx, "main")?;
    for l in &unreadable {
        say_unreadable(&tx, l.file)?;
    }
    for l in legacy {
        say_restored(&tx, data, l.file)?;
    }
    if !all_read {
        shut(&tx)?;
    }
    // Whether `cache.db` has yet to be given what the copies hold.
    let words_owed = meta(&tx, "legacy_folded")?.is_none();
    // Unreadable, or gone while the words are still owed: what it held is not to be had, and
    // the copy taken next is an older one. Only an earlier release writes a `transcripts.db`
    // after the upgrade, what it reset is recorded nowhere, and that copy may be from before
    // the reset.
    let no_store = (unreadable.iter().any(|l| l.file == files::TRANSCRIPTS)
        || (words_owed
            && !words_stubbed
            && !sources
                .iter()
                .any(|(l, lock)| l.file == files::TRANSCRIPTS && lock.is_some())))
        && !is_stub(&data.join(files::TRANSCRIPTS));
    if no_store && newest(&archive, files::TRANSCRIPTS)?.is_some() {
        sessions::fence_reset(&tx, now)?;
    }
    let live = sources
        .iter()
        .any(|(l, lock)| l.file == files::TRANSCRIPTS && lock.is_some());
    let aside = if ran || live || no_store {
        sessions::copy_words_aside(data, now)?
    } else {
        None
    };
    if let Some((_, path)) = &aside {
        written.push(path.clone());
        let name = path.file_name().context("a store has a name")?;
        // One under the name of a store the person removed says the same words again.
        store::unsay(&tx, store::LEGACY_WRITTEN)?;
        say(
            &tx,
            "main",
            store::LEGACY_WRITTEN,
            &format!(
                "brain set aside what past sessions had said, since an earlier release of brain \
                 may have run again and reset some of it. Past sessions whose files are gone will \
                 not be found by search: they are kept in {} in brain's data folder until you \
                 remove it, and what you delete is still taken out of it.",
                name.display()
            ),
        )?;
    }
    let today = now.to_zoned(TimeZone::system()).date();
    let lost = gone
        || (upgraded && new)
        || sources.iter().any(|(_, lock)| lock.is_none())
        || not_taken(data, &tx)?
            .iter()
            .any(|(_, may_be_lost)| *may_be_lost);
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
    // Neither a set aside `brain.db` nor the copy beside the words ever held what such a record
    // was told, so neither vouches for it.
    if gone {
        shut(&tx)?;
    }
    if let Some(was) = was {
        store::widen_gap(&tx, &was)?;
    }
    // As every change to a fence does, so a mirror without what was added never counts as whole.
    // A cache that cannot be written is left to the writer start that rechecks it, and one that
    // is there is owed its copy until then. With none there is no mark to go stale.
    let path = data.join(files::CACHE);
    if path.exists() {
        sessions::owe_mirror(data);
    }
    // What this run changed is not in a cache still owed the words: it takes the copies beside
    // what it holds, words past sessions said since an upgrade before this one too. Before the
    // commit, so a cut fold, done again, still leaves it to take them. One SQLite cannot read is
    // cleared first.
    if words_owed && path.exists() && !copies::unreadable(&path) {
        let cache = db::open_copy(&path).context("opening cache.db")?;
        untake(&cache).context("telling cache.db it lacks the copies made now")?;
    }
    if let Ok(cache) = db::open_copy(&path) {
        let _ = sessions::unmark(&cache);
    }
    abort_at("fold-before-commit");
    tx.commit()?;
    if new {
        abort_at("fold-before-seal");
        db::seal(conn, &target, &brain_db)?;
    }
    written.clear();
    // Once `brain.db` says where they are.
    if let Some((cache, _)) = aside {
        abort_at("words-aside-committed");
        sessions::drop_words(&cache)?;
    }
    abort_at("fold-committed");
    // What they marked is in `brain.db` now.
    for l in legacy {
        remove(&data.join(files::lost(l.file)))?;
    }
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

/// Every name a release before `brain.db` kept a database under.
pub(crate) const NAMES: [&str; 6] = [
    files::STORE,
    files::HOURS,
    files::TRANSCRIPTS,
    files::ACTIVITY,
    files::VERDICTS,
    files::INDEX_2,
];

/// The daily copies and markers those releases kept beside them.
const BESIDE: [&str; 4] = [
    files::COPIES,
    files::MADE,
    files::HOURS_COPIES,
    files::HOURS_MADE,
];

/// What is left under a legacy name: no table but a count of steps no release reaches, which none
/// may change.
const STUB: &str = "
    CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
    INSERT INTO meta VALUES ('schema_version', '999');
    CREATE TRIGGER meta_inserted BEFORE INSERT ON meta
    BEGIN SELECT RAISE(ABORT, 'brain has upgraded this record; update brain'); END;
    CREATE TRIGGER meta_updated BEFORE UPDATE ON meta
    BEGIN SELECT RAISE(ABORT, 'brain has upgraded this record; update brain'); END;
    CREATE TRIGGER meta_deleted BEFORE DELETE ON meta
    BEGIN SELECT RAISE(ABORT, 'brain has upgraded this record; update brain'); END;";

/// Run at every writer start, after `truth`, with what it read. In a folder that had any file of a
/// release before `brain.db`, leaves under each of their names a stub every release refuses, once
/// the file's rows are in `brain.db` or in a copy that reads whole, and then moves their daily
/// copies and markers into the archive. `false` when a name is left for the next start, until
/// which `brain.made` waits: a record made since `truth` ran, or a file that cannot be taken now.
pub fn retire(data: &Path, held: Held, now: Timestamp) -> anyhow::Result<bool> {
    clear_temporary(data)?;
    let had = once(files::LEGACY_ARCHIVE)
        .chain(NAMES)
        .chain(BESIDE)
        .any(|name| fs::symlink_metadata(data.join(name)).is_ok());
    if !had {
        return Ok(true);
    }
    create_dir_private(&data.join(files::LEGACY_ARCHIVE))?;
    // The locked ones first, so no other process writes to one after its copy.
    stub_held(data, held)?;
    let folded = legacy_folded(data)?;
    let mut all = true;
    for file in NAMES {
        all &= stub_name(data, file, folded, now)?;
    }
    for path in NAMES.map(|file| data.join(file)) {
        if is_stub(&path) {
            db::shrink(&path);
        }
    }
    abort_at("stubs-done");
    if all {
        move_beside(data)?;
    }
    Ok(all)
}

/// Stubs each file `truth` holds the lock of. One that fails leaves its file and those after it
/// as they were, whose copies then only take up room, so they go.
fn stub_held(data: &Path, held: Held) -> anyhow::Result<()> {
    let mut locks = held
        .read
        .into_iter()
        .filter_map(|r| Some((r.file, r.lock?)));
    while let Some((file, lock)) = locks.next() {
        if let Err(e) = write_stub(&lock, &file) {
            drop(lock);
            // Collected first, so every lock is let go before a file is looked at.
            let after: Vec<String> = locks.map(|(file, _)| file).collect();
            for file in once(file).chain(after) {
                drop_copy(data, &file)?;
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Replaces what `lock`'s file holds with a stub, in the transaction `lock` is in, and commits.
/// Views go first, then virtual tables, which take their own tables with them.
fn write_stub(lock: &Connection, file: &str) -> anyhow::Result<()> {
    let replace = || -> rusqlite::Result<()> {
        for (kind, of) in [
            ("VIEW", "type = 'view'"),
            ("TABLE", "type = 'table' AND sql LIKE 'CREATE VIRTUAL%'"),
            ("TABLE", "type = 'table'"),
        ] {
            let names = lock
                .prepare(&format!(
                    "SELECT name FROM sqlite_master WHERE {of} AND name NOT LIKE 'sqlite~_%' ESCAPE '~'"
                ))?
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            for name in names {
                lock.execute_batch(&format!("DROP {kind} \"{name}\""))?;
            }
        }
        lock.execute_batch(STUB)
    };
    replace().with_context(|| format!("replacing {file}"))?;
    abort_at(&format!("stub:{file}"));
    lock.execute_batch("COMMIT")
        .with_context(|| format!("replacing {file}"))?;
    abort_at(&format!("stubbed:{file}"));
    Ok(())
}

/// Removes the newest copy of `file` when the file still holds what was copied.
fn drop_copy(data: &Path, file: &str) -> anyhow::Result<()> {
    let Some(conn) = db::open_read_only(&data.join(file))? else {
        return Ok(());
    };
    if matches!(found(&conn), Ok(Found::Records | Found::Nothing))
        && let Some((_, copy)) = newest(&data.join(files::LEGACY_ARCHIVE), file)?
    {
        db::clear(&copy)?;
    }
    Ok(())
}

fn is_stub(path: &Path) -> bool {
    matches!(
        db::open_read_only(path),
        Ok(Some(conn)) if matches!(found(&conn), Ok(Found::Stub))
    )
}

/// Leaves a stub under `file`, copying first what there is to keep; `false` when that waits for
/// the next start. `folded` is whether `cache.db` has had what the old caches give.
fn stub_name(data: &Path, file: &str, folded: bool, now: Timestamp) -> anyhow::Result<bool> {
    let path = data.join(file);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return place_stub(data, file),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        Ok(_) => {}
    }
    if is_stub(&path) {
        return Ok(true);
    }
    let truth = files::TRUTH.contains(&file);
    if damaged(data, &path)? {
        // A record is set aside, or restored first, by the next start's fold.
        if truth {
            return Ok(false);
        }
        set_aside(data, file, now)?;
        return place_stub(data, file);
    }
    let Some(lock) = db::hold(&path)? else {
        return Ok(false);
    };
    // A record made since `truth` ran: the next start folds it, or takes its fences.
    if truth && matches!(found(&lock)?, Found::Records) {
        return Ok(false);
    }
    // The index is made again from the notes and holds their text, so one rebuilt since
    // `cache.db` took its vectors is not copied.
    let rebuilt = folded && file == files::INDEX_2;
    let tables: bool = lock.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view'))",
        [],
        |r| r.get(0),
    )?;
    let copied = !rebuilt && tables;
    if copied {
        keep(data, file)?;
    }
    if let Err(e) = write_stub(&lock, file) {
        drop(lock);
        if copied {
            drop_copy(data, file)?;
        }
        return Err(e);
    }
    Ok(true)
}

/// Takes a cache that is damaged out of the way of its stub. The index is made again from
/// the notes; verdicts cannot be, so they are set aside and said.
fn set_aside(data: &Path, file: &str, now: Timestamp) -> anyhow::Result<()> {
    if file == files::INDEX_2 {
        return db::clear(&data.join(file));
    }
    // Said before it is moved: a cut between the two finds the file again, and says it once.
    // Without a `brain.db` there is nowhere a door would read it.
    if let Ok(brain) = db::open_copy(&data.join(files::BRAIN))
        && db::has_table(&brain, "meta")?
    {
        say_unreadable(&brain, file)?;
    }
    copies::move_aside_existing(data, file, now)?;
    eprintln!("brain: {file} cannot be read; it is kept beside the other files");
    Ok(())
}

/// Puts a stub at `file`, which is not there: built beside it, and put in place only if nothing
/// is there by then, so what an earlier release makes meanwhile is left to the next start.
fn place_stub(data: &Path, file: &str) -> anyhow::Result<bool> {
    // A log left beside a name with no file would be read into the new one as its own. Removed
    // straight after the look that found no file: later, it may be an earlier release's.
    db::remove_logs(&data.join(file))?;
    let built = data.join(files::building(file));
    let stub = db::open_memory()?;
    stub.execute_batch(STUB)?;
    db::vacuum_into(&stub, &built)?;
    let bytes = fs::read(&built)?;
    db::clear(&built)?;
    // A test makes the file here, as an earlier release may.
    wait_at_gate("BRAIN_TEST_STUB_GATE");
    abort_at(&format!("stub:{file}"));
    let placed = match create_new(data, Path::new(file), &bytes, Privacy::Private) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
        Err(e) => return Err(e).with_context(|| format!("replacing {file}")),
    };
    abort_at(&format!("stubbed:{file}"));
    Ok(placed)
}

/// Moves the daily copies and markers into the archive, under a numbered name where it holds
/// one already.
fn move_beside(data: &Path) -> anyhow::Result<()> {
    let archive = data.join(files::LEGACY_ARCHIVE);
    for name in BESIDE {
        if fs::symlink_metadata(data.join(name)).is_err() {
            continue;
        }
        let to = match fs::symlink_metadata(archive.join(name)) {
            Ok(_) => {
                let number = newest(&archive, name)?.map_or(1, |(n, _)| n);
                format!("{name}.{}", number + 1)
            }
            Err(_) => name.to_string(),
        };
        rename_within(
            data,
            Path::new(name),
            &Path::new(files::LEGACY_ARCHIVE).join(to),
        )
        .with_context(|| format!("moving {name} into {}", files::LEGACY_ARCHIVE))?;
    }
    Ok(())
}

/// Stage B: `cache.db` made from the vault, from the `cache.db` it replaces and from the copies of
/// what releases before `brain.db` kept beside their records, after which `brain.db` is told it is
/// done. Run once `brain.made` is there, by the holder of `writer.lock`; a cut run is done again.
pub fn cache(
    data: &Path,
    vault: &Vault,
    now: Timestamp,
    extra: &[ExtraFold<'_>],
) -> anyhow::Result<usize> {
    if legacy_folded(data)? {
        return Ok(0);
    }
    let cache_db = data.join(files::CACHE);
    if copies::unreadable(&cache_db) {
        db::clear(&cache_db)?;
    }
    let taken = match db::open_read_only(&cache_db)? {
        Some(conn) => has_taken(&conn)?,
        None => false,
    };
    let mut vectors = 0;
    if !taken {
        let migrations: Vec<&db::Migrations> = once(sessions::CACHE_SESSIONS_MIGRATIONS)
            .chain(extra.iter().map(|e| e.migrations))
            .collect();
        let built = upgrade::build_index(data, vault, now, &migrations, extra, |idx| {
            add_copies(data, idx, extra)
        });
        clear_temporary(data)?;
        // It holds the words, so a build that failed leaves none of it.
        db::clear(&data.join(files::building(files::CACHE)))?;
        vectors = built?;
    }
    abort_at("cache-sealed");
    // What is fenced leaves the words and every kept copy, and the copy of the fences is whole.
    sessions::Sessions::open(data, now, env!("CARGO_PKG_VERSION"))?.recheck()?;
    // Its vectors are in `cache.db`, and it holds the text of notes.
    for (_, copy) in numbered(&data.join(files::LEGACY_ARCHIVE), files::INDEX_2)? {
        db::clear(&copy)?;
    }
    let brain = db::open(
        &data.join(files::BRAIN),
        store::MIGRATIONS,
        Durability::Full,
    )?;
    // A release took words out of its live store alone, and its daily copies are in the archive
    // now: what `brain.db` holds no words of leaves every kept copy. One that cannot be changed
    // is named, and holds up no start.
    let unworded = store::without_words(&brain)?;
    let done = scrub::confirmed_words(data, &unworded);
    // A notice that cannot be left fails the start, and the next one does this again.
    scrub::say(&brain, "main", scrub::warnings(&done))?;
    if let Err(e) = done {
        eprintln!("brain: could not finish scrubbing daily copies: {e:#}");
    }
    brain.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('legacy_folded', '1')",
        [],
    )?;
    abort_at("legacy-folded");
    store::copy_today(data, now.to_zoned(TimeZone::system()).date())?;
    Ok(vectors)
}

/// Whether `brain.db` says `cache.db` has had what the old caches give.
fn legacy_folded(data: &Path) -> anyhow::Result<bool> {
    let Some(brain) = db::open_read_only(&data.join(files::BRAIN))? else {
        return Ok(false);
    };
    Ok(db::has_table(&brain, "meta")? && meta(&brain, "legacy_folded")?.is_some())
}

/// The key of `cache.db`'s `meta` that says it holds what the copies of the old files gave.
const TAKEN_COPIES: &str = "legacy_taken";

pub(crate) fn has_taken(cache: &Connection) -> rusqlite::Result<bool> {
    Ok(db::has_table(cache, "meta")? && meta(cache, TAKEN_COPIES)?.is_some())
}

/// Takes away the mark that `cache` holds what the copies of the old files gave.
fn untake(cache: &Connection) -> rusqlite::Result<()> {
    if db::has_table(cache, "meta")? {
        cache.execute("DELETE FROM meta WHERE key = ?1", [TAKEN_COPIES])?;
    }
    Ok(())
}

pub(crate) fn mark_taken(cache: &Connection) -> rusqlite::Result<()> {
    cache.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, '1')",
        [TAKEN_COPIES],
    )?;
    Ok(())
}

/// Adds to the index being built the words, the verdicts and the vectors the newest copies hold.
fn add_copies(data: &Path, idx: &mut Index, extra: &[ExtraFold<'_>]) -> anyhow::Result<()> {
    let archive = data.join(files::LEGACY_ARCHIVE);
    let truth = db::open_current(
        &data.join(files::BRAIN),
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        Durability::Full,
        std::time::Duration::from_millis(db::BUSY_MS),
    )?;
    let kept = once(SAID).chain(extra.iter().filter_map(|e| e.legacy));
    for (i, l) in kept.enumerate() {
        let Some((_, copy)) = newest(&archive, l.file)? else {
            continue;
        };
        let whole = read_whole_copy(&copy)?;
        // One with no count of steps is no release's record, and only kept.
        if !matches!(found(&whole)?, Found::Records) {
            continue;
        }
        let path = bring_up(data, &l, &whole)?;
        if l.file == files::TRANSCRIPTS {
            // Before a word of it is in the file being built, which a cut run leaves.
            sessions::take_out_of_copy(&db::open_copy(&path)?, &truth)?;
        }
        db::attach(&idx.conn, &path, &schema(i), l.steps)?;
        add(&idx.conn, &schema(i), &l)?;
    }
    mark_taken(&idx.conn)?;
    abort_at("legacy-added");
    // Vectors are made again from the notes, so a copy that cannot give them is passed over.
    if let Some((_, copy)) = newest(&archive, files::INDEX_2)?
        && let Err(e) = take_old_vectors(idx, &copy)
    {
        eprintln!("brain makes the vectors of {} again: {e:#}", files::INDEX_2);
    }
    Ok(())
}

fn take_old_vectors(idx: &mut Index, copy: &Path) -> anyhow::Result<()> {
    if let Some(whole) = copies::whole(copy)
        && db::has_table(&whole, "vectors")?
        && let Some(model) = meta(&whole, "model")?
    {
        idx.take_vectors_from(copy, &model)?;
    }
    Ok(())
}

/// Adds the rows `legacy` takes from its copy, attached as `schema`, to a cache that may hold rows
/// of its own. What the cache holds under a key is newer and stays, and the numbers the release
/// gave its rows move above those the cache has given out.
fn add(conn: &Connection, schema: &str, legacy: &Legacy<'_>) -> anyhow::Result<()> {
    // Rows are renumbered and left out in the copy, table by table.
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    let tx = conn.unchecked_transaction()?;
    for &(new, old) in legacy.tables {
        let parents = parents(&tx, schema, old)?;
        for key in unique_keys(&tx, new)? {
            // A key holding a parent's number says nothing until that number has moved.
            if key
                .iter()
                .any(|c| parents.iter().any(|(column, _)| column == c))
            {
                continue;
            }
            let key = key.join(", ");
            tx.execute(
                &format!(
                    "DELETE FROM {schema}.\"{old}\" WHERE ({key}) IN (SELECT {key} FROM main.\"{new}\")"
                ),
                [],
            )?;
        }
        // What hung on a row left out goes with it.
        for (column, parent) in &parents {
            tx.execute(
                &format!(
                    "DELETE FROM {schema}.\"{old}\"
                     WHERE \"{column}\" NOT IN (SELECT rowid FROM {schema}.\"{parent}\")"
                ),
                [],
            )?;
        }
    }
    let mut moved = Vec::new();
    for &(new, old) in legacy.tables {
        let Some(number) = numbered_by(&tx, new)? else {
            continue;
        };
        let by = given(&tx, new, &number)?;
        shift(&tx, schema, old, &number, by)?;
        for &(_, child) in legacy.tables {
            for (column, parent) in parents(&tx, schema, child)? {
                if parent == old {
                    shift(&tx, schema, child, &column, by)?;
                }
            }
        }
        moved.push((new, old, by));
    }
    take(&tx, schema, legacy, true)?;
    // A number given out and since removed is not given out again.
    let counted: bool = tx.query_row(
        &format!("SELECT count(*) > 0 FROM {schema}.sqlite_master WHERE name = 'sqlite_sequence'"),
        [],
        |r| r.get(0),
    )?;
    for (new, old, by) in moved.into_iter().filter(|_| counted) {
        let theirs = format!("SELECT seq + {by} FROM {schema}.sqlite_sequence WHERE name = ?2");
        tx.execute(
            "INSERT INTO main.sqlite_sequence(name, seq) SELECT ?1, 0
             WHERE NOT EXISTS (SELECT 1 FROM main.sqlite_sequence WHERE name = ?1)",
            [new],
        )?;
        tx.execute(
            &format!(
                "UPDATE main.sqlite_sequence SET seq = max(seq, ifnull(({theirs}), 0))
                 WHERE name = ?1"
            ),
            [new, old],
        )?;
    }
    tx.commit()?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

/// The columns of `table` in `schema` that refer to another table, with that table.
fn parents(
    conn: &Connection,
    schema: &str,
    table: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    conn.prepare("SELECT \"from\", \"table\" FROM pragma_foreign_key_list(?1, ?2)")?
        .query_map([table, schema], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// The columns of each key of the main `table` no two of its rows share.
fn unique_keys(conn: &Connection, table: &str) -> rusqlite::Result<Vec<Vec<String>>> {
    let indexes: Vec<String> = conn
        .prepare("SELECT name FROM pragma_index_list(?1, 'main') WHERE \"unique\"")?
        .query_map([table], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut columns = conn.prepare("SELECT name FROM pragma_index_info(?1, 'main')")?;
    indexes
        .iter()
        .map(|index| columns.query_map([index], |r| r.get(0))?.collect())
        .collect()
}

/// The column that numbers the rows of the main `table`, when one alone is its key.
fn numbered_by(conn: &Connection, table: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT name FROM pragma_table_info(?1, 'main') WHERE pk = 1 AND type = 'INTEGER'
         AND (SELECT count(*) FROM pragma_table_info(?1, 'main') WHERE pk > 0) = 1",
        [table],
        |r| r.get(0),
    )
    .optional()
}

/// The highest number the main `table` has given a row, one since removed too where it keeps count.
fn given(conn: &Connection, table: &str, number: &str) -> rusqlite::Result<i64> {
    let held: i64 = conn.query_row(
        &format!("SELECT ifnull(max({number}), 0) FROM main.\"{table}\""),
        [],
        |r| r.get(0),
    )?;
    if !db::has_table(conn, "sqlite_sequence")? {
        return Ok(held);
    }
    let counted: Option<i64> = conn
        .query_row(
            "SELECT seq FROM main.sqlite_sequence WHERE name = ?1",
            [table],
            |r| r.get(0),
        )
        .optional()?;
    Ok(held.max(counted.unwrap_or(0)))
}

/// Moves every number in `column` up by `by`, through numbers none holds, so none meets another.
fn shift(
    conn: &Connection,
    schema: &str,
    table: &str,
    column: &str,
    by: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        &format!("UPDATE {schema}.\"{table}\" SET \"{column}\" = -(\"{column}\" + ?1)"),
        [by],
    )?;
    conn.execute(
        &format!("UPDATE {schema}.\"{table}\" SET \"{column}\" = -\"{column}\""),
        [],
    )?;
    Ok(())
}

/// The value `meta` holds under `key`.
fn meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

/// Copies `file` into the archive under the next number there.
fn keep(data: &Path, file: &str) -> anyhow::Result<PathBuf> {
    let archive = data.join(files::LEGACY_ARCHIVE);
    let number = newest(&archive, file)?.map_or(1, |(n, _)| n + 1);
    let to = archive.join(format!("{file}.{number}"));
    let from = db::open_read_only(&data.join(file))?.with_context(|| format!("{file} is gone"))?;
    db::vacuum_into(&from, &to).with_context(|| format!("copying {file}"))?;
    if let Err(e) = read_whole_copy(&to) {
        db::clear(&to)?;
        return Err(e);
    }
    Ok(to)
}

fn read_whole_copy(copy: &Path) -> anyhow::Result<Connection> {
    copies::whole(copy).with_context(|| format!("the copy {} does not read whole", copy.display()))
}

/// The copy `whole` brought up to the last step of `legacy`'s release, beside its file.
fn bring_up(data: &Path, legacy: &Legacy<'_>, whole: &Connection) -> anyhow::Result<PathBuf> {
    let to = data.join(format!("{}.upgrading", legacy.file));
    // A log a cut run left would be read as the new file's own.
    db::clear(&to)?;
    db::vacuum_into(whole, &to)?;
    drop(db::open(&to, legacy.steps, Durability::Normal)?);
    Ok(to)
}

/// A hash of every row the database `conn` holds, to tell whether a file holds what it did.
fn contents(conn: &Connection) -> rusqlite::Result<String> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%'
             AND name NOT LIKE 'sqlite~_%' ESCAPE '~' ORDER BY name",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut hash = Sha256::new();
    for table in tables {
        let columns = conn
            .prepare(&format!("SELECT * FROM \"{table}\""))?
            .column_count();
        let order: Vec<String> = (1..=columns).map(|n| n.to_string()).collect();
        let (rows, of_rows) = digest(
            conn,
            &format!("SELECT * FROM \"{table}\" ORDER BY {}", order.join(", ")),
        )?;
        hash.update(format!("{table} {rows} "));
        hash.update(of_rows);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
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
            "SELECT value FROM meta NOT INDEXED WHERE key = 'schema_version'",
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

/// Whether SQLite still faults the database at `path` once every index is rebuilt from its rows.
/// A release compares no index with its table, so it runs on a file no copy of which reads whole.
/// SQLite faults a file with a row of its check or by failing it, and either is rebuilt, once the
/// file as it was is in the archive. A file another holds, or one this process cannot reach, is
/// an error: the next start tries again.
pub(crate) fn damaged(data: &Path, path: &Path) -> anyhow::Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let mended = || -> anyhow::Result<bool> {
        Ok(faultless(path)? || !copies::unreadable(path) && unless_faulted(rebuild(data, path))?)
    };
    Ok(!mended().with_context(|| format!("checking {}", path.display()))?)
}

/// Whether SQLite faults nothing of the database at `path`, by a row of its check or by failing
/// it.
pub(crate) fn faultless(path: &Path) -> anyhow::Result<bool> {
    let said = db::integrity_check(path).map(|said| said == "ok");
    unless_faulted(said.map_err(Into::into))
}

/// `done`, or `false` when it failed by what SQLite says of the file.
pub(crate) fn unless_faulted(done: anyhow::Result<bool>) -> anyhow::Result<bool> {
    match done {
        Err(e) if e.downcast_ref().is_some_and(of_the_file) => Ok(false),
        done => done,
    }
}

/// Whether `e` is SQLite's word on what a file holds. The rest say another holds it, or this
/// process cannot reach it or finish with it, which the next start may find changed; an error
/// SQLite did not give says nothing of the file either.
pub(crate) fn of_the_file(e: &rusqlite::Error) -> bool {
    e.sqlite_error_code().is_some_and(|code| {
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

/// Rebuilds every index of the database at `path`, and says whether SQLite then faults none of
/// it. A copy of it as it was is in the archive first, and stays only if the rebuild mended it, or
/// if the check could not finish.
fn rebuild(data: &Path, path: &Path) -> anyhow::Result<bool> {
    let archive = data.join(files::LEGACY_ARCHIVE);
    create_dir_private(&archive)?;
    // A daily copy goes by its folder too, which says whose record it is.
    let name = path
        .strip_prefix(data)
        .context("a database of the data folder")?
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join(".");
    let reindex = || -> rusqlite::Result<()> {
        db::open_copy(path)?.execute_batch("REINDEX")?;
        // A test faults or holds the file here, between the rebuild and its check.
        wait_at_gate("BRAIN_TEST_REBUILT_GATE");
        Ok(())
    };
    // The old index is made again from the notes and holds their text: no copy of it stays.
    if name == files::INDEX_2 {
        reindex()?;
        return faultless(path);
    }
    let mut number = 1u64;
    let kept = loop {
        let kept = archive.join(format!("{name}{}{number}", files::BEFORE_REBUILD));
        // A link holds its name too, whether or not it leads anywhere.
        match fs::symlink_metadata(&kept) {
            Ok(_) => number += 1,
            Err(e) if e.kind() == ErrorKind::NotFound => break kept,
            // It says nothing of whether the name is free, and no later number would.
            Err(e) => return Err(e).with_context(|| format!("looking for {}", kept.display())),
        }
    };
    db::copy_pages(path, &kept)?;
    if let Err(e) = reindex() {
        db::clear(&kept)?;
        return Err(e.into());
    }
    // A check that cannot finish leaves the copy: the file is rebuilt either way.
    let mended = faultless(path)?;
    if !mended {
        db::clear(&kept)?;
    }
    Ok(mended)
}

/// Leaves the notice of each file the archive holds as it was before a rebuild; one already
/// told is not told again.
pub(crate) fn tell_rebuilt(data: &Path, conn: &Connection) -> anyhow::Result<()> {
    for name in names(&data.join(files::LEGACY_ARCHIVE))? {
        let Some((file, number)) = name.split_once(files::BEFORE_REBUILD) else {
            continue;
        };
        // What SQLite keeps beside one is not a copy.
        if number.parse::<u64>().is_err() {
            continue;
        }
        say(
            conn,
            "main",
            store::LEGACY_REBUILT,
            &format!(
                "brain found {file}, which an earlier release wrote, damaged, and rebuilt its \
                 indexes. It kept the file as it was in its data folder as {}/{name}.",
                files::LEGACY_ARCHIVE
            ),
        )?;
    }
    Ok(())
}

/// Whether the file at `path` holds an earlier release's record, not yet folded into a stub. One
/// another holds, or this process cannot reach, is an error: it may hold one.
pub(crate) fn holds_records(path: &Path) -> anyhow::Result<bool> {
    let Some(conn) = db::open_read_only(path)? else {
        return Ok(false);
    };
    match found(&conn) {
        Ok(found) => Ok(matches!(found, Found::Records)),
        Err(e) if of_the_file(&e) => Ok(false),
        Err(e) => Err(anyhow::Error::from(e).context(format!("reading {}", path.display()))),
    }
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

/// The names in the folder `dir`, in order; none when there is no such folder.
fn names(dir: &Path) -> anyhow::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    Ok(names)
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

/// Whether the newest copy of `file` is one to read records from: there is one, and it is not a
/// database no release wrote its count of steps in. One that cannot be looked at is, and stops
/// the fold.
fn has_records(archive: &Path, file: &str) -> anyhow::Result<bool> {
    let Some((_, copy)) = newest(archive, file)? else {
        return Ok(false);
    };
    let copy = db::open_read_only(&copy)?;
    Ok(!copy.is_some_and(|c| matches!(found(&c), Ok(Found::Nothing))))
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

/// Removes what a cut run left half made in the data folder and the archive: a copy holds what
/// its file does.
fn clear_temporary(data: &Path) -> anyhow::Result<()> {
    let mut found: Vec<PathBuf> = names(data)?.iter().map(|n| data.join(n)).collect();
    let mut folders = vec![data.join(files::LEGACY_ARCHIVE)];
    while let Some(folder) = folders.pop() {
        for path in names(&folder)?.iter().map(|n| folder.join(n)) {
            if is_folder(&path) {
                folders.push(path);
            } else {
                found.push(path);
            }
        }
    }
    for path in found {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if name.is_some_and(|n| n.contains(".upgrading") || n.contains(".tmp.")) {
            remove(&path)?;
        }
    }
    Ok(())
}

/// Moves the tables `legacy` takes from its copy, attached as `schema`, and checks that every row
/// arrived. Each replaces the table there unless the rows there are kept `beside` them, as `meta`,
/// shared with `brain.db`'s own keys, always is.
fn take(conn: &Connection, schema: &str, legacy: &Legacy<'_>, beside: bool) -> anyhow::Result<()> {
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
        if beside || new == "meta" {
            let key: Vec<String> = conn
                .prepare("SELECT name FROM pragma_table_info(?1, 'main') WHERE pk > 0 ORDER BY pk")?
                .query_map([new], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let key = key.join(", ");
            to += &format!(" WHERE ({key}) IN (SELECT {key} FROM ({from}))");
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
    // Past any index, which in a damaged file may not hold every row.
    let rows = fence.rows.replace("{facts}", facts);
    let mut st = from.prepare(&format!(
        "SELECT {} FROM {table} NOT INDEXED WHERE {rows}",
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

/// What is done when not all that keeps things from being read or recorded may be here: past
/// sessions are paused, and nobody is recorded until the person answers the notice left.
fn shut(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO session_meta(key, value) VALUES (?1, ?2)",
        params!["paused", "1"],
    )?;
    say_lost(conn)
}

/// The key of `brain.db`'s `meta` that says the set aside `brain.db` named `name` gave every
/// fence it had.
fn taken(name: &str) -> String {
    format!("taken:{name}")
}

/// The `brain.db`s set aside in `data` whose fences `brain` has not taken whole, each with
/// whether it may be the one just lost: one `brain.made` names had another put in its place, so
/// what that one was told is not in it.
fn not_taken(data: &Path, brain: &Connection) -> rusqlite::Result<Vec<(String, bool)>> {
    let replaced = fs::read_to_string(data.join(files::BRAIN_MADE)).unwrap_or_default();
    let mut names = Vec::new();
    for name in copies::set_aside(data, files::BRAIN) {
        let has: bool = brain.query_row(
            "SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1)",
            [taken(&name)],
            |r| r.get(0),
        )?;
        if !has {
            let may_be_lost = !replaced.lines().any(|line| line == name);
            names.push((name, may_be_lost));
        }
    }
    Ok(names)
}

/// What a `brain.db` brought back from `copy_day` does before anything reads it: nothing is
/// shared, the days it never saw are written down, and the fences a set aside `brain.db` and the
/// copy beside the words still hold go back in. With neither of them whole, it is `shut`.
pub(crate) fn fail_closed(
    data: &Path,
    conn: &Connection,
    copy_day: Date,
    today: Date,
) -> anyhow::Result<()> {
    store::mark_restored(conn, copy_day, today)?;
    // A copy can hold an unanswered loss as already said.
    store::unsay(conn, store::FENCE_LOSS)?;
    if !union_lost(data, conn)? {
        shut(conn)?;
    }
    Ok(())
}

/// Leaves the notice that not all of what was fenced came back, to be said at each door whatever
/// was said of an earlier loss. It stands until the person answers it.
fn say_lost(conn: &Connection) -> rusqlite::Result<()> {
    store::raise_anew(
        conn,
        store::FENCE_LOSS,
        "brain lost its record and could not bring back all of what you had deleted or left \
             out of past sessions, or who had said no to being recorded. Past sessions are \
             paused, and `brain transcripts resume` may read again what you deleted or left out. \
             brain lets nobody be recorded until you say that is all right: tell your AI, and on \
             your yes it calls confirm with fence_loss.",
    )
}

/// Adds the fences a lost `brain.db` left behind, every table that reads. Whether one of the
/// places was whole: the set aside files that may be the one just lost, when there is one and the
/// fence tables of each read, or a mirror marked complete in a sound `cache.db`, all of whose
/// tables read, with no note that a copy is owed.
fn union_lost(data: &Path, into: &Connection) -> anyhow::Result<bool> {
    // Whether each that may be the one just lost read whole.
    let mut lost = Vec::new();
    for (name, may_be_lost) in not_taken(data, into)? {
        let (read, all) = salvage(&data.join(&name), |f| Some(f.table.to_string()))?;
        put(into, read)?;
        if may_be_lost {
            lost.push(all);
        }
        if all {
            into.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, '1')",
                [taken(&name)],
            )?;
        }
    }
    let mut whole = !lost.is_empty() && !lost.contains(&false);
    let cache = data.join(files::CACHE);
    let (read, all) = salvage(&cache, |f| f.mirror.map(str::to_string))?;
    put(into, read)?;
    if all
        && !sessions::mirror_owed(data)
        && let Some(sound) = copies::whole(&cache)
    {
        whole |= sessions::marked(&sound)?;
    }
    Ok(whole)
}

/// Leaves the notice that `file` was set aside and the rest upgraded.
fn say_unreadable(conn: &Connection, file: &str) -> rusqlite::Result<()> {
    say(
        conn,
        "main",
        store::LEGACY_UNREADABLE,
        &format!(
            "brain could not read {file}, which an earlier release wrote. It kept it in its data \
             folder, as files whose names start {file}.unreadable-, and upgraded the rest. Keep \
             them: they may be the only copy of what {file} held. They may still hold what you \
             have removed."
        ),
    )
}

/// What the mark of a lost record holds once its copy, of the day that follows, is in its place.
pub(crate) const RESTORED_FROM: &str = "restored from ";
/// What the mark of a lost record holds once no copy of it read.
pub(crate) const RESTORED_NONE: &str = "restored none";

/// Leaves the notice that `file` was lost and what was brought back, when its mark says so. A
/// mark that says nothing is of a set aside cut short, and says nothing here.
fn say_restored(conn: &Connection, data: &Path, file: &str) -> anyhow::Result<()> {
    let mark = data.join(files::lost(file));
    let said = match fs::read_to_string(&mark) {
        Ok(said) => said,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", mark.display())),
    };
    let kept = if !copies::left_aside(data, file)? {
        String::new()
    } else {
        format!(
            " Whatever was left of it brain kept in its data folder, as files whose names start \
             {file}.unreadable-. They may still hold what you have removed."
        )
    };
    let text = if let Some(day) = said.strip_prefix(RESTORED_FROM) {
        format!(
            "brain lost {file}, which an earlier release wrote, and brought it back from its \
             daily copy of {day}: what was written after that day is not in brain's record.{kept}"
        )
    } else if said == RESTORED_NONE {
        format!(
            "brain lost {file}, which an earlier release wrote, and no copy of it read, so what \
             it held is not in brain's record.{kept}"
        )
    } else {
        return Ok(());
    };
    say(conn, "main", store::HOURS_RESTORED, &text)?;
    Ok(())
}

/// Leaves the notice that `file` was written since the upgrade, and kept as copy `number`.
fn say_written(conn: &Connection, file: &str, number: u64) -> rusqlite::Result<()> {
    say(
        conn,
        "main",
        store::LEGACY_WRITTEN,
        &format!(
            "An earlier release of brain ran again after the upgrade and wrote {file}. What it \
             wrote is not in brain's record: brain kept it in its data folder as \
             {}/{file}.{number}, and took only what keeps things from being read or recorded. \
             Sharing is off.",
            files::LEGACY_ARCHIVE
        ),
    )
}

/// Adds `text` to the notice `kind` of the record `schema` of `conn`, so one not yet said is not
/// lost.
pub(crate) fn say(conn: &Connection, schema: &str, kind: &str, text: &str) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO {schema}.meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = value || ' ' || excluded.value
             WHERE instr(value, excluded.value) = 0"
        ),
        [&store::notice_key(kind), text],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The archive's names come in one order on every system, so what is told of it is too.
    #[test]
    fn the_names_in_a_folder_are_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let made: Vec<String> = (0..40).rev().map(|n| format!("copy-{n:02}")).collect();
        for name in &made {
            create_new(dir.path(), Path::new(name), b"", Privacy::Private).unwrap();
        }
        let mut sorted = made.clone();
        sorted.sort();

        assert_eq!(names(dir.path()).unwrap(), sorted);
    }

    #[test]
    fn an_error_sqlite_did_not_say_judges_no_file() {
        assert!(!of_the_file(&rusqlite::Error::QueryReturnedNoRows));
        assert!(!of_the_file(&rusqlite::Error::InvalidQuery));
    }

    /// By SQLite's result codes: what another holds, and what this process cannot reach or
    /// finish, say nothing of the file, and every other failure does.
    #[test]
    fn only_what_sqlite_says_of_a_file_judges_it() {
        use rusqlite::ffi::*;
        let judges = |code| of_the_file(&rusqlite::Error::SqliteFailure(Error::new(code), None));
        for code in [
            SQLITE_PERM,
            SQLITE_BUSY,
            SQLITE_LOCKED,
            SQLITE_NOMEM,
            SQLITE_READONLY,
            SQLITE_INTERRUPT,
            SQLITE_IOERR,
            SQLITE_FULL,
            SQLITE_CANTOPEN,
            SQLITE_PROTOCOL,
        ] {
            assert!(!judges(code), "{code}");
        }
        for code in [
            SQLITE_ERROR,
            SQLITE_CORRUPT,
            SQLITE_CORRUPT_INDEX,
            SQLITE_TOOBIG,
            SQLITE_CONSTRAINT,
            SQLITE_MISMATCH,
            SQLITE_NOTADB,
        ] {
            assert!(judges(code), "{code}");
        }
    }

    /// A database at `path` that `sql` made.
    fn made(path: &Path, sql: &str) {
        let memory = db::open_memory().unwrap();
        memory.execute_batch(sql).unwrap();
        db::vacuum_into(&memory, path).unwrap();
    }

    /// A name too long to be looked up is no free name, and the search for one ends. The file
    /// is never made: Windows cannot make one at a path this long.
    #[test]
    fn a_file_whose_kept_name_cannot_be_looked_up_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b".repeat(250));

        let said = format!("{:#}", rebuild(dir.path(), &path).unwrap_err());
        // What Windows answers for such a name has not been seen.
        assert!(!cfg!(unix) || said.contains("looking for"), "{said}");
    }

    /// SQLite's check names what it faults, and a damaged name need not be text.
    #[test]
    fn a_check_that_says_more_than_text_faults_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("named.db");
        made(
            &path,
            "CREATE TABLE t(x, y); INSERT INTO t VALUES (1, 2); CREATE INDEX i ON t(x)",
        );
        db::open_copy(&path)
            .unwrap()
            .execute_batch(
                "PRAGMA writable_schema = ON;
                 UPDATE sqlite_master SET name = CAST(x'ff' AS TEXT),
                     sql = 'CREATE INDEX \"' || CAST(x'ff' AS TEXT) || '\" ON t(y)'
                 WHERE name = 'i';",
            )
            .unwrap();

        assert!(!faultless(&path).unwrap());
    }

    /// A commit that reports a failure may still have landed, and then the copy is all there is.
    #[test]
    fn the_copy_of_a_file_that_is_a_stub_stays() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let archive = data.join(files::LEGACY_ARCHIVE);
        create_dir_private(&archive).unwrap();
        let memory = db::open_memory().unwrap();
        memory.execute_batch(STUB).unwrap();
        let copy = archive.join(format!("{}.1", files::STORE));
        for to in [&data.join(files::STORE), &copy] {
            db::vacuum_into(&memory, to).unwrap();
        }

        drop_copy(data, files::STORE).unwrap();

        assert!(copy.exists());
    }
}
