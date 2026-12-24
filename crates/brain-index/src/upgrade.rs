//! Readies the record files in a data folder before a writer's first pass: an index of a release
//! before the store becomes a store and a new index, keeping every id and every vector and
//! writing no note, the records of a release before `brain.db` are folded into it and `cache.db`,
//! and every namespace of both files is brought up to date. One decision list, rows in order; a
//! run cut short anywhere is finished by the next.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use brain_note::mark::{self, Mark};
use brain_note::{Entry, Note, Vault, rel_key};
use brain_platform::dialog;
use brain_platform::fs::{Privacy, file_id, remove, tighten_private_file, write_atomic};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::copies::{Copied, Restored};
use crate::db::{self, Durability};
use crate::embed::{RECIPE, input};
use crate::reindex::{abort_at, insert, new_vault, sha256, stat};
use crate::vaults::Recognised;
use crate::{Index, activity, copies, files, fold, sessions, store, vaults};

/// What an upgrade kept.
#[derive(Debug, Default)]
pub struct Upgraded {
    pub records: usize,
    pub ids_kept: usize,
    pub vectors_kept: usize,
}

impl std::fmt::Display for Upgraded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A run that found the store already made counted no notes, and claims none.
        if self.records > 0 {
            write!(f, "{} notes, {} ids kept, ", self.records, self.ids_kept)?;
        }
        write!(f, "{} vectors kept", self.vectors_kept)
    }
}

/// A namespace another part of brain keeps in `files::BRAIN` or `files::CACHE`, which a writer's
/// start brings up to date with the rest.
pub struct ExtraFold<'a> {
    pub migrations: &'a db::Migrations<'a>,
    pub carry_on_rebuild: Option<&'a Carry>,
    /// The file of a release before `brain.db` whose records this namespace takes.
    pub legacy: Option<crate::fold::Legacy<'a>>,
}

/// What of a `files::CACHE` being replaced its rebuild keeps: from the old file, to the new.
pub type Carry = dyn Fn(&Connection, &Connection) -> anyhow::Result<()> + Sync;

/// `ready_with` no namespace but brain-index's own: a bundle's data folder, which no other part
/// of brain writes.
pub fn ready(data: &Path, vault: &Vault, now: Timestamp) -> anyhow::Result<Option<Upgraded>> {
    ready_with(data, vault, now, &[], &[])
}

/// Makes the store and the index in `data` when either is missing, from the records of a release
/// before `brain.db`, the old index and the vault, brings every namespace of both files up to
/// date, `extra_brain` and `extra_cache` with them, and clears what an older release or a cut run
/// left. Called only by the holder of `writer.lock`, before its first pass. `Some` when it built
/// either file from an older release's index; a new vault's files are made, not upgraded. An
/// error when a record of an earlier release could not be taken yet, and then no door may write.
pub fn ready_with(
    data: &Path,
    vault: &Vault,
    now: Timestamp,
    extra_brain: &[ExtraFold<'_>],
    extra_cache: &[ExtraFold<'_>],
) -> anyhow::Result<Option<Upgraded>> {
    let at = |name: &str| data.join(name);
    let brain: Vec<&db::Migrations> = [
        store::MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        activity::BRAIN_ACTIVITY_MIGRATIONS,
    ]
    .into_iter()
    .chain(extra_brain.iter().map(|e| e.migrations))
    .collect();
    // One a 0.6.0 reader made again holds no notes, and is no release to upgrade from.
    let old = old_notes(data);
    let mut up = None::<Upgraded>;
    // Owner-only before anything reads them, as their opens make them: one this user may not
    // read would otherwise refuse every start. SQLite makes a log in its file's mode, so a look
    // at a read-only file would leave one no later start could write.
    for name in [files::BRAIN, files::CACHE].into_iter().chain(fold::NAMES) {
        for end in ["", "-wal", "-shm", "-journal"] {
            let path = at(&format!("{name}{end}"));
            tighten_private_file(&path)
                .with_context(|| format!("making {} owner-only", path.display()))?;
        }
    }
    // U0. A store cut to nothing holds nothing, so it is lost and U1 restores it.
    if fs::metadata(at(files::BRAIN)).is_ok_and(|m| m.len() == 0) {
        db::clear(&at(files::BRAIN))?;
    }
    // An unreadable store is set aside here, and is lost like any other.
    store::move_unreadable_aside(data, now)?;
    // U1. A store this folder shows it had, by its marker or its copies, with no old index to
    // migrate from.
    let had = at(files::BRAIN_MADE).exists() || copies::has_any(&at(files::BRAIN_COPIES));
    // One that reads but holds no record of the notes is no store: it is kept, set aside whole.
    if had && lacks_store(&at(files::BRAIN))? {
        copies::move_aside_existing(data, files::BRAIN, now)?;
    }
    if !at(files::BRAIN).is_file() && had && !old {
        let today = now.to_zoned(TimeZone::system()).date();
        match store::restore_with(data, today, &brain)? {
            store::Restored::FromCopy(day) => {
                eprintln!("brain restored its record of your notes from its copy of {day}");
            }
            // U2 walks the vault, so each note keeps the id its file holds.
            store::Restored::Fresh => {
                eprintln!("brain could not read its record of your notes and started a fresh one")
            }
        }
    }
    // A record of a release before `brain.db` that is gone comes back before it is folded.
    let legacy: Vec<fold::Legacy> = [fold::STORE, fold::TRANSCRIPTS, fold::ACTIVITY]
        .into_iter()
        .chain(extra_brain.iter().filter_map(|e| e.legacy))
        .collect();
    for record in &legacy {
        restore_legacy(data, record, now)?;
    }
    // U2. With no store of an earlier release to fold, one is made from the vault, and from an
    // older index when there is one.
    if !at(files::BRAIN).is_file() && !fold::holds_records(&at(files::STORE))? {
        let (records, ids_kept) = build_store(data, vault, old, had, now, &brain)?;
        let u = up.get_or_insert_with(Upgraded::default);
        (u.records, u.ids_kept) = (records, ids_kept);
    }
    // Stage A: what an earlier release recorded goes into `brain.db`, and its names are left
    // refusing that release.
    let held = fold::truth(data, now, &brain, &legacy)?;
    if !fold::retire(data, held, now)? {
        bail!(
            "brain has not finished upgrading its record: a file an earlier release wrote could \
             not be taken yet. Nothing is lost, and the next start tries again."
        );
    }
    // A store from an earlier release is migrated here, the one place a writer starts, so no
    // reader or writer finds it behind. Only now may the doors write.
    for migrations in &brain {
        drop(db::open(&at(files::BRAIN), migrations, Durability::Full)?);
    }
    // Kept until every name is a stub, so a run cut before then still fails closed for what was
    // lost, and gone before a door may write, so none after takes back what the person then chose.
    for record in &legacy {
        remove(&data.join(files::lost(record.file)))?;
    }
    made(data)?;
    abort_at("brain-made");
    let store = store::Store::open(data)?;
    store::ensure_due_indexes(&store.conn);
    fold::tell_rebuilt(data, &store.conn)?;
    drop(store);
    // Stage B: what the old caches held goes into `cache.db`, once.
    let kept = fold::cache(data, vault, now, extra_cache)?;
    // A start cut after the store was made has no other word of its upgrade, but keeps these.
    if kept > 0 {
        up.get_or_insert_with(Upgraded::default).vectors_kept = kept;
    }
    // U3. The index is a cache: one SQLite cannot read is cleared, never carried from, and one no
    // pass finished is built again.
    if copies::unreadable(&at(files::CACHE)) {
        db::clear(&at(files::CACHE))?;
    }
    let ready = match db::open_read_only(&at(files::CACHE))? {
        Some(conn) => {
            let ready = crate::index_ready(&conn);
            db::named(&conn, &at(files::CACHE), "reading the tables of", ready)?
        }
        None => false,
    };
    let cache: Vec<&db::Migrations> = [db::INDEX_MIGRATIONS, sessions::CACHE_SESSIONS_MIGRATIONS]
        .into_iter()
        .chain(extra_cache.iter().map(|e| e.migrations))
        .collect();
    if ready {
        for migrations in &cache {
            drop(db::open(&at(files::CACHE), migrations, Durability::Normal)?);
        }
    } else {
        up.get_or_insert_with(Upgraded::default).vectors_kept =
            build_index(data, vault, now, &cache[1..], extra_cache, |_| Ok(()))?;
    }
    // What was fenced while no writer ran, by a run cut short or during a rebuild.
    sessions::Sessions::open(data, now, env!("CARGO_PKG_VERSION"))?.recheck()?;
    // The folder's mark, once the store has its name: a vault with none is marked from its row.
    mark_unmarked(data, vault)?;
    // U4. Best effort: on Windows a release before the store that still has it open keeps it.
    for end in ["", "-wal", "-shm"] {
        let old = at(&format!("{}{end}", files::OLD_INDEX));
        if let Err(e) = remove(&old) {
            eprintln!(
                "brain could not remove {} yet ({e}); it tries again at its next start",
                old.display()
            );
        }
    }
    // U5.
    for entry in fs::read_dir(data)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let ours = [files::BRAIN, files::CACHE].iter().any(|f| {
            name.starts_with(&files::building(f))
                || name.starts_with(&format!("{f}.")) && name.contains(".tmp.")
        });
        if ours {
            remove(&at(&name))?;
        }
    }
    Ok(up.filter(|_| old))
}

/// Brings back a record of a release before `brain.db` that its marker or its copies show was
/// made and that is gone, empty or unreadable, from the newest copy that reads whole; one with
/// none is only set aside. `files::lost` marks it until a start has failed closed for it and
/// finished: a copy lacks every delete and every no said after it was made.
fn restore_legacy(data: &Path, record: &fold::Legacy<'_>, now: Timestamp) -> anyhow::Result<()> {
    let made = record.made.is_some_and(|m| data.join(m).exists());
    if !made
        && !record
            .copies
            .is_some_and(|d| copies::has_any(&data.join(d)))
    {
        return Ok(());
    }
    let path = data.join(record.file);
    let mark = files::lost(record.file);
    let marked = |said: &[u8]| write_atomic(data, Path::new(&mark), said, Privacy::Private);
    if path.try_exists()? {
        let found = fs::metadata(&path)?;
        // A release's store runs in WAL, so what it wrote last may be in its log alone.
        let mut log = path.clone().into_os_string();
        log.push("-wal");
        let logged = fs::metadata(log).ok().filter(|m| m.len() > 0);
        let written = found
            .modified()
            .ok()
            .max(logged.and_then(|m| m.modified().ok()));
        // A set aside cut short can leave a file that reads, without its log: it is done again.
        // One written after the mark is not what was being set aside.
        let cut = fs::metadata(data.join(&mark))
            .is_ok_and(|m| m.len() == 0 && m.modified().ok() >= written);
        if !cut && found.len() > 0 && !fold::damaged(data, &path)? {
            return Ok(());
        }
    }
    marked(b"")?;
    copies::move_aside_existing(data, record.file, now)?;
    let today: Date = now.to_zoned(TimeZone::system()).date();
    let restored = match record.copies {
        Some(dir) => {
            let spec = Copied {
                file: record.file,
                dir,
                label: record.file,
            };
            // A release's daily copy carries its indexes as they were. Those the restore gets
            // to are rebuilt; an empty one it passes over.
            for copy in copies::list(&data.join(dir))? {
                if copies::empty(&copy.path) {
                    continue;
                }
                // Owner-only before it is rebuilt, as its record is.
                tighten_private_file(&copy.path)
                    .with_context(|| format!("making {} owner-only", copy.path.display()))?;
                if !fold::damaged(data, &copy.path)? {
                    break;
                }
            }
            copies::restore(data, &spec, &[record.steps], |conn, copy_day| {
                // Only the store shares anything.
                if record.file == files::STORE {
                    store::mark_restored(conn, copy_day, today)?;
                }
                // Before the copy is in place: a run cut after that finds a file that reads,
                // and the mark is its only word of the loss.
                marked(format!("{}{copy_day}", fold::RESTORED_FROM).as_bytes())?;
                Ok(())
            })?
        }
        None => Restored::Fresh,
    };
    abort_at("legacy-sealed");
    // The mark says what came back, so the fold tells it.
    match restored {
        Restored::FromCopy(day) => {
            eprintln!("brain restored {} from its copy of {day}", record.file);
        }
        Restored::Fresh => {
            eprintln!(
                "brain could not bring back {}, which an earlier release wrote",
                record.file
            );
            marked(fold::RESTORED_NONE.as_bytes())?;
        }
    }
    abort_at("legacy-restored");
    Ok(())
}

/// Whether the database at `path` names the steps run in it, but none of the store's. One that
/// names none is left to its open.
fn lacks_store(path: &Path) -> anyhow::Result<bool> {
    let Some(conn) = db::open_read_only(path)? else {
        return Ok(false);
    };
    let named = db::has_table(&conn, "schema_migrations");
    if !db::named(&conn, path, "reading the tables of", named)? {
        return Ok(false);
    }
    let lacks = conn.query_row(
        "SELECT count(*) = 0 FROM schema_migrations WHERE namespace = ?1",
        [store::MIGRATIONS.namespace],
        |r| r.get(0),
    );
    db::named(&conn, path, "reading the steps run in", lacks)
}

/// Writes `.brain` from the store's row for the vault at `vault` when it has none. Best effort:
/// the pass says what keeps it from being written.
fn mark_unmarked(data: &Path, vault: &Vault) -> anyhow::Result<()> {
    if !matches!(mark::read(&vault.root), Ok(None)) {
        return Ok(());
    }
    let store = store::Store::open(data)?;
    if let Some((id, made)) = store.vault_at(&vault.root)?
        // Not when the folder here is another vault's, moved onto the path.
        && store.recognise(&vault.root)? == Recognised::Known(id.to_string())
    {
        let _ = mark::write(&vault.root, &Mark { id, made });
    }
    Ok(())
}

/// Writes that the doors may write. `brain.made` names the `brain.db`s set aside by now: this
/// one was put in the place of each, so none of them holds what it is told.
fn made(data: &Path) -> anyhow::Result<()> {
    let replaced = store::set_aside(data).join("\n");
    if fs::read_to_string(data.join(files::BRAIN_MADE)).is_ok_and(|held| held == replaced) {
        return Ok(());
    }
    Ok(write_atomic(
        data,
        Path::new(files::BRAIN_MADE),
        replaced.as_bytes(),
        Privacy::Private,
    )?)
}

/// A note as the pass's W5 reads it.
struct Read {
    path: String,
    note: Note,
    size: i64,
    mtime_ns: i64,
    file: Option<brain_platform::fs::FileId>,
}

/// U2: a record for every note the walk reads, built under a temporary name and renamed into
/// place whole; from an older release's index when `old`. In place of one that was `lost` it takes
/// what that one fenced, as a restore does. Returns the records made and how many kept their
/// file's id.
fn build_store(
    data: &Path,
    vault: &Vault,
    old: bool,
    lost: bool,
    now: Timestamp,
    migrations: &[&db::Migrations],
) -> anyhow::Result<(usize, usize)> {
    let found = mark::read(&vault.root)
        .map_err(|e| anyhow::anyhow!(vaults::unreadable(&vault.root, &e)))?;
    let built = data.join(files::building(files::BRAIN));
    db::clear(&built)?;
    for migrations in migrations {
        drop(db::open(&built, migrations, Durability::Full)?);
    }
    let held = old_holders(data)?;
    let notes = read(vault);

    // Of two files with one id, the one the old index held it at keeps it, else the first.
    let mut keeper: HashMap<Uuid, &str> = HashMap::new();
    for r in &notes {
        if let Some(id) = r.note.id {
            let path = r.path.as_str();
            if held.get(&id).map(String::as_str) == Some(path) {
                keeper.insert(id, path);
            } else {
                keeper.entry(id).or_insert(path);
            }
        }
    }

    let today = now.to_zoned(TimeZone::system()).date();
    let at = now.to_string();
    let mut conn = db::open_memory()?;
    db::attach(&conn, &built, "store", store::MIGRATIONS)?;
    let tx = conn.transaction()?;
    new_vault(&tx, "store", &vault.root, found)?;
    let source = tx.last_insert_rowid();
    let mut kept = 0;
    for (i, r) in notes.iter().enumerate() {
        let own = r
            .note
            .id
            .filter(|id| keeper.get(id) == Some(&r.path.as_str()));
        kept += usize::from(own.is_some());
        let id = own.unwrap_or_else(Uuid::now_v7);
        let file = (r.size, r.mtime_ns, r.file);
        insert(&tx, source, id, &r.path, &r.note, file, today, &at)?;
        abort_at(&format!("store-records:{}", i + 1));
    }
    // A name no earlier release kept anything under counts as folded, so what one makes there
    // later is never folded over this record.
    if files::TRUTH
        .iter()
        .all(|file| fold::never_used(&data.join(file)))
    {
        fold::mark_folded(&tx, "store")?;
    }
    // With no old cache here, none waits to be taken.
    if [files::TRANSCRIPTS, files::VERDICTS, files::INDEX_2]
        .iter()
        .all(|file| fold::never_used(&data.join(file)))
    {
        tx.execute(
            "INSERT INTO store.meta(key, value) VALUES ('legacy_folded', '1')",
            [],
        )?;
    }
    let silent = notes.iter().filter(|r| r.note.silent).count();
    if old && silent > 0 {
        tx.execute(
            "INSERT INTO store.meta(key, value) VALUES (?1, ?2)",
            [
                store::notice_key(store::SILENT_SHARED),
                silent_shared(silent, dialog::supported()),
            ],
        )?;
    }
    tx.commit()?;
    conn.execute("DETACH DATABASE store", [])?;
    drop(conn);
    let conn = db::open(&built, store::MIGRATIONS, Durability::Full)?;
    if lost {
        let tx = conn.unchecked_transaction()?;
        fold::fail_closed(data, &tx, today, today)?;
        tx.commit()?;
    }
    db::seal(conn, &built, &data.join(files::BRAIN))?;
    abort_at("store-renamed");
    Ok((notes.len(), kept))
}

/// What a person is told once of the `count` notes that are shared no longer.
fn silent_shared(count: usize, window: bool) -> String {
    let next = if window {
        "To share a folder, ask your AI to share it; a window on your screen asks you to say yes."
    } else {
        "Sharing a folder is macOS only at first."
    };
    format!(
        "{count} of your notes counted as shared only because they said nothing about it. \
         Nothing is shared now. {next}"
    )
}

/// Which path the old index held each id at.
fn old_holders(data: &Path) -> anyhow::Result<HashMap<Uuid, String>> {
    let Some(old) = open_old(data)? else {
        return Ok(HashMap::new());
    };
    let mut st = old.prepare("SELECT note_uuid, path FROM notes WHERE note_uuid IS NOT NULL")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    for row in rows {
        let (id, path) = row?;
        if let Ok(id) = id.parse() {
            out.insert(id, path);
        }
    }
    Ok(out)
}

/// The index of a release before the store. It is a cache, so one SQLite cannot read is as none.
fn open_old(data: &Path) -> anyhow::Result<Option<Connection>> {
    let path = data.join(files::OLD_INDEX);
    if copies::unreadable(&path) {
        return Ok(None);
    }
    db::open_read_only(&path)
}

/// Whether an older release's index holds a note.
fn old_notes(data: &Path) -> bool {
    let Ok(Some(old)) = open_old(data) else {
        return false;
    };
    old.query_row("SELECT EXISTS (SELECT 1 FROM notes)", [], |r| r.get(0))
        .unwrap_or(false)
}

/// Every note the walk reads, as the pass reads it: a copy of an assistant's memory holding a
/// secret is not one.
fn read(vault: &Vault) -> Vec<Read> {
    let mut out = Vec::new();
    for entry in vault.walk() {
        let Entry::Note { rel, place } = entry else {
            continue;
        };
        let path = vault.root.join(&rel);
        let (Ok((size, mtime_ns)), Ok(raw)) = (stat(&path), vault.read(&rel)) else {
            continue;
        };
        if vault.layout.is_memory(&rel)
            && (brain_note::holds_secret(&raw) || brain_note::is_withheld(&raw))
        {
            continue;
        }
        out.push(Read {
            path: rel_key(&rel),
            note: Note::parse(&rel, &raw, place),
            size,
            mtime_ns,
            file: file_id(&path).ok().flatten(),
        });
    }
    out
}

/// U3: a new index beside the namespaces `extra` of its file, its vectors copied from a 0.6.0
/// index by the text they were made from, filled by a pass, given what `folds` carry, what `add`
/// brings and the vectors of any index it replaces, and renamed into place. Returns the 0.6.0
/// vectors kept.
pub(crate) fn build_index(
    data: &Path,
    vault: &Vault,
    now: Timestamp,
    extra: &[&db::Migrations],
    folds: &[ExtraFold<'_>],
    add: impl FnOnce(&mut Index) -> anyhow::Result<()>,
) -> anyhow::Result<usize> {
    let mut idx = Index::building_with(data, extra)?;
    let today = now.to_zoned(TimeZone::system()).date().to_string();
    let mut kept = 0;
    if let Some(old) = open_old(data)? {
        let mut st = old.prepare(
            "SELECT e.model, e.data, c.title, c.tags, c.body
             FROM embeddings e JOIN notes_content c ON c.id = e.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let tx = idx.conn.transaction()?;
        let mut models: HashMap<String, usize> = HashMap::new();
        for row in rows {
            let (model, data, title, tags, body) = row?;
            let hash = sha256(&input(&title, &tags, &body));
            kept += tx.execute(
                "INSERT INTO main.vectors(model, recipe, text_hash, data, used)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO NOTHING",
                params![model, RECIPE, &hash[..], data, today],
            )?;
            *models.entry(model).or_default() += 1;
        }
        // The model most vectors were made with; a later embed by another pends only notes it
        // has no vector for.
        if let Some((model, _)) = models
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        {
            tx.execute(
                "INSERT INTO main.meta(key, value) VALUES ('model', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [model],
            )?;
        }
        tx.commit()?;
    }
    idx.reindex(vault, now)?;
    let mut model = None;
    let cache = data.join(files::CACHE);
    if let Some(from) = db::open_read_only(&cache)? {
        // A file only other namespaces wrote holds no index tables.
        let vectors = db::has_table(&from, "vectors");
        if db::named(&from, &cache, "reading the tables of", vectors)? {
            model = from
                .query_row("SELECT value FROM meta WHERE key = 'model'", [], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
        }
        for carry in folds.iter().filter_map(|f| f.carry_on_rebuild) {
            carry(&from, &idx.conn)?;
        }
        if db::has_table(&from, "session_exchanges")? {
            // A step added since the old file was written is run on it first.
            drop(db::open(
                &cache,
                sessions::CACHE_SESSIONS_MIGRATIONS,
                Durability::Normal,
            )?);
            sessions::carry(&idx.conn, &cache)?;
        }
        // A rebuild holds what the old file took from an earlier release's copies.
        if fold::has_taken(&from)? {
            fold::mark_taken(&idx.conn)?;
        }
    }
    add(&mut idx)?;
    // What `brain.db` fences goes before the new file has its name.
    let truth = db::open_current(
        &data.join(files::BRAIN),
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        Durability::Full,
        std::time::Duration::from_millis(db::BUSY_MS),
    )?;
    sessions::mirror(&mut idx.conn, &truth, true)?;
    drop(truth);
    if let Some(model) = model {
        idx.take_vectors(data, &model)?;
    }
    idx.conn.execute(
        "INSERT INTO main.meta(key, value) VALUES ('index_ready', '1')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    abort_at("index-built");
    let built = data.join(files::building(files::CACHE));
    db::seal(idx.conn, &built, &cache)?;
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_with_no_window_is_offered_none() {
        let said = super::silent_shared(1, false);
        assert!(
            !said.contains("window") && said.contains("macOS only"),
            "{said}"
        );
    }

    /// A whole start clears an old cache like this one, or stops at its first look, before the
    /// rebuild reads it, so only a cache damaged in between gets here. Asked of the rebuild itself.
    #[test]
    fn a_rebuild_names_the_old_cache_it_cannot_read() {
        let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (data, vault) = (data.path(), Vault::open(root.path()).unwrap());
        ready(data, &vault, Timestamp::UNIX_EPOCH).unwrap();
        let cache = data.join(files::CACHE);
        db::clear(&cache).unwrap();
        let junk = "not a database ".repeat(400);
        write_atomic(
            data,
            Path::new(files::CACHE),
            junk.as_bytes(),
            Privacy::Private,
        )
        .unwrap();

        let migrations = [sessions::CACHE_SESSIONS_MIGRATIONS];
        let now = Timestamp::UNIX_EPOCH;
        let e = build_index(data, &vault, now, &migrations, &[], |_| Ok(())).unwrap_err();
        let reading = format!("reading the tables of {}: ", cache.display());
        assert!(format!("{e:#}").starts_with(&reading), "{e:#}");
    }
}
