use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_index::db::{self, Durability};
use brain_index::store::{self, MIGRATIONS, Store, Updating};
use brain_index::whatsapp::{
    DELETED, Delete, HeldBy, WaAccount, WaChange, WaChat, WaLine, WaNamed, WaRequest, WaState, WaTx,
};
use brain_index::whatsapp::{NAMES_PRINT, folder_mark};
use brain_index::{Index, files};
use brain_note::Vault;
use brain_platform::fs::FileId;
use rusqlite::Connection;
use rusqlite::types::Value;

use crate::Fixture;

const ONE: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                   CREATE TABLE t(x TEXT NOT NULL);
                   INSERT INTO t VALUES ('a');";
const TWO: &str = "INSERT INTO t VALUES ('b');";

fn rows(path: &Path) -> String {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT group_concat(x) FROM (SELECT x FROM t ORDER BY x)",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn copies(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".v"))
        .collect();
    names.sort();
    names
}

fn age(path: &Path) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
        .unwrap();
}

#[test]
fn a_durable_database_syncs_fully() {
    let dir = tempfile::tempdir().unwrap();
    let sync = |name: &str, d: Durability| -> i64 {
        let conn = db::open(&dir.path().join(name), &[ONE], d).unwrap();
        conn.query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(sync("full.db", Durability::Full), 2);
    assert_eq!(sync("normal.db", Durability::Normal), 1);
}

#[test]
fn a_migration_is_preceded_by_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    assert_eq!(
        copies(dir.path()),
        Vec::<String>::new(),
        "a first open copies nothing"
    );
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
    assert_eq!(rows(&dir.path().join("store.db.v1")), "a");
    assert_eq!(rows(&path), "a,b");
}

#[test]
fn the_copy_stays_in_the_process_that_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
}

#[test]
fn the_copy_goes_at_the_next_clean_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    // Written before this process started, as a copy from an earlier run is.
    age(&dir.path().join("store.db.v1"));
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), Vec::<String>::new());
}

#[test]
fn a_left_copy_does_not_block_the_next_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, &[ONE], Durability::Full).unwrap());
    // A run cut short left both a copy and a half-written one.
    fs::write(dir.path().join("store.db.v1"), b"old").unwrap();
    let half = format!("store.db.v1.tmp.{}", std::process::id());
    fs::write(dir.path().join(half), b"half").unwrap();
    drop(db::open(&path, &[ONE, TWO], Durability::Full).unwrap());
    assert_eq!(rows(&dir.path().join("store.db.v1")), "a");
    assert_eq!(rows(&path), "a,b");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join("store.db.v1"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn open_existing_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("x.db");
    let got = db::open_existing(&path, &[ONE], Durability::Full).unwrap();
    assert!(got.is_none());
    assert!(!dir.path().join("sub").exists());
}

/// Every row of what a person told brain, in a fixed order, each column as SQLite holds it.
fn told(path: &Path) -> Vec<Vec<Value>> {
    let conn = Connection::open(path).unwrap();
    // Each with the table it reads: an older fixture does not hold the later ones.
    let queries = [
        (
            "notes",
            "SELECT id, owner, confirmed, confirmed_hash, confirmed_for, review, kept, status,
                    status_at
             FROM notes ORDER BY id",
        ),
        ("ids", "SELECT id, note FROM ids ORDER BY id"),
        (
            "history",
            "SELECT id, note, at, what, old_path, new_path, file_hash, size, file_ns, who
             FROM history ORDER BY id",
        ),
        (
            "confirmed_words",
            "SELECT note, title, body FROM confirmed_words ORDER BY note",
        ),
        (
            "supersessions",
            "SELECT id, from_note, to_note, kind, by, state, at FROM supersessions ORDER BY id",
        ),
        (
            "people",
            "SELECT id, display_name, kind, made_by, created_at FROM people ORDER BY id",
        ),
        (
            "person_names",
            "SELECT id, person, name, folded, origin FROM person_names ORDER BY id",
        ),
        (
            "person_facts",
            "SELECT id, person, scope, source, state, at, evidence_key FROM person_facts
             ORDER BY id",
        ),
        (
            "wa_holds",
            "SELECT jid_hash, held_by FROM wa_holds ORDER BY jid_hash, held_by",
        ),
    ];
    let mut out = Vec::new();
    for (table, q) in queries {
        let held: bool = conn
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        if !held {
            continue;
        }
        let mut stmt = conn.prepare(q).unwrap();
        let n = stmt.column_count();
        let rows = stmt
            .query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect())
            .unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    out
}

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store");
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    found.sort();
    found
}

/// Loads `fixture` as the store of a fresh data folder, upgrades it with `upgrade`, and says
/// whether everything it was told is still as it was.
fn keeps_what_it_was_told(fixture: &Path, upgrade: impl FnOnce(&Path)) -> bool {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("store.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    let before = told(&path);
    assert!(!before.is_empty(), "{} holds rows", fixture.display());
    upgrade(data.path());
    told(&path) == before
}

#[test]
fn every_released_store_upgrades_with_what_it_was_told() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty());
    for fixture in &fixtures {
        let kept = keeps_what_it_was_told(fixture, |data| drop(Store::open(data).unwrap()));
        assert!(kept, "{} lost what it was told", fixture.display());
    }
    // The check goes red when a migration loses what was told.
    let losing: Vec<&str> = MIGRATIONS
        .iter()
        .copied()
        .chain(["UPDATE notes SET owner = NULL;"])
        .collect();
    let kept = keeps_what_it_was_told(&fixtures[0], |data| {
        drop(db::open(&data.join("store.db"), &losing, Durability::Full).unwrap())
    });
    assert!(!kept, "a migration that clears owners is caught");
}

/// A database's schema as what a migration is judged by: its tables with their columns, and the
/// name of each index, trigger and view. The text of the statements is not, so comments differ.
fn schema_of(conn: &Connection) -> Vec<String> {
    let mut st = conn
        .prepare(
            "SELECT m.type || ' ' || m.name || coalesce(' ' || (
                 SELECT group_concat(p.name || ' ' || p.type || ' ' || p.\"notnull\" || ' '
                     || coalesce(p.dflt_value, '') || ' ' || p.pk, ', ')
                 FROM pragma_table_info(m.name) p WHERE m.type = 'table'), '')
             FROM sqlite_master m WHERE m.name NOT LIKE 'sqlite_%' ORDER BY m.type, m.name",
        )
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The fixture of each release is the store that release made, so a table a migration adds is in
/// the fixture of the release that has it, and a hold on that store finds it. The fixture `N.sql`
/// is the schema of the first `N` migrations.
#[test]
fn every_released_stores_fixture_has_the_schema_its_migrations_make() {
    for fixture in fixtures() {
        let release: usize = fixture
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let data = tempfile::tempdir().unwrap();
        let made = data.path().join("made.db");
        drop(db::open(&made, &MIGRATIONS[..release], Durability::Full).unwrap());
        let loaded = Connection::open_in_memory().unwrap();
        loaded
            .execute_batch(&fs::read_to_string(&fixture).unwrap())
            .unwrap();

        let (migrated, fixed) = (
            schema_of(&Connection::open(&made).unwrap()),
            schema_of(&loaded),
        );

        let only_in = |these: &[String], those: &[String]| -> Vec<String> {
            these
                .iter()
                .filter(|s| !those.contains(s))
                .cloned()
                .collect()
        };
        assert_eq!(
            (only_in(&migrated, &fixed), only_in(&fixed, &migrated)),
            (vec![], vec![]),
            "{}: (made by the migrations only, in the fixture only)",
            fixture.display()
        );
    }
}

#[test]
fn the_store_refuses_to_open_when_missing() {
    let data = tempfile::tempdir().unwrap();
    let err = Store::open(data.path()).err().expect("no store, no answer");
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!data.path().join("store.db").exists());
}

// The pass: one test per row of its decision list.

fn pass(f: &Fixture) -> brain_index::Reindexed {
    let mut idx = f.index();
    f.pass(&mut idx)
}

fn one<T: rusqlite::types::FromSql>(c: &Connection, sql: &str, p: impl rusqlite::Params) -> T {
    c.query_row(sql, p, |r| r.get(0)).unwrap()
}

/// What history holds for the record `id`, in order: `what` and its paths.
fn history(f: &Fixture, id: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let c = f.store();
    let mut st = c
        .prepare("SELECT what, old_path, new_path FROM history WHERE note = ?1 ORDER BY id")
        .unwrap();
    st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn whats(f: &Fixture, id: &str) -> Vec<String> {
    history(f, id).into_iter().map(|(w, _, _)| w).collect()
}

/// A note long enough that bytes alone may move its record (64 bytes or more).
fn long(word: &str) -> String {
    format!(
        "{word} {}\n",
        "and some more words to pass sixty four bytes".repeat(2)
    )
}

#[cfg(unix)]
fn later(path: &Path, secs: u64) {
    let file = fs::File::options().write(true).open(path).unwrap();
    let at = fs::metadata(path).unwrap().modified().unwrap() + Duration::from_secs(secs);
    file.set_modified(at).unwrap();
}

fn today() -> String {
    crate::now()
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
        .to_string()
}

#[test]
fn a_missing_vault_changes_no_record() {
    let f = Fixture::new();
    f.put("a.md", "kept\n");
    let vault = f.vault();
    let mut idx = f.index();
    idx.reindex(&vault, crate::now()).unwrap();
    let away = f.vault.path().with_extension("away");
    fs::rename(f.vault.path(), &away).unwrap();
    assert!(idx.reindex(&vault, crate::now()).is_err());
    fs::rename(&away, f.vault.path()).unwrap();
    let c = f.store();
    let row: (i64, i64) = c
        .query_row("SELECT here, missed FROM notes", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(row, (1, 0));
}

#[test]
fn a_second_vault_leaves_the_first_ones_records() {
    let f = Fixture::new();
    f.put("a.md", "first vault\n");
    pass(&f);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("b.md"), "second vault\n").unwrap();
    let mut idx = f.index();
    for _ in 0..2 {
        idx.reindex(&Vault::open(other.path()).unwrap(), crate::now())
            .unwrap();
    }
    let c = f.store();
    assert_eq!(one::<i64>(&c, "SELECT count(*) FROM vaults", []), 2);
    let a: (i64, i64) = c
        .query_row(
            "SELECT here, missed FROM notes WHERE path = 'a.md'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        a,
        (1, 0),
        "a record of another vault is never marked missing"
    );
    assert_eq!(
        one::<i64>(&c, "SELECT count(*) FROM notes WHERE path = 'b.md'", []),
        1
    );
}

#[test]
fn switching_vaults_empties_the_index_not_the_store() {
    let f = Fixture::new();
    f.put("a.md", "first vault\n");
    pass(&f);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("b.md"), "second vault\n").unwrap();
    let mut idx = f.index();
    idx.reindex(&Vault::open(other.path()).unwrap(), crate::now())
        .unwrap();
    assert_eq!(idx.note_count().unwrap(), 1);
    assert_eq!(f.fts("first"), Vec::<String>::new());
    assert!(f.record_of("a.md").is_some());
}

/// A note moved over another takes its place: the other's record is missed in the same pass, so
/// the move never meets a path still held.
#[test]
fn a_note_moved_over_another_takes_its_place() {
    let f = Fixture::new();
    f.put("a.md", &long("alpha"));
    f.put("b.md", &long("beta"));
    pass(&f);
    let (a, b) = (f.record_of("a.md").unwrap(), f.record_of("b.md").unwrap());
    let root = f.vault.path();
    fs::rename(root.join("a.md"), root.join("b.md")).unwrap();
    let r = pass(&f);
    assert_eq!((r.moved, r.removed), (1, 1));
    assert_eq!(f.record_of("b.md"), Some(a));
    assert_eq!(f.fts("alpha"), ["b.md"]);
    pass(&f);
    assert_eq!(whats(&f, &b), ["new", "gone"]);
}

/// A new file that carries the id of a record in another vault is a record of its own, under a
/// new id: no two records share one.
#[test]
fn a_new_file_with_another_vaults_id_gets_its_own() {
    let f = Fixture::new();
    let id = "0193b000-0000-7000-8000-0000000000bb";
    f.put("a.md", &format!("---\nid: {id}\n---\nfirst vault\n"));
    pass(&f);
    let other = tempfile::tempdir().unwrap();
    fs::write(
        other.path().join("b.md"),
        format!("---\nid: {id}\n---\nsecond vault\n"),
    )
    .unwrap();
    let mut idx = f.index();
    idx.reindex(&Vault::open(other.path()).unwrap(), crate::now())
        .unwrap();
    let ids: Vec<String> = {
        let c = f.store();
        let mut st = c.prepare("SELECT id FROM notes ORDER BY path").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], id);
    assert_ne!(ids[1], id);
}

#[test]
fn index_rows_with_no_record_are_dropped() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let old = f.record_of("a.md").unwrap();
    let c = f.store();
    c.execute("DELETE FROM history", []).unwrap();
    c.execute("DELETE FROM notes", []).unwrap();
    pass(&f);
    let held: Vec<String> = {
        let c = f.sql();
        let mut st = c.prepare("SELECT note FROM notes").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(held.len(), 1);
    assert_ne!(held[0], old, "the row of a record that is not there went");
}

/// Runs a pass in a child that `abort` (an environment variable and its value) stops.
pub(crate) fn cut(f: &Fixture, abort: (&str, &str)) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["reindex_child", "--exact", "--ignored", "--nocapture"])
        .env("BRAIN_TEST_VAULT", f.vault.path())
        .env("BRAIN_TEST_DATA", f.data.path())
        .env(abort.0, abort.1)
        .status()
        .unwrap();
    assert!(!status.success(), "the child was meant to abort");
}

/// Runs a pass that stops right after its store commit, in a child.
fn cut_after_the_store(f: &Fixture) {
    cut(f, ("BRAIN_TEST_ABORT_AT", "store-committed"));
}

/// Writes `text` over `path` and gives the file back the modified time it had.
fn rewrite_keeping_the_time(f: &Fixture, path: &str, text: &str) {
    let full = f.vault.path().join(path);
    let at = fs::metadata(&full).unwrap().modified().unwrap();
    f.put(path, text);
    fs::File::options()
        .write(true)
        .open(&full)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// A pass cut after the store took an edit and before the index did: the next pass reads the note
/// again, though the store already holds the file's new size and its unchanged time.
#[test]
fn a_cut_inside_the_index_write_is_mended_by_the_next_pass() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    rewrite_keeping_the_time(&f, "a.md", "omega, a longer note\n");
    cut(&f, ("BRAIN_TEST_ABORT_AFTER_NOTES", "1"));
    assert_eq!(f.fts("omega"), Vec::<String>::new(), "the index was cut");
    pass(&f);
    assert_eq!(f.fts("omega"), ["a.md"]);
}

/// A note made private is gone to everything shared, so its traces are purged: also when the pass
/// that read it was cut before the index took the change.
#[test]
fn a_note_made_private_is_gone_even_across_a_cut() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    f.put("b.md", "b note\n");
    pass(&f);
    f.share_all();
    let (a, b) = (f.record_of("a.md").unwrap(), f.record_of("b.md").unwrap());
    let private = "---\nvisibility: private\n---\n";
    f.put("a.md", &format!("{private}a note\n"));
    let a: uuid::Uuid = a.parse().unwrap();
    assert_eq!(pass(&f).gone, [a]);
    Store::open(f.data.path())
        .unwrap()
        .mark_purged(&[a])
        .unwrap();
    f.put("b.md", &format!("{private}b note\n"));
    cut(&f, ("BRAIN_TEST_ABORT_AFTER_NOTES", "1"));
    assert_eq!(pass(&f).gone, [b.parse::<uuid::Uuid>().unwrap()]);
}

/// A purge a note is owed, for going private, leaving search or going, is asked for at every
/// pass until it is done: a crash before the daemon purges loses nothing.
#[test]
fn a_purge_owed_is_asked_for_until_it_is_done() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    f.put("b.md", "b note\n");
    pass(&f);
    f.share_all();
    let id = |p: &str| f.record_of(p).unwrap().parse::<uuid::Uuid>().unwrap();
    let (a, b) = (id("a.md"), id("b.md"));
    f.put("a.md", "---\nvisibility: private\n---\na note\n");
    f.put("b.md", &"x".repeat(brain_note::MAX_NOTE_BYTES as usize + 1));
    let mut owed = vec![a, b];
    owed.sort();
    assert_eq!(
        pass(&f).gone,
        owed,
        "owed, and the daemon is killed before it purges"
    );
    let since = |id: uuid::Uuid| -> String {
        one(
            &f.store(),
            "SELECT purge_owed_at FROM notes WHERE id = ?1",
            [id.to_string()],
        )
    };
    let first = since(b);
    assert_eq!(pass(&f).gone, owed, "so the next pass asks again");
    fs::remove_file(f.vault.path().join("b.md")).unwrap();
    pass(&f);
    pass(&f);
    assert_eq!(since(b), first, "gone since, owed since it first was");
    Store::open(f.data.path())
        .unwrap()
        .mark_purged(&[a])
        .unwrap();
    assert_eq!(pass(&f).gone, [b]);
}

/// A note that goes and comes back before its purge runs is still found, shared as it was, after
/// the purge: the purge takes its old traces, never the note.
#[test]
fn a_note_back_before_its_purge_is_found_after_it() {
    let f = Fixture::new();
    f.put("a.md", "walrus note\n");
    pass(&f);
    let id: uuid::Uuid = f.record_of("a.md").unwrap().parse().unwrap();
    let file = f.vault.path().join("a.md");
    fs::remove_file(&file).unwrap();
    pass(&f);
    assert_eq!(pass(&f).gone, [id], "gone, and owed a purge");
    f.put("a.md", "walrus note\n");
    assert_eq!(pass(&f).gone, [id], "back, and still owed");
    assert_eq!(f.fts("walrus"), ["a.md"], "found while the purge is owed");
    Store::open(f.data.path())
        .unwrap()
        .mark_purged(&[id])
        .unwrap();
    assert_eq!(pass(&f).gone, Vec::<uuid::Uuid>::new());
    assert_eq!(f.record_of("a.md"), Some(id.to_string()));
    assert_eq!(f.fts("walrus"), ["a.md"]);
    let disclosure: String = f
        .sql()
        .query_row(
            "SELECT disclosure FROM notes WHERE path = 'a.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(disclosure, "shared");
}

/// Only a note that leaves sharing owes a purge: an edited note that stays shared does not, nor
/// does a private note that is edited or leaves search.
#[test]
fn only_a_note_that_leaves_sharing_owes_a_purge() {
    let f = Fixture::new();
    let private = "---\nvisibility: private\n---\n";
    f.put("shared.md", "a note\n");
    f.put("private.md", &format!("{private}a note\n"));
    f.put("large.md", &format!("{private}a note\n"));
    pass(&f);
    f.share_all();
    f.put("shared.md", "a note, edited\n");
    f.put("private.md", &format!("{private}a note, edited\n"));
    let large = "x".repeat(brain_note::MAX_NOTE_BYTES as usize);
    f.put("large.md", &format!("{private}{large}"));
    assert_eq!(pass(&f).gone, Vec::<uuid::Uuid>::new());
}

/// An edit that leaves the file's modified time as it was is read all the same: its size changed.
#[test]
fn an_edit_that_keeps_the_modified_time_is_read() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    rewrite_keeping_the_time(&f, "a.md", "omega, a longer note\n");
    pass(&f);
    assert_eq!(f.fts("omega"), ["a.md"]);
}

#[test]
fn a_cut_between_the_two_files_is_mended_by_the_next_pass() {
    let f = Fixture::new();
    f.put("a.md", &long("alpha"));
    // Created on different clock ticks, so NTFS tunneling would trade their creation times.
    std::thread::sleep(std::time::Duration::from_millis(50));
    f.put("b.md", &long("beta"));
    pass(&f);
    let (a, b) = (f.record_of("a.md").unwrap(), f.record_of("b.md").unwrap());
    let root = f.vault.path();
    fs::rename(root.join("a.md"), root.join("t.md")).unwrap();
    fs::rename(root.join("b.md"), root.join("a.md")).unwrap();
    fs::rename(root.join("t.md"), root.join("b.md")).unwrap();
    cut_after_the_store(&f);
    assert_eq!(
        f.record_of("b.md").as_ref(),
        Some(&a),
        "the store moved first"
    );
    pass(&f);
    assert_eq!(f.record_of("b.md"), Some(a));
    assert_eq!(f.record_of("a.md"), Some(b));
    assert_eq!(f.fts("alpha"), ["b.md"]);
    assert_eq!(f.fts("beta"), ["a.md"]);

    // A file put back unchanged after one missed pass, its index row already gone, is read again.
    let away = f.data.path().join("c.md");
    f.put("c.md", "gamma\n");
    pass(&f);
    fs::rename(root.join("c.md"), &away).unwrap();
    pass(&f);
    assert_eq!(f.fts("gamma"), Vec::<String>::new());
    fs::rename(&away, root.join("c.md")).unwrap();
    pass(&f);
    assert_eq!(f.fts("gamma"), ["c.md"]);
    assert!(f.record_of("c.md").is_some(), "no longer missed");
    pass(&f);
    assert_eq!(f.fts("gamma"), ["c.md"], "and so kept by the next pass");
}

#[cfg(unix)]
#[test]
fn an_unreadable_note_keeps_its_record_and_is_not_gone() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let path = f.vault.path().join("a.md");
    later(&path, 60);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&path).is_ok() {
        println!("skipped: run as root, so no file is unreadable");
        return;
    }
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    f.pass(&mut idx);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        r.skipped
            .iter()
            .any(|(p, why)| p == "a.md" && matches!(why, brain_note::Skip::Unreadable(_)))
    );
    let id = f.record_of("a.md").expect("here and not missed");
    assert_eq!(whats(&f, &id), ["new"]);
}

#[test]
fn a_note_that_becomes_too_large_keeps_its_record_but_leaves_search() {
    let f = Fixture::new();
    f.put("a.md", "small note\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    f.put("a.md", &"x".repeat(brain_note::MAX_NOTE_BYTES as usize + 1));
    pass(&f);
    pass(&f);
    assert_eq!(f.record_of("a.md"), Some(id));
    assert_eq!(f.index().note_count().unwrap(), 0);
}

#[test]
fn a_note_missed_once_that_returns_too_large_keeps_its_record() {
    let f = Fixture::new();
    f.put("a.md", "small note\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    let path = f.vault.path().join("a.md");
    fs::rename(&path, f.vault.path().join("a.away")).unwrap();
    pass(&f);
    f.put("a.md", &"x".repeat(brain_note::MAX_NOTE_BYTES as usize + 1));
    pass(&f);
    f.put("a.md", "small note\n");
    pass(&f);
    assert_eq!(f.record_of("a.md"), Some(id.clone()));
    assert_eq!(whats(&f, &id), ["new"]);
}

#[test]
fn a_note_withheld_for_a_secret_keeps_its_record_and_loses_its_words() {
    let f = Fixture::new();
    let rel = "working-memory/proj/a.md";
    f.put(rel, "a clean memory\n");
    pass(&f);
    let id = f.record_of(rel).unwrap();
    f.store()
        .execute(
            "INSERT INTO confirmed_words(note, title, body) VALUES (?1, 'a', 'a clean memory')",
            [&id],
        )
        .unwrap();
    f.put(rel, &format!("PASSWORD={}\n", "q7".repeat(6)));
    pass(&f);
    pass(&f);
    assert_eq!(f.record_of(rel), Some(id));
    assert_eq!(f.index().note_count().unwrap(), 0);
    assert_eq!(
        one::<i64>(&f.store(), "SELECT count(*) FROM confirmed_words", []),
        0
    );
}

#[cfg(unix)]
#[test]
fn an_unchanged_note_is_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let path = f.vault.path().join("a.md");
    // Unreadable now, but its size and time are as the record has them: a pass never opens it.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let r = pass(&f);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!(f.index().note_count().unwrap(), 1);
}

#[test]
fn a_new_note_gets_a_record() {
    let f = Fixture::new();
    f.put("2026-11-02 call.md", "---\ndate: 2026-11-01\n---\ntext\n");
    let r = pass(&f);
    assert_eq!(r.added, 1);
    let id = f.record_of("2026-11-02 call.md").unwrap();
    let row: (String, i64, String, String) = f
        .store()
        .query_row(
            "SELECT first_seen, here, said, said_from FROM notes WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            today(),
            1,
            "2026-11-01 2026-11-02".into(),
            "date name".into()
        )
    );
    assert_eq!(whats(&f, &id), ["new"]);
    assert_eq!(f.uuid_of("2026-11-02 call.md"), Some(id));
}

#[test]
fn a_swap_of_two_notes_through_the_pass() {
    let f = Fixture::new();
    f.put("a.md", &long("alpha"));
    // Created on different clock ticks, so NTFS tunneling would trade their creation times.
    std::thread::sleep(std::time::Duration::from_millis(50));
    f.put("b.md", &long("beta"));
    pass(&f);
    let (a, b) = (f.record_of("a.md").unwrap(), f.record_of("b.md").unwrap());
    let root = f.vault.path();
    fs::rename(root.join("a.md"), root.join("t.md")).unwrap();
    fs::rename(root.join("b.md"), root.join("a.md")).unwrap();
    fs::rename(root.join("t.md"), root.join("b.md")).unwrap();
    let r = pass(&f);
    assert_eq!(r.moved, 2);
    assert_eq!(f.record_of("b.md"), Some(a.clone()));
    assert_eq!(f.record_of("a.md"), Some(b));
    assert_eq!(
        history(&f, &a),
        [
            ("new".into(), None, Some("a.md".into())),
            ("moved".into(), Some("a.md".into()), Some("b.md".into()))
        ]
    );
    assert_eq!(f.fts("alpha"), ["b.md"]);
    assert_eq!(f.fts("beta"), ["a.md"]);
}

#[test]
fn a_rotated_note_through_the_pass() {
    let f = Fixture::new();
    f.put("today.md", &long("alpha"));
    pass(&f);
    let id = f.record_of("today.md").unwrap();
    let root = f.vault.path();
    fs::rename(root.join("today.md"), root.join("2026-12-01.md")).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(root.join("2026-12-01.md"))
        .unwrap()
        .write_all(b"an evening line\n")
        .unwrap();
    f.put("today.md", &long("beta"));
    pass(&f);
    assert_eq!(f.record_of("2026-12-01.md"), Some(id.clone()));
    assert_ne!(f.record_of("today.md"), Some(id.clone()));
    assert!(whats(&f, &id).contains(&"moved".to_string()));
    assert_eq!(f.fts("alpha"), ["2026-12-01.md"]);
    assert_eq!(f.fts("beta"), ["today.md"]);
}

#[test]
fn a_pure_rename_is_moved_not_changed() {
    let f = Fixture::new();
    f.put("headed.md", &format!("# Watering\n\n{}", long("alpha")));
    f.put("plain.md", &long("beta"));
    pass(&f);
    let (h, p) = (
        f.record_of("headed.md").unwrap(),
        f.record_of("plain.md").unwrap(),
    );
    let root = f.vault.path();
    fs::rename(root.join("headed.md"), root.join("headed2.md")).unwrap();
    fs::rename(root.join("plain.md"), root.join("plain2.md")).unwrap();
    pass(&f);
    for id in [&h, &p] {
        assert_eq!(whats(&f, id), ["new", "moved"]);
        let changed: Option<String> =
            one(&f.store(), "SELECT changed FROM notes WHERE id = ?1", [id]);
        assert_eq!(changed, None);
    }
}

#[test]
fn an_edited_note_keeps_its_record() {
    let f = Fixture::new();
    f.put("a.md", "first words\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    f.put("a.md", "other words, longer now\n");
    let r = pass(&f);
    assert_eq!(r.changed, 1);
    assert_eq!(f.record_of("a.md"), Some(id.clone()));
    assert_eq!(whats(&f, &id), ["new", "changed"]);
    let (changed, size): (String, i64) = f
        .store()
        .query_row(
            "SELECT changed, size FROM notes WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((changed, size), (today(), 24));
    assert_eq!(f.fts("longer"), ["a.md"]);
}

#[test]
fn an_id_an_older_brain_wrote_is_recorded_on_return() {
    let f = Fixture::new();
    f.put("a.md", &long("alpha"));
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    let written = "0193b000-0000-7000-8000-000000000001";
    f.put(
        "a.md",
        &format!("---\nid: {written}\n---\n{}", long("alpha")),
    );
    pass(&f);
    let held: String = one(&f.store(), "SELECT note FROM ids WHERE id = ?1", [written]);
    assert_eq!(held, id);
    // The file moves and changes: its id finds the record.
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    f.put("b/a.md", &format!("---\nid: {written}\n---\nrewritten\n"));
    pass(&f);
    assert_eq!(f.record_of("b/a.md"), Some(id));
}

#[test]
fn a_pass_keeps_what_a_command_set_while_the_line_is_unchanged() {
    let f = Fixture::new();
    let note = |owner: &str, body: &str| match owner {
        "" => format!("{body}\n"),
        o => format!("---\nowner: {o}\nstatus: open\n---\n{body}\n"),
    };
    let owner = |id: &str| -> (Option<String>, Option<String>) {
        f.store()
            .query_row(
                "SELECT owner, line_owner FROM notes WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    let command = |id: &str, to: &str| {
        f.store()
            .execute("UPDATE notes SET owner = ?1 WHERE id = ?2", [to, id])
            .unwrap();
    };
    f.put("a.md", &note("sam", "body"));
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    assert_eq!(owner(&id), (Some("sam".into()), Some("sam".into())));
    let status: (String, String) = f
        .store()
        .query_row(
            "SELECT status, status_at FROM notes WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, ("open".into(), today()));

    // A body edit keeps what a command set.
    command(&id, "alex");
    f.put("a.md", &note("sam", "body edited"));
    pass(&f);
    assert_eq!(owner(&id), (Some("alex".into()), Some("sam".into())));

    // A changed line wins, and is history told by the pass.
    f.put("a.md", &note("kim", "body edited"));
    pass(&f);
    assert_eq!(owner(&id), (Some("kim".into()), Some("kim".into())));
    assert_eq!(whats(&f, &id).last().map(String::as_str), Some("told"));
    let who: String = one(
        &f.store(),
        "SELECT who FROM history WHERE note = ?1 AND what = 'told'",
        [&id],
    );
    assert_eq!(who, "pass");

    // A removed line clears the record while it holds that line's value.
    f.put("a.md", &note("", "body edited"));
    pass(&f);
    assert_eq!(owner(&id), (None, None));

    // A command's later value survives the line's removal.
    f.put("a.md", &note("kim", "body edited"));
    pass(&f);
    command(&id, "alex");
    f.put("a.md", &note("", "body edited again"));
    pass(&f);
    assert_eq!(owner(&id), (Some("alex".into()), None));
}

#[test]
fn a_renamed_note_with_no_id_keeps_its_record_history_and_vector() {
    let f = Fixture::new();
    f.put("a.md", &format!("# Watering\n\n{}", "w".repeat(200)));
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.embed_pending(&brain_index::HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let id = f.record_of("a.md").unwrap();
    let vectors = |f: &Fixture| one::<i64>(&f.sql(), "SELECT count(*) FROM vectors", []);
    let before = vectors(&f);
    fs::rename(f.vault.path().join("a.md"), f.vault.path().join("b.md")).unwrap();
    let r = f.pass(&mut idx);
    assert_eq!(r.moved, 1);
    assert_eq!(f.record_of("b.md"), Some(id.clone()));
    assert_eq!(
        history(&f, &id),
        [
            ("new".into(), None, Some("a.md".into())),
            ("moved".into(), Some("a.md".into()), Some("b.md".into()))
        ]
    );
    assert_eq!(vectors(&f), before);
    let embedded: i64 = one(
        &f.sql(),
        "SELECT embedded FROM notes WHERE path = 'b.md'",
        [],
    );
    assert_eq!(embedded, 1);
}

#[test]
fn a_note_titled_by_its_file_name_is_embedded_again_after_a_rename() {
    let f = Fixture::new();
    f.put("a.md", &"w".repeat(200));
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.embed_pending(&brain_index::HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let id = f.record_of("a.md").unwrap();
    fs::rename(f.vault.path().join("a.md"), f.vault.path().join("b.md")).unwrap();
    f.pass(&mut idx);
    let embedded: i64 = one(
        &f.sql(),
        "SELECT embedded FROM notes WHERE path = 'b.md'",
        [],
    );
    assert_eq!(embedded, 0, "the model saw the old title");
    assert_eq!(whats(&f, &id), ["new", "moved"]);
}

#[test]
fn a_note_is_gone_after_two_passes() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO confirmed_words(note, title, body) VALUES (?1, 'a', 'a note')",
            [&id],
        )
        .unwrap();
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    let r = pass(&f);
    assert_eq!(r.removed, 1);
    assert!(r.gone.is_empty());
    let state = |f: &Fixture| -> (i64, i64, Option<String>) {
        f.store()
            .query_row(
                "SELECT here, missed, gone_at FROM notes WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    };
    assert_eq!(state(&f), (1, 1, None));
    assert_eq!(
        f.index().note_count().unwrap(),
        0,
        "search stops showing it at once"
    );
    let r = pass(&f);
    let (here, missed, gone_at) = state(&f);
    assert_eq!((here, missed, gone_at.is_some()), (0, 0, true));
    assert_eq!(r.gone, [id.parse::<uuid::Uuid>().unwrap()]);
    assert_eq!(whats(&f, &id), ["new", "gone"]);
    assert_eq!(
        one::<i64>(&f.store(), "SELECT count(*) FROM confirmed_words", []),
        0
    );
    f.put("a.md", "a note\n");
    pass(&f);
    assert_eq!(
        f.record_of("a.md"),
        Some(id.clone()),
        "put back, it returns"
    );
    assert_eq!(whats(&f, &id), ["new", "gone", "returned"]);
}

/// The ids a record keeps are only those no record holds: a file's own record id is not one, nor
/// is the id of the note a copy was made from.
#[test]
fn a_record_keeps_no_id_a_record_holds() {
    let f = Fixture::new();
    let id = "0193b000-0000-7000-8000-0000000000aa";
    f.put("a.md", &format!("---\nid: {id}\n---\nfirst\n"));
    pass(&f);
    f.put("a.md", &format!("---\nid: {id}\n---\nfirst, edited\n"));
    f.put("b.md", &format!("---\nid: {id}\n---\na copy\n"));
    pass(&f);
    f.put("b.md", &format!("---\nid: {id}\n---\na copy, edited\n"));
    pass(&f);
    assert_eq!(f.record_of("a.md").as_deref(), Some(id));
    assert_eq!(one::<i64>(&f.store(), "SELECT count(*) FROM ids", []), 0);
}

#[test]
fn a_new_file_at_the_path_of_a_missed_note_is_new() {
    let f = Fixture::new();
    f.put("a.md", "first file\n");
    pass(&f);
    let old = f.record_of("a.md").unwrap();
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    pass(&f);
    f.put("a.md", "another file entirely\n");
    pass(&f);
    let new = f.record_of("a.md").unwrap();
    assert_ne!(new, old);
    pass(&f);
    let here: i64 = one(&f.store(), "SELECT here FROM notes WHERE id = ?1", [&old]);
    assert_eq!(here, 0);
}

#[test]
fn a_deleted_index_is_rebuilt_with_every_record_kept() {
    let f = Fixture::new();
    let words = ["alpha", "beta", "gamma", "delta", "epsilon"];
    for w in words {
        f.put(&format!("{w}.md"), &format!("{w}\n"));
    }
    pass(&f);
    let ids: Vec<_> = words
        .iter()
        .map(|w| f.record_of(&format!("{w}.md")))
        .collect();
    let rows = |f: &Fixture| one::<i64>(&f.store(), "SELECT count(*) FROM history", []);
    let before = rows(&f);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", f.db().display()));
    }
    let mut building = Index::building(f.data.path()).unwrap();
    f.pass(&mut building);
    drop(building);
    let built = f.data.path().join(format!("{}.building", files::INDEX));
    fs::rename(built, f.db()).unwrap();
    let idx = Index::open(f.data.path()).unwrap();
    assert_eq!(idx.note_count().unwrap(), 5);
    let after: Vec<_> = words
        .iter()
        .map(|w| f.record_of(&format!("{w}.md")))
        .collect();
    assert_eq!(after, ids);
    assert_eq!(rows(&f), before);
    for w in words {
        assert_eq!(f.fts(w), [format!("{w}.md")]);
    }
}

#[test]
fn gone_ids_survive_a_cut_before_the_purge() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let id: uuid::Uuid = f.record_of("a.md").unwrap().parse().unwrap();
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    pass(&f);
    assert_eq!(pass(&f).gone, [id]);
    assert_eq!(pass(&f).gone, [id], "not purged yet, so asked for again");
    Store::open(f.data.path())
        .unwrap()
        .mark_purged(&[id])
        .unwrap();
    assert!(pass(&f).gone.is_empty());
}

#[test]
fn a_file_id_round_trips_through_the_store() {
    let f = Fixture::new();
    drop(f.index());
    let c = f.store();
    let round = |file: Option<FileId>| -> Option<FileId> {
        let (volume, id, birth) = store::file_columns(file);
        c.query_row(
            "SELECT ?1, ?2, ?3",
            rusqlite::params![volume, id, birth],
            |r| Ok(store::file_from_columns(r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    };
    let most = FileId {
        volume: u64::MAX,
        file: u128::MAX,
        birth_ns: 1_764_000_000_123_456_789,
    };
    assert_eq!(round(Some(most)), Some(most));
    let early = FileId {
        volume: 1,
        file: 2,
        birth_ns: -5,
    };
    assert_eq!(round(Some(early)), Some(early));
    let beyond = FileId {
        birth_ns: i128::from(i64::MAX) + 1,
        ..most
    };
    assert_eq!(store::file_columns(Some(beyond)), (None, None, None));
    assert_eq!(round(None), None);
}

#[test]
fn history_holds_no_body_text() {
    let f = Fixture::new();
    f.put("a.md", &long("zanzibar"));
    pass(&f);
    fs::rename(f.vault.path().join("a.md"), f.vault.path().join("b.md")).unwrap();
    pass(&f);
    f.put("b.md", &long("zanzibar quokka"));
    pass(&f);
    let c = f.store();
    let mut st = c.prepare("SELECT * FROM history").unwrap();
    let n = st.column_count();
    let rows: Vec<Vec<Value>> = st
        .query_map([], |r| (0..n).map(|i| r.get(i)).collect())
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(rows.len() >= 3);
    for row in rows {
        for v in row {
            if let Value::Text(t) = v {
                assert!(!t.contains("zanzibar") && !t.contains("quokka"), "{t}");
            }
        }
    }
}

#[test]
fn a_pass_writes_nothing_once_the_mark_is_there() {
    let f = Fixture::new();
    f.put("a.md", "a note with no id\n");
    f.put("b/c.md", "---\ntitle: c\n---\nanother\n");
    let snapshot = |f: &Fixture| {
        let mut out = Vec::new();
        for rel in ["a.md", "b/c.md"] {
            out.push(fs::read(f.vault.path().join(rel)).unwrap());
        }
        out.push(
            fs::read_dir(f.vault.path())
                .unwrap()
                .count()
                .to_le_bytes()
                .to_vec(),
        );
        out
    };
    pass(&f);
    let before = snapshot(&f);
    pass(&f);
    pass(&f);
    assert_eq!(snapshot(&f), before);
}

#[test]
fn a_grant_and_what_is_kept_with_it_are_one_commit() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    let id = store.vault_id(&f.vault().root).unwrap().unwrap();
    let shared = || -> Option<String> { one(&f.store(), "SELECT shared_folder FROM vaults", []) };
    // What is kept cannot be written: the grant goes with it.
    f.store()
        .execute_batch(
            "CREATE TRIGGER stop BEFORE INSERT ON meta WHEN NEW.key = 'kept'
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
    let offs = store.share_offs().unwrap();
    assert!(
        store
            .grant_share(&id, "work", offs, &[("kept", "yes")])
            .is_err()
    );
    assert_eq!(shared(), None);
    f.store().execute_batch("DROP TRIGGER stop").unwrap();
    assert!(
        store
            .grant_share(&id, "work", offs, &[("kept", "yes")])
            .unwrap()
    );
    assert_eq!(shared().as_deref(), Some("work"));
    assert_eq!(store.meta("kept").unwrap().as_deref(), Some("yes"));
}

#[test]
fn clear_share_clears_every_vault_and_refuses_a_yes_asked_before() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let other = tempfile::tempdir().unwrap();
    f.index()
        .reindex(&Vault::open(other.path()).unwrap(), crate::now())
        .unwrap();
    let store = Store::open(f.data.path()).unwrap();
    let id = store.vault_id(&f.vault().root).unwrap().unwrap();
    let rows = || {
        let c = f.store();
        let mut st = c
            .prepare("SELECT id, shared_folder FROM vaults ORDER BY id = ?1 DESC")
            .unwrap();
        st.query_map([&id], |r| r.get::<_, Option<String>>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
    };
    let other_id: String = one(&f.store(), "SELECT id FROM vaults WHERE id != ?1", [&id]);
    let before = store.share_offs().unwrap();
    assert!(store.grant_share(&id, "work", before, &[]).unwrap());
    assert!(store.grant_share(&other_id, "", before, &[]).unwrap());
    assert_eq!(rows(), [Some("work".to_string()), Some(String::new())]);
    assert!(
        store
            .grant_share("no such vault", "work", before, &[])
            .is_err()
    );
    store.clear_share().unwrap();
    assert_eq!(rows(), [None, None]);
    assert!(!store.grant_share(&id, "work", before, &[]).unwrap());
    assert_eq!(rows(), [None, None]);
    let after = store.share_offs().unwrap();
    assert!(store.grant_share(&id, "work", after, &[]).unwrap());
    assert_eq!(rows(), [Some("work".to_string()), None]);
}

#[test]
fn a_vault_is_found_by_its_path_or_its_mark() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let root = f.vault().root;
    let store = Store::open(f.data.path()).unwrap();
    let id: String = one(&f.store(), "SELECT id FROM vaults", []);
    assert_eq!(store.vault_id(&root).unwrap().as_deref(), Some(&*id));
    let copy = tempfile::tempdir().unwrap();
    assert_eq!(store.vault_id(copy.path()).unwrap(), None);
    // A copy carries the mark and is not the vault while the vault is where it was.
    fs::copy(root.join(".brain"), copy.path().join(".brain")).unwrap();
    assert_eq!(store.vault_id(copy.path()).unwrap(), None);
    let away = root.with_extension("away");
    fs::rename(&root, &away).unwrap();
    assert_eq!(store.vault_id(copy.path()).unwrap().as_deref(), Some(&*id));
    fs::rename(&away, &root).unwrap();
    // A mark naming no record is no answer.
    fs::write(
        copy.path().join(".brain"),
        "id = \"0193b000-0000-7000-8000-0000000000ff\"\nmade = false\n",
    )
    .unwrap();
    assert_eq!(store.vault_id(copy.path()).unwrap(), None);
    // A root the vault was bound to before answers too.
    assert_eq!(store.vault_paths(&id).unwrap(), [root.to_string_lossy()]);
    let was = std::path::Path::new("/old/notes");
    let identity = store.vault_identity(&id).unwrap();
    for to in [was, &root] {
        store
            .follow_to(&id, to, identity.as_deref().unwrap_or_default())
            .unwrap();
    }
    assert_eq!(store.vault_id(was).unwrap().as_deref(), Some(&*id));
    assert_eq!(
        store.vault_paths(&id).unwrap(),
        [root.to_string_lossy().into_owned(), "/old/notes".into()]
    );
}

#[test]
fn an_attached_store_from_before_its_migrations_waits_for_the_update() {
    let f = Fixture::new();
    drop(f.index());
    f.store()
        .execute(
            "UPDATE meta SET value = '0' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    let err = Index::open(f.data.path()).err().unwrap();
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
}

/// A gone note whose path was hashed when its traces were purged, put back where it was, returns
/// to its record: the path is written out again, and the note did not move.
#[test]
fn a_hashed_record_returns_by_its_bytes() {
    let f = Fixture::new();
    f.put("a.md", &long("alpha"));
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    let file = f.vault.path().join("a.md");
    let text = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    pass(&f);
    pass(&f);
    f.store()
        .execute(
            "UPDATE notes SET path = ?1, path_hashed = 1 WHERE id = ?2",
            [brain_index::identity::hashed_path("a.md"), id.clone()],
        )
        .unwrap();
    fs::write(&file, text).unwrap();
    let r = pass(&f);
    assert_eq!((r.added, r.moved), (0, 0));
    assert_eq!(f.record_of("a.md"), Some(id.clone()));
    let hashed: i64 = one(
        &f.store(),
        "SELECT path_hashed FROM notes WHERE id = ?1",
        [&id],
    );
    assert_eq!(hashed, 0);
    assert_eq!(whats(&f, &id), ["new", "gone", "returned"]);
}

/// A status line that changes dates the status: the day the pass read it.
#[test]
fn a_changed_status_line_dates_the_status() {
    let f = Fixture::new();
    f.put("a.md", "---\nstatus: open\n---\nbody\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    f.store()
        .execute(
            "UPDATE notes SET status_at = '2026-01-01' WHERE id = ?1",
            [&id],
        )
        .unwrap();
    f.put("a.md", "---\nstatus: done\n---\nbody\n");
    pass(&f);
    let status: (String, String) = f
        .store()
        .query_row(
            "SELECT status, status_at FROM notes WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, ("done".into(), today()));
}

#[test]
fn an_attached_store_from_a_newer_brain_is_refused() {
    let f = Fixture::new();
    drop(f.index());
    f.store()
        .execute(
            "UPDATE meta SET value = '99' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    let err = format!("{:#}", Index::open(f.data.path()).err().unwrap());
    assert!(
        err.contains("schema version 99") && err.contains(&format!("brain's {}", MIGRATIONS.len())),
        "{err}"
    );
}

#[test]
fn an_odd_data_folder_attaches_the_store_and_makes_no_file() {
    let top = tempfile::tempdir().unwrap();
    // A colon is no name on Windows.
    let data = top
        .path()
        .join(if cfg!(unix) { "a b#c%d:e" } else { "a b#c%d" });
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("a.md"), "a note\n").unwrap();
    crate::make(&data);
    let mut idx = Index::open(&data).unwrap();
    idx.reindex(&Vault::open(vault.path()).unwrap(), crate::now())
        .unwrap();
    drop(idx);
    let records: i64 = one(
        &Connection::open(data.join(files::STORE)).unwrap(),
        "SELECT count(*) FROM notes",
        [],
    );
    assert_eq!(records, 1);
    let mut names: Vec<String> = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    names.sort();
    assert_eq!(names, [files::INDEX, files::STORE]);
    assert_eq!(fs::read_dir(top.path()).unwrap().count(), 1);
}

#[test]
fn the_attached_store_syncs_fully() {
    let f = Fixture::new();
    drop(f.index());
    let conn = Connection::open(f.db()).unwrap();
    db::attach(&conn, &f.store_db(), "store", MIGRATIONS).unwrap();
    let sync: i64 = one(&conn, "PRAGMA store.synchronous", []);
    assert_eq!(sync, 2);
    let missing = f.data.path().join("none.db");
    let err = db::attach(&conn, &missing, "other", MIGRATIONS).unwrap_err();
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!missing.exists());
}

/// A data folder named in any shape its platform allows is attached: a path that starts with two
/// slashes, and on Windows the `\\?\` form `canonicalize` gives.
#[test]
fn the_store_attaches_from_a_folder_named_any_way() {
    let f = Fixture::new();
    drop(f.index());
    let conn = Connection::open(f.db()).unwrap();
    let mut shapes = vec![];
    #[cfg(unix)]
    shapes.push(PathBuf::from(format!("/{}", f.store_db().display())));
    #[cfg(windows)]
    shapes.push(fs::canonicalize(f.store_db()).unwrap());
    for (i, path) in shapes.iter().enumerate() {
        db::attach(&conn, path, &format!("s{i}"), MIGRATIONS)
            .unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
    }
}

// The daily copies, and a lost store restored from them.

fn day(n: i64) -> jiff::civil::Date {
    jiff::civil::date(2026, 11, 1)
        .checked_add(jiff::Span::new().days(n))
        .unwrap()
}

fn copy_names(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(f.data.path().join(files::COPIES))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The store gone, as a disk fault or a person's hand leaves it.
fn lose_store(f: &Fixture) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", f.store_db().display()));
    }
}

fn record_ids(f: &Fixture) -> Vec<String> {
    let c = f.store();
    let mut st = c.prepare("SELECT id FROM notes ORDER BY path").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The name of the copy numbered `number`, made on `day(n)`.
fn copy_name(number: u64, n: i64) -> String {
    format!("{number}.{}.db", day(n))
}

fn copy_on(f: &Fixture, n: i64) -> bool {
    store::copy_today(f.data.path(), day(n)).unwrap()
}

#[test]
fn the_newest_seven_copies_are_kept() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    for n in 0..10 {
        assert!(copy_on(&f, n), "day {n}");
        if n == 0 {
            // A copy a cut run left half made holds words with no number to age out by.
            let half = format!("{}.tmp.999", copy_name(2, 1));
            fs::write(f.data.path().join(files::COPIES).join(half), "x").unwrap();
        }
    }
    // Ten is past nine: the numbers are compared as numbers.
    let mut kept: Vec<String> = (4..=10).map(|k| copy_name(k, k as i64 - 1)).collect();
    kept.sort();
    assert_eq!(copy_names(&f), kept);
}

#[test]
fn one_copy_a_day() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    assert!(copy_on(&f, 0));
    assert!(!copy_on(&f, 0));
    assert_eq!(copy_names(&f), [copy_name(1, 0)]);
}

#[test]
fn a_data_folder_whose_name_looks_half_made_keeps_its_copies() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let data = f.data.path().join("old.tmp.1");
    fs::create_dir(&data).unwrap();
    fs::copy(f.store_db(), data.join(files::STORE)).unwrap();
    for n in 0..2 {
        store::copy_today(&data, day(n)).unwrap();
    }
    assert_eq!(fs::read_dir(data.join(files::COPIES)).unwrap().count(), 2);
}

#[test]
fn a_clock_set_wrong_deletes_no_copy() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    for n in 0..7 {
        assert!(copy_on(&f, n));
    }
    // Set to 2062, then back to the first day.
    assert!(copy_on(&f, 13_000));
    assert!(copy_on(&f, 0));
    let mut kept: Vec<String> = (3..=7).map(|k| copy_name(k, k as i64 - 1)).collect();
    kept.extend([copy_name(8, 13_000), copy_name(9, 0)]);
    kept.sort();
    assert_eq!(copy_names(&f), kept);
}

#[test]
fn restore_takes_the_highest_numbered_copy_that_reads() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    // Made while the clock ran ahead, so its date is the latest and its number is not.
    copy_on(&f, 400);
    f.put("b.md", "beta\n");
    f.pass(&mut idx);
    copy_on(&f, 0);
    let copied = record_ids(&f);
    f.put("c.md", "gamma\n");
    f.pass(&mut idx);
    copy_on(&f, 1);
    drop(idx);
    let dir = f.data.path().join(files::COPIES);
    fs::write(dir.join(copy_name(3, 1)), b"0123456789").unwrap();
    lose_store(&f);
    assert!(matches!(
        store::restore(f.data.path(), day(9)).unwrap(),
        store::Restored::FromCopy(d) if d == day(0)
    ));
    assert_eq!(record_ids(&f), copied);
}

#[test]
fn a_no_written_after_the_latest_copy_is_gone_with_a_restored_store() {
    use brain_index::people::{Name, Scope, Source, Verdict, may_record, note_decline};
    let f = Fixture::new();
    f.put("a.md", "alpha words\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    store::copy_today(f.data.path(), day(0)).unwrap();
    let ana = [Name::new("Ana Example").unwrap()];
    let open = || Store::open_current(f.data.path(), std::time::Duration::from_secs(1)).unwrap();
    note_decline(
        &open(),
        &ana,
        Scope::Record,
        Source::Meet,
        "room",
        crate::now(),
    )
    .unwrap();
    assert_eq!(may_record(&open(), &ana, Scope::Record), Verdict::Declined);
    drop(idx);
    lose_store(&f);
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(may_record(&open(), &ana, Scope::Record), Verdict::Allow);
}

#[test]
fn a_lost_store_is_restored_from_the_latest_copy() {
    let f = Fixture::new();
    f.put("a.md", "alpha words\n");
    f.put("b.md", "beta words\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let embedder = brain_index::HashEmbedder::new(8);
    idx.embed_pending(&embedder, 10, crate::today()).unwrap();
    f.store()
        .execute("UPDATE vaults SET shared_folder = 'notes/'", [])
        .unwrap();
    store::copy_today(f.data.path(), day(0)).unwrap();
    let copied = record_ids(&f);
    f.put("c.md", "gamma words\n");
    f.pass(&mut idx);
    idx.embed_pending(&embedder, 10, crate::today()).unwrap();
    drop(idx);
    lose_store(&f);
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(
        record_ids(&f),
        copied,
        "the copy's records, not the later one"
    );
    let shared: Option<String> = one(&f.store(), "SELECT shared_folder FROM vaults", []);
    assert_eq!(shared, None, "the shared folder is never restored");
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    for word in ["alpha", "beta", "gamma"] {
        assert_eq!(f.fts(word).len(), 1, "{word}");
    }
    assert_eq!(idx.stats().unwrap().pending, 0, "the vectors were kept");
}

/// A copy that opens and reads, but that SQLite's own check finds damaged.
#[test]
fn a_damaged_copy_is_passed_over() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    store::copy_today(f.data.path(), day(0)).unwrap();
    let copied = record_ids(&f);
    f.put("c.md", "gamma\n");
    f.pass(&mut idx);
    store::copy_today(f.data.path(), day(1)).unwrap();
    drop(idx);
    let newest = f.data.path().join(files::COPIES).join(copy_name(2, 1));
    // An index whose definition no longer matches its rows: every query still answers.
    Connection::open(&newest)
        .unwrap()
        .execute_batch(
            "CREATE TABLE z(a, b); INSERT INTO z VALUES (1, 2), (3, 4);
             CREATE INDEX zi ON z(a);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = 'CREATE INDEX zi ON z(b)' WHERE name = 'zi';",
        )
        .unwrap();
    lose_store(&f);
    assert!(matches!(
        store::restore(f.data.path(), day(9)).unwrap(),
        store::Restored::FromCopy(d) if d == day(0)
    ));
    assert_eq!(record_ids(&f), copied);
}

#[test]
fn with_no_copy_brain_says_it_starts_fresh() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    fs::write(f.data.path().join(files::MADE), "").unwrap();
    lose_store(&f);
    assert!(matches!(
        store::restore(f.data.path(), day(9)).unwrap(),
        store::Restored::Fresh
    ));
    assert!(!f.store_db().exists());
}

/// Removes `rel` and runs the two passes that make its record gone, then marks its purge done as
/// the daemon's `forget` does. The record's id.
fn gone(f: &Fixture, rel: &str) -> uuid::Uuid {
    let id: uuid::Uuid = f.record_of(rel).unwrap().parse().unwrap();
    fs::remove_file(f.vault.path().join(rel)).unwrap();
    pass(f);
    assert!(pass(f).gone.contains(&id));
    Store::open(f.data.path())
        .unwrap()
        .mark_purged(&[id])
        .unwrap();
    id
}

fn gone_at(f: &Fixture, id: uuid::Uuid) -> jiff::Timestamp {
    one::<String>(
        &f.store(),
        "SELECT gone_at FROM notes WHERE id = ?1",
        [id.to_string()],
    )
    .parse()
    .unwrap()
}

fn path_of(f: &Fixture, id: uuid::Uuid) -> String {
    one(
        &f.store(),
        "SELECT path FROM notes WHERE id = ?1",
        [id.to_string()],
    )
}

/// Every path history holds for `id`.
fn paths_in_history(f: &Fixture, id: uuid::Uuid) -> Vec<String> {
    history(f, &id.to_string())
        .into_iter()
        .flat_map(|(_, old, new)| [old, new])
        .flatten()
        .collect()
}

#[test]
fn lost_told_holds_for_seven_days() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nthe gate code\n",
    );
    f.put("b.md", "---\nowner: robin\n---\nthe spare key\n");
    f.put("c.md", "the kettle is fixed\n");
    f.put("d.md", "the kettle is broken\n");
    f.put("e.md", "the kettle is new\n");
    pass(&f);
    let [c, d, e] = ["c.md", "d.md", "e.md"].map(|p| f.record_of(p).unwrap());
    let s = f.store();
    s.execute(
        "INSERT INTO supersessions(from_note, to_note, kind, by, state, at)
         VALUES (?1, ?2, 'corrects', 'command', 'accepted', 'x'),
                (?3, ?2, 'corrects', 'proposal', 'refused', 'x'),
                (?3, ?2, 'copy_of', 'proposal', 'accepted', 'x')",
        [&c, &d, &e],
    )
    .unwrap();
    let ids = ["a.md", "b.md", "c.md", "e.md"].map(|p| gone(&f, p));
    let went = gone_at(&f, ids[0]);
    let at = |days: i64| went + jiff::SignedDuration::from_hours(24 * days);
    let lost = f.index().lost_told(at(6)).unwrap();
    let named: Vec<_> = lost
        .iter()
        .map(|l| (l.id, l.path.as_str(), l.what.clone()))
        .collect();
    assert_eq!(
        named,
        [
            (ids[0], "a.md", vec!["confirmed", "given a review date"]),
            (ids[1], "b.md", vec!["owned"]),
            (ids[2], "c.md", vec!["used to correct another note"]),
        ]
    );
    assert_eq!(lost[0].gone_at, went);
    let store = Store::open(f.data.path()).unwrap();
    assert_eq!(
        store.hash_gone_paths(&ids, at(6)).unwrap(),
        1,
        "only e.md held nothing told"
    );
    assert!(path_of(&f, ids[3]).starts_with("sha256:"));
    assert_eq!(path_of(&f, ids[0]), "a.md");
    assert_eq!(
        store.due_for_hashing(at(6)).unwrap(),
        Vec::<uuid::Uuid>::new()
    );
    assert_eq!(store.due_for_hashing(at(8)).unwrap(), ids[..3]);
    assert!(f.index().lost_told(at(8)).unwrap().is_empty());
    assert_eq!(store.hash_gone_paths(&ids, at(8)).unwrap(), 3);
    for (id, rel) in ids.iter().zip(["a.md", "b.md", "c.md", "e.md"]) {
        let hashed = brain_index::identity::hashed_path(rel);
        assert_eq!(path_of(&f, *id), hashed);
        let held = paths_in_history(&f, *id);
        assert!(
            !held.is_empty() && held.iter().all(|p| *p == hashed),
            "{held:?}"
        );
    }
}

#[test]
fn a_gone_note_with_nothing_told_has_its_path_hashed_when_purged() {
    let f = Fixture::new();
    f.put("a.md", "the gate code\n");
    f.put("b.md", "the spare key\n");
    f.put("c.md", "the kettle\n");
    f.put("d.md", "the teapot\n");
    pass(&f);
    let b: uuid::Uuid = f.record_of("b.md").unwrap().parse().unwrap();
    let a = gone(&f, "a.md");
    let d = gone(&f, "d.md");
    let c: uuid::Uuid = f.record_of("c.md").unwrap().parse().unwrap();
    fs::remove_file(f.vault.path().join("c.md")).unwrap();
    pass(&f);
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    assert_eq!(
        store.hash_gone_paths(&[a, b, c], crate::now()).unwrap(),
        1,
        "b.md is here, c.md is not purged yet and d.md was not asked for"
    );
    assert_eq!(path_of(&f, d), "d.md");
    assert_eq!(
        store.hash_gone_paths(&[a], crate::now()).unwrap(),
        0,
        "hashed once"
    );
    assert_eq!(path_of(&f, a), brain_index::identity::hashed_path("a.md"));
    assert_eq!(
        paths_in_history(&f, a),
        ["a.md"; 2].map(brain_index::identity::hashed_path)
    );
    assert_eq!(path_of(&f, b), "b.md");
    assert_eq!(path_of(&f, c), "c.md");
    assert!(f.index().lost_told(crate::now()).unwrap().is_empty());
}

#[test]
fn a_record_hashed_when_purged_returns_under_another_name() {
    let f = Fixture::new();
    f.put("a.md", &long("quince"));
    pass(&f);
    let id = gone(&f, "a.md");
    let store = Store::open(f.data.path()).unwrap();
    assert_eq!(store.hash_gone_paths(&[id], crate::now()).unwrap(), 1);
    f.put("b.md", &long("quince"));
    pass(&f);
    assert_eq!(f.record_of("b.md"), Some(id.to_string()));
    assert_eq!(path_of(&f, id), "b.md");
    assert_eq!(
        one::<i64>(
            &f.store(),
            "SELECT path_hashed FROM notes WHERE id = ?1",
            [id.to_string()]
        ),
        0
    );
    assert_eq!(whats(&f, &id.to_string())[..3], ["new", "gone", "returned"]);
    assert_eq!(
        store.hash_gone_paths(&[id], crate::now()).unwrap(),
        0,
        "back, so not gone"
    );
    assert_eq!(path_of(&f, id), "b.md");
    gone(&f, "b.md");
    assert_eq!(store.hash_gone_paths(&[id], crate::now()).unwrap(), 1);
    let [a, b] = ["a.md", "b.md"].map(brain_index::identity::hashed_path);
    let held = paths_in_history(&f, id);
    assert!(
        held.iter().all(|p| *p == a || *p == b),
        "each hashed once: {held:?}"
    );
    assert!(held.contains(&a) && held.contains(&b), "{held:?}");
}

/// Broken frontmatter is no one's while it is broken, and says nothing to the record: once mended,
/// the note is the person's again, and when it goes brain does not say they owned it.
#[test]
fn broken_frontmatter_tells_the_record_no_owner() {
    let f = Fixture::new();
    let today = jiff::civil::date(2026, 11, 28);
    let open = |f: &Fixture| -> Vec<String> {
        let notes = f.index().unconfirmed("robin", today, 10).unwrap();
        notes.into_iter().map(|n| n.path).collect()
    };
    f.put("a.md", "---\ntitle: half typed\nthe gate code\n");
    pass(&f);
    assert!(open(&f).is_empty(), "no one's while broken");
    f.put("a.md", "---\ntitle: typed\n---\nthe gate code\n");
    pass(&f);
    assert_eq!(open(&f), ["a.md"], "the person's once mended");
    f.put("b.md", "---\nowner: [robin, dana]\n---\nthe spare key\n");
    pass(&f);
    gone(&f, "a.md");
    gone(&f, "b.md");
    let lost = f.index().lost_told(crate::now()).unwrap();
    assert!(lost.is_empty(), "nothing was told: {lost:?}");
}

fn confirmed_words(f: &Fixture, id: &str) -> (bool, Option<String>) {
    let s = f.store();
    let hash: bool = one(
        &s,
        "SELECT confirmed_hash IS words_hash AND confirmed_hash IS NOT NULL FROM notes WHERE id = ?1",
        [id],
    );
    let body = s
        .query_row(
            "SELECT body FROM confirmed_words WHERE note = ?1",
            [id],
            |r| r.get(0),
        )
        .ok();
    (hash, body)
}

/// A confirmation a pass reads keeps the words as they are then, and only a later one sets them
/// again: a line taken away, unreadable, back from gone or from an older version leaves them, so
/// one that comes back never makes words nobody confirmed the confirmed ones.
#[test]
fn a_confirmation_a_pass_reads_keeps_its_words() {
    let f = Fixture::new();
    let words = |body: &str| (true, Some(format!("{body}\n")));
    let stale = |body: &str| (false, Some(format!("{body}\n")));
    let confirmed = |date: &str, body: &str| format!("---\nconfirmed: {date}\n---\n{body}\n");
    f.put("a.md", &confirmed("2026-11-01", "the gate code is 4411"));
    f.put("b.md", "the kettle is fixed\n");
    pass(&f);
    let [a, b] = ["a.md", "b.md"].map(|p| f.record_of(p).unwrap());
    assert_eq!(
        confirmed_words(&f, &a),
        words("the gate code is 4411"),
        "a new note"
    );
    assert_eq!(confirmed_words(&f, &b), (false, None));
    f.put("b.md", &confirmed("2026-11-02", "the kettle is fixed"));
    pass(&f);
    assert_eq!(
        confirmed_words(&f, &b),
        words("the kettle is fixed"),
        "a line added"
    );
    f.put("b.md", &confirmed("2026-11-03", "the kettle is new"));
    pass(&f);
    assert_eq!(
        confirmed_words(&f, &b),
        words("the kettle is new"),
        "confirmed again"
    );
    f.put("b.md", "the kettle is new\n");
    pass(&f);
    assert_eq!(
        confirmed_words(&f, &b),
        words("the kettle is new"),
        "the line taken away"
    );

    // Edited since it was confirmed; then each way a line goes for a pass and comes back.
    f.put("a.md", &confirmed("2026-11-01", "the gate code is 9999"));
    pass(&f);
    let back = confirmed("2026-11-01", "the gate code is 9999");
    for (how, away) in [
        ("read empty mid-save", String::new()),
        (
            "a line duplicated",
            "---\nconfirmed: 2026-11-01\nconfirmed: 2026-11-01\n---\nthe gate code is 9999\n"
                .to_string(),
        ),
        ("a line undone", "the gate code is 9999\n".to_string()),
        (
            "a line that does not parse",
            confirmed("someday", "the gate code is 9999"),
        ),
    ] {
        f.put("a.md", &away);
        pass(&f);
        f.put("a.md", &back);
        pass(&f);
        assert_eq!(
            confirmed_words(&f, &a),
            stale("the gate code is 4411"),
            "{how}"
        );
    }
    f.put("a.md", &confirmed("2026-11-20", "the gate code is 9999"));
    pass(&f);
    assert_eq!(
        confirmed_words(&f, &a),
        words("the gate code is 9999"),
        "confirmed again"
    );
    let edited = confirmed("2026-11-20", "the gate code is 7");
    f.put("a.md", &edited);
    pass(&f);
    f.put("a.md", &confirmed("2026-11-01", "the gate code is 5"));
    pass(&f);
    assert_eq!(
        confirmed_words(&f, &a),
        stale("the gate code is 9999"),
        "an older version restored"
    );
    f.put("a.md", &edited);
    pass(&f);
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    pass(&f);
    pass(&f);
    f.put("a.md", &edited);
    pass(&f);
    assert_eq!(
        f.record_of("a.md").as_deref(),
        Some(a.as_str()),
        "back from gone"
    );
    f.put("a.md", "the gate code is 7\n");
    pass(&f);
    f.put("a.md", &edited);
    pass(&f);
    let s = f.store();
    let (hash, day): (bool, Option<String>) = s
        .query_row(
            "SELECT confirmed_hash IS words_hash, confirmed_for FROM notes WHERE id = ?1",
            [&a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (hash, day.as_deref()),
        (false, Some("2026-11-20")),
        "a line undone after the note came back from gone"
    );

    // A memory that held a secret for a pass, then the line undone and done again.
    let rel = "working-memory/proj/m.md";
    f.put(rel, &confirmed("2026-11-01", "the alarm code is 4411"));
    pass(&f);
    let m = f.record_of(rel).unwrap();
    f.put(rel, &confirmed("2026-11-01", "the alarm code is 9999"));
    pass(&f);
    f.put(rel, &format!("PASSWORD={}\n", "q7".repeat(6)));
    pass(&f);
    f.put(rel, "the alarm code is 9999\n");
    pass(&f);
    f.put(rel, &confirmed("2026-11-01", "the alarm code is 9999"));
    pass(&f);
    assert!(!confirmed_words(&f, &m).0, "back from withheld");

    // A day typed in the future is taken as today, so a later confirmation still counts.
    let day_of = |at: jiff::Timestamp| at.to_zoned(jiff::tz::TimeZone::system()).date().to_string();
    let taken_for = |id: &str| -> Option<String> {
        one(
            &f.store(),
            "SELECT confirmed_for FROM notes WHERE id = ?1",
            [id],
        )
    };
    f.put("d.md", &confirmed("2062-11-20", "the safe code is 4411"));
    pass(&f);
    let d = f.record_of("d.md").unwrap();
    assert_eq!(confirmed_words(&f, &d), words("the safe code is 4411"));
    assert_eq!(
        taken_for(&d),
        Some(day_of(crate::now())),
        "a day typed in the future"
    );
    f.put("d.md", &confirmed("2062-11-20", "the safe code is 9999"));
    pass(&f);
    assert!(
        !confirmed_words(&f, &d).0,
        "edited after a day typed in the future"
    );
    let later = crate::now() + jiff::SignedDuration::from_hours(48);
    f.put("d.md", &confirmed(&day_of(later), "the safe code is 9999"));
    f.index().reindex(&f.vault(), later).unwrap();
    assert_eq!(
        confirmed_words(&f, &d),
        words("the safe code is 9999"),
        "confirmed after a day typed in the future"
    );

    // A pass whose own clock ran a year ahead holds back no confirmation once the clock is right.
    let ahead = crate::now() + jiff::SignedDuration::from_hours(400 * 24);
    f.put("e.md", &confirmed(&day_of(ahead), "the vault code is 4411"));
    f.index().reindex(&f.vault(), ahead).unwrap();
    let e = f.record_of("e.md").unwrap();
    f.put("e.md", &confirmed(&day_of(ahead), "the vault code is 9999"));
    pass(&f);
    f.put("e.md", &confirmed(&day_of(later), "the vault code is 9999"));
    f.index().reindex(&f.vault(), later).unwrap();
    assert_eq!(
        confirmed_words(&f, &e),
        words("the vault code is 9999"),
        "confirmed after a pass whose clock ran ahead"
    );
}

/// Once a gone note's path is hashed, no file brain keeps beside its copies holds its name or the
/// words it was confirmed with, even while a daemon holds the index open; the daily copies age out
/// on their own.
#[test]
fn a_hashed_path_is_in_no_file_of_the_data_folder() {
    let f = Fixture::new();
    let name = "zqxvltk";
    let word = "qzxgatk";
    f.put(
        &format!("{name}.md"),
        &format!("---\nconfirmed: 2026-11-01\n---\nthe {word} code\n"),
    );
    f.put("b.md", "the spare key\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let id: uuid::Uuid = f.record_of(&format!("{name}.md")).unwrap().parse().unwrap();
    fs::remove_file(f.vault.path().join(format!("{name}.md"))).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    let store = Store::open(f.data.path()).unwrap();
    store.mark_purged(&[id]).unwrap();
    assert_eq!(
        store
            .hash_gone_paths(
                &[id],
                crate::now() + jiff::SignedDuration::from_hours(24 * 8)
            )
            .unwrap(),
        1
    );
    for secret in [name, word] {
        let held = holding(&f, secret);
        assert!(held.is_empty(), "{secret} is still in {held:?}");
    }
    drop(idx);
}

/// The files of the data folder, copies aside, that hold `secret`.
fn holding(f: &Fixture, secret: &str) -> Vec<String> {
    fs::read_dir(f.data.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let bytes = fs::read(p).unwrap();
            bytes.windows(secret.len()).any(|w| w == secret.as_bytes())
        })
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

/// The words confirmed in a memory that now holds a secret leave every file of the data folder,
/// even while a daemon holds the index open.
#[test]
fn a_withheld_memorys_confirmed_words_leave_the_files() {
    let f = Fixture::new();
    let rel = "working-memory/proj/a.md";
    let word = "qzxlockk";
    f.put(
        rel,
        &format!("---\nconfirmed: 2026-11-01\n---\nthe {word} memory\n"),
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put(rel, &format!("PASSWORD={}\n", "q7".repeat(6)));
    f.pass(&mut idx);
    assert_eq!(
        one::<i64>(&f.store(), "SELECT count(*) FROM confirmed_words", []),
        0
    );
    let held = holding(&f, word);
    assert!(held.is_empty(), "{word} is still in {held:?}");
    drop(idx);
}

/// A vault a pass meets first is marked made by brain by the same rule as the upgrade's.
#[test]
fn a_vault_the_pass_meets_first_is_made_by_the_upgrades_rule() {
    let made = |folders: &[&str]| -> bool {
        let f = Fixture::new();
        for folder in folders {
            fs::create_dir(f.vault.path().join(folder)).unwrap();
        }
        pass(&f);
        one(&f.store(), "SELECT made FROM vaults", [])
    };
    assert!(made(&["0-inbox", "working-memory"]));
    assert!(!made(&["0-inbox"]));
}

/// A fence left open for a pass, as an editor saves mid-typing, says nothing to the record: what
/// was told stays, and the words confirmed stay the ones confirmed.
#[test]
fn a_fence_left_open_for_a_pass_tells_the_record_nothing() {
    let f = Fixture::new();
    let told =
        |f: &Fixture, id: &str| -> (Option<String>, Option<String>, (bool, Option<String>)) {
            let s = f.store();
            let row: (Option<String>, Option<String>) = s
                .query_row(
                    "SELECT confirmed, owner FROM notes WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            (row.0, row.1, confirmed_words(f, id))
        };
    f.put(
        "a.md",
        "---\nconfirmed: 2026-11-01\nowner: dana\n---\nthe gate code is 4411\n",
    );
    pass(&f);
    let a = f.record_of("a.md").unwrap();
    f.put(
        "a.md",
        "---\nconfirmed: 2026-11-01\nowner: dana\n---\nthe gate code is 9999\n",
    );
    pass(&f);
    let before = told(&f, &a);
    assert_eq!(before.2.1.as_deref(), Some("the gate code is 4411\n"));
    f.put(
        "a.md",
        "---\nconfirmed: 2026-11-01\nowner: dana\nthe gate code is 9999\n",
    );
    pass(&f);
    assert_eq!(told(&f, &a), before, "while the fence is open");
    f.put(
        "a.md",
        "---\nconfirmed: 2026-11-01\nowner: dana\n---\nthe gate code is 9999\n",
    );
    pass(&f);
    assert_eq!(told(&f, &a), before, "once it closes");
}

/// The tables WhatsApp adds hold what the source depends on: a line is one per chat, sender and
/// message id, a person's hold and omit's stand side by side, and there is one account.
#[test]
fn the_whatsapp_tables_take_a_line_once_and_a_hold_per_holder() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("store.db");
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(&fixtures()[1]).unwrap())
        .unwrap();
    drop(Store::open(data.path()).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         INSERT INTO wa_account(id, vault, state) SELECT 1, id, 'linked' FROM vaults;
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) SELECT 1, id, X'01', 'A', 0 FROM vaults;
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind) VALUES (1, X'02', 'M', 0, '2026-12-04', 'text');
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind) VALUES (1, X'03', 'M', 0, '2026-12-04', 'text');
         INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person');
         INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'crm');
         INSERT INTO wa_folders(vault, dir, jid_hash) SELECT id, 'Mum', X'01' FROM vaults;",
    )
    .unwrap();
    for refused in [
        "INSERT INTO wa_folders(vault, dir, jid_hash) SELECT id, 'MUM', X'09' FROM vaults",
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind) VALUES (1, X'02', 'M', 0, '2026-12-04', 'text')",
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind) VALUES (9, X'02', 'N', 0, '2026-12-04', 'text')",
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'other')",
        "INSERT INTO wa_account(id, vault, state) SELECT 2, id, 'linked' FROM vaults",
    ] {
        assert!(conn.execute(refused, []).is_err(), "{refused}");
    }
}

fn fresh_store() -> (tempfile::TempDir, Store) {
    let data = tempfile::tempdir().unwrap();
    drop(
        db::open(
            &data.path().join(files::STORE),
            MIGRATIONS,
            Durability::Full,
        )
        .unwrap(),
    );
    let store = Store::open(data.path()).unwrap();
    (data, store)
}

/// A scan takes every key under its prefix and none past it, one ending in 0xff bytes included.
#[test]
fn the_ports_storage_is_read_by_key_and_by_prefix() {
    let (_data, store) = fresh_store();
    store
        .wa_write(|tx| {
            for key in [&[1, 0xfe][..], &[1, 0xff], &[1, 0xff, 0xff], &[2], &[2, 0]] {
                tx.put(key, key)?;
            }
            tx.put(&[2], b"again")?;
            tx.delete(&[2, 0])
        })
        .unwrap();
    store
        .wa_read(|tx| {
            let keys = |prefix: &[u8]| -> anyhow::Result<Vec<Vec<u8>>> {
                Ok(tx.scan(prefix)?.into_iter().map(|(k, _)| k).collect())
            };
            assert_eq!(keys(&[1, 0xff])?, [vec![1, 0xff], vec![1, 0xff, 0xff]]);
            assert_eq!(keys(&[2])?, [vec![2]]);
            assert_eq!(keys(&[])?.len(), 4);
            assert_eq!(tx.get(&[2])?, Some(b"again".to_vec()));
            assert_eq!(tx.get(&[2, 0])?, None);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_write_to_the_ports_storage_that_fails_leaves_nothing() {
    let (_data, store) = fresh_store();
    let done: anyhow::Result<()> = store.wa_write(|tx| {
        tx.put(&[1], b"half")?;
        anyhow::bail!("cut")
    });
    assert!(done.is_err());
    assert_eq!(store.wa_read(|tx| tx.get(&[1])).unwrap(), None);
}

/// A writer that holds the store longer than SQLite's usual five seconds delays the write, and
/// never loses it.
#[test]
fn a_write_to_the_ports_storage_waits_out_a_writer() {
    let (data, store) = fresh_store();
    let other = Connection::open(data.path().join(files::STORE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(6000));
        other.execute_batch("COMMIT").unwrap();
    });
    store.wa_write(|tx| tx.put(&[1], b"kept")).unwrap();
    holder.join().unwrap();
    assert_eq!(
        store.wa_read(|tx| tx.get(&[1])).unwrap(),
        Some(b"kept".to_vec())
    );
}

#[test]
fn a_hold_by_either_holder_is_found_by_its_chats_hash() {
    let (data, store) = fresh_store();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch(
            "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person');
             INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'02', 'crm');",
        )
        .unwrap();
    let held = |hash: &[u8]| store.wa_read(|tx| tx.held(hash)).unwrap();
    assert!(held(&[1]) && held(&[2]));
    assert!(!held(&[3]));
}

/// A store with the one WhatsApp account row, as linking leaves it.
fn wa_linked() -> (tempfile::TempDir, Store) {
    let (data, store) = fresh_store();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0);
             INSERT INTO wa_account(id, vault, state) VALUES (1, 'v', 'linked');",
        )
        .unwrap();
    (data, store)
}

#[test]
fn the_whatsapp_account_reads_back_its_state_and_ban() {
    let (_data, none) = fresh_store();
    assert_eq!(none.wa_account().unwrap(), None);

    let (data, store) = wa_linked();
    let account = || {
        Store::open(data.path())
            .unwrap()
            .wa_account()
            .unwrap()
            .unwrap()
    };
    let mut expected = WaAccount {
        vault: "v".to_owned(),
        state: WaState::Linked,
        ban_until: None,
        request: None,
        asked_at: None,
        number_tail: None,
        reviewed: false,
    };
    assert_eq!(account(), expected);

    let until: jiff::Timestamp = "2026-12-05T01:02:03Z".parse().unwrap();
    store.wa_set_ban(Some((101, until))).unwrap();
    expected.ban_until = Some(until);
    assert_eq!(account(), expected);
    store.wa_set_ban(None).unwrap();
    expected.ban_until = None;
    assert_eq!(account(), expected);

    for state in [
        WaState::Linking,
        WaState::Unlinked,
        WaState::Attention,
        WaState::Linked,
    ] {
        store.wa_set_state(state).unwrap();
        assert_eq!(account().state, state);
    }
}

fn at(second: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(second).unwrap()
}

/// A store with a vault `v` and no WhatsApp account.
fn wa_vault() -> (tempfile::TempDir, Store) {
    let (data, store) = fresh_store();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0);
             INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/w', 'inbox', 0);",
        )
        .unwrap();
    (data, store)
}

fn account_of(store: &Store) -> WaAccount {
    store.wa_account().unwrap().unwrap()
}

/// Asking makes the account's row without linking anything. An account that is not unlinked
/// keeps its state and its vault.
#[test]
fn a_whatsapp_request_changes_neither_a_state_nor_a_linked_accounts_vault() {
    let (_data, store) = wa_vault();
    store.wa_request("v", WaRequest::Link, at(1)).unwrap();
    let asked = account_of(&store);
    assert_eq!(asked.state, WaState::Unlinked);
    assert_eq!(asked.request, Some(WaRequest::Link));
    assert_eq!(asked.asked_at, Some(at(1)));
    // Unlinked, so another vault may take the row.
    store.wa_request("w", WaRequest::Link, at(2)).unwrap();
    assert_eq!(account_of(&store).vault, "w");

    store.wa_set_state(WaState::Linked).unwrap();
    store.wa_request("v", WaRequest::Unlink, at(3)).unwrap();
    let after = account_of(&store);
    assert_eq!(after.vault, "w");
    assert_eq!(after.state, WaState::Linked);
    assert_eq!(after.request, Some(WaRequest::Unlink));
    assert_eq!(after.asked_at, Some(at(3)));

    store.wa_drop_request(WaRequest::Link).unwrap();
    assert_eq!(account_of(&store).request, after.request);
    store.wa_drop_request(WaRequest::Unlink).unwrap();
    assert_eq!(account_of(&store).request, None);
}

/// A yes in the window starts a link only while its request stands, and a link with no session
/// starts unreviewed.
#[test]
fn linking_starts_only_while_a_link_request_stands() {
    let (data, store) = wa_vault();
    store.wa_request("v", WaRequest::Unlink, at(1)).unwrap();
    assert!(!store.wa_start_linking(at(2)).unwrap());
    assert_eq!(account_of(&store).state, WaState::Unlinked);

    let reviewed = || {
        Connection::open(data.path().join(files::STORE))
            .unwrap()
            .execute("UPDATE wa_account SET reviewed = 1", [])
            .unwrap();
    };
    reviewed();
    store.wa_request("v", WaRequest::Link, at(3)).unwrap();
    assert!(store.wa_start_linking(at(4)).unwrap());
    let linking = account_of(&store);
    assert_eq!(linking.state, WaState::Linking);
    assert_eq!(linking.request, None);
    assert!(!linking.reviewed);
    assert_eq!(linking.asked_at, Some(at(4)));

    // A session kept from before is the same link, reviewed as it was.
    store.wa_write(|tx| tx.put(&[1], b"kept")).unwrap();
    reviewed();
    store.wa_set_state(WaState::Attention).unwrap();
    store.wa_request("v", WaRequest::Link, at(5)).unwrap();
    assert!(store.wa_start_linking(at(6)).unwrap());
    assert!(account_of(&store).reviewed);
}

#[test]
fn only_an_account_being_linked_or_linked_is_marked_linked() {
    let (_data, store) = wa_vault();
    store.wa_request("v", WaRequest::Link, at(1)).unwrap();
    store.wa_linked("0001").unwrap();
    assert_eq!(account_of(&store).state, WaState::Unlinked);
    assert!(store.wa_start_linking(at(2)).unwrap());
    store.wa_linked("0001").unwrap();
    let linked = account_of(&store);
    assert_eq!(linked.state, WaState::Linked);
    assert_eq!(linked.number_tail.as_deref(), Some("0001"));
    for state in [WaState::Unlinked, WaState::Attention] {
        store.wa_set_state(state).unwrap();
        store.wa_linked("0002").unwrap();
        assert_eq!(account_of(&store).state, state);
    }
}

/// Two chats with a line, a parked edit and a rendered day each.
fn wa_two_chats() -> (tempfile::TempDir, Store) {
    let (data, store) = wa_linked();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES
                 (7, 'v', X'0A', 'quokka-private', 0), (9, 'v', X'0B', 'Book club', 1);
             INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text) VALUES
                 (7, X'01', 'M', 0, '2026-12-04', 'text', 'quokka-secret-words'),
                 (9, X'01', 'M', 0, '2026-12-04', 'text', 'chapter two');
             INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at) VALUES
                 (7, X'01', 'N', 'text', 'quokka-secret-edit', 0, 0),
                 (9, X'01', 'N', 'text', 'chapter three', 0, 0);
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at) VALUES
                 (7, '2026-12-04', 1, 'a.md', X'00', 'x'), (9, '2026-12-04', 1, 'b.md', X'00', 'x');
             INSERT INTO wa_contacts(jid_hash, name) VALUES
                 (X'0A', 'quokka-saved-name'), (X'0B', 'Book keeper');",
        )
        .unwrap();
    (data, store)
}

/// How many rows of `table` the chat `id` has.
fn of_chat(data: &Path, table: &str, id: i64) -> i64 {
    let column = if table == "wa_chats" { "id" } else { "chat" };
    Connection::open(data.join(files::STORE))
        .unwrap()
        .query_row(
            &format!("SELECT count(*) FROM {table} WHERE {column} = ?1"),
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

/// The person holds the chat whose address hashes to `hash`, from their own command.
fn hold_chat(store: &Store, hash: &[u8]) {
    store
        .wa_destroy(|tx| tx.hold(hash, HeldBy::Person, Delete::Now, at(1), &|_| [0; 32]))
        .unwrap();
}

/// What the store's database and its log hold of `words`.
fn on_disk(data: &Path, words: &str) -> bool {
    [files::STORE.to_string(), format!("{}-wal", files::STORE)]
        .iter()
        .filter_map(|name| fs::read(data.join(name)).ok())
        .any(|bytes| bytes.windows(words.len()).any(|w| w == words.as_bytes()))
}

fn contacts(data: &Path) -> Vec<(Vec<u8>, String)> {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    let mut st = conn
        .prepare("SELECT jid_hash, name FROM wa_contacts ORDER BY jid_hash")
        .unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// A held chat's everything is gone from the store, its words from the files too.
#[test]
fn a_hold_leaves_none_of_the_chats_words() {
    let (data, store) = wa_two_chats();
    assert_eq!(
        store.wa_chats().unwrap(),
        [
            WaChat {
                id: 9,
                name: "Book club".into(),
                group: true
            },
            WaChat {
                id: 7,
                name: "quokka-private".into(),
                group: false
            }
        ]
    );
    assert!(on_disk(data.path(), "quokka-secret-words"));
    execute(
        data.path(),
        "INSERT INTO wa_withdrawn(chat, day, path)
             VALUES (7, '2026-12-04', 'a.md'), (9, '2026-12-04', 'b.md');",
    );

    hold_chat(&store, &[0x0a]);

    for table in [
        "wa_chats",
        "wa_lines",
        "wa_pending",
        "wa_days",
        "wa_withdrawn",
    ] {
        assert_eq!(of_chat(data.path(), table, 7), 0, "{table}");
        assert_eq!(of_chat(data.path(), table, 9), 1, "{table}");
    }
    let holds: Vec<(Vec<u8>, String)> = {
        let conn = Connection::open(data.path().join(files::STORE)).unwrap();
        let mut st = conn
            .prepare("SELECT jid_hash, held_by FROM wa_holds")
            .unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(holds, [(vec![0x0a], "person".to_string())]);
    assert_eq!(
        contacts(data.path()),
        [(vec![0x0b], "Book keeper".to_string())]
    );
    for words in ["quokka-saved-name", "quokka-secret-edit", "quokka-private"] {
        assert!(!on_disk(data.path(), words), "{words}");
    }
    // Only what the sessions still owe is left of the lines, in the queue, until it is done.
    assert!(on_disk(data.path(), "quokka-secret-words"));
    let owed = store.wa_quoted().unwrap();
    store
        .wa_quoted_done(&owed.iter().map(|(id, _)| *id).collect::<Vec<_>>())
        .unwrap();
    assert!(!on_disk(data.path(), "quokka-secret-words"));
}

fn owed(store: &Store) -> Vec<String> {
    let mut words: Vec<String> = store
        .wa_quoted()
        .unwrap()
        .into_iter()
        .map(|(_, words)| words)
        .collect();
    words.sort();
    words
}

/// What a hold queues for past sessions: the typed words of the chat's lines, what quotes it in
/// other chats, and nothing of another chat or of a line that is no typed words.
#[test]
fn a_hold_queues_the_chats_typed_words_for_the_sessions() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, quote, quote_chat,
             quote_author, quote_id) VALUES
             (7, X'01', 'V', 0, '2026-12-04', 'voice', '[voice, 0:03, not transcribed]',
                 NULL, NULL, NULL, NULL),
             (7, X'02', 'R', 0, '2026-12-04', 'text', 'quokka-reply', 'quokka-own-quote',
                 X'0A', X'01', 'M'),
             (7, X'01', 'M3', 0, '2026-12-04', 'text', 'quokka-secret-words', NULL, NULL, NULL, NULL),
             (7, X'01', 'E', 0, '2026-12-04', 'text', '', NULL, NULL, NULL, NULL),
             (9, X'0A', 'G', 0, '2026-12-04', 'text', 'quokka-persons-group-line', NULL, NULL,
                 NULL, NULL),
             (9, X'01', 'W', 0, '2026-12-04', 'text', 'chapter five',
                 '[voice, 0:03, not transcribed]', X'0A', X'01', 'V'),
             (9, X'01', 'Q', 0, '2026-12-04', 'text', 'chapter four', 'quokka-quoted-in-club',
                 X'0A', X'01', 'M');",
    );

    hold_chat(&store, &[0x0a]);

    assert_eq!(
        owed(&store),
        [
            "quokka-own-quote",
            "quokka-quoted-in-club",
            "quokka-reply",
            "quokka-secret-words"
        ]
    );
}

/// A number the company's records hold loses its lines in groups too, and what quotes them.
#[test]
fn a_company_hold_queues_the_senders_words_in_every_chat() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, quote, quote_chat,
             quote_author, quote_id) VALUES
             (9, X'02', 'R', 0, '2026-12-04', 'text', 'chapter six', 'quokka-crm-quote',
                 X'0B', X'01', 'M');",
    );
    store
        .wa_destroy(|tx| tx.hold(&[0x01], HeldBy::Crm, Delete::Now, at(1), &|_| [0; 32]))
        .unwrap();

    assert_eq!(
        owed(&store),
        ["chapter two", "quokka-crm-quote", "quokka-secret-words"]
    );
}

/// A hold waiting for its yes queues nothing: the lines are still there, and a no keeps them.
#[test]
fn a_hold_waiting_for_a_yes_queues_nothing() {
    let (_data, store) = wa_two_chats();
    store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::OnAYes, at(1), &|_| [0; 32]))
        .unwrap();

    assert!(owed(&store).is_empty());
}

/// The words a sender takes back are queued with what quotes them, once.
#[test]
fn a_delete_for_everyone_queues_the_words_it_clears() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, quote, quote_chat,
             quote_author, quote_id) VALUES
             (9, X'01', 'Q', 0, '2026-12-04', 'text', 'chapter four', 'quokka-quoted-in-club',
                 X'0A', X'01', 'M');",
    );
    let of = WaNamed {
        chats: [&[0x0a], &[0x0a]],
        senders: [&[1], &[1]],
        msg_id: "M",
    };
    let delete = || WaChange::Delete {
        kind: DELETED,
        utc_offset: 0,
    };

    store.wa_write(|tx| tx.change(&of, delete(), 1)).unwrap();
    assert_eq!(
        owed(&store),
        ["quokka-quoted-in-club", "quokka-secret-words"]
    );
    let ids: Vec<i64> = store
        .wa_quoted()
        .unwrap()
        .iter()
        .map(|(id, _)| *id)
        .collect();
    store.wa_quoted_done(&ids).unwrap();
    assert!(owed(&store).is_empty());

    // Taken back again, it has no words left to queue.
    store.wa_write(|tx| tx.change(&of, delete(), 2)).unwrap();
    assert!(owed(&store).is_empty());
}

/// The same words typed in two chats are owed once, so the second hold or delete is no failure.
#[test]
fn words_owed_already_are_not_owed_twice() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text) VALUES
             (9, X'01', 'D', 0, '2026-12-04', 'text', 'quokka-secret-words');",
    );
    hold_chat(&store, &[0x0a]);
    let of = WaNamed {
        chats: [&[0x0b], &[0x0b]],
        senders: [&[1], &[1]],
        msg_id: "D",
    };
    let delete = WaChange::Delete {
        kind: DELETED,
        utc_offset: 0,
    };

    store.wa_write(|tx| tx.change(&of, delete, 1)).unwrap();

    assert_eq!(owed(&store), ["quokka-secret-words"]);
}

/// A limit: what an edit replaced is not looked for in past sessions, only what a delete took.
#[test]
fn an_edit_queues_nothing() {
    let (_data, store) = wa_two_chats();
    let of = WaNamed {
        chats: [&[0x0a], &[0x0a]],
        senders: [&[1], &[1]],
        msg_id: "M",
    };
    let edit = WaChange::Edit {
        kind: "text",
        text: "quokka-edited-words",
        held: false,
    };

    store.wa_write(|tx| tx.change(&of, edit, 5)).unwrap();

    assert!(owed(&store).is_empty());
}

#[test]
fn a_hold_of_an_already_held_chat_keeps_one_hold() {
    let (data, store) = wa_two_chats();
    let conn = Connection::open(data.path().join(files::STORE)).unwrap();
    conn.execute_batch("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person')")
        .unwrap();

    hold_chat(&store, &[0x0a]);

    let holds: i64 = conn
        .query_row("SELECT count(*) FROM wa_holds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(holds, 1);
    assert_eq!(of_chat(data.path(), "wa_chats", 7), 0);
}

#[test]
fn forgetting_a_link_leaves_no_session_bytes_in_the_files() {
    let (data, store) = wa_linked();
    store
        .wa_write(|tx| tx.put(&[1], b"quokka-session-bytes"))
        .unwrap();
    assert!(on_disk(data.path(), "quokka-session-bytes"));

    store.wa_forget().unwrap();

    assert!(!on_disk(data.path(), "quokka-session-bytes"));
}

/// What a link leaves behind goes, and what the person has of their chats stays.
#[test]
fn forgetting_a_link_keeps_chats_lines_and_holds() {
    let (data, store) = wa_two_chats();
    store.wa_write(|tx| tx.put(&[1], b"session")).unwrap();
    store.wa_set_backoff(4).unwrap();
    store.wa_set_ban(Some((101, at(9)))).unwrap();
    pend(&store, 1, &[], at(1));
    store.wa_linked("0001").unwrap();
    store.wa_request("v", WaRequest::Link, at(2)).unwrap();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch(
            "UPDATE wa_account SET reviewed = 1;
             INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0C', 'person');",
        )
        .unwrap();

    store.wa_forget().unwrap();

    assert!(store.wa_session_empty().unwrap());
    assert_eq!(store.wa_backoff().unwrap(), 0);
    assert_eq!(waiting(&store), []);
    let account = account_of(&store);
    assert_eq!(account.state, WaState::Unlinked);
    assert_eq!(account.number_tail, None);
    assert_eq!(account.ban_until, None);
    // Still asked, and what was rendered may still be rendered.
    assert_eq!(account.request, Some(WaRequest::Link));
    assert!(account.reviewed);
    assert_eq!(store.wa_chats().unwrap().len(), 2);
    assert_eq!(of_chat(data.path(), "wa_lines", 7), 1);
    assert!(store.wa_read(|tx| tx.held(&[0x0c])).unwrap());
}

/// What went wrong with the link is kept to be shown, and told once, until it is something else.
#[test]
fn what_is_said_of_whatsapp_is_told_once() {
    let (_data, store) = wa_linked();
    assert_eq!(store.wa_said().unwrap(), None);
    assert_eq!(store.wa_tell().unwrap(), None);
    store.wa_say("unlinked").unwrap();
    assert_eq!(store.wa_said().unwrap().as_deref(), Some("unlinked"));
    assert_eq!(store.wa_tell().unwrap().as_deref(), Some("unlinked"));
    assert_eq!(store.wa_tell().unwrap(), None);
    // The same thing again, as a retry finds it, is not news.
    store.wa_say("unlinked").unwrap();
    assert_eq!(store.wa_tell().unwrap(), None);
    assert_eq!(store.wa_said().unwrap().as_deref(), Some("unlinked"));
    store.wa_say("stopped").unwrap();
    assert_eq!(store.wa_tell().unwrap().as_deref(), Some("stopped"));
    store.wa_say("").unwrap();
    assert_eq!(store.wa_said().unwrap(), None);
    assert_eq!(store.wa_tell().unwrap(), None);
    store.wa_say("stopped").unwrap();
    assert_eq!(store.wa_tell().unwrap().as_deref(), Some("stopped"));
}

/// A ban brain cannot read is not a ban that has ended.
#[test]
fn a_whatsapp_ban_that_cannot_be_read_is_an_error() {
    let (data, store) = wa_linked();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch("UPDATE wa_account SET ban_code = 101, ban_until = 'soon'")
        .unwrap();
    assert!(store.wa_account().is_err());
}

#[test]
fn the_reconnect_count_starts_at_none_and_is_kept() {
    let (data, store) = fresh_store();
    assert_eq!(store.wa_backoff().unwrap(), 0);
    store.wa_set_backoff(3).unwrap();
    store.wa_set_backoff(4).unwrap();
    assert_eq!(Store::open(data.path()).unwrap().wa_backoff().unwrap(), 4);
}

#[test]
fn the_session_reads_as_empty_until_a_row_is_stored() {
    let (_data, store) = fresh_store();
    assert!(store.wa_session_empty().unwrap());
    store.wa_write(|tx| tx.put(&[1], b"row")).unwrap();
    assert!(!store.wa_session_empty().unwrap());
}

/// Leaves the linked id of the hash `[own]` waiting.
fn pend(store: &Store, own: u8, hashes: &[&[u8]], now: jiff::Timestamp) {
    let sealed = [own, own];
    store
        .wa_write(|tx| tx.pend_lid(&[own], &sealed, hashes, now))
        .unwrap();
}

/// The linked ids waiting, each by its hash and how often it was looked up.
fn waiting(store: &Store) -> Vec<(u8, u32)> {
    let waits = store.wa_read(|tx| tx.pending_lids()).unwrap();
    waits.iter().map(|w| (w.hash[0], w.tries)).collect()
}

/// A linked id waiting for its number is kept once, counts its tries, and goes when resolved. A
/// held chat or sender leaves none.
#[test]
fn a_linked_id_waits_for_its_number_unless_its_chat_is_held() {
    let (data, store) = wa_linked();
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person');")
        .unwrap();
    let now: jiff::Timestamp = "2026-12-05T01:02:03Z".parse().unwrap();
    pend(&store, 100, &[&[1], &[2]], now);
    pend(&store, 101, &[&[2], &[1]], now);
    assert_eq!(waiting(&store), []);

    pend(&store, 102, &[&[2]], now);
    store.wa_lids_tried(&[vec![102]]).unwrap();
    pend(&store, 102, &[&[2]], now);
    pend(&store, 103, &[&[2]], now);
    assert_eq!(waiting(&store), [(102, 1), (103, 0)]);
    store.wa_write(|tx| tx.drop_pending_lid(&[102])).unwrap();
    assert_eq!(waiting(&store), [(103, 0)]);

    // A hold of the id itself, made since, stops it waiting.
    pend(&store, 104, &[&[2]], now);
    Connection::open(data.path().join(files::STORE))
        .unwrap()
        .execute_batch("INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'67', 'person');")
        .unwrap();
    store.wa_write(|tx| tx.drop_held_lids()).unwrap();
    assert_eq!(waiting(&store), [(104, 0)]);
}

/// The lines of the store, each as its chat, sender, message id and sender's name.
fn lines_of(data: &Path) -> Vec<(i64, Vec<u8>, String, String)> {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    let mut st = conn
        .prepare(
            "SELECT chat, sender, msg_id, sender_name FROM wa_lines ORDER BY msg_id, chat, sender",
        )
        .unwrap();
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// The chats of the store, each as its id, address and name.
fn chats_of(data: &Path) -> Vec<(i64, Vec<u8>, String)> {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    let mut st = conn
        .prepare("SELECT id, jid_hash, name FROM wa_chats ORDER BY id")
        .unwrap();
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

fn execute(data: &Path, sql: &str) {
    Connection::open(data.join(files::STORE))
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

/// A linked id X'10' with its own chat and a line in a group. Its number, X'20', is unseen.
fn wa_linked_id() -> (tempfile::TempDir, Store) {
    let (data, store) = wa_linked();
    execute(
        data.path(),
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES
             (1, 'v', X'10', '999', 0), (2, 'v', X'30', 'Club', 1);
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, sender_name) VALUES
             (1, X'10', 'a', 0, '2026-12-04', 'text', '999'),
             (2, X'10', 'g', 0, '2026-12-04', 'text', 'Pat');",
    );
    (data, store)
}

fn readdress(store: &Store) {
    store
        .wa_write(|tx| tx.readdress(&[0x10], &[0x20], "999", "+15550000009"))
        .unwrap();
}

/// A linked id's chat and lines become its number's: a name that was only the id becomes the
/// number, and a name the person set stays.
#[test]
fn a_linked_ids_rows_move_to_its_number() {
    let (data, store) = wa_linked_id();

    readdress(&store);

    assert_eq!(
        chats_of(data.path()),
        [
            (1, vec![0x20], "+15550000009".to_string()),
            (2, vec![0x30], "Club".to_string())
        ]
    );
    assert_eq!(
        lines_of(data.path()),
        [
            (1, vec![0x20], "a".to_string(), "+15550000009".to_string()),
            (2, vec![0x20], "g".to_string(), "Pat".to_string())
        ]
    );
}

#[test]
fn a_chat_named_by_its_sender_keeps_the_name_at_the_number() {
    let (data, store) = wa_linked_id();
    execute(data.path(), "UPDATE wa_chats SET name = 'Pat' WHERE id = 1");

    readdress(&store);

    assert_eq!(chats_of(data.path())[0], (1, vec![0x20], "Pat".to_string()));
}

#[test]
fn a_saved_name_follows_the_person_to_their_number() {
    for (saved, expected) in [
        ("INSERT INTO wa_contacts VALUES (X'10', 'Ana')", "Ana"),
        // The number's own saved name wins.
        (
            "INSERT INTO wa_contacts VALUES (X'10', 'Ana'), (X'20', 'Ana Ng')",
            "Ana Ng",
        ),
    ] {
        let (data, store) = wa_linked_id();
        execute(data.path(), saved);

        readdress(&store);

        assert_eq!(chats_of(data.path())[0].2, expected);
        // A group keeps its own name.
        assert_eq!(chats_of(data.path())[1].2, "Club");
        assert!(lines_of(data.path()).iter().all(|l| l.3 == expected));
        assert_eq!(contacts(data.path()), [(vec![0x20], expected.to_string())]);
    }
}

/// The number had a chat already: the linked id's lines join it, a message known under both once.
#[test]
fn a_linked_ids_chat_joins_the_numbers_chat() {
    let (data, store) = wa_linked_id();
    execute(
        data.path(),
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES (3, 'v', X'20', 'Ana', 0);
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, sender_name) VALUES
             (3, X'20', 'a', 0, '2026-12-04', 'text', 'Ana'),
             (3, X'20', 'b', 0, '2026-12-04', 'text', 'Ana'),
             (1, X'10', 'c', 0, '2026-12-04', 'text', '999'),
             (2, X'20', 'g', 0, '2026-12-04', 'text', 'Ana');",
    );

    readdress(&store);

    assert_eq!(
        chats_of(data.path()),
        [
            (2, vec![0x30], "Club".to_string()),
            (3, vec![0x20], "Ana".to_string())
        ]
    );
    let ids: Vec<(i64, String)> = lines_of(data.path())
        .into_iter()
        .map(|l| (l.0, l.2))
        .collect();
    assert_eq!(
        ids,
        [
            (3, "a".into()),
            (3, "b".into()),
            (3, "c".into()),
            (2, "g".into())
        ]
    );
}

/// A message known under both addresses is one line, and the one that could be read.
#[test]
fn a_readable_line_outlives_its_unreadable_twin_when_addresses_join() {
    let (data, store) = wa_linked_id();
    execute(
        data.path(),
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES (3, 'v', X'20', 'Ana', 0);
         UPDATE wa_lines SET text = 'readable';
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, sender_name) VALUES
             (3, X'20', 'a', 0, '2026-12-04', 'unreadable', 'lost', ''),
             (2, X'20', 'g', 0, '2026-12-04', 'unreadable', 'lost', ''),
             (1, X'10', 'h', 0, '2026-12-04', 'unreadable', 'lost', ''),
             (3, X'20', 'h', 0, '2026-12-04', 'text', 'readable', ''),
             (2, X'10', 'i', 0, '2026-12-04', 'unreadable', 'lost', ''),
             (2, X'20', 'i', 0, '2026-12-04', 'text', 'readable', ''),
             -- Read under both, the number's stays.
             (2, X'10', 'j', 0, '2026-12-04', 'text', 'other', ''),
             (2, X'20', 'j', 0, '2026-12-04', 'text', 'readable', ''),
             (1, X'10', 'k', 0, '2026-12-04', 'text', 'other', ''),
             (3, X'20', 'k', 0, '2026-12-04', 'text', 'readable', '');",
    );

    readdress(&store);

    let conn = Connection::open(data.path().join(files::STORE)).unwrap();
    let mut st = conn
        .prepare("SELECT chat || msg_id || text FROM wa_lines ORDER BY msg_id, chat")
        .unwrap();
    let lines: Vec<String> = st
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        lines,
        [
            "3areadable",
            "2greadable",
            "3hreadable",
            "2ireadable",
            "2jreadable",
            "3kreadable"
        ]
    );
}

/// What a company's hold of either address deletes by, who wrote and who was quoted, stays.
#[test]
fn a_companys_held_address_keeps_what_it_wrote_where_it_was() {
    for held in ["X'10'", "X'20'"] {
        let (data, store) = wa_linked_id();
        execute(
            data.path(),
            &format!(
                "UPDATE wa_lines SET quote = 'q', quote_chat = X'30', quote_author = X'10';
                 INSERT INTO wa_holds(jid_hash, held_by) VALUES ({held}, 'crm');"
            ),
        );

        readdress(&store);

        let senders: Vec<Vec<u8>> = lines_of(data.path()).into_iter().map(|l| l.1).collect();
        assert_eq!(senders, [[0x10], [0x10]], "{held}");
        let authors: i64 = Connection::open(data.path().join(files::STORE))
            .unwrap()
            .query_row(
                "SELECT count(*) FROM wa_lines WHERE quote_author = X'10'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(authors, 2, "{held}");
    }
}

/// A reply puts held words in its own chat's day, so that day has them too.
#[test]
fn a_day_that_quotes_what_a_hold_takes_has_held_words() {
    for (by, quoted_in, author, path, held, quote_gone) in [
        (HeldBy::Person, [0x0a], [0x0c], "b.md", true, true),
        (HeldBy::Crm, [0x0d], [0x0a], "b.md", true, true),
        (HeldBy::Person, [0x0d], [0x0a], "b.md", false, false),
        // A day nothing was written for has no file to judge.
        (HeldBy::Person, [0x0a], [0x0c], "", false, true),
    ] {
        let (data, store) = wa_two_chats();
        let conn = Connection::open(data.path().join(files::STORE)).unwrap();
        conn.execute("UPDATE wa_days SET note_path = ?1 WHERE chat = 9", [path])
            .unwrap();
        conn.execute(
            "UPDATE wa_lines SET quote = 'q', quote_chat = ?1, quote_author = ?2 WHERE chat = 9",
            [quoted_in, author],
        )
        .unwrap();

        store
            .wa_destroy(|tx| tx.hold(&[0x0a], by, Delete::Now, at(1), &|_| [0; 32]))
            .unwrap();

        let day: (bool, bool) = conn
            .query_row(
                "SELECT d.held_words, l.quote IS NULL FROM wa_days d
                 JOIN wa_lines l ON l.chat = d.chat WHERE d.chat = 9",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            day,
            (held, quote_gone),
            "{by:?} {quoted_in:?} {author:?} {path}"
        );
    }
}

/// A message known under both of a person's addresses keeps what was done to it under either,
/// and of two waiting edits the newer, in a chat of their own and in a group.
#[test]
fn a_pair_keeps_what_was_done_to_a_message_under_either_address() {
    let (data, store) = wa_linked_id();
    execute(
        data.path(),
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES (3, 'v', X'20', 'Ana', 0);
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, sender_name, text, state,
             edited_at) VALUES
             (1, X'10', 'e', 0, '2026-12-04', 'text', 'Ana', 'edited', 'edited', 5),
             (3, X'20', 'e', 0, '2026-12-04', 'text', 'Ana', 'as first said', 'live', NULL),
             (1, X'10', 'd', 0, '2026-12-04', 'text', 'Ana', 'to be deleted', 'live', NULL),
             (3, X'20', 'd', 0, '2026-12-04', 'deleted', 'Ana', NULL, 'deleted', NULL),
             (1, X'10', 'u', 0, '2026-12-04', 'unreadable', 'Ana', 'not read', 'live', NULL),
             (3, X'20', 'u', 0, '2026-12-04', 'text', 'Ana', 'read', 'live', NULL),
             (1, X'10', 'n', 0, '2026-12-04', 'text', 'Ana', 'newer', 'edited', 7),
             (3, X'20', 'n', 0, '2026-12-04', 'text', 'Ana', 'older', 'edited', 3),
             (1, X'10', 't', 0, '2026-12-04', 'deleted', 'Ana', '', 'deleted', NULL),
             (3, X'20', 't', 0, '2026-12-04', 'deleted', NULL, NULL, 'deleted', NULL),
             (2, X'10', 'k', 0, '2026-12-04', 'text', 'Pat', 'twice', 'live', NULL),
             (2, X'20', 'k', 0, '2026-12-04', 'text', 'Pat', 'twice', 'live', NULL);
         -- Replies of another's, to a line edited under the linked id and to one nobody changed.
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, quote, quote_chat,
             quote_author, quote_id) VALUES
             (3, X'30', 'to-e', 0, '2026-12-05', 'text', 'x', 'as first said', X'20', X'20', 'e'),
             (3, X'30', 'to-u', 0, '2026-12-06', 'text', 'x', 'read', X'20', X'20', 'u');
         INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at) VALUES
             (1, X'10', 'p', 'text', 'older', 1, 0), (3, X'20', 'p', 'text', 'newer', 2, 0),
             (1, X'10', 'q', 'text', 'newer', 2, 0), (3, X'20', 'q', 'text', 'older', 1, 0),
             (2, X'10', 'r', 'text', 'newer', 2, 0), (2, X'20', 'r', 'text', 'older', 1, 0),
             (1, X'10', 's', 'text', 'same', 2, 0), (3, X'20', 's', 'text', 'same', 2, 0),
             (2, X'10', 'v', 'text', 'same', 2, 0), (2, X'20', 'v', 'text', 'same', 2, 0);
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at) VALUES
             (3, '2026-12-04', 1, 'a.md', X'00', 'x'), (3, '2026-12-05', 1, 'b.md', X'00', 'x'),
             (2, '2026-12-04', 1, 'g.md', X'00', 'x');",
    );

    readdress(&store);

    let conn = Connection::open(data.path().join(files::STORE)).unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(
        rows(
            "SELECT msg_id || ' ' || chat || ' ' || state || ' ' || coalesce(text, '-')
             FROM wa_lines WHERE msg_id IN ('d', 'e', 'n', 't', 'u') ORDER BY msg_id"
        ),
        // Of two deleted, the one that was a line, so it is still shown as deleted.
        [
            "d 3 deleted ",
            "e 3 edited edited",
            "n 3 edited newer",
            "t 3 deleted ",
            "u 3 live read"
        ]
    );
    assert_eq!(
        rows("SELECT msg_id || ' ' || chat || ' ' || text FROM wa_pending ORDER BY msg_id"),
        [
            "p 3 newer",
            "q 3 newer",
            "r 2 newer",
            "s 3 same",
            "v 2 same"
        ]
    );
    assert_eq!(
        rows("SELECT msg_id FROM wa_lines WHERE quote IS NOT NULL"),
        ["to-u"]
    );
    // The notes had the words of what the pair took away.
    assert_eq!(
        rows("SELECT chat || ' ' || day || ' ' || path FROM wa_withdrawn ORDER BY chat, day"),
        [
            "2 2026-12-04 g.md",
            "3 2026-12-04 a.md",
            "3 2026-12-05 b.md"
        ]
    );
}

/// The daemon lists the days, purges, then forgets them: one that changed in between still has
/// something to purge.
#[test]
fn a_day_changed_since_it_was_listed_is_not_forgotten() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_withdrawn(chat, day, path)
             VALUES (7, '2026-12-04', 'a.md'), (9, '2026-12-04', 'b.md');",
    );
    let listed = store.wa_withdrawn("v").unwrap();
    assert_eq!(listed.len(), 2);

    let of = WaNamed {
        chats: [&[0x0a], &[0x0a]],
        senders: [&[1], &[1]],
        msg_id: "M",
    };
    store
        .wa_write(|tx| {
            tx.change(
                &of,
                WaChange::Delete {
                    kind: DELETED,
                    utc_offset: 0,
                },
                1,
            )
        })
        .unwrap();
    store.wa_forgot_withdrawn(&listed).unwrap();

    let left: Vec<i64> = store
        .wa_withdrawn("v")
        .unwrap()
        .iter()
        .map(|d| d.0)
        .collect();
    assert_eq!(left, [] as [i64; 0], "the changed day waits to be written");
    let marks: Vec<i64> = {
        let conn = Connection::open(data.path().join(files::STORE)).unwrap();
        let mut st = conn.prepare("SELECT chat FROM wa_withdrawn").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(marks, [7]);
}

/// A day brain does not write is purged once, and again when more is taken back, also what was
/// taken while the daemon was purging what it had listed.
#[test]
fn a_left_alone_day_withdrawn_again_since_listed_is_purged_again() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (7, X'01', 'M2', 0, '2026-12-04', 'text', 'x');
         UPDATE wa_days SET stopped = 1 WHERE chat = 7;",
    );
    let delete = |msg_id| {
        let of = WaNamed {
            chats: [&[0x0a], &[0x0a]],
            senders: [&[1], &[1]],
            msg_id,
        };
        store
            .wa_write(|tx| {
                tx.change(
                    &of,
                    WaChange::Delete {
                        kind: DELETED,
                        utc_offset: 0,
                    },
                    1,
                )
            })
            .unwrap();
    };
    let owed = || store.wa_withdrawn("v").unwrap().len();
    delete("M");
    let listed = store.wa_withdrawn("v").unwrap();

    delete("M2");
    store.wa_forgot_withdrawn(&listed).unwrap();

    assert_eq!(owed(), 1, "what was taken since is still to be purged");
    let listed = store.wa_withdrawn("v").unwrap();
    store.wa_forgot_withdrawn(&listed).unwrap();
    assert_eq!(owed(), 0, "and once purged, is not purged again");
}

/// A held chat let back in while the daemon purges its day has the day still to be written, so
/// the mark stays, owed even if the chat is held again before then.
#[test]
fn a_day_let_back_in_since_it_was_listed_is_still_owed_its_purge() {
    let (data, store) = wa_two_chats();
    let hold = "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person');";
    execute(data.path(), hold);
    execute(
        data.path(),
        "INSERT INTO wa_withdrawn(chat, day, path) VALUES (7, '2026-12-04', 'a.md');",
    );
    let listed = store.wa_withdrawn("v").unwrap();

    execute(
        data.path(),
        "DELETE FROM wa_holds; INSERT INTO wa_stale(chat, day) VALUES (7, '2026-12-04');",
    );
    store.wa_forgot_withdrawn(&listed).unwrap();
    execute(data.path(), hold);

    assert_eq!(store.wa_withdrawn("v").unwrap().len(), 1);
}

/// A hold takes its chat's marks while the daemon purges what it listed. A mark made after that
/// is another one, which that purge does not answer for.
#[test]
fn a_mark_gone_since_it_was_listed_lends_no_other_its_place() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "UPDATE wa_days SET stopped = 1;
         INSERT INTO wa_withdrawn(chat, day, path) VALUES (7, '2026-12-04', 'a.md');",
    );
    let listed = store.wa_withdrawn("v").unwrap();

    hold_chat(&store, &[0x0a]);
    let of = WaNamed {
        chats: [&[0x0b], &[0x0b]],
        senders: [&[1], &[1]],
        msg_id: "M",
    };
    let delete = WaChange::Delete {
        kind: DELETED,
        utc_offset: 0,
    };
    store.wa_write(|tx| tx.change(&of, delete, 1)).unwrap();
    store.wa_forgot_withdrawn(&listed).unwrap();

    assert_eq!(store.wa_withdrawn("v").unwrap().len(), 1);
}

/// A day nothing was written for leaves nothing to purge, and another vault's days are not this
/// one's.
#[test]
fn only_a_written_day_of_the_vault_is_marked_as_having_withdrawn_words() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "UPDATE wa_days SET note_path = '' WHERE chat = 7",
    );
    for chat in [0x0a, 0x0b] {
        let hash = [chat];
        let of = WaNamed {
            chats: [&hash, &hash],
            senders: [&[1], &[1]],
            msg_id: "M",
        };
        store
            .wa_write(|tx| {
                tx.change(
                    &of,
                    WaChange::Delete {
                        kind: DELETED,
                        utc_offset: 0,
                    },
                    1,
                )
            })
            .unwrap();
    }
    execute(data.path(), "DELETE FROM wa_stale");

    let marked = store.wa_withdrawn("v").unwrap();

    let paths: Vec<&str> = marked.iter().map(|(_, path)| path.as_str()).collect();
    assert_eq!(paths, ["b.md"]);
    assert_eq!(store.wa_withdrawn("w").unwrap(), []);
}

/// A pair that finds nothing under the linked id says so, and the caller leaves the log be.
#[test]
fn a_pair_says_whether_anything_was_kept_under_the_linked_id() {
    let line = "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, sender_name, text,
                    quote_chat, quote_author)
                VALUES (3, X'30', 'x', 0, '2026-12-04', 'text', 'Ana', 'x'";
    for (case, kept) in [
        (String::new(), false),
        (
            "UPDATE wa_chats SET jid_hash = X'10' WHERE id = 3;".to_owned(),
            true,
        ),
        (
            "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (3, X'10', 'x', 0, '2026-12-04', 'text', 'x');"
                .to_owned(),
            true,
        ),
        (format!("{line}, X'30', X'10');"), true),
        (format!("{line}, X'10', X'30');"), true),
        (
            "INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
             VALUES (3, X'10', 'x', 'text', 'x', 0, 0);"
                .to_owned(),
            true,
        ),
    ] {
        let (data, store) = wa_linked();
        execute(
            data.path(),
            &format!(
                "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                     VALUES (3, 'v', X'30', 'Ana', 0);
                 {case}"
            ),
        );

        let said = store
            .wa_write(|tx| tx.readdress(&[0x10], &[0x20], "lid", "number"))
            .unwrap();

        assert_eq!(said, kept, "{case}");
    }
}

/// Every look of the daemon's asks, so one with nothing to drop takes no turn to write.
#[test]
fn expiring_nothing_waits_for_no_writer() {
    let (data, store) = wa_two_chats();
    let writer = Connection::open(data.path().join(files::STORE)).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    store.wa_expire_pending(at(0)).unwrap();
}

/// A chat brain has made something of, or one either address of which is held, stays where it is.
#[test]
fn a_linked_ids_chat_with_notes_or_a_hold_is_not_moved() {
    let chat = "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                VALUES (3, 'v', X'20', 'Ana', 0);";
    for made in [
        format!("{chat} INSERT INTO wa_folders(vault, dir, jid_hash) VALUES ('v', 'x', X'10')"),
        format!(
            "{chat} INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, 'a.md', X'00', 'x')"
        ),
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'10', 'person')".to_string(),
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'20', 'person')".to_string(),
    ] {
        let (data, store) = wa_linked_id();
        execute(data.path(), &made);

        readdress(&store);

        assert_eq!(chats_of(data.path())[0].1, [0x10], "{made}");
        assert_eq!(lines_of(data.path())[0].0, 1, "{made}");
    }
}

/// A message of a linked id's person says the pair every time, so one already known writes
/// nothing.
#[test]
fn a_pair_already_known_rewrites_nothing() {
    let (data, store) = wa_linked_id();
    execute(data.path(), "INSERT INTO wa_contacts VALUES (X'20', 'Ana')");
    readdress(&store);
    execute(
        data.path(),
        "CREATE TRIGGER line_written BEFORE UPDATE ON wa_lines
             BEGIN SELECT RAISE(ABORT, 'a line was written again'); END;
         CREATE TRIGGER chat_written BEFORE UPDATE ON wa_chats
             BEGIN SELECT RAISE(ABORT, 'a chat was written again'); END;",
    );

    readdress(&store);
}

#[test]
fn unreadable_lines_are_counted_but_a_held_chats_are_not() {
    let (data, store) = wa_linked_id();
    assert_eq!(store.wa_unreadable().unwrap(), 0);
    execute(data.path(), "UPDATE wa_lines SET kind = 'unreadable'");
    assert_eq!(store.wa_unreadable().unwrap(), 2);

    execute(
        data.path(),
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'10', 'person')",
    );

    assert_eq!(store.wa_unreadable().unwrap(), 1);
}

/// The holds on record, as the store's own file says them.
fn holds_of(data: &Path) -> Vec<(Vec<u8>, String)> {
    let conn = Connection::open(data.join(files::STORE)).unwrap();
    let mut st = conn
        .prepare("SELECT jid_hash, held_by FROM wa_holds ORDER BY jid_hash, held_by")
        .unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// The person holds `hash`, under a name hash of `[7; 32]` when brain has a chat of that name.
fn hold_as_asked(store: &Store, hash: &[u8], by: HeldBy) {
    store
        .wa_destroy(|tx| tx.hold(hash, by, Delete::OnAYes, at(1), &|_| [7; 32]))
        .unwrap();
}

/// A store with a linked account and Ana's chat, a note of hers written, and a copy of that.
fn ana_copied(f: &Fixture) {
    f.put("a.md", "alpha\n");
    pass(f);
    execute(
        f.data.path(),
        "INSERT INTO wa_account(id, vault, state, reviewed) SELECT 1, id, 'linked', 1 FROM vaults;
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'Ana', 0 FROM vaults;
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, 'a.md', X'00', 'x');",
    );
    store::copy_today(f.data.path(), day(0)).unwrap();
}

/// A hold made since the copy is in the file beside the store, so the copy brings back the chat
/// and the hold on it, and one on a chat brain had nothing of. What the copy has of Ana waits for a
/// yes, as it does when brain finds a held chat's folder; nothing of the other is asked.
#[test]
fn a_hold_made_since_the_copy_is_kept_after_a_restore() {
    let f = Fixture::new();
    ana_copied(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    hold_as_asked(&store, &[0x0b], HeldBy::Crm);
    drop(store);
    lose_store(&f);

    store::restore(f.data.path(), day(9)).unwrap();

    // Held before anyone opens the store, so no reader finds the chat's notes unheld.
    let held = vec![
        (vec![0x0a], "person".to_string()),
        (vec![0x0b], "crm".to_string()),
    ];
    assert_eq!(holds_of(f.data.path()), held);
    let store = Store::open(f.data.path()).unwrap();
    assert_eq!(
        chats_of(f.data.path()),
        [(1, vec![0x0a], "Ana".to_string())]
    );
    assert!(store.wa_chats().unwrap().is_empty());
    let asked = store.wa_deletes_asked().unwrap();
    let asked: Vec<(Option<&str>, &[u8])> = asked
        .iter()
        .map(|(chat, hash)| (chat.as_ref().map(|c| c.name.as_str()), hash.as_slice()))
        .collect();
    assert_eq!(asked, [(Some("Ana"), &[0x0a][..])]);
    // The hash of its name came back with it, so an unhold can name it.
    let named = store.wa_read(|tx| tx.held_named(&[7; 32])).unwrap();
    assert_eq!(named, [vec![0x0a]]);
}

/// The paths a vault owes a delete of, whether the file is gone or not.
fn day_notes_queued(f: &Fixture, store: &Store) -> Vec<String> {
    let vault: String = one(&f.store(), "SELECT id FROM vaults", []);
    let queued = store.wa_purges(&vault).unwrap();
    queued.into_iter().map(|(_, path, _)| path).collect()
}

/// What a copy knows brain wrote of Ana's is still known after the restore, so each door that
/// deletes what brain wrote (a window's yes for a hold, a hold that deletes at once, the yes of an
/// unlink's erase) queues her day note. The restore forgets only what the file held, not that
/// brain wrote it.
#[test]
fn a_day_note_a_copy_knew_is_deleted_by_a_yes_to_a_hold_made_since() {
    let f = Fixture::new();
    ana_copied(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    drop(store);
    lose_store(&f);
    store::restore(f.data.path(), day(9)).unwrap();
    let store = Store::open(f.data.path()).unwrap();
    assert_eq!(day_notes_queued(&f, &store), [] as [&str; 0]);

    store.wa_answer_delete(&[vec![0x0a]], true, at(10)).unwrap();

    assert_eq!(day_notes_queued(&f, &store), ["_archive/a.md", "a.md"]);
}

#[test]
fn a_day_note_a_copy_knew_is_deleted_by_a_hold_that_deletes_at_once() {
    let f = Fixture::new();
    ana_copied(&f);
    lose_store(&f);
    store::restore(f.data.path(), day(9)).unwrap();
    let store = Store::open(f.data.path()).unwrap();

    store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::Now, at(10), &|_| [0; 32]))
        .unwrap();

    assert_eq!(day_notes_queued(&f, &store), ["_archive/a.md", "a.md"]);
}

#[test]
fn a_day_note_a_copy_knew_is_deleted_by_a_yes_to_an_unlinks_erase() {
    let f = Fixture::new();
    ana_copied(&f);
    lose_store(&f);
    store::restore(f.data.path(), day(9)).unwrap();
    execute(f.data.path(), "UPDATE wa_account SET request = 'erase'");
    let store = Store::open(f.data.path()).unwrap();

    store.wa_answer_erase(true, at(10)).unwrap();

    assert_eq!(day_notes_queued(&f, &store), ["_archive/a.md", "a.md"]);
}

/// A day the copy knew only as about to be written may have its file, written after the copy, so
/// it is as much brain's as one written.
#[test]
fn a_day_note_a_copy_knew_as_about_to_be_written_is_deleted_by_a_hold_after_a_restore() {
    let f = Fixture::new();
    ana_copied(&f);
    execute(
        f.data.path(),
        "UPDATE wa_days SET wrote_hash = X'', claim_hash = X'01'",
    );
    store::copy_today(f.data.path(), day(1)).unwrap();
    lose_store(&f);
    store::restore(f.data.path(), day(9)).unwrap();
    let store = Store::open(f.data.path()).unwrap();

    store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::Now, at(10), &|_| [0; 32]))
        .unwrap();

    assert_eq!(day_notes_queued(&f, &store), ["_archive/a.md", "a.md"]);
}

/// A day whose file brain found to be the person's has an empty hash, and the restore leaves it
/// so: no door queues a file brain never wrote.
#[test]
fn a_file_of_the_persons_that_stood_in_a_days_place_is_queued_by_no_door_after_a_restore() {
    let f = Fixture::new();
    ana_copied(&f);
    execute(f.data.path(), "UPDATE wa_days SET wrote_hash = X''");
    store::copy_today(f.data.path(), day(1)).unwrap();
    lose_store(&f);
    store::restore(f.data.path(), day(9)).unwrap();
    execute(f.data.path(), "UPDATE wa_account SET request = 'erase'");
    let store = Store::open(f.data.path()).unwrap();
    store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::Now, at(10), &|_| [0; 32]))
        .unwrap();

    store.wa_answer_erase(true, at(11)).unwrap();

    assert_eq!(day_notes_queued(&f, &store), [] as [&str; 0]);
}

/// A folder found by its mark is claimed once, so a delete the person said no to is not asked
/// about again as another folder is found. One found under a name on record already, as two
/// folders a case apart are, changes nothing.
#[test]
fn a_found_folder_is_claimed_once() {
    let f = Fixture::new();
    pass(&f);
    execute(
        f.data.path(),
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person'), (X'0B', 'person')",
    );
    let store = Store::open(f.data.path()).unwrap();
    let vault: String = one(&f.store(), "SELECT id FROM vaults", []);
    let found = |dir: &str, whose: u8| {
        let mark = folder_mark(&[whose]);
        store
            .wa_write(|tx| tx.found_folder(&vault, dir, &mark))
            .unwrap();
    };
    found("Ana", 0x0a);
    execute(f.data.path(), "UPDATE wa_holds SET delete_pending = 0");

    found("Ben", 0x0b);
    found("ana", 0x0a);

    let asked: String = one(
        &f.store(),
        "SELECT group_concat(hex(jid_hash)) FROM wa_holds WHERE delete_pending",
        [],
    );
    assert_eq!(asked, "0B");
    let folders: i64 = one(&f.store(), "SELECT count(*) FROM wa_folders", []);
    assert_eq!(folders, 2);
}

/// With no copy to bring back, or with no sign a store was ever made, the store brain starts holds
/// what the file beside the old one says, and the print of the Names key they were taken under.
#[test]
fn a_fresh_store_holds_what_the_file_says() {
    for marked in [true, false] {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        pass(&f);
        let store = Store::open(f.data.path()).unwrap();
        store.set_meta(NAMES_PRINT, "a print").unwrap();
        hold_as_asked(&store, &[0x0a], HeldBy::Person);
        hold_as_asked(&store, &[0x0b], HeldBy::Crm);
        drop(store);
        let made = f.data.path().join(files::MADE);
        match marked {
            true => fs::write(made, "").unwrap(),
            false => drop(fs::remove_file(made)),
        }
        lose_store(&f);

        brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();

        let held = vec![
            (vec![0x0a], "person".to_string()),
            (vec![0x0b], "crm".to_string()),
        ];
        assert_eq!(holds_of(f.data.path()), held, "marked {marked}");
        let store = Store::open(f.data.path()).unwrap();
        assert_eq!(
            store.meta(NAMES_PRINT).unwrap().as_deref(),
            Some("a print"),
            "marked {marked}"
        );
    }
}

/// An unhold takes the entry out of the file, so a store lost after it holds nothing of that chat.
#[test]
fn an_unhold_takes_its_hold_out_of_the_file() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    hold_as_asked(&store, &[0x0b], HeldBy::Person);
    let file = || fs::read_to_string(f.data.path().join(files::HOLDS)).unwrap();
    assert!(file().contains("\nhold 0a person"), "{}", file());
    store
        .wa_write(|tx| tx.ask_lift(&[vec![0x0a]], HeldBy::Person, None, at(2)))
        .unwrap();
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();
    assert!(!file().contains("\nhold 0a person"), "{}", file());
    assert!(file().contains("\nhold 0b person"), "{}", file());
    store
        .wa_write(|tx| tx.ask_lift(&[vec![0x0b]], HeldBy::Person, None, at(3)))
        .unwrap();
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();
    // The last one too: the file says none.
    assert_eq!(file(), "");
    drop(store);
    lose_store(&f);

    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();

    assert_eq!(holds_of(f.data.path()), []);
}

/// A limit: with the file gone as well as the store, nothing says what was held.
#[test]
fn a_store_and_its_file_both_lost_hold_nothing() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    drop(store);
    fs::remove_file(f.data.path().join(files::HOLDS)).unwrap();
    lose_store(&f);

    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();

    assert_eq!(holds_of(f.data.path()), []);
}

/// A limit: a copy made while a chat was held brings the hold back, though it was lifted since.
#[test]
fn a_hold_lifted_since_the_copy_is_held_again_after_a_restore() {
    let f = Fixture::new();
    ana_copied(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    store::copy_today(f.data.path(), day(1)).unwrap();
    store
        .wa_write(|tx| tx.ask_lift(&[vec![0x0a]], HeldBy::Person, None, at(2)))
        .unwrap();
    let lifts = store.wa_lifts(at(0)).unwrap();
    store.wa_answer_lift(&lifts, true).unwrap();
    assert_eq!(holds_of(f.data.path()), []);
    drop(store);
    lose_store(&f);

    store::restore(f.data.path(), day(9)).unwrap();

    assert_eq!(
        holds_of(f.data.path()),
        [(vec![0x0a], "person".to_string())]
    );
}

/// What the file holds that the store lacks is held, and asked about; a hold the store has, whose
/// delete the person said no to, is not asked about again at the next open.
#[test]
fn a_no_to_a_delete_is_not_asked_again_at_the_next_open() {
    let f = Fixture::new();
    ana_copied(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    hold_as_asked(&store, &[0x0b], HeldBy::Person);
    store.wa_answer_delete(&[vec![0x0a]], false, at(2)).unwrap();
    assert_eq!(store.wa_deletes_asked().unwrap().len(), 0);
    // The store lacks the other, as it does after a restore.
    execute(f.data.path(), "DELETE FROM wa_holds WHERE jid_hash = X'0B'");
    drop(store);

    let store = Store::open(f.data.path()).unwrap();

    assert_eq!(holds_of(f.data.path()).len(), 2);
    assert_eq!(store.wa_deletes_asked().unwrap().len(), 0);
}

/// What the store had of a chat the file brings a hold back on, with nothing waiting for a yes,
/// goes at once, and from the log too.
#[test]
fn a_hold_brought_back_for_a_chat_with_nothing_to_delete_takes_its_name_at_once() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    execute(
        f.data.path(),
        "INSERT INTO wa_account(id, vault, state, reviewed) SELECT 1, id, 'linked', 1 FROM vaults;
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'quokka-private', 0 FROM vaults;",
    );
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    drop(store);
    execute(
        f.data.path(),
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 2, id, X'0A', 'quokka-private', 0 FROM vaults;
         DELETE FROM wa_holds;",
    );
    assert!(on_disk(f.data.path(), "quokka-private"));

    // Held open, so the log is the one the open left.
    let _store = Store::open(f.data.path()).unwrap();

    assert_eq!(holds_of(f.data.path()).len(), 1);
    assert_eq!(chats_of(f.data.path()), []);
    assert!(!on_disk(f.data.path(), "quokka-private"));
}

/// A write that changes no hold leaves the file as it is.
#[test]
fn a_write_that_changes_no_hold_leaves_the_file_alone() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    let long_ago = std::time::UNIX_EPOCH;
    brain_platform::fs::set_modified(f.data.path(), Path::new(files::HOLDS), long_ago).unwrap();

    store.wa_write(|_| Ok(())).unwrap();
    Store::open(f.data.path()).unwrap();

    let file = f.data.path().join(files::HOLDS);
    assert_eq!(fs::metadata(file).unwrap().modified().unwrap(), long_ago);
}

/// A hold is not made, and so not promised, while the file cannot take it.
#[test]
fn a_hold_the_file_cannot_take_is_not_made() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    // A folder where the file goes: nothing can be put there.
    fs::create_dir(f.data.path().join(files::HOLDS)).unwrap();

    let err = store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::Now, at(1), &|_| [7; 32]))
        .unwrap_err();

    assert!(!format!("{err:#}").is_empty());
    assert_eq!(holds_of(f.data.path()), []);
}

/// The file says what the store keeps for a hold and no more: hashes, who holds, and the print of
/// the Names key. Owner-only, beside the store and outside its copies.
#[test]
fn the_file_holds_hashes_and_who_held_and_is_private() {
    let f = Fixture::new();
    ana_copied(&f);
    let store = Store::open(f.data.path()).unwrap();
    store.set_meta(NAMES_PRINT, "fe01").unwrap();
    store
        .wa_destroy(|tx| tx.hold(&[0x0a], HeldBy::Person, Delete::Now, at(1), &|_| [0x5c; 32]))
        .unwrap();
    hold_as_asked(&store, &[0x0b], HeldBy::Crm);

    let file = f.data.path().join(files::HOLDS);
    let text = fs::read_to_string(&file).unwrap();

    let name = "5c".repeat(32);
    assert_eq!(
        text,
        format!("brain whatsapp holds\nnames fe01\nhold 0a person {name}\nhold 0b crm -\n")
    );
    assert!(!text.contains("Ana"));
    assert_eq!(file.parent(), Some(f.data.path()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let copies = f.data.path().join(files::COPIES);
    let in_copies = fs::read_dir(copies).unwrap().any(|e| {
        let name = e.unwrap().file_name();
        name.to_string_lossy().contains("holds")
    });
    assert!(!in_copies);
}

/// The store and the file may disagree, a hold lifted in the store only by a restore, or one made
/// whose file was lost, and the held side wins both ways at the next open.
#[test]
fn a_hold_either_side_lacks_is_put_back_at_the_next_open() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let store = Store::open(f.data.path()).unwrap();
    hold_as_asked(&store, &[0x0a], HeldBy::Person);
    let file = f.data.path().join(files::HOLDS);
    let kept = fs::read(&file).unwrap();

    // The store lacks it.
    execute(f.data.path(), "DELETE FROM wa_holds");
    Store::open(f.data.path()).unwrap();
    assert_eq!(
        holds_of(f.data.path()),
        [(vec![0x0a], "person".to_string())]
    );

    // The file lacks it.
    fs::remove_file(&file).unwrap();
    Store::open(f.data.path()).unwrap();
    assert_eq!(fs::read(&file).unwrap(), kept);

    // Neither is told of the other when they agree: opening waits for no writer.
    let writer = Connection::open(f.data.path().join(files::STORE)).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    Store::open(f.data.path()).unwrap();
}

/// A file that cannot be read is no empty one: brain says so and goes no further.
#[test]
fn a_file_that_is_not_the_holds_is_an_error_and_is_left_as_it_is() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    let file = f.data.path().join(files::HOLDS);
    let head = "brain whatsapp holds\n";
    for bad in [
        "hold 0a person -\n".to_string(),
        format!("{head}hold zz person -\n"),
        format!("{head}hold +f person -\n"),
        format!("{head}hold 0a person 5\n"),
        format!("{head}hold 0a nobody -\n"),
        format!("{head}hold 0a person\n"),
        format!("{head}something else\n"),
    ] {
        fs::write(&file, &bad).unwrap();

        let err = Store::open(f.data.path())
            .err()
            .expect("an unreadable file");

        assert!(format!("{err:#}").contains(files::HOLDS), "{bad}: {err:#}");
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    }
}

/// What a copy holds of the session, of what was said and of the ids still to be looked up is not
/// brought back, and nothing renders until the person has seen the hold screen again. A held chat
/// stays held.
#[test]
fn a_restored_store_has_no_session_lines_or_parked_edits_and_is_not_reviewed() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    execute(
        f.data.path(),
        "INSERT INTO wa_account(id, vault, state, reviewed) SELECT 1, id, 'linked', 1 FROM vaults;
         INSERT INTO wa_session VALUES (X'01', CAST('quokka-session-bytes' AS BLOB));
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'Ana', 0 FROM vaults;
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (1, X'0A', 'M', 0, '2026-12-04', 'text', 'quokka-secret-words');
         INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
             VALUES (1, X'0A', 'N', 'text', 'quokka-secret-edit', 0, 0);
         INSERT INTO wa_pending_lids VALUES (X'0D', X'0D', 'x', 0);
         INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0C', 'person');
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, claim_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, 'a.md', X'00', X'01', 'x');",
    );
    store::copy_today(f.data.path(), day(0)).unwrap();
    lose_store(&f);

    store::restore(f.data.path(), day(9)).unwrap();

    let c = f.store();
    for table in ["wa_session", "wa_lines", "wa_pending", "wa_pending_lids"] {
        let n: i64 = one(&c, &format!("SELECT count(*) FROM {table}"), []);
        assert_eq!(n, 0, "{table}");
    }
    for words in [
        "quokka-session-bytes",
        "quokka-secret-words",
        "quokka-secret-edit",
    ] {
        assert!(!on_disk(f.data.path(), words), "{words}");
    }
    let store = Store::open(f.data.path()).unwrap();
    assert!(!account_of(&store).reviewed);
    assert!(store.wa_read(|tx| tx.held(&[0x0c])).unwrap());
    assert_eq!(
        chats_of(f.data.path()),
        [(1, vec![0x0a], "Ana".to_string())]
    );
    // The lines of a written day are gone, so its file is no longer one brain may write over: the
    // day says brain wrote it with a hash that no file has.
    let hashes: String = one(&c, "SELECT hex(wrote_hash) FROM wa_days", []);
    assert_eq!(hashes, "00");
    let claimed = "SELECT count(*) FROM wa_days WHERE claim_hash IS NOT NULL";
    let claims: i64 = one(&c, claimed, []);
    assert_eq!(claims, 0);
}

/// The days waiting to be rendered, as `chat day`.
fn stale(store: &Store) -> Vec<String> {
    let days = store.wa_stale("v").unwrap();
    days.iter()
        .map(|(chat, day)| format!("{chat} {day}"))
        .collect()
}

fn rendered(store: &Store) {
    for (chat, day) in store.wa_stale("v").unwrap() {
        store.wa_write(|tx| tx.rendered(chat, day)).unwrap();
    }
    assert!(stale(store).is_empty());
}

fn heard<'a>(chat: i64, msg_id: &'a str, day: &str) -> WaLine<'a> {
    WaLine {
        chat,
        sender: &[0x01],
        msg_id,
        at: at(0),
        day: day.parse().unwrap(),
        utc_offset: 0,
        sender_name: "Pat",
        kind: "text",
        text: Some("words"),
        quote: None,
        media_ref: None,
    }
}

/// A hold keeps lines and quotes out of notes while it stands, so lifting it marks every day it
/// filtered: of its own chat, of what its address wrote, and of what quotes it. The next day's
/// header links such a day.
#[test]
fn lifting_a_hold_marks_the_days_it_filtered() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "UPDATE wa_account SET reviewed = 1;
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group) VALUES (11, 'v', X'50', 'Bo', 0);
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, quote_chat, quote_author) VALUES
             (11, X'01', 'own', 0, '2026-11-14', 'text', NULL, NULL),
             (9, X'01', 'apart', 0, '2026-11-11', 'text', NULL, NULL),
             (9, X'01', 'author', 0, '2026-11-08', 'text', X'0B', X'50'),
             (9, X'01', 'chat', 0, '2026-11-05', 'text', X'50', X'01'),
             (9, X'01', 'next', 0, '2026-11-02', 'text', NULL, NULL),
             (9, X'50', 'sent', 0, '2026-11-01', 'text', NULL, NULL),
             (9, X'50', 'again', 0, '2026-11-01', 'text', NULL, NULL);
         INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'50', 'crm');",
    );
    rendered(&store);
    store
        .wa_write(|tx| tx.ask_lift(&[vec![0x50]], HeldBy::Crm, None, at(1)))
        .unwrap();
    let lifts = store.wa_lifts(at(0)).unwrap();

    store.wa_answer_lift(&lifts, true).unwrap();

    assert_eq!(
        stale(&store),
        [
            "11 2026-11-14",
            "9 2026-11-08",
            "9 2026-11-05",
            "9 2026-11-02",
            "9 2026-11-01"
        ]
    );
}

/// Whichever write changes what a day note is rendered from, the day is waiting to be rendered.
#[test]
fn a_change_to_what_a_day_is_rendered_from_marks_it() {
    let (data, store) = wa_two_chats();
    execute(data.path(), "UPDATE wa_account SET reviewed = 1");
    let after = |change: &dyn Fn(&WaTx) -> anyhow::Result<()>| {
        rendered(&store);
        store.wa_write(change).unwrap();
        stale(&store)
    };
    // A new line, newest day first. The next day's header links this one.
    assert_eq!(
        after(&|tx| tx.line(&heard(9, "a", "2026-12-05"))),
        ["9 2026-12-05"]
    );
    assert_eq!(
        after(&|tx| tx.line(&heard(9, "b", "2026-12-04"))),
        ["9 2026-12-05", "9 2026-12-04"]
    );
    // A line that came again changes nothing.
    assert!(after(&|tx| tx.line(&heard(9, "b", "2026-12-04"))).is_empty());
    // A sender's new name.
    let all = ["9 2026-12-05", "7 2026-12-04", "9 2026-12-04"];
    assert_eq!(after(&|tx| tx.name_contact(&[0x01], "Ada", true)), all);
    assert!(after(&|tx| tx.name_contact(&[0x01], "Ada", true)).is_empty());
    // A chat's new name: every day it has lines of.
    assert_eq!(
        after(&|tx| tx.name_chat(9, "Book club", "Reading")),
        ["9 2026-12-05", "9 2026-12-04"]
    );
    // A name it has already is no change.
    assert!(after(&|tx| tx.name_chat(9, "Reading", "Reading")).is_empty());
    // A line that goes: a company's hold takes its sender's out of a group.
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
         VALUES (9, X'40', 'theirs', 0, '2026-12-02', 'text')",
    );
    assert_eq!(
        after(&|tx| tx
            .hold(&[0x40], HeldBy::Crm, Delete::Now, at(1), &|_| [0; 32])
            .map(drop)),
        ["9 2026-12-02"]
    );
    // A line moved to another sender.
    execute(
        data.path(),
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
         VALUES (7, X'30', 'moved', 0, '2026-12-01', 'text')",
    );
    assert_eq!(
        after(&|tx| tx.readdress(&[0x30], &[0x31], "30", "31").map(drop)),
        ["7 2026-12-01"]
    );
    // A day brain forgot it had written.
    assert_eq!(
        after(&|tx| tx.drop_part(9, "2026-12-04".parse()?, 1)),
        ["9 2026-12-04"]
    );
}

/// A write that settles its own conflicts must not fail on a day that is waiting already: what
/// could not be read comes again while its day still waits.
#[test]
fn a_waiting_day_is_marked_again_without_failing_the_write() {
    let (data, store) = wa_two_chats();
    execute(data.path(), "UPDATE wa_account SET reviewed = 1");
    let unread = WaLine {
        kind: "unreadable",
        ..heard(9, "u", "2026-12-04")
    };

    store
        .wa_write(|tx| {
            tx.line(&unread)?;
            tx.line(&heard(9, "v", "2026-12-05"))?;
            tx.line(&heard(9, "u", "2026-12-04"))
        })
        .unwrap();

    assert_eq!(stale(&store), ["9 2026-12-05", "9 2026-12-04"]);
}

/// A day waits while brain may not render it, and a chat brain deletes waits for nothing.
#[test]
fn a_day_that_may_not_be_rendered_is_not_listed() {
    let (data, store) = wa_two_chats();
    store
        .wa_write(|tx| {
            tx.line(&heard(7, "n", "2026-12-04"))?;
            tx.line(&heard(9, "n", "2026-12-04"))
        })
        .unwrap();
    assert!(stale(&store).is_empty(), "nothing before the review");
    execute(data.path(), "UPDATE wa_account SET reviewed = 1");
    let both = ["7 2026-12-04", "9 2026-12-04"];
    assert_eq!(stale(&store), both);
    assert!(store.wa_stale("w").unwrap().is_empty(), "another vault");

    execute(
        data.path(),
        "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person')",
    );
    assert_eq!(stale(&store), ["9 2026-12-04"], "a held chat");
    execute(
        data.path(),
        "UPDATE wa_days SET held_words = 1 WHERE chat = 9",
    );
    assert!(stale(&store).is_empty(), "a day with held words");
    execute(
        data.path(),
        "DELETE FROM wa_holds; UPDATE wa_days SET held_words = 0",
    );
    assert_eq!(stale(&store), both, "kept for later");

    hold_chat(&store, &[0x0A]);
    hold_chat(&store, &[0x0B]);
    let left: i64 = one(
        &Connection::open(data.path().join(files::STORE)).unwrap(),
        "SELECT count(*) FROM wa_stale",
        [],
    );
    assert_eq!(left, 0, "nothing waits for a chat that is gone");
}

/// Stopping, forgetting, keeping out, letting in and listing reach no other day's rows and no
/// other vault's folders, queue or records.
#[test]
fn a_days_writes_reach_no_other_day_and_no_other_vault() {
    let (data, store) = wa_two_chats();
    execute(
        data.path(),
        "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/w', 'inbox', 0);
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             VALUES (5, 'w', X'0C', 'Other', 0);
         INSERT INTO wa_folders(vault, dir, jid_hash) VALUES ('w', 'Other', X'0C');
         INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, resume_asked,
             rendered_at) VALUES
             (7, '2026-12-05', 1, 'c.md', X'00', 0, 1, 'x'),
             (7, '2026-12-03', 1, 'd.md', X'00', 1, 0, 'x'),
             (5, '2026-12-04', 1, 'a.md', X'00', 1, 1, 'x');
         INSERT INTO wa_purge(vault, path, queued_at) VALUES ('w', 'a.md', 'x');
         INSERT INTO sources(id, vault, kind, name, path) VALUES
             (91, 'v', 'home', 'mine', '/v'), (92, 'w', 'home', 'theirs', '/w');
         INSERT INTO notes(id, source, path, size, mtime_ns, file_hash, words_hash, here,
             first_seen) VALUES
             ('mine', 91, 'moved.md', 1, 1, X'00', X'00', 1, 'x'),
             ('theirs', 92, 'moved.md', 1, 1, X'00', X'00', 1, 'x'),
             ('other', 91, 'else.md', 1, 1, X'00', X'00', 1, 'x');
         INSERT INTO history(note, at, what, old_path, new_path, who) VALUES
             ('mine', 'x', 'moved', 'a.md', 'moved.md', 'pass'),
             ('theirs', 'x', 'moved', 'a.md', 'moved.md', 'pass'),
             ('other', 'x', 'moved', 'b.md', 'else.md', 'pass');",
    );
    let rows = |sql: &str| -> Vec<String> {
        let conn = Connection::open(data.path().join(files::STORE)).unwrap();
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let day = |day: &str| day.parse().unwrap();
    let kept = "SELECT note FROM wa_kept ORDER BY note";

    store
        .wa_write(|tx| {
            assert!(tx.dirs("v")?.is_empty());
            assert!(tx.queued("v")?.is_empty());
            tx.keep_moved("v", "a.md")
        })
        .unwrap();
    assert_eq!(rows(kept), ["mine"]);
    execute(data.path(), "INSERT INTO wa_kept(note) VALUES ('theirs')");
    store.wa_write(|tx| tx.unkeep("v", "moved.md")).unwrap();
    assert_eq!(rows(kept), ["theirs"]);

    let listed = |days: Vec<brain_index::whatsapp::WaStopped>| -> Vec<String> {
        days.iter()
            .map(|d| format!("{} {}", d.chat, d.day))
            .collect()
    };
    assert_eq!(listed(store.wa_resumable("v").unwrap()), ["7 2026-12-03"]);
    assert_eq!(store.wa_resumes("v").unwrap(), [(7, day("2026-12-05"))]);
    store
        .wa_write(|tx| tx.stop_day(7, day("2026-12-04")))
        .unwrap();
    execute(
        data.path(),
        "UPDATE wa_days SET held_words = 1 WHERE chat = 9",
    );
    // By the chat's name, then the day.
    assert_eq!(
        listed(store.wa_resumable("v").unwrap()),
        ["9 2026-12-04", "7 2026-12-03", "7 2026-12-04"]
    );

    store
        .wa_write(|tx| tx.drop_day(7, day("2026-12-04")))
        .unwrap();
    assert_eq!(
        rows("SELECT chat || ' ' || day FROM wa_days ORDER BY chat, day"),
        [
            "5 2026-12-04",
            "7 2026-12-03",
            "7 2026-12-05",
            "9 2026-12-04"
        ]
    );
}
