use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_index::callers::NewCaller;
use brain_index::db::{self, Durability, Migrations};
use brain_index::people::{
    Name, Scope, Source, Verdict, acknowledge_loss, acknowledge_loss_shown, loss_waiting,
    may_record, note_decline,
};
use brain_index::sessions::{Sessions, Switch, Which};
use brain_index::store::{self, Door, MIGRATIONS, Store, Updating};
use brain_index::{Index, activity, files, sessions, upgrade};
use brain_note::Vault;
use brain_note::floor::Tier;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::FileId;
use rusqlite::Connection;
use rusqlite::types::Value;

use crate::fold::{BRAIN_HOURS, break_table, column, paused};
use crate::{Fixture, Midnight};

const ONE: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                   CREATE TABLE t(x TEXT NOT NULL);
                   INSERT INTO t VALUES ('a');";
const TWO: &str = "INSERT INTO t VALUES ('b');";
const FIRST: &Migrations = &Migrations {
    namespace: "t",
    steps: &[("0001", ONE)],
};
const BOTH: &Migrations = &Migrations {
    namespace: "t",
    steps: &[("0001", ONE), ("0002", TWO)],
};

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
        let conn = db::open(&dir.path().join(name), FIRST, d).unwrap();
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
    drop(db::open(&path, FIRST, Durability::Full).unwrap());
    assert_eq!(
        copies(dir.path()),
        Vec::<String>::new(),
        "a first open copies nothing"
    );
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
    assert_eq!(rows(&dir.path().join("store.db.v1")), "a");
    assert_eq!(rows(&path), "a,b");
}

#[test]
fn the_copy_stays_in_the_process_that_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, FIRST, Durability::Full).unwrap());
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), ["store.db.v1"]);
}

#[test]
fn the_copy_goes_at_the_next_clean_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, FIRST, Durability::Full).unwrap());
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
    // Written before this process started, as a copy from an earlier run is.
    age(&dir.path().join("store.db.v1"));
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
    assert_eq!(copies(dir.path()), Vec::<String>::new());
}

#[test]
fn a_left_copy_does_not_block_the_next_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(db::open(&path, FIRST, Durability::Full).unwrap());
    // A run cut short left both a copy and a half-written one.
    fs::write(dir.path().join("store.db.v1"), b"old").unwrap();
    let half = format!("store.db.v1.tmp.{}", std::process::id());
    fs::write(dir.path().join(half), b"half").unwrap();
    drop(db::open(&path, BOTH, Durability::Full).unwrap());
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
    let got = db::open_existing(&path, FIRST, Durability::Full).unwrap();
    assert!(got.is_none());
    assert!(!dir.path().join("sub").exists());
}

#[test]
fn open_existing_says_what_is_there_but_cannot_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    fs::create_dir(&path).unwrap();
    assert!(db::open_existing(&path, FIRST, Durability::Full).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o700, 0o700, "the folder lost its owner's way in");
    }
}

#[cfg(unix)]
#[test]
fn open_existing_refuses_a_linked_folder() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    drop(db::open(&real.join("x.db"), FIRST, Durability::Full).unwrap());
    std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
    let path = dir.path().join("link").join("x.db");
    let e = db::open_existing(&path, FIRST, Durability::Full).unwrap_err();
    assert!(format!("{e:#}").contains("is a link"), "{e:#}");
}

#[cfg(unix)]
#[test]
fn open_existing_refuses_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.db");
    drop(db::open(&real, FIRST, Durability::Full).unwrap());
    let path = dir.path().join("x.db");
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert!(db::open_existing(&path, FIRST, Durability::Full).is_err());
}

#[cfg(unix)]
#[test]
fn open_existing_opens_a_read_only_file_to_write_and_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    drop(db::open(&path, FIRST, Durability::Full).unwrap());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    let conn = db::open_existing(&path, BOTH, Durability::Full)
        .unwrap()
        .unwrap();
    conn.execute("INSERT INTO t VALUES ('c')", []).unwrap();
    drop(conn);
    assert_eq!(rows(&path), "a,b,c");
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// Every row of what a person told brain, in a fixed order, each column as SQLite holds it.
fn told(path: &Path) -> Vec<Vec<Value>> {
    let conn = Connection::open(path).unwrap();
    // A store from before the filters holds none, and an upgrade leaves its notes so.
    let filtered: bool = conn
        .query_row(
            "SELECT count(*) > 0 FROM pragma_table_info('notes') WHERE name = 'filters'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let notes = format!(
        "SELECT id, owner, confirmed, confirmed_hash, confirmed_for, review, kept, status,
                status_at, {}
         FROM notes ORDER BY id",
        if filtered { "filters" } else { "NULL" }
    );
    // Each with the table it reads: an older fixture does not hold the later ones.
    let queries = [
        ("notes", notes.as_str()),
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
            "batches",
            "SELECT id, seq, writer_kind, writer, at, label, request, undoes FROM batches
             ORDER BY seq",
        ),
        (
            "changes",
            "SELECT id, batch, record_kind, record, verb, version, before, after FROM changes
             ORDER BY id",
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
    let path = data.path().join(files::BRAIN);
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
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
    let mut steps = MIGRATIONS.steps.to_vec();
    steps.push(("9999_lose_owners", "UPDATE notes SET owner = NULL;"));
    let losing = Migrations {
        namespace: MIGRATIONS.namespace,
        steps: &steps,
    };
    let kept = keeps_what_it_was_told(&fixtures[0], |data| {
        drop(db::open(&data.join(files::BRAIN), &losing, Durability::Full).unwrap())
    });
    assert!(!kept, "a migration that clears owners is caught");
    let filtered = fixtures.iter().find(|f| f.ends_with("8.sql")).unwrap();
    for lost in ["NULL", "'[]'"] {
        let sql = format!("UPDATE notes SET filters = {lost} WHERE filters IS NOT NULL;");
        let kept = keeps_what_it_was_told(filtered, |data| {
            let conn = Connection::open(data.join(files::BRAIN)).unwrap();
            conn.execute_batch(&sql).unwrap();
        });
        assert!(!kept, "a migration that sets filters to {lost} is caught");
    }
    let logged = fixtures.iter().find(|f| f.ends_with("7.sql")).unwrap();
    let kept = keeps_what_it_was_told(logged, |data| {
        let conn = Connection::open(data.join(files::BRAIN)).unwrap();
        conn.execute("UPDATE changes SET version = NULL", [])
            .unwrap();
    });
    assert!(!kept, "a migration that clears logged versions is caught");
}

/// A store the slice before this one made has a `callers` table with no `tool` in it.
#[test]
fn a_store_made_before_a_caller_named_its_tool_takes_one_once_opened() {
    let data = tempfile::tempdir().unwrap();
    let before = Migrations {
        namespace: MIGRATIONS.namespace,
        steps: &MIGRATIONS.steps[..5],
    };
    let path = data.path().join(files::BRAIN);
    drop(db::open(&path, &before, Durability::Full).unwrap());
    fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
    let store = Store::open(data.path()).unwrap();
    let new = NewCaller {
        provider: "openai",
        tool: "codex",
        tier: Tier::Consumer,
        person: None,
        config_dir: None,
        sessions_root: None,
    };
    store
        .mint_caller("a", &new, "2026-12-18T00:00:00Z")
        .unwrap();
    assert_eq!(store.caller("a").unwrap().unwrap().tool, "codex");
}

#[test]
fn the_store_refuses_to_open_when_missing() {
    let data = tempfile::tempdir().unwrap();
    let err = Store::open(data.path()).err().expect("no store, no answer");
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!data.path().join(files::BRAIN).exists());
}

/// The tables, then the triggers, of the database at `path`, by name, leaving out the tables an
/// FTS5 index keeps its pages in.
fn schema(path: &Path) -> (Vec<String>, Vec<String>) {
    let conn = Connection::open(path).unwrap();
    let names = |kind: &str| {
        let mut st = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = ?1 AND name NOT GLOB 'sqlite_*' \
                 AND name NOT GLOB '*_fts_*' ORDER BY name",
            )
            .unwrap();
        st.query_map([kind], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<String>>()
    };
    (names("table"), names("trigger"))
}

#[test]
fn fresh_brain_db_and_cache_db_apply_all_namespaces_without_meta_collision() {
    let data = tempfile::tempdir().unwrap();
    let brain = data.path().join(files::BRAIN);
    for migrations in [
        MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        activity::BRAIN_ACTIVITY_MIGRATIONS,
    ] {
        drop(db::open(&brain, migrations, Durability::Full).unwrap());
    }
    let cache = data.path().join(files::CACHE);
    for migrations in [db::INDEX_MIGRATIONS, sessions::CACHE_SESSIONS_MIGRATIONS] {
        drop(db::open(&cache, migrations, Durability::Normal).unwrap());
    }

    let applied = |path: &Path| -> Vec<(String, String)> {
        let conn = Connection::open(path).unwrap();
        let mut st = conn
            .prepare("SELECT namespace, id FROM schema_migrations ORDER BY namespace, id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let pairs = |all: &[(&str, &str)]| -> Vec<(String, String)> {
        all.iter()
            .map(|(n, id)| (n.to_string(), id.to_string()))
            .collect()
    };
    assert_eq!(
        applied(&brain),
        pairs(&[
            ("activity", "0001_activity_truth"),
            ("activity", "0002_send_states"),
            ("activity", "0003_slip_states"),
            ("sessions", "0001_sessions_truth"),
            ("store", "0001_store"),
            ("store", "0002_shown"),
            ("store", "0003_people"),
            ("store", "0004_narrow_indexes"),
            ("store", "0005_floors_callers_stamps"),
            ("store", "0006_callers_tool"),
            ("store", "0007_batches"),
            ("store", "0008_filters"),
        ])
    );
    assert_eq!(
        applied(&cache),
        pairs(&[
            ("index", "0001_index"),
            ("index", "0002_drop_unscoped_view"),
            ("index", "0003_pending"),
            ("index", "0004_stems"),
            ("index", "0005_filters"),
            ("sessions_cache", "0001_sessions_cache"),
        ])
    );

    let (tables, triggers) = schema(&brain);
    assert_eq!(
        tables,
        [
            "activity_counts",
            "activity_meta",
            "activity_sends",
            "batches",
            "callers",
            "changes",
            "confirmed_words",
            "floor_paths",
            "floor_seen",
            "floors_accepted",
            "gaps",
            "history",
            "ids",
            "meta",
            "misses",
            "notes",
            "people",
            "person_facts",
            "person_names",
            "room_shown",
            "schema_migrations",
            "session_buried",
            "session_meta",
            "session_skips",
            "session_tombstones",
            "slips",
            "sources",
            "stamps",
            "supersessions",
            "vaults",
        ]
    );
    assert_eq!(triggers, Vec::<String>::new());

    let (tables, triggers) = schema(&cache);
    assert_eq!(
        tables,
        [
            "fence_declined_people",
            "fence_declined_person_facts",
            "fence_declined_person_names",
            "fence_meta",
            "fence_session_buried",
            "fence_session_skips",
            "fence_session_tombstones",
            "links",
            "meta",
            "notes",
            "notes_content",
            "notes_fts",
            "schema_migrations",
            "session_exchanges",
            "session_exchanges_fts",
            "session_reads",
            "session_records",
            "session_seen",
            "session_titles",
            "skipped",
            "vectors",
        ]
    );
    assert_eq!(
        triggers,
        [
            "notes_content_ad",
            "notes_content_ai",
            "notes_content_au",
            "session_exchanges_added",
            "session_exchanges_removed",
            "session_exchanges_rewritten",
        ]
    );

    // The words of past sessions are found as before: stemmed, with accents folded, and a deleted
    // word leaves the index's own pages. An exchange stored without the flag was not typed.
    let conn = Connection::open(&cache).unwrap();
    conn.execute(
        "INSERT INTO session_exchanges(uuid, session, at, until, agent, text) \
         VALUES ('u', 's', 0, 0, 0, 'Café owners running late')",
        [],
    )
    .unwrap();
    let found: (i64, i64, i64) = conn
        .query_row(
            "SELECT (SELECT count(*) FROM session_exchanges_fts
                     WHERE session_exchanges_fts MATCH 'cafe run'),
                    (SELECT typed FROM session_exchanges),
                    (SELECT v FROM session_exchanges_fts_config WHERE k = 'secure-delete')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(found, (1, 0, 1));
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

#[test]
fn a_pass_counts_the_notes_it_found_by_place() {
    let f = Fixture::new();
    // With an id of its own, it is known after a move and an edit on any file system.
    let bravo = |word| {
        let id = "0195f2e0-0000-7000-8000-000000000001";
        format!("---\nid: {id}\n---\n{}", long(word))
    };
    f.put("a.md", &long("alpha"));
    f.put("birds/b.md", &bravo("bravo"));
    f.put("birds/c.md", &long("charlie"));
    let r = pass(&f);
    assert_eq!((r.added, r.in_root, r.in_folders), (3, 1, 2));
    // One moved out of its folder, one changed in it, and one gone from the root.
    let v = f.vault.path();
    fs::rename(v.join("birds/b.md"), v.join("b.md")).unwrap();
    f.put("birds/c.md", &long("a changed charlie"));
    fs::remove_file(v.join("a.md")).unwrap();
    let r = pass(&f);
    assert_eq!((r.moved, r.changed, r.removed), (1, 1, 1));
    assert_eq!((r.in_root, r.in_folders), (2, 1));
    // Changed where it is, in the root.
    f.put("b.md", &bravo("a changed bravo"));
    let r = pass(&f);
    assert_eq!((r.changed, r.in_root, r.in_folders), (1, 1, 0));
    // Moved and changed at once: two changes, one note.
    fs::rename(v.join("b.md"), v.join("birds/b.md")).unwrap();
    f.put("birds/b.md", &bravo("echo"));
    let r = pass(&f);
    assert_eq!((r.moved, r.changed, r.found()), (1, 1, 2));
    assert_eq!((r.in_root, r.in_folders), (0, 1));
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
    let (r, day) = f.pass_on(&mut f.index(), &SystemClock);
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
            day.to_string(),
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
    let (r, day) = f.pass_on(&mut f.index(), &SystemClock);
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
    assert_eq!((changed, size), (day.to_string(), 24));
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
    let (_, day) = f.pass_on(&mut f.index(), &SystemClock);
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
    assert_eq!(status, ("open".into(), day.to_string()));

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
    let built = f.data.path().join(format!("{}.building", files::CACHE));
    fs::rename(built, f.db()).unwrap();
    f.sql()
        .execute(
            "INSERT INTO meta(key, value) VALUES ('index_ready', '1')",
            [],
        )
        .unwrap();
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
        .execute("DELETE FROM schema_migrations WHERE id = '0003_people'", [])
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
    let (_, day) = f.pass_on(&mut f.index(), &SystemClock);
    let status: (String, String) = f
        .store()
        .query_row(
            "SELECT status, status_at FROM notes WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, ("done".into(), day.to_string()));
}

#[test]
fn an_attached_store_from_a_newer_brain_is_refused() {
    let f = Fixture::new();
    drop(f.index());
    f.store()
        .execute(
            "INSERT INTO schema_migrations(namespace, id, applied_at)
             VALUES ('store', '9999_newer', '2026-12-11T00:00:00Z')",
            [],
        )
        .unwrap();
    let err = format!("{:#}", Index::open(f.data.path()).err().unwrap());
    assert!(
        err.contains("9999_newer") && err.contains("update brain"),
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
        &Connection::open(data.join(files::BRAIN)).unwrap(),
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
    assert_eq!(names, [files::BRAIN, files::BRAIN_MADE, files::CACHE]);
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
    let mut names: Vec<String> = fs::read_dir(f.data.path().join(files::BRAIN_COPIES))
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
            fs::write(f.data.path().join(files::BRAIN_COPIES).join(half), "x").unwrap();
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

/// A change being written when a copy falls due is in the copy, so a removal's scrub, which runs
/// after it commits, never misses a copy read before.
#[test]
fn a_copy_waits_for_a_change_being_written() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let writer = f.store();
    writer
        .execute_batch(
            "BEGIN IMMEDIATE; INSERT INTO meta(key, value) VALUES ('written', 'in the copy');",
        )
        .unwrap();
    let copying = std::thread::spawn({
        let data = f.data.path().to_path_buf();
        move || store::copy_today(&data, day(0)).unwrap()
    });
    // Long enough for a copy that does not wait to have read.
    std::thread::sleep(Duration::from_millis(200));
    writer.execute_batch("COMMIT").unwrap();
    assert!(copying.join().unwrap());
    let copy = f
        .data
        .path()
        .join(files::BRAIN_COPIES)
        .join(copy_name(1, 0));
    let written: Option<String> = one(
        &Connection::open(copy).unwrap(),
        "SELECT max(value) FROM meta WHERE key = 'written'",
        [],
    );
    assert_eq!(written.as_deref(), Some("in the copy"));
}

/// A change waits while a copy is read, put in place and the oldest dropped, so a removal's
/// scrub, which runs after it commits, finds the copy in place and never one half made.
#[test]
fn a_copy_blocks_a_removal_until_it_is_in_place() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    for n in 0..7 {
        assert!(copy_on(&f, n), "day {n}");
    }
    let gates = tempfile::tempdir().unwrap();
    let gate = gates.path().join("copy");
    fs::write(&gate, b"").unwrap();
    // Gated on the copying thread alone: other tests share this process under `cargo test`.
    let copying = std::thread::spawn({
        let data = f.data.path().to_path_buf();
        let gate = gate.clone();
        move || {
            let _gated = brain_platform::fs::gate_this_thread("BRAIN_TEST_COPY_GATE", &gate);
            store::copy_today(&data, day(7)).unwrap()
        }
    });
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        assert!(!copying.is_finished(), "the copy never reached its gate");
        std::thread::sleep(Duration::from_millis(10));
    }
    let kept: Vec<String> = (2..=8).map(|k| copy_name(k, k as i64 - 1)).collect();
    assert_eq!(copy_names(&f), kept);
    let removal = f.store();
    removal.busy_timeout(Duration::ZERO).unwrap();
    let e = removal.execute_batch("BEGIN IMMEDIATE").unwrap_err();
    assert_eq!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "{e}"
    );
    fs::remove_file(&waiting).unwrap();
    assert!(copying.join().unwrap());
    removal.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
}

/// A scrub takes a half made copy away only while it holds the lock a running copy holds: with
/// that lock another's, the file stays and the scrub says it is not done.
#[test]
fn a_half_made_copy_goes_only_when_no_copy_runs() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    assert!(copy_on(&f, 0));
    let half = format!("{}.tmp.999", copy_name(2, 1));
    let half = f.data.path().join(files::BRAIN_COPIES).join(half);
    fs::write(&half, "x").unwrap();
    let scrub = || brain_index::scrub::confirmed_words(f.data.path(), &[]);
    let running = f.store();
    running.execute_batch("BEGIN IMMEDIATE").unwrap();
    let said = format!("{:#}", scrub().unwrap_err());
    assert!(said.contains("locked"), "{said}");
    assert!(half.exists());
    running.execute_batch("COMMIT").unwrap();
    scrub().unwrap();
    assert!(!half.exists());
    assert_eq!(copy_names(&f), [copy_name(1, 0)]);
}

/// One half made copy that cannot be deleted keeps no other from being: all are tried, and the
/// error names each that stays.
#[test]
fn every_half_made_copy_is_tried() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let copies = f.data.path().join(files::BRAIN_COPIES);
    let half = |n: u32| copies.join(format!("{n}.2026-01-01.db.tmp.999"));
    for n in [1, 3] {
        fs::create_dir_all(half(n)).unwrap();
    }
    fs::write(half(2), "x").unwrap();
    let scrub = || brain_index::scrub::confirmed_words(f.data.path(), &[]);
    let said = format!("{:#}", scrub().unwrap_err());
    assert!(!half(2).exists());
    for n in [1, 3] {
        assert!(said.contains(half(n).to_str().unwrap()), "{said}");
    }
}

/// A folder of copies that cannot be listed is said once.
#[cfg(unix)]
#[test]
fn a_copies_folder_that_cannot_be_listed_is_said_once() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    assert!(copy_on(&f, 0));
    let copies = f.data.path().join(files::BRAIN_COPIES);
    let mode = |mode| fs::set_permissions(&copies, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    let said = brain_index::scrub::confirmed_words(f.data.path(), &[]);
    mode(0o700);
    let said = format!("{:#}", said.unwrap_err());
    assert_eq!(said.matches("denied").count(), 1, "{said}");
    assert!(said.contains("listing"), "{said}");
}

/// With today's copy made, a change being written holds nothing up.
#[test]
fn a_copy_not_due_waits_for_nothing() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    assert!(copy_on(&f, 0));
    let writer = f.store();
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO meta(key, value) VALUES ('written', 'yes');")
        .unwrap();
    let started = std::time::Instant::now();
    let made = store::copy_today(f.data.path(), day(0));
    let took = started.elapsed();
    writer.execute_batch("COMMIT").unwrap();
    assert!(!made.unwrap());
    assert!(took < Duration::from_secs(1), "{took:?}");
}

/// A store that is gone is not copied, so its copies are never rotated away while it is lost.
#[test]
fn a_lost_store_is_not_copied() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    lose_store(&f);
    assert!(!store::copy_today(f.data.path(), day(0)).unwrap());
    assert!(!f.data.path().join(files::BRAIN_COPIES).exists());
}

#[test]
fn a_data_folder_whose_name_looks_half_made_keeps_its_copies() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let data = f.data.path().join("old.tmp.1");
    fs::create_dir(&data).unwrap();
    fs::copy(f.store_db(), data.join(files::BRAIN)).unwrap();
    fs::write(data.join(files::BRAIN_MADE), "").unwrap();
    for n in 0..2 {
        store::copy_today(&data, day(n)).unwrap();
    }
    assert_eq!(
        fs::read_dir(data.join(files::BRAIN_COPIES))
            .unwrap()
            .count(),
        2
    );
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
    let dir = f.data.path().join(files::BRAIN_COPIES);
    fs::write(dir.join(copy_name(3, 1)), b"0123456789").unwrap();
    lose_store(&f);
    assert!(matches!(
        store::restore(f.data.path(), day(9)).unwrap(),
        store::Restored::FromCopy(d) if d == day(0)
    ));
    assert_eq!(record_ids(&f), copied);
}

#[test]
fn a_no_lost_with_the_store_records_nobody_until_the_loss_is_answered() {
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
    assert_eq!(may_record(&open(), &ana, Scope::Record), Verdict::Declined);
    assert!(acknowledge_loss(&open()).unwrap());
    assert_eq!(
        may_record(&open(), &ana, Scope::Record),
        Verdict::Allow,
        "the no itself is gone"
    );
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
    let newest = f
        .data
        .path()
        .join(files::BRAIN_COPIES)
        .join(copy_name(2, 1));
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
    fs::write(f.data.path().join(files::BRAIN_MADE), "").unwrap();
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
    f.put("b.md", "---\nowner: riley\n---\nthe spare key\n");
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
        let notes = f.index().unconfirmed("riley", today, 10).unwrap();
        notes.into_iter().map(|n| n.path).collect()
    };
    f.put("a.md", "---\ntitle: half typed\nthe gate code\n");
    pass(&f);
    assert!(open(&f).is_empty(), "no one's while broken");
    f.put("a.md", "---\ntitle: typed\n---\nthe gate code\n");
    pass(&f);
    assert_eq!(open(&f), ["a.md"], "the person's once mended");
    f.put("b.md", "---\nowner: [riley, dana]\n---\nthe spare key\n");
    pass(&f);
    gone(&f, "a.md");
    gone(&f, "b.md");
    let lost = f.index().lost_told(crate::now()).unwrap();
    assert!(lost.is_empty(), "nothing was told: {lost:?}");
}

const WORDS: &str = "the gate code is 4411";

/// A note with confirmed words, a daily copy that holds them, and one pass since it went missing:
/// the next marks it gone.
fn about_to_go() -> Fixture {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO confirmed_words(note, title, body) VALUES (?1, 'a', ?2)",
            [&id, WORDS],
        )
        .unwrap();
    assert!(copy_on(&f, 0));
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    pass(&f);
    f
}

fn copy_of(f: &Fixture) -> std::path::PathBuf {
    f.data
        .path()
        .join(files::BRAIN_COPIES)
        .join(copy_name(1, 0))
}

fn says_words(path: &Path) -> bool {
    let bytes = fs::read(path).unwrap_or_default();
    bytes.windows(WORDS.len()).any(|w| w == WORDS.as_bytes())
}

/// The second miss marks a note gone and drops its confirmed words in one write. A pass cut there
/// has emptied neither the log nor the daily copies.
#[test]
fn a_cut_pass_leaves_no_words_of_a_gone_note_behind() {
    let f = about_to_go();
    cut_after_the_store(&f);
    assert!(says_words(&copy_of(&f)), "the cut left them");
    pass(&f);
    let wal = format!("{}-wal", f.store_db().display());
    for path in [copy_of(&f), f.store_db(), wal.into()] {
        assert!(!says_words(&path), "{}", path.display());
    }
}

/// Puts a link where the daily copy is, which every scrub refuses at once, and gives back where
/// the copy went.
#[cfg(unix)]
fn refuse_the_copy(f: &Fixture) -> std::path::PathBuf {
    let aside = f.data.path().join("aside.db");
    fs::rename(copy_of(f), &aside).unwrap();
    std::os::unix::fs::symlink(&aside, copy_of(f)).unwrap();
    aside
}

#[cfg(unix)]
#[test]
fn a_refused_copy_is_scrubbed_by_a_later_pass() {
    let f = about_to_go();
    let aside = refuse_the_copy(&f);
    let done = pass(&f);
    assert_eq!(done.unscrubbed, done.gone);
    assert_eq!(done.gone.len(), 1);
    assert!(says_words(&aside), "refused");
    fs::remove_file(copy_of(&f)).unwrap();
    fs::rename(&aside, copy_of(&f)).unwrap();
    assert!(pass(&f).unscrubbed.is_empty());
    assert!(!says_words(&copy_of(&f)));
}

/// A kept store SQLite cannot read is named for the person to delete. No retry would read it, so
/// it does not hold the purge.
#[test]
fn an_unreadable_kept_store_does_not_hold_the_purge() {
    let f = about_to_go();
    let kept = f.data.path().join(format!("{}.unreadable-1", files::BRAIN));
    fs::write(&kept, "no database").unwrap();
    let done = pass(&f);
    assert_eq!(done.gone.len(), 1);
    assert!(done.unscrubbed.is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn a_log_a_reader_holds_is_not_marked_clean() {
    let f = about_to_go();
    let mut idx = f.index().with_busy_wait(std::time::Duration::ZERO).unwrap();
    let reader = f.store();
    reader
        .execute_batch("BEGIN; SELECT * FROM confirmed_words")
        .unwrap();
    assert_eq!(f.pass(&mut idx).unscrubbed.len(), 1);
    drop(reader);
    assert!(f.pass(&mut idx).unscrubbed.is_empty());
    let wal = format!("{}-wal", f.store_db().display());
    for path in [f.store_db(), wal.into()] {
        assert!(!says_words(&path), "{}", path.display());
    }
}

/// Words confirmed after a note came back were never dropped, also while an earlier scrub is
/// still refused: the store and the copies made since keep them.
#[cfg(unix)]
#[test]
fn words_confirmed_after_a_return_outlive_a_refused_scrub() {
    let f = Fixture::new();
    let note = |day: &str, words: &str| format!("---\nconfirmed: {day}\n---\n{words}\n");
    f.put("a.md", &note("2026-01-01", "the old code"));
    pass(&f);
    let id = f.record_of("a.md").unwrap();
    assert!(copy_on(&f, 0));
    refuse_the_copy(&f);
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    pass(&f);
    pass(&f);
    f.put("a.md", &note("2026-01-01", "the old code"));
    pass(&f);
    f.put("a.md", &note("2026-06-01", "the new code"));
    pass(&f);
    assert!(copy_on(&f, 1));
    pass(&f);
    let newer = f
        .data
        .path()
        .join(files::BRAIN_COPIES)
        .join(copy_name(2, 1));
    assert_eq!(
        confirmed_words(&f, &id).1,
        Some("the new code\n".to_string())
    );
    assert!(copy_holds(&newer, "the new code"));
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

/// Hashing takes the write before it reads, so it waits its turn behind another writer and never
/// fails on a record that writer changed.
#[test]
fn hashing_gone_paths_waits_for_another_writer() {
    let f = Fixture::new();
    f.put("a.md", "the gate code\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let id: uuid::Uuid = f.record_of("a.md").unwrap().parse().unwrap();
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    drop(idx);
    let store = Store::open(f.data.path()).unwrap();
    store.mark_purged(&[id]).unwrap();
    let other = rusqlite::Connection::open(f.data.path().join(brain_index::files::BRAIN)).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO meta(key, value) VALUES ('held', '1');")
        .unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        other.execute_batch("COMMIT").unwrap();
    });
    let later = crate::now() + jiff::SignedDuration::from_hours(24 * 8);
    assert_eq!(store.hash_gone_paths(&[id], later).unwrap(), 1);
    writer.join().unwrap();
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

/// A copy put back is brought up to every namespace the file is given, each by its own open, and
/// the last open is the one sealed.
#[test]
fn a_restored_copy_is_migrated_to_every_namespace_given() {
    use brain_index::copies::{self, Copied, Restored};
    const EXTRA: &Migrations = &Migrations {
        namespace: "extra",
        steps: &[("0001_extra", "CREATE TABLE extra(x);")],
    };
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    copy_on(&f, 0);
    let copied = record_ids(&f);
    lose_store(&f);
    let spec = Copied {
        file: files::BRAIN,
        dir: files::BRAIN_COPIES,
        label: "notes",
    };
    assert!(copies::restore(f.data.path(), &spec, &[], |_, _| Ok(())).is_err());
    let restored = copies::restore(f.data.path(), &spec, &[EXTRA, MIGRATIONS], |conn, _| {
        conn.execute("INSERT INTO extra VALUES ('carried')", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(restored, Restored::FromCopy(day(0)));
    assert_eq!(record_ids(&f), copied);
    assert_eq!(
        one::<String>(&f.store(), "SELECT x FROM extra", []),
        "carried"
    );
}

/// A file set aside takes its logs with it, and the caller is told where it went; with nothing
/// there, nothing moves.
#[test]
fn a_file_moved_aside_takes_its_logs_and_says_where() {
    use brain_index::copies;
    let dir = tempfile::tempdir().unwrap();
    for end in ["", "-wal", "-shm"] {
        fs::write(dir.path().join(format!("t.db{end}")), end).unwrap();
    }
    let now = jiff::Timestamp::from_second(1_700_000_000).unwrap();
    let moved = copies::move_aside_existing(dir.path(), "t.db", now).unwrap();
    let aside = "t.db.unreadable-1700000000";
    assert_eq!(moved, Some(dir.path().join(aside)));
    let mut names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            aside.to_string(),
            format!("{aside}-shm"),
            format!("{aside}-wal")
        ]
    );
    assert_eq!(
        copies::move_aside_existing(dir.path(), "t.db", now).unwrap(),
        None
    );
}

/// The words of the note the scrubs take back: once on one table leaf page of each file.
const SECRET: &str = "qzxscrubsecret200 the words a person took back";
const HEADER: &[u8; 16] = b"SQLite format 3\0";
const LEAF: usize = 4096;

/// A database of confirmed words as the store keeps them, in rollback mode as a daily copy is.
fn words_db(path: &Path, rows: &[(&str, &str)]) -> Connection {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA page_size = 4096;
         CREATE TABLE confirmed_words (note TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL);",
    )
    .unwrap();
    for (note, body) in rows {
        conn.execute(
            "INSERT INTO confirmed_words VALUES (?1, 'title', ?2)",
            [note, body],
        )
        .unwrap();
    }
    conn
}

/// `words_db` in WAL mode, kept open by the caller so no close of the scrub's checkpoints it.
fn held_words_db(path: &Path, rows: &[(&str, &str)]) -> Connection {
    let conn = words_db(path, &[]);
    let mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    for (note, body) in rows {
        conn.execute(
            "INSERT INTO confirmed_words VALUES (?1, 'title', ?2)",
            [note, body],
        )
        .unwrap();
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    conn
}

/// Whether the database at `path` holds a confirmed-words row for `note`, read without changing it.
fn has_words(path: &Path, note: &str) -> bool {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    Connection::open_with_flags(path, flags)
        .unwrap()
        .query_row(
            "SELECT count(*) > 0 FROM confirmed_words WHERE note = ?1",
            [note],
            |r| r.get(0),
        )
        .unwrap()
}

/// Whether `path`, or the log beside it, holds `secret` anywhere in its bytes.
fn bytes_hold(path: &Path, secret: &str) -> bool {
    ["", "-wal"].iter().any(|end| {
        fs::read(format!("{}{end}", path.display()))
            .is_ok_and(|b| b.windows(secret.len()).any(|w| w == secret.as_bytes()))
    })
}

/// A file SQLite opens by its header but cannot read the confirmed words of `target` from: a
/// store of 400 confirmed notes whose 200th is `target`, with the table leaf page holding its
/// words filled with 0xAB. Only a look for `target` reads that page.
fn spoiled_bytes(target: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("whole.db");
    let fillers: Vec<(String, String)> = (0..400)
        .map(|i| {
            (
                uuid::Uuid::now_v7().to_string(),
                format!("filler {i:03} {}", "x".repeat(150)),
            )
        })
        .collect();
    let rows: Vec<(&str, &str)> = fillers
        .iter()
        .enumerate()
        .map(|(i, (note, body))| {
            if i == 199 {
                (target, SECRET)
            } else {
                (note.as_str(), body.as_str())
            }
        })
        .collect();
    drop(words_db(&path, &rows));
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes
        .windows(SECRET.len())
        .position(|w| w == SECRET.as_bytes())
        .unwrap();
    let page = at / LEAF;
    assert!(page > 0, "the words are on the first page");
    assert_eq!(
        bytes[page * LEAF],
        0x0D,
        "the words are not on a table leaf"
    );
    bytes[page * LEAF..(page + 1) * LEAF].fill(0xAB);
    bytes
}

/// The data folder's scrub targets, relative and `/`-separated, with whether each may be deleted.
fn targets(data: &Path) -> Vec<(String, bool)> {
    let mut found: Vec<(String, bool)> = brain_index::scrub::walk_sqlite_targets(data)
        .into_iter()
        .map(|(path, deletable)| {
            let rel = path.strip_prefix(data).unwrap();
            let rel: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            (rel.join("/"), deletable)
        })
        .collect();
    found.sort();
    found
}

/// A withheld note's confirmed words leave every copy and archived store, down to the bytes, and
/// nothing live: a copy SQLite cannot read is deleted where brain makes copies and kept and said
/// where it archives, a log, marker or half-made file is no target, and a copy it cannot change
/// fails the scrub only after the rest are done.
#[test]
fn withheld_note_scrubs_confirmed_words_from_copies_v_backups_unreadable_and_legacy_archive() {
    use brain_index::scrub;
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let at = |rel: &str| data.join(rel);
    let target = uuid::Uuid::now_v7();
    let target_id = target.to_string();
    let kept_id = uuid::Uuid::now_v7().to_string();
    let rows = [
        (target_id.as_str(), SECRET),
        (kept_id.as_str(), "kept words"),
    ];
    let copies = files::BRAIN_COPIES;
    let legacy = files::LEGACY_ARCHIVE;
    let upgrading = format!("{}.upgrading", files::STORE);
    let post = format!("{legacy}/{}.post-123", files::STORE);
    let archived_copy = format!("{legacy}/{}/1.2026-12-10.db", files::COPIES);
    let rollback = [
        format!("{copies}/1.2026-12-11.db"),
        format!("{}.v1", files::BRAIN),
        upgrading.clone(),
        post.clone(),
        archived_copy.clone(),
    ];
    for rel in &rollback {
        drop(words_db(&at(rel), &rows));
    }
    let unreadable_1 = format!("{}.unreadable-1", files::BRAIN);
    let held = held_words_db(&at(&unreadable_1), &rows);
    let set_aside = at("transcripts-set-aside-1.db");
    let idle = Connection::open(&set_aside).unwrap();
    idle.execute_batch(
        "PRAGMA journal_mode = WAL; CREATE TABLE session_exchanges(x); INSERT INTO session_exchanges VALUES ('said');",
    )
    .unwrap();
    let idle_log = fs::metadata(format!("{}-wal", set_aside.display()))
        .unwrap()
        .len();
    assert!(idle_log > 0);
    drop(words_db(&at(files::HOURS), &rows));

    let headerless = format!("{copies}/2.2026-12-12.db");
    let empty_copy = format!("{copies}/3.2026-12-13.db");
    let bad_header = format!("{copies}/4.2026-12-14.db");
    let unreadable_2 = format!("{}.unreadable-2", files::BRAIN);
    let unreadable_3 = format!("{}.unreadable-3", files::BRAIN);
    let corrupt = format!("{legacy}/corrupt.db");
    let marker = format!("{legacy}/{}", files::MADE);
    let marker_post = format!("{legacy}/{}.post-1", files::MADE);
    let journal = format!("{legacy}/orphan.db-journal");
    let half = format!("{}.v2.tmp.99", files::BRAIN);
    fs::write(at(&headerless), b"not a database").unwrap();
    fs::write(at(&empty_copy), b"").unwrap();
    let mut bad = HEADER.to_vec();
    bad.extend([0xFF; 84]);
    fs::write(at(&bad_header), bad).unwrap();
    fs::write(at(&unreadable_2), b"not a database").unwrap();
    let spoiled = spoiled_bytes(&target_id);
    fs::write(at(&unreadable_3), &spoiled).unwrap();
    fs::write(at(&corrupt), &spoiled).unwrap();
    for rel in [&marker, &marker_post] {
        fs::write(at(rel), b"").unwrap();
    }
    fs::write(at(&journal), b"half a journal").unwrap();
    fs::write(at(&half), b"half a copy").unwrap();
    let stray = format!("{copies}/readme.txt");
    fs::write(at(&stray), b"not a copy").unwrap();

    let mut expected: Vec<(String, bool)> = vec![
        (rollback[0].clone(), true),
        (rollback[1].clone(), true),
        (upgrading.clone(), false),
        (post.clone(), false),
        (archived_copy.clone(), false),
        (unreadable_1.clone(), false),
        ("transcripts-set-aside-1.db".into(), false),
        (headerless.clone(), true),
        (empty_copy.clone(), true),
        (bad_header.clone(), true),
        (unreadable_2.clone(), false),
        (unreadable_3.clone(), false),
        (corrupt.clone(), false),
    ];
    expected.sort();
    assert_eq!(targets(data), expected);

    let outcome = scrub::confirmed_words(data, &[target]).unwrap();
    assert_eq!(outcome.changed, 6);
    assert_eq!(outcome.skipped_unreadable, 3);
    assert_eq!(outcome.warnings.len(), 3, "{:?}", outcome.warnings);
    for rel in rollback.iter().chain([&unreadable_1]) {
        assert!(!has_words(&at(rel), &target_id), "{rel} kept the words");
        assert!(
            has_words(&at(rel), &kept_id),
            "{rel} lost another note's words"
        );
        assert!(!bytes_hold(&at(rel), SECRET), "{rel} kept the words' bytes");
    }
    for rel in &rollback {
        assert_eq!(
            fs::read(at(rel)).unwrap()[18],
            1,
            "{rel} left rollback mode"
        );
    }
    assert_eq!(
        fs::metadata(format!("{}-wal", set_aside.display()))
            .unwrap()
            .len(),
        idle_log,
        "a target the scrub left alone was checkpointed"
    );
    assert!(
        has_words(&at(files::HOURS), &target_id),
        "a live store was scrubbed"
    );
    for rel in [&headerless, &empty_copy, &bad_header] {
        assert!(!at(rel).exists(), "{rel} was kept");
    }
    for rel in [
        &unreadable_2,
        &marker,
        &marker_post,
        &journal,
        &half,
        &stray,
    ] {
        assert!(at(rel).exists(), "{rel} was deleted");
    }
    for rel in [&unreadable_3, &corrupt] {
        assert_eq!(fs::read(at(rel)).unwrap(), spoiled, "{rel} changed");
    }
    drop((held, idle));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(at(&format!("{legacy}/bad\ninjected.db")), b"not a database").unwrap();
        let locked = at(&format!("{copies}/5.2026-12-15.db"));
        drop(words_db(&locked, &rows));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o400)).unwrap();
        for rel in [&rollback[1], &post] {
            Connection::open(at(rel))
                .unwrap()
                .execute(
                    "INSERT INTO confirmed_words VALUES (?1, 'title', ?2)",
                    [target_id.as_str(), SECRET],
                )
                .unwrap();
        }
        let e = scrub::confirmed_words(data, &[target]).unwrap_err();
        assert!(e.downcast_ref::<scrub::ScrubError>().is_some(), "{e:#}");
        for rel in [&rollback[1], &post] {
            assert!(
                !has_words(&at(rel), &target_id),
                "{rel} was left behind the locked copy"
            );
        }
        assert!(has_words(&locked, &target_id));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
        let outcome = scrub::confirmed_words(data, &[target]).unwrap();
        assert_eq!(outcome.changed, 1);
        assert!(!has_words(&locked, &target_id));
        assert_eq!(outcome.skipped_unreadable, 4);
        for warning in &outcome.warnings {
            assert!(!warning.contains(['\n', '\r']), "{warning:?}");
        }
        assert!(
            outcome
                .warnings
                .iter()
                .any(|w| w.contains("badinjected.db")),
            "{:?}",
            outcome.warnings
        );

        // A copy SQLite cannot read that cannot be deleted either fails the scrub, after the rest.
        let other = tempfile::tempdir().unwrap();
        let other = other.path();
        let copies_dir = other.join(copies);
        fs::create_dir(&copies_dir).unwrap();
        fs::write(copies_dir.join("1.2026-12-11.db"), b"not a database").unwrap();
        let backup = other.join(format!("{}.v1", files::BRAIN));
        drop(words_db(&backup, &rows));
        fs::set_permissions(&copies_dir, fs::Permissions::from_mode(0o500)).unwrap();
        let e = scrub::confirmed_words(other, &[target]).unwrap_err();
        fs::set_permissions(&copies_dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(e.downcast_ref::<scrub::ScrubError>().is_some(), "{e:#}");
        assert!(copies_dir.join("1.2026-12-11.db").exists());
        assert!(!has_words(&backup, &target_id));
    }
}

/// A scrub never follows a link out of the data folder: not a linked file or folder in the
/// archive, not the archive or the copies folder being a link.
#[cfg(unix)]
#[test]
fn scrub_skips_symlinks_inside_legacy_archive_and_copies() {
    use brain_index::scrub;
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    let out = |rel: &str| outside.path().join(rel);
    let target = uuid::Uuid::now_v7();
    let target_id = target.to_string();
    let rows = [(target_id.as_str(), SECRET)];
    let outside_dbs = [
        "file.db",
        "sub/inner.db",
        "copies/1.2026-12-11.db",
        "archive/a.db",
        "archive/deeper/b.db",
    ];
    for rel in outside_dbs {
        drop(words_db(&out(rel), &rows));
    }

    let data = tempfile::tempdir().unwrap();
    let legacy = data.path().join(files::LEGACY_ARCHIVE);
    fs::create_dir(&legacy).unwrap();
    symlink(out("file.db"), legacy.join("linked.db")).unwrap();
    symlink(out("sub"), legacy.join("linked")).unwrap();
    symlink(out("copies"), data.path().join(files::BRAIN_COPIES)).unwrap();
    let linked_archive = tempfile::tempdir().unwrap();
    symlink(
        out("archive"),
        linked_archive.path().join(files::LEGACY_ARCHIVE),
    )
    .unwrap();

    for data in [data.path(), linked_archive.path()] {
        assert_eq!(targets(data), Vec::<(String, bool)>::new());
        // What a link leads to is not looked at, so the scrub says it is not done.
        let why = scrub::confirmed_words(data, &[target]).unwrap_err();
        assert!(why.to_string().contains("is a link"), "{why}");
    }
    assert!(matches!(
        db::open_plain_for_scrub(&legacy.join("linked.db")).unwrap(),
        db::PlainTarget::Skip
    ));
    for rel in outside_dbs {
        assert!(
            has_words(&out(rel), &target_id),
            "{rel} was scrubbed through a link"
        );
    }
}

fn updating<T>(opened: anyhow::Result<T>) -> bool {
    opened.err().is_some_and(|e| e.is::<Updating>())
}

/// A reader answers only from what a writer finished: the record it made here, and an index a
/// pass filled.
#[test]
fn index_open_requires_brain_made_and_index_ready_flag() {
    let f = Fixture::new();
    drop(f.index());
    let data = f.data.path();
    let made = data.join(files::BRAIN_MADE);
    fs::remove_file(&made).unwrap();
    assert!(updating(Index::open(data)), "an index with no brain.made");
    assert!(updating(Store::open(data)), "a store with no brain.made");
    let current = Store::open_current(data, Duration::from_secs(1));
    assert!(updating(current), "a current store with no brain.made");
    fs::write(&made, "").unwrap();
    f.sql()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    assert!(updating(Index::open(data)), "an index with no index_ready");
    f.sql()
        .execute(
            "INSERT INTO meta(key, value) VALUES ('index_ready', '0')",
            [],
        )
        .unwrap();
    assert!(updating(Index::open(data)), "an index_ready that is not 1");
    f.sql()
        .execute("UPDATE meta SET value = '1' WHERE key = 'index_ready'", [])
        .unwrap();
    Index::open(data).unwrap();
    Store::open(data).unwrap();
}

/// A pass changes `cache.db` where it is, so what other namespaces write beside the index stays.
#[test]
fn reindex_updates_cache_db_in_place_preserving_file_id() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    let mut idx = f.index();
    drop(
        db::open(
            &f.db(),
            sessions::CACHE_SESSIONS_MIGRATIONS,
            Durability::Normal,
        )
        .unwrap(),
    );
    f.sql()
        .execute(
            "INSERT INTO session_titles(session, title, rank) VALUES ('s', 'kept beside', 1)",
            [],
        )
        .unwrap();
    let before = brain_platform::fs::file_id(&f.db()).unwrap();
    f.pass(&mut idx);
    fs::remove_file(f.vault.path().join("b.md")).unwrap();
    f.put("c.md", "gamma\n");
    f.pass(&mut idx);
    f.pass(&mut idx);
    assert_eq!(brain_platform::fs::file_id(&f.db()).unwrap(), before);
    assert_eq!(f.fts("gamma"), ["c.md"]);
    let title: String = one(&f.sql(), "SELECT title FROM session_titles", []);
    assert_eq!(title, "kept beside");
}

fn copy_holds(copy: &Path, words: &str) -> bool {
    fs::read(copy)
        .unwrap()
        .windows(words.len())
        .any(|w| w == words.as_bytes())
}

/// Makes the day's first copy and says where it is. The day is read once: a second read can fall
/// past midnight and name a copy that was never made, which opening would make empty.
fn daily_copy(data: &Path, clock: &dyn Clock) -> PathBuf {
    let today = clock.today();
    assert!(store::copy_today(data, today).unwrap());
    data.join(files::BRAIN_COPIES).join(format!("1.{today}.db"))
}

#[test]
fn the_day_a_pass_wrote_holds_across_midnight() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let (_, day) = f.pass_on(&mut f.index(), &Midnight::default());
    let seen: String = one(&f.store(), "SELECT first_seen FROM notes", []);
    assert_eq!(seen, day.to_string());
}

#[test]
fn a_daily_copy_made_at_midnight_is_the_one_named() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    pass(&f);
    assert!(daily_copy(f.data.path(), &Midnight::default()).is_file());
}

/// The words of a confirmed note a pass withholds or forgets leave the daily copies too, bytes
/// and all, once the pass commits.
#[test]
fn reindex_withheld_note_scrubs_confirmed_words_from_brain_copies() {
    let f = Fixture::new();
    let memory = "working-memory/proj/a.md";
    f.put(memory, "---\nconfirmed: 2026-11-01\n---\nqzxmemsecret\n");
    f.put("b.md", "---\nconfirmed: 2026-11-01\n---\nqzxordgone\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let (a, b) = (f.record_of(memory).unwrap(), f.record_of("b.md").unwrap());
    let copy = daily_copy(f.data.path(), &SystemClock);
    let words_of = |id: &str| -> i64 {
        one(
            &Connection::open(&copy).unwrap(),
            "SELECT count(*) FROM confirmed_words WHERE note = ?1",
            [id],
        )
    };
    assert_eq!((words_of(&a), words_of(&b)), (1, 1));
    assert!(copy_holds(&copy, "qzxmemsecret") && copy_holds(&copy, "qzxordgone"));
    f.put(
        memory,
        &format!(
            "---\nconfirmed: 2026-11-01\n---\nqzxmemsecret PASSWORD={}\n",
            "q7".repeat(6)
        ),
    );
    fs::remove_file(f.vault.path().join("b.md")).unwrap();
    f.pass(&mut idx);
    assert_eq!(words_of(&a), 0, "the memory holding a secret");
    assert_eq!(words_of(&b), 1, "missed once is not gone");
    f.pass(&mut idx);
    assert_eq!(words_of(&b), 0, "the note gone");
    assert!(!copy_holds(&copy, "qzxmemsecret"), "the memory's bytes");
    assert!(!copy_holds(&copy, "qzxordgone"), "the gone note's bytes");
}

/// A pass that takes no confirmed words away leaves the copies as they are, even one a scrub would
/// delete.
#[test]
fn a_pass_that_forgets_no_words_leaves_the_copies_alone() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let bad = f
        .data
        .path()
        .join(files::BRAIN_COPIES)
        .join(copy_name(1, 0));
    fs::create_dir(bad.parent().unwrap()).unwrap();
    fs::write(&bad, "not a database").unwrap();
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    assert_eq!(f.pass(&mut idx).removed, 1);
    assert!(bad.exists());
}

#[test]
fn the_narrow_indexes_are_made() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(files::BRAIN);
    drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
    let conn = Connection::open(&path).unwrap();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name IN ('notes_here_path', 'notes_file') ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(names, ["notes_file", "notes_here_path"]);
}

/// A pass reads the vault's row and then writes it: had as a reader first, that write is refused
/// at once when another holds `brain.db`. And it takes no lock of `cache.db` while it waits, since
/// past sessions hold `brain.db` first and then write `cache.db`.
#[test]
fn a_pass_waits_for_another_writer() {
    let f = Fixture::new();
    f.put("a.md", "the gate code\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let other = rusqlite::Connection::open(f.data.path().join(brain_index::files::BRAIN)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let cache = rusqlite::Connection::open(f.data.path().join(brain_index::files::CACHE)).unwrap();
    cache
        .busy_timeout(std::time::Duration::from_millis(200))
        .unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        cache.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
        other.execute_batch("COMMIT").unwrap();
    });
    f.pass(&mut idx);
    writer.join().unwrap();
}

// A lost `brain.db` brought back: what keeps things from being read or recorded comes back from
// the one set aside and from the copy beside the words.

fn ana() -> [Name; 1] {
    [Name::new("Ana Example").unwrap()]
}

/// Someone who never said no.
fn sam() -> [Name; 1] {
    [Name::new("Sam Example").unwrap()]
}

fn asked(f: &Fixture, names: &[Name]) -> Verdict {
    may_record(&open_store(f), names, Scope::Record)
}

fn sessions_of(f: &Fixture) -> Sessions {
    Sessions::open(f.data.path(), crate::now(), "probe").unwrap()
}

fn open_store(f: &Fixture) -> Store {
    Store::open(f.data.path()).unwrap()
}

/// A writer's start as the daemon makes it, hours and all: a `brain.db` without that namespace
/// would read as missing a table of fences.
fn start(f: &Fixture) {
    let hours = upgrade::ExtraFold {
        migrations: BRAIN_HOURS,
        carry_on_rebuild: None,
        legacy: None,
    };
    upgrade::ready_with(f.data.path(), &f.vault(), crate::now(), &[hours], &[]).unwrap();
}

/// A data folder with a daily copy made while past sessions were read, and since then brain told
/// to stop, to leave a folder out and to forget a session, and someone saying no.
fn told_since_the_copy() -> Fixture {
    let f = Fixture::new();
    f.put("a.md", "alpha words\n");
    start(&f);
    let mut s = sessions_of(&f);
    s.set_switch(Switch::On).unwrap();
    assert!(copy_on(&f, 0));
    s.set_switch(Switch::Off).unwrap();
    s.skip(Path::new("/work/shed")).unwrap();
    let gone = Which::Session("s-gone".into());
    s.delete(&gone, &BTreeSet::new(), crate::now()).unwrap();
    let (scope, source) = (Scope::Record, Source::Meet);
    note_decline(&open_store(&f), &ana(), scope, source, "room", crate::now()).unwrap();
    f
}

const TOLD: [&str; 4] = [
    "declined Ana Example",
    "deleted s-gone",
    "skip /work/shed",
    "switch off",
];

fn kept(f: &Fixture) -> Vec<String> {
    column(
        &f.store(),
        "SELECT 'switch ' || value FROM session_meta WHERE key = 'switch'
         UNION ALL SELECT 'skip ' || folder FROM session_skips
         UNION ALL SELECT 'deleted ' || value FROM session_tombstones WHERE kind = 'session'
         UNION ALL SELECT 'declined ' || p.display_name FROM person_facts f
             JOIN people p ON p.id = f.person WHERE f.state = 'declined'
         ORDER BY 1",
    )
}

/// A page of the notes' history damaged: the store is unreadable, and every fence in it reads.
fn damage_store(f: &Fixture) {
    break_table(&f.store_db(), "history");
}

fn lose_mirror(f: &Fixture) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", f.db().display()));
    }
}

#[test]
fn a_restore_takes_the_fences_of_the_brain_db_set_aside() {
    let f = told_since_the_copy();
    damage_store(&f);
    lose_mirror(&f);

    start(&f);

    assert_eq!(store::set_aside(f.data.path()).len(), 1);
    assert_eq!(kept(&f), TOLD);
    assert!(!paused(&f.store()));
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
}

/// The writer start that restores also writes the copy beside the words from `brain.db`, so it
/// is read first or it is gone.
#[test]
fn a_restore_takes_the_fences_of_the_copy_beside_the_words() {
    let f = told_since_the_copy();
    lose_store(&f);

    start(&f);

    assert_eq!(kept(&f), TOLD);
    assert!(!paused(&f.store()));
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
    assert_eq!(
        column(&f.sql(), "SELECT folder FROM fence_session_skips"),
        ["/work/shed"]
    );
}

/// Turned off last, so no later change to a fence carries it to the copy beside the words.
#[test]
fn a_restore_from_the_copy_beside_the_words_keeps_agents_off() {
    let f = Fixture::new();
    start(&f);
    let mut s = sessions_of(&f);
    s.set_switch(Switch::On).unwrap();
    s.set_agents(true).unwrap();
    assert!(copy_on(&f, 0));
    s.set_agents(false).unwrap();
    drop(s);
    lose_store(&f);

    start(&f);

    assert_eq!(
        column(
            &f.store(),
            "SELECT value FROM session_meta WHERE key = 'agents'"
        ),
        ["0"]
    );
}

fn lee() -> [Name; 1] {
    [Name::new("Lee Example").unwrap()]
}

fn declines(f: &Fixture) -> anyhow::Result<()> {
    let (scope, source) = (Scope::Record, Source::Meet);
    note_decline(&open_store(f), &lee(), scope, source, "room", crate::now())
}

/// A no heard while another program holds the search database, so neither its copy of the fences
/// nor the mark that says the copy is whole can be written.
fn declines_with_the_copy_held(f: &Fixture) {
    let held = f.sql();
    held.execute_batch("BEGIN EXCLUSIVE").unwrap();
    declines(f).unwrap();
}

#[test]
fn a_copy_that_missed_a_no_is_not_trusted_to_hold_them_all() {
    let f = told_since_the_copy();
    declines_with_the_copy_held(&f);
    lose_store(&f);

    start(&f);

    assert_eq!(asked(&f, &lee()), Verdict::Declined);
    assert_eq!(unsaid(&f), BOTH_DOORS);
    assert!(paused(&f.store()));
    assert_eq!(kept(&f), TOLD, "what the copy does hold is still taken");
}

#[test]
fn a_writer_start_that_copies_what_was_missed_makes_the_copy_whole_again() {
    let f = told_since_the_copy();
    declines_with_the_copy_held(&f);
    start(&f);
    lose_store(&f);

    start(&f);

    assert_eq!(asked(&f, &lee()), Verdict::Declined);
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
    assert!(!paused(&f.store()));
}

#[test]
fn a_pass_copies_what_a_held_search_database_missed() {
    let f = told_since_the_copy();
    declines_with_the_copy_held(&f);
    assert!(f.data.path().join(files::MIRROR_OWED).exists());

    sessions_of(&f);

    assert!(!f.data.path().join(files::MIRROR_OWED).exists());
    lose_store(&f);
    start(&f);
    assert_eq!(asked(&f, &lee()), Verdict::Declined);
    assert!(!paused(&f.store()));
}

/// A copy already owed has kept files still to scrub, which a later no does not do.
#[test]
fn a_no_leaves_a_copy_that_was_already_owed_owed() {
    let f = told_since_the_copy();
    let owed = f.data.path().join(files::MIRROR_OWED);
    fs::write(&owed, "").unwrap();

    declines(&f).unwrap();

    assert!(owed.exists());
    sessions_of(&f);
    assert!(!owed.exists(), "a pass does what was owed");
}

#[test]
fn a_no_heard_with_the_copy_held_leaves_a_copy_that_was_already_owed_owed() {
    let f = told_since_the_copy();
    let owed = f.data.path().join(files::MIRROR_OWED);
    fs::write(&owed, "").unwrap();

    declines_with_the_copy_held(&f);

    assert!(owed.exists());
    sessions_of(&f);
    assert!(!owed.exists(), "a pass does what was owed");
}

/// Left first, so a cut anywhere after the change finds it.
#[test]
fn the_note_that_a_copy_is_owed_is_left_before_the_change() {
    let f = told_since_the_copy();
    let owed = f.data.path().join(files::MIRROR_OWED);
    assert!(!owed.exists(), "every copy was written");
    f.store()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON person_facts
                 BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();

    declines(&f).unwrap_err();

    assert!(owed.exists());
}

#[test]
fn a_no_is_recorded_when_the_note_that_its_copy_is_owed_cannot_be_left() {
    let f = told_since_the_copy();
    fs::create_dir(f.data.path().join(files::MIRROR_OWED)).unwrap();

    declines(&f).unwrap();

    assert_eq!(asked(&f, &lee()), Verdict::Declined);
}

#[test]
fn a_restore_takes_the_fences_of_both() {
    let f = told_since_the_copy();
    f.store()
        .execute("INSERT INTO session_skips VALUES ('/aside only')", [])
        .unwrap();
    f.sql()
        .execute(
            "INSERT INTO fence_session_skips VALUES ('/mirror only')",
            [],
        )
        .unwrap();
    damage_store(&f);

    start(&f);

    assert_eq!(
        column(
            &f.store(),
            "SELECT folder FROM session_skips ORDER BY folder"
        ),
        ["/aside only", "/mirror only", "/work/shed"]
    );
    assert!(!paused(&f.store()));
}

#[test]
fn a_restore_with_neither_source_pauses_past_sessions() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);

    start(&f);

    assert_eq!(kept(&f), ["switch on"], "the copy holds no more");
    assert!(paused(&f.store()));
}

#[test]
fn people_parents_come_before_their_facts() {
    for source in ["set aside", "mirror"] {
        let f = told_since_the_copy();
        match source {
            "mirror" => lose_store(&f),
            _ => {
                damage_store(&f);
                lose_mirror(&f);
            }
        }

        start(&f);

        let store = f.store();
        for table in ["people", "person_names", "person_facts"] {
            let n: i64 = one(&store, &format!("SELECT count(*) FROM {table}"), []);
            assert_eq!(n, 1, "{source}: {table}");
        }
        assert_eq!(asked(&f, &ana()), Verdict::Declined, "{source}");
    }
}

/// A copy carries the days an earlier restore never saw, and this one's are added to them.
#[test]
fn a_restore_keeps_the_days_already_unseen() {
    for (held, unseen) in [
        ("2020-01-01 2099-01-01", "2020-01-01 2099-01-01"),
        ("2026-11-05 2026-11-06", "2026-11-01 2026-11-09"),
    ] {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        pass(&f);
        f.store()
            .execute("INSERT INTO meta VALUES ('restored.gap', ?1)", [held])
            .unwrap();
        assert!(copy_on(&f, 0));
        lose_store(&f);

        store::restore(f.data.path(), day(8)).unwrap();

        let gap: String = one(
            &f.store(),
            "SELECT value FROM meta WHERE key = 'restored.gap'",
            [],
        );
        assert_eq!(gap, unseen, "{held}");
    }
}

/// The kinds of notice each door has still to say.
fn unsaid(f: &Fixture) -> Vec<(&'static str, &'static str)> {
    let idx = Index::open(f.data.path()).unwrap();
    let mut unsaid = Vec::new();
    for (name, door) in [("status", Door::Status), ("session", Door::Session)] {
        unsaid.extend(idx.notices(door).unwrap().iter().map(|(k, _)| (name, *k)));
    }
    unsaid
}

const BOTH_DOORS: [(&str, &str); 2] = [("status", "fence_loss"), ("session", "fence_loss")];

#[test]
fn a_folder_that_lost_nothing_asks_nothing() {
    let f = Fixture::new();
    start(&f);
    assert!(!paused(&f.store()));
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
    assert_eq!(unsaid(&f), []);
}

#[test]
fn acknowledging_fence_loss_allows_facts_again() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    assert_eq!(asked(&f, &sam()), Verdict::Declined);
    assert_eq!(unsaid(&f), BOTH_DOORS);
    // A no heard meanwhile is kept.
    let (scope, source) = (Scope::Record, Source::Meet);
    note_decline(&open_store(&f), &ana(), scope, source, "room", crate::now()).unwrap();

    assert!(acknowledge_loss(&open_store(&f)).unwrap());

    assert_eq!(asked(&f, &sam()), Verdict::Allow);
    assert_eq!(asked(&f, &ana()), Verdict::Declined);
    assert!(paused(&f.store()), "past sessions stay as they were");
    assert_eq!(unsaid(&f), []);
    assert!(!acknowledge_loss(&open_store(&f)).unwrap(), "nothing waits");
    // The copy beside the words no longer asks either.
    lose_store(&f);
    start(&f);
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
}

const OPEN: &str = "fence_loss.open";

/// A stop after the yes must not leave the answered window on record as open.
#[test]
fn a_yes_for_a_shown_loss_empties_the_window_mark_with_it() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let loss = loss_waiting(&open_store(&f)).unwrap().unwrap();
    open_store(&f).set_meta(OPEN, "open x").unwrap();
    assert!(acknowledge_loss_shown(&open_store(&f), &loss, OPEN).unwrap());
    assert_eq!(open_store(&f).meta(OPEN).unwrap().as_deref(), Some(""));
}

/// A loss brought back with the copy beside the words is not the one an earlier window was about.
#[test]
fn a_loss_brought_back_gets_an_id_of_its_own() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let first = loss_waiting(&open_store(&f)).unwrap().unwrap();
    lose_store(&f);
    start(&f);
    let again = loss_waiting(&open_store(&f)).unwrap().unwrap();
    assert!(!again.is_empty() && again != first, "{first} {again}");
}

/// A yes given for one loss is no yes to a loss that came after it.
#[test]
fn a_yes_for_a_shown_loss_leaves_a_later_one_waiting() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let first = loss_waiting(&open_store(&f)).unwrap().unwrap();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let later = loss_waiting(&open_store(&f)).unwrap().unwrap();
    assert!(!first.is_empty() && first != later, "{first} {later}");

    assert!(!acknowledge_loss_shown(&open_store(&f), &first, OPEN).unwrap());
    assert_eq!(asked(&f, &sam()), Verdict::Declined);
    assert_eq!(unsaid(&f), BOTH_DOORS);

    assert!(acknowledge_loss_shown(&open_store(&f), &later, OPEN).unwrap());
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
    assert_eq!(loss_waiting(&open_store(&f)).unwrap(), None);
}

/// With no copy to put back, the record made anew takes the same fences, and says the same when
/// it cannot have them all.
#[test]
fn a_record_made_anew_after_a_loss_takes_the_fences_or_fails_closed() {
    for mirrored in [true, false] {
        let f = told_since_the_copy();
        fs::remove_dir_all(f.data.path().join(files::BRAIN_COPIES)).unwrap();
        lose_store(&f);
        if !mirrored {
            lose_mirror(&f);
        }

        start(&f);

        assert_eq!(kept(&f), if mirrored { &TOLD[..] } else { &[] });
        assert_eq!(paused(&f.store()), !mirrored);
        let (verdict, notices) = match mirrored {
            true => (Verdict::Allow, &[][..]),
            false => (Verdict::Declined, &BOTH_DOORS[..]),
        };
        assert_eq!(asked(&f, &sam()), verdict, "mirrored {mirrored}");
        assert_eq!(unsaid(&f), notices, "mirrored {mirrored}");
        let today = crate::now().to_zoned(jiff::tz::TimeZone::system()).date();
        let gap: String = one(
            &f.store(),
            "SELECT value FROM meta WHERE key = 'restored.gap'",
            [],
        );
        assert_eq!(gap, format!("{today} {today}"), "mirrored {mirrored}");
    }
}

/// What the `brain.db` in its place was told is in no file set aside before it, though the copy
/// put back again was made before that file was read.
#[test]
fn a_set_aside_brain_db_already_replaced_does_not_answer_for_a_later_loss() {
    let f = told_since_the_copy();
    damage_store(&f);
    lose_mirror(&f);
    start(&f);
    assert!(!paused(&f.store()), "it was the one lost");
    lose_store(&f);
    lose_mirror(&f);

    start(&f);

    assert!(paused(&f.store()));
    assert_eq!(asked(&f, &sam()), Verdict::Declined);
    assert_eq!(kept(&f), TOLD, "what it does hold is still taken");
}

/// One that was damaged was answered for when it was lost, and does not count against a later one
/// that reads whole.
#[test]
fn a_damaged_brain_db_already_replaced_asks_nothing_more() {
    let f = told_since_the_copy();
    break_table(&f.store_db(), "session_buried");
    lose_mirror(&f);
    start(&f);
    assert!(acknowledge_loss(&open_store(&f)).unwrap());
    sessions_of(&f).set_paused(false).unwrap();
    damage_store(&f);
    lose_mirror(&f);

    start(&f);

    assert!(!paused(&f.store()));
    assert_eq!(asked(&f, &sam()), Verdict::Allow);
}

/// A loss nobody has answered is itself kept, and said again after the next one.
#[test]
fn a_loss_still_unanswered_stands_after_a_second_restore() {
    for source in ["set aside", "mirror"] {
        let f = told_since_the_copy();
        lose_store(&f);
        lose_mirror(&f);
        start(&f);
        match source {
            "mirror" => lose_store(&f),
            _ => {
                damage_store(&f);
                lose_mirror(&f);
            }
        }

        start(&f);

        assert_eq!(asked(&f, &sam()), Verdict::Declined, "{source}");
    }
}

/// A later loss is news, whatever was said of an earlier one.
#[test]
fn a_second_loss_with_nothing_whole_is_said_again() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let idx = Index::open(f.data.path()).unwrap();
    for door in [Door::Status, Door::Session] {
        let text = idx.notice(store::FENCE_LOSS, door).unwrap().unwrap();
        idx.said(store::FENCE_LOSS, door, &text).unwrap();
    }
    drop(idx);
    assert_eq!(unsaid(&f), []);
    // The next copy holds the notice as said at both doors.
    assert!(copy_on(&f, 1));
    lose_store(&f);
    lose_mirror(&f);

    start(&f);

    assert_eq!(unsaid(&f), BOTH_DOORS);
}

/// The restored file holds the notice as said, and nobody has answered it.
#[test]
fn a_loss_still_unanswered_is_said_again_after_a_restore_that_lost_nothing_more() {
    let f = told_since_the_copy();
    lose_store(&f);
    lose_mirror(&f);
    start(&f);
    let idx = Index::open(f.data.path()).unwrap();
    for door in [Door::Status, Door::Session] {
        let text = idx.notice(store::FENCE_LOSS, door).unwrap().unwrap();
        idx.said(store::FENCE_LOSS, door, &text).unwrap();
    }
    drop(idx);
    assert!(copy_on(&f, 1));
    lose_store(&f);

    start(&f);

    assert_eq!(unsaid(&f), BOTH_DOORS);
}

/// Doors look for the marker while a writer starts, so it is not written over for nothing.
#[test]
fn a_start_with_nothing_new_leaves_the_marker_alone() {
    let f = Fixture::new();
    start(&f);
    let made = f.data.path().join(files::BRAIN_MADE);
    age(&made);
    let aged = fs::metadata(&made).unwrap().modified().unwrap();

    start(&f);

    assert_eq!(fs::metadata(&made).unwrap().modified().unwrap(), aged);
}

// The partial indexes `due` and `written_since` search by: built by a writer's start, never by an
// open, and never a change to what they answer.

fn index_names(f: &Fixture) -> Vec<String> {
    let c = f.store();
    let mut st = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' \
             AND name IN ('notes_review', 'notes_said') ORDER BY name",
        )
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn opening_the_store_or_the_index_builds_no_due_index_and_waits_for_no_writer() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nowner: riley\nreview: 2026-12-01\n---\nalpha\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    assert!(index_names(&f).is_empty());
    let held = f.store();
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    drop(Store::open(f.data.path()).unwrap());
    drop(Index::open(f.data.path()).unwrap());
    assert!(started.elapsed() < Duration::from_secs(1), "an open waited");
    held.execute_batch("ROLLBACK").unwrap();
    assert!(index_names(&f).is_empty(), "an open built an index");
}

#[test]
fn due_and_written_since_answer_the_same_before_and_after_the_indexes_are_built() {
    let f = Fixture::new();
    let owned = |review: &str, date: &str| {
        format!("---\nowner: riley\nreview: {review}\ndate: {date}\n---\nbody\n")
    };
    f.put("a.md", &owned("2026-12-01", "2026-12-01"));
    f.put("b.md", &owned("2026-12-01", "2026-12-02"));
    f.put("c.md", &owned("2026-11-01", "2026-11-05"));
    f.put("d.md", &owned("2027-01-01", "2026-10-01"));
    f.put("e.md", "---\nowner: riley\ndate: 2026-12-03\n---\nbody\n");
    f.put("f.md", &owned("2026-11-02", "2026-12-04"));
    f.put("g.md", &owned("2026-11-03", "2026-12-05"));
    f.put("h.md", &owned("2026-11-04", "2026-12-06"));
    f.put("i.md", &owned("2026-11-04", "2026-12-07"));
    f.put("l.md", "---\nowner: riley\ndate: 2026-12-10\n---\nbody\n");
    f.put("0-inbox/j.md", &owned("2026-11-01", "2026-12-08"));
    f.put("private/k.md", &owned("2026-11-01", "2026-12-08"));
    f.put("old.md", &owned("2026-11-06", "2026-12-09"));
    f.put(
        "new.md",
        "---\nowner: riley\nsupersedes: old.md\n---\nlater\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    let s = f.store();
    for (path, set) in [
        ("e.md", "review = '2026-12-05'"),
        ("c.md", "review = NULL"),
        ("d.md", "review = '2026-01-01'"),
        ("f.md", "owner = 'dana'"),
        ("g.md", "said = '2099-01-01 2026-12-10'"),
        ("h.md", "said = '2020-01-01 2026-12-10'"),
        ("i.md", "said = '2026-12-10 2020-01-01'"),
        ("a.md", "said = NULL"),
    ] {
        let rows = s
            .execute(&format!("UPDATE notes SET {set} WHERE path = ?1"), [path])
            .unwrap();
        assert_eq!(rows, 1, "{path}");
    }
    let today = jiff::civil::date(2026, 12, 12);
    let answers = |idx: &Index| {
        let due = |by| {
            idx.due("riley", by)
                .unwrap()
                .into_iter()
                .map(|d| (d.path, d.review.to_string()))
                .collect::<Vec<_>>()
        };
        let written = |since| {
            idx.written_since("riley", since, today)
                .unwrap()
                .into_iter()
                .map(|w| (w.path, w.said.to_string()))
                .collect::<Vec<_>>()
        };
        (
            due(today),
            due(jiff::civil::date(2026, 11, 3)),
            written(jiff::civil::date(2026, 12, 1)),
            written(jiff::civil::date(2026, 12, 10)),
            written(jiff::civil::date(2026, 12, 11)),
            written(jiff::civil::date(2026, 12, 13)),
            written(jiff::civil::date(-5, 1, 1)),
        )
    };
    let before = Index::open(f.data.path()).unwrap();
    assert!(!before.stats().unwrap().search_indexes_built);
    let before = answers(&before);
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(index_names(&f), ["notes_review", "notes_said"]);
    let after = Index::open(f.data.path()).unwrap();
    assert!(after.stats().unwrap().search_indexes_built);
    assert_eq!(answers(&after), before);

    let (due_all, due_early, since_dec_1, since_dec_10, since_dec_11, since_future, since_bc) =
        before;
    let paths = |rows: &[(String, String)]| rows.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
    // c.md's review is told away and f.md is dana's; the ties go by path.
    assert_eq!(
        paths(&due_all),
        [
            "d.md", "g.md", "h.md", "i.md", "old.md", "a.md", "b.md", "e.md"
        ]
    );
    assert_eq!(paths(&due_early), ["d.md", "g.md"]);
    // The first candidate not after today is the day a note was written; a note told no day is not.
    assert!(since_dec_1.contains(&("g.md".into(), "2026-12-10".into())));
    assert!(since_dec_1.contains(&("i.md".into(), "2026-12-10".into())));
    assert!(!paths(&since_dec_1).contains(&"h.md".to_string()), "2020");
    assert!(!paths(&since_dec_1).contains(&"a.md".to_string()), "no day");
    assert!(
        !paths(&since_dec_1).contains(&"old.md".to_string()),
        "overtaken"
    );
    assert!(!paths(&since_dec_1).contains(&"j.md".to_string()), "inbox");
    assert_eq!(
        paths(&since_dec_10),
        ["g.md", "i.md", "l.md"],
        "the day itself"
    );
    assert_eq!(paths(&since_dec_11), Vec::<String>::new());
    assert_eq!(since_future, vec![]);
    assert!(
        paths(&since_bc).contains(&"h.md".to_string()),
        "all dated notes"
    );
}

#[test]
fn the_due_indexes_leave_the_stores_schema_for_a_release_that_has_it_as_it_was() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nowner: riley\nreview: 2026-12-01\n---\nalpha\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    let steps = |f: &Fixture| -> Vec<String> {
        let c = f.store();
        let mut st = c
            .prepare("SELECT id FROM schema_migrations WHERE namespace = 'store' ORDER BY rowid")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let before = steps(&f);
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(index_names(&f), ["notes_review", "notes_said"]);
    assert_eq!(steps(&f), before, "the indexes add no step of their own");
    // The release that built the store reads and writes it as before.
    drop(
        db::open_current(
            &f.store_db(),
            MIGRATIONS,
            Durability::Full,
            Duration::from_secs(1),
        )
        .unwrap(),
    );
    let c = f.store();
    c.execute("UPDATE notes SET review = '2026-12-02'", [])
        .unwrap();
    assert_eq!(one::<String>(&c, "PRAGMA integrity_check", []), "ok");
    // A second start builds nothing again.
    brain_index::upgrade::ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(index_names(&f), ["notes_review", "notes_said"]);
}

/// A note gone before the store kept the tag was never read for it, so it holds back from a model.
#[test]
fn a_note_gone_before_the_tag_was_kept_is_held_back_from_a_model() {
    let fixture = fixtures()
        .into_iter()
        .find(|f| f.ends_with("7.sql"))
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join(files::BRAIN);
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
    drop(Store::open(data.path()).unwrap());
    let conn = Connection::open(&path).unwrap();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert!(count("SELECT count(*) FROM notes WHERE here = 0") > 0);
    assert_eq!(
        count("SELECT count(*) FROM notes WHERE filters IS NOT NULL"),
        0
    );
}

/// Another write met between what the index's write of a pass reads and what it changes waits
/// for it: the pass does not fail.
#[test]
fn a_write_that_meets_a_pass_is_waited_for() {
    let f = Fixture::new();
    f.put("a.md", "quokka\n");
    pass(&f);
    // A missed note gives that write a row to delete.
    fs::remove_file(f.vault.path().join("a.md")).unwrap();

    let gate = f.data.path().join("unread-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let mut idx = f.index();
    let passed = std::thread::scope(|s| {
        let pass = s.spawn(|| {
            let _held = brain_platform::fs::gate_this_thread("BRAIN_TEST_UNREAD_READ_GATE", &gate);
            idx.reindex(&f.vault(), SystemClock.now())
        });
        while !waiting.exists() {
            assert!(!pass.is_finished(), "the pass never reached the gate");
            std::thread::yield_now();
        }
        let other = f.sql();
        other.busy_timeout(std::time::Duration::ZERO).unwrap();
        // Refused while the pass holds the write, which is as it should be.
        let _ = other.execute("INSERT INTO meta(key, value) VALUES ('other', '1')", []);
        fs::remove_file(&waiting).unwrap();
        pass.join().unwrap()
    });
    passed.unwrap();
}
