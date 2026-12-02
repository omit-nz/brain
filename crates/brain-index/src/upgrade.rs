//! Readies the record files in a data folder before a writer's first pass: an index of a release
//! before the store becomes a store and a new index, keeping every id and every vector and
//! writing no note. One decision list, rows in order; a run cut short anywhere is finished by the
//! next.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use brain_note::{Entry, Note, Vault, rel_key};
use brain_platform::fs::{Privacy, file_id, remove, write_atomic};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::{Connection, params};
use uuid::Uuid;

use crate::db::{self, Durability};
use crate::embed::{RECIPE, input};
use crate::reindex::{abort_at, insert, sha256, stat};
use crate::{Index, files, store};

/// What an upgrade kept.
#[derive(Debug, Default)]
pub struct Upgraded {
    pub records: usize,
    pub ids_kept: usize,
    pub vectors_kept: usize,
}

/// Makes the store and the index in `data` when either is missing, from the old index and the
/// vault, and clears what an older release or a cut run left. Called only by the holder of
/// `writer.lock`, before its first pass. `Some` when it built either file from an older release's
/// index; a new vault's files are made, not upgraded.
pub fn ready(data: &Path, vault: &Vault, now: Timestamp) -> anyhow::Result<Option<Upgraded>> {
    let at = |name: &str| data.join(name);
    // One a 0.6.0 reader made again holds no notes, and is no release to upgrade from.
    let old = old_notes(data);
    let mut up = None::<Upgraded>;
    // U0. A run cut between the store's rename and its marker.
    if at(files::STORE).is_file() && !at(files::MADE).exists() {
        made(data)?;
    }
    // U1. A store this folder shows it had, by its marker or its copies, with no old index to
    // migrate from.
    let had = at(files::MADE).exists()
        || fs::read_dir(at(files::COPIES)).is_ok_and(|mut d| d.next().is_some());
    if !at(files::STORE).is_file() && had && !old {
        match store::restore(data)? {
            store::Restored::FromCopy(day) => {
                eprintln!("brain restored its record of your notes from its copy of {day}");
            }
            store::Restored::Fresh => {
                eprintln!("brain could not read its record of your notes and started a fresh one")
            }
        }
    }
    // U2. A store from an earlier release is migrated here, the one place a writer starts, so no
    // reader or writer finds it behind.
    if !at(files::STORE).is_file() {
        let (records, ids_kept) = build_store(data, vault, now)?;
        let u = up.get_or_insert_with(Upgraded::default);
        (u.records, u.ids_kept) = (records, ids_kept);
    } else {
        drop(store::Store::open(data)?);
    }
    // U3.
    if !at(files::INDEX).is_file() {
        up.get_or_insert_with(Upgraded::default).vectors_kept = build_index(data, vault, now)?;
    }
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
        let ours = [files::STORE, files::INDEX].iter().any(|f| {
            name.starts_with(&format!("{f}.building"))
                || name.starts_with(&format!("{f}.")) && name.contains(".tmp.")
        });
        if ours {
            remove(&at(&name))?;
        }
    }
    Ok(up.filter(|_| old))
}

fn made(data: &Path) -> anyhow::Result<()> {
    Ok(write_atomic(
        data,
        Path::new(files::MADE),
        b"",
        Privacy::Private,
    )?)
}

/// Clears `path` and its `-wal` and `-shm`, left by a cut run.
fn clear(path: &Path) -> anyhow::Result<()> {
    for end in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        remove(Path::new(&name))?;
    }
    Ok(())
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
/// place whole. Returns the records made and how many kept their file's id.
fn build_store(data: &Path, vault: &Vault, now: Timestamp) -> anyhow::Result<(usize, usize)> {
    let built = data.join(format!("{}.building", files::STORE));
    clear(&built)?;
    drop(db::open(&built, store::MIGRATIONS, Durability::Full)?);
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
    let root = vault.root.to_string_lossy();
    let vault_id = Uuid::now_v7().to_string();
    let made_here =
        vault.root.join("0-inbox").is_dir() && vault.root.join("working-memory").is_dir();
    tx.execute(
        "INSERT INTO store.vaults(id, path, save_folder, made) VALUES (?1, ?2, '0-inbox', ?3)",
        params![vault_id, root, made_here],
    )?;
    tx.execute(
        "INSERT INTO store.sources(vault, kind, name, path) VALUES (?1, 'home', 'home', ?2)",
        params![vault_id, root],
    )?;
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
        // A confirmation read at upgrade takes the words as they are then.
        if r.note.lines.confirmed.is_some() {
            tx.execute(
                "UPDATE store.notes SET confirmed_hash = words_hash WHERE id = ?1",
                [id.to_string()],
            )?;
            tx.execute(
                "INSERT INTO store.confirmed_words(note, title, body) VALUES (?1, ?2, ?3)",
                params![id.to_string(), r.note.title, r.note.body],
            )?;
        }
        abort_at(&format!("store-records:{}", i + 1));
    }
    tx.commit()?;
    conn.execute("DETACH DATABASE store", [])?;
    drop(conn);
    let conn = db::open(&built, store::MIGRATIONS, Durability::Full)?;
    db::seal(conn, &built, &data.join(files::STORE))?;
    abort_at("store-renamed");
    made(data)?;
    Ok((notes.len(), kept))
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

fn open_old(data: &Path) -> anyhow::Result<Option<Connection>> {
    db::open_read_only(&data.join(files::OLD_INDEX))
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

/// U3: a new index, its vectors copied from the old one by the text they were made from, filled by
/// a pass and renamed into place. Returns the vectors kept.
fn build_index(data: &Path, vault: &Vault, now: Timestamp) -> anyhow::Result<usize> {
    let mut idx = Index::building(data)?;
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
    abort_at("index-built");
    let built = data.join(format!("{}.building", files::INDEX));
    db::seal(idx.conn, &built, &data.join(files::INDEX))?;
    Ok(kept)
}
