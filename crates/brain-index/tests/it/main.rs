mod activity;
mod coreml;
mod db_keyed;
mod due_perf_timing;
mod edges;
mod embed;
#[cfg(debug_assertions)]
mod floor_view;
#[cfg(debug_assertions)]
mod floors;
mod fold;
mod identity;
mod infer;
mod kept_back;
mod latest;
mod look;
mod migrations;
mod newer;
mod no_ai;
mod opening;
mod people_consent;
mod people_store;
mod pool;
mod profiles;
mod profiles_measure;
mod record_refusal;
mod records;
mod rerank;
mod search;
mod sessions;
mod sharing;
mod stems;
mod store;
mod telemetry;
mod upgrade;
mod vaults;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use brain_index::db::{self, Durability};
use brain_index::{Index, Reindexed, files};
use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::Connection;

fn now() -> Timestamp {
    SystemClock.now()
}

fn today() -> jiff::civil::Date {
    SystemClock.today()
}

/// A clock that passes midnight between its first read and any later one.
#[derive(Default)]
struct Midnight(AtomicBool);

impl Clock for Midnight {
    fn now(&self) -> Timestamp {
        let at = match self.0.swap(true, Ordering::Relaxed) {
            false => jiff::civil::date(2026, 11, 30).at(23, 59, 59, 0),
            true => jiff::civil::date(2026, 12, 1).at(0, 0, 1, 0),
        };
        at.to_zoned(TimeZone::system()).unwrap().timestamp()
    }

    fn today(&self) -> jiff::civil::Date {
        self.now().to_zoned(TimeZone::system()).date()
    }
}

/// Makes the store and the index in `data`, as setup and the upgrade do; a reader never makes them.
fn make(data: &Path) {
    let store = brain_index::store::MIGRATIONS;
    let brain = db::open(&data.join(files::BRAIN), store, Durability::Full).unwrap();
    // A start marks a new folder: no old cache waits to be taken.
    brain
        .execute(
            "INSERT OR IGNORE INTO meta(key, value) VALUES ('legacy_folded', '1')",
            [],
        )
        .unwrap();
    drop(brain);
    let index = db::open(
        &data.join(files::CACHE),
        db::INDEX_MIGRATIONS,
        Durability::Normal,
    )
    .unwrap();
    // Ignored once there, so a second make writes nothing.
    index
        .execute(
            "INSERT OR IGNORE INTO meta(key, value) VALUES ('index_ready', '1')",
            [],
        )
        .unwrap();
    drop(index);
    if !data.join(files::BRAIN_MADE).exists() {
        let made = Path::new(files::BRAIN_MADE);
        brain_platform::fs::write_atomic(data, made, b"", brain_platform::fs::Privacy::Private)
            .unwrap();
    }
}

struct Fixture {
    vault: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture {
            vault: tempfile::tempdir().unwrap(),
            data: tempfile::tempdir().unwrap(),
        }
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.vault.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.vault.path().join(rel)).unwrap()
    }

    fn db(&self) -> PathBuf {
        self.data.path().join(files::CACHE)
    }

    fn store_db(&self) -> PathBuf {
        self.data.path().join(files::BRAIN)
    }

    fn index(&self) -> Index {
        make(self.data.path());
        Index::open(self.data.path()).unwrap()
    }

    /// `index`, with floors counting: the gate is off in a build that does not ask for it, and an
    /// index each test sets for itself leaves no test depending on another's environment. Debug
    /// builds only, like `with_floors`; a release test build does not compile the floor tests.
    #[cfg(debug_assertions)]
    fn index_with_floors(&self) -> Index {
        self.index().with_floors(true).unwrap()
    }

    fn pass(&self, idx: &mut Index) -> Reindexed {
        self.pass_on(idx, &SystemClock).0
    }

    /// A pass, and the day it wrote. The clock is read once, so a test that asserts the day holds
    /// across midnight.
    fn pass_on(&self, idx: &mut Index, clock: &dyn Clock) -> (Reindexed, jiff::civil::Date) {
        let at = clock.now();
        let done = idx.reindex(&self.vault(), at).unwrap();
        (done, at.to_zoned(TimeZone::system()).date())
    }

    fn store(&self) -> Connection {
        Connection::open(self.store_db()).unwrap()
    }

    /// Chooses `folder` as the shared one, the empty string being the whole vault; `None` is no
    /// folder. A vault row exists once a pass has run.
    fn share(&self, folder: Option<&str>) {
        let rows = self
            .store()
            .execute("UPDATE vaults SET shared_folder = ?1", [folder])
            .unwrap();
        assert!(rows > 0, "no vault row to share");
    }

    fn share_all(&self) {
        self.share(Some(""));
    }

    /// The id of the record at `path` that is here.
    fn record_of(&self, path: &str) -> Option<String> {
        self.store()
            .query_row(
                "SELECT id FROM notes WHERE path = ?1 AND here = 1 AND missed = 0",
                [path],
                |r| r.get(0),
            )
            .ok()
    }

    fn vault(&self) -> Vault {
        Vault::open(self.vault.path()).unwrap()
    }

    fn sql(&self) -> Connection {
        Connection::open(self.db()).unwrap()
    }

    fn uuid_of(&self, path: &str) -> Option<String> {
        self.sql()
            .query_row("SELECT note FROM notes WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn fts(&self, word: &str) -> Vec<String> {
        let c = self.sql();
        let mut st = c
            .prepare(
                "SELECT n.path FROM notes_fts JOIN notes n ON n.id = notes_fts.rowid
                 WHERE notes_fts MATCH ?1 ORDER BY n.path",
            )
            .unwrap();
        st.query_map([word], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    fn count(&self, sql: &str) -> i64 {
        self.sql().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

const ID_A: &str = "0195f2e0-0000-7000-8000-00000000000a";

#[test]
fn a_new_vault_indexes_every_note() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\ntitle: Alpha\ntags: [x, y]\nkind: rule\n---\nalpha body\n",
    );
    f.put("0-inbox/b.md", "beta body\n");
    f.put("private/c.md", "gamma\n");
    f.put("listed.md", "---\nvisibility: listed\n---\ndelta\n");
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!((r.added, r.changed, r.removed), (4, 0, 0));
    assert_eq!(idx.note_count().unwrap(), 4);
    let row: (String, String, String, String, String) = f
        .sql()
        .query_row(
            "SELECT title, tags, kind, place, disclosure FROM notes WHERE path = 'a.md'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "Alpha".into(),
            "[\"x\",\"y\"]".into(),
            "rule".into(),
            "kept".into(),
            "shared".into()
        )
    );
    let places: Vec<(String, String, String)> = {
        let c = f.sql();
        let mut st = c
            .prepare("SELECT path, place, disclosure FROM notes ORDER BY path")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    assert_eq!(
        places,
        vec![
            ("0-inbox/b.md".into(), "inbox".into(), "private".into()),
            ("a.md".into(), "kept".into(), "shared".into()),
            ("listed.md".into(), "kept".into(), "listed".into()),
            ("private/c.md".into(), "private".into(), "private".into()),
        ]
    );
    assert_eq!(f.fts("alpha"), vec!["a.md"]);
}

#[test]
fn an_unchanged_note_is_not_rewritten() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let after_first = f.read("a.md");
    let r = f.pass(&mut idx);
    assert_eq!((r.added, r.changed, r.removed), (0, 0, 0));
    assert_eq!(f.read("a.md"), after_first);

    // Same bytes, new mtime: the hash says nothing changed.
    let path = f.vault.path().join("a.md");
    let later =
        fs::metadata(&path).unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let r = f.pass(&mut idx);
    assert_eq!((r.added, r.changed, r.removed), (0, 0, 0));
}

#[test]
fn a_changed_note_updates_its_fts_row() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\n---\nhorse\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(f.fts("horse"), vec!["a.md"]);
    f.put(
        "a.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\n---\nzebra crossing\n",
    );
    let r = f.pass(&mut idx);
    assert_eq!((r.added, r.changed), (0, 1));
    assert_eq!(f.fts("horse"), Vec::<String>::new());
    assert_eq!(f.fts("zebra"), vec!["a.md"]);
}

#[test]
fn a_deleted_file_leaves_the_index() {
    let f = Fixture::new();
    f.put("a.md", "apple\n");
    f.put("b.md", "banana\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    fs::remove_file(f.vault.path().join("a.md")).unwrap();
    let r = f.pass(&mut idx);
    assert_eq!(r.removed, 1);
    assert_eq!(idx.note_count().unwrap(), 1);
    assert_eq!(f.fts("apple"), Vec::<String>::new());
    let content: i64 = f
        .sql()
        .query_row("SELECT count(*) FROM notes_content", [], |r| r.get(0))
        .unwrap();
    assert_eq!(content, 1);
}

/// brain writes nothing into a note it did not make: no id, and the file keeps its bytes and time.
#[test]
fn a_pass_writes_nothing_into_a_note_with_no_id() {
    let f = Fixture::new();
    f.put("plain.md", "no frontmatter at all\n");
    f.put("titled.md", "---\ntitle: t\n---\nbody\n");
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for name in ["plain.md", "titled.md"] {
        fs::File::options()
            .write(true)
            .open(f.vault.path().join(name))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let stamp = |name: &str| {
        fs::metadata(f.vault.path().join(name))
            .unwrap()
            .modified()
            .unwrap()
    };
    let before = (
        f.read("plain.md"),
        f.read("titled.md"),
        stamp("plain.md"),
        stamp("titled.md"),
    );
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!(r.added, 2);
    assert_eq!(
        (
            f.read("plain.md"),
            f.read("titled.md"),
            stamp("plain.md"),
            stamp("titled.md")
        ),
        before
    );
    assert!(f.uuid_of("plain.md").is_some(), "a record id all the same");
    assert_eq!(f.fts("frontmatter"), vec!["plain.md"]);
}

/// A copy that repeats another note's id is left as it is, and is a record of its own.
#[test]
fn a_duplicate_id_leaves_both_files_alone() {
    let f = Fixture::new();
    let text = format!("---\nid: {ID_A}\n---\nheld\n");
    f.put("z.md", &text);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put("a.md", &text);
    f.pass(&mut idx);
    assert_eq!(f.read("a.md"), text);
    assert_eq!(f.read("z.md"), text);
    assert_eq!(f.uuid_of("z.md").unwrap(), ID_A);
    assert_ne!(f.uuid_of("a.md").as_deref(), Some(ID_A));
}

#[test]
fn two_new_notes_with_one_id_split_by_walk_order() {
    let f = Fixture::new();
    let text = format!("---\nid: {ID_A}\n---\nsame\n");
    f.put("b.md", &text);
    f.put("a.md", &text);
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(f.uuid_of("a.md").unwrap(), ID_A);
    assert_ne!(f.uuid_of("b.md").as_deref(), Some(ID_A));
    assert_eq!(f.read("b.md"), text);
}

#[test]
fn a_moved_note_keeps_its_id() {
    let f = Fixture::new();
    let text = format!("---\nid: {ID_A}\n---\nmoving\n");
    f.put("z.md", &text);
    let mut idx = f.index();
    f.pass(&mut idx);
    fs::rename(f.vault.path().join("z.md"), f.vault.path().join("a.md")).unwrap();
    let r = f.pass(&mut idx);
    assert_eq!((r.added, r.removed, r.moved), (0, 0, 1));
    assert_eq!(f.uuid_of("a.md").unwrap(), ID_A);
}

#[test]
fn a_note_without_an_id_is_indexed_and_reported() {
    let f = Fixture::new();
    let raw = "---\ntitle: never closed\nwalrus\n";
    f.put("broken.md", raw);
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE note IS NULL"), 0);
    let held = f.uuid_of("broken.md");
    assert!(held.is_some(), "a record id all the same");
    assert_eq!(f.fts("walrus"), vec!["broken.md"]);
    assert_eq!(f.read("broken.md"), raw);
    f.pass(&mut idx);
    assert_eq!(f.uuid_of("broken.md"), held);
}

#[test]
fn skipped_files_are_reported_and_recorded() {
    let f = Fixture::new();
    f.put("ok.md", "fine\n");
    fs::write(f.vault.path().join("bin.md"), [0xff, 0xfe, 0x00]).unwrap();
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!(
        r.skipped,
        vec![("bin.md".to_string(), brain_note::Skip::NotUtf8)]
    );
    assert_eq!(idx.note_count().unwrap(), 1);
    let why: String = f
        .sql()
        .query_row("SELECT why FROM skipped WHERE path = 'bin.md'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(!why.is_empty());
}

/// A post written again from another, as a copy to its addressee's room or a reminder of an ask,
/// is its original's words twice: only the original is searched, and only in a room.
#[test]
fn room_posts_written_again_are_not_indexed() {
    let f = Fixture::new();
    f.put("rooms/a/one.md", "id: x\n");
    f.put("rooms/a/ask.md", "---\nid: ask\n---\nwho owns the rota\n");
    f.put(
        "rooms/b/copy.md",
        "---\nid: c\ncopy_of: ask\n---\nwho owns the rota\n",
    );
    f.put(
        "rooms/b/slip.md",
        "---\nid: s\nslip_of: ask\nowes: bo\n---\nno one answered who owns the rota\n",
    );
    f.put(
        "kept.md",
        "---\nid: k\nslip_of: ask\n---\na note that names a slip\n",
    );
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    let mut skipped: Vec<_> = r.skipped.iter().map(|(p, _)| p.as_str()).collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["rooms/b/copy.md", "rooms/b/slip.md"]);
    assert_eq!(idx.note_count().unwrap(), 3);
}

fn rows(c: &Connection) -> Vec<Vec<String>> {
    let mut st = c
        .prepare(
            "SELECT note, path, hex(hash), size, mtime_ns, title, tags, kind, place,
                    disclosure, owner, review
             FROM notes ORDER BY path",
        )
        .unwrap();
    st.query_map([], |r| {
        (0..12)
            .map(|i| r.get_ref(i).map(|v| format!("{v:?}")))
            .collect()
    })
    .unwrap()
    .map(|r| r.unwrap())
    .collect()
}

/// The index is a cache: rebuilt from the vault and the store, every row comes back as it was,
/// under the same record ids.
#[test]
fn the_index_rebuilds_from_the_vault_and_the_store() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\ntitle: A\nowner: riley\nreview: 2027-02-22\n---\nalpha [[b]]\n",
    );
    f.put("b.md", "beta\n");
    f.put("0-inbox/c.md", "gamma\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let before = rows(&f.sql());
    drop(idx);
    for entry in fs::read_dir(f.data.path()).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(files::CACHE)
        {
            fs::remove_file(path).unwrap();
        }
    }
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!((r.added, idx.note_count().unwrap()), (0, 3));
    assert_eq!(rows(&f.sql()), before);
    let links: Vec<String> = {
        let c = f.sql();
        let mut st = c.prepare("SELECT target FROM links").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    assert_eq!(links, vec!["b"]);
}

/// While the daemon holds a long write, a reader (`brain status`, a search) still opens the
/// index at once: opening an up-to-date index takes no write lock.
#[test]
fn opening_an_up_to_date_index_waits_for_no_writer() {
    let f = Fixture::new();
    drop(f.index());
    let writer = f.sql();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let opened = Index::open(f.data.path());
    writer.execute_batch("ROLLBACK").unwrap();
    assert!(opened.is_ok(), "{:?}", opened.err());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "open waited {:?}",
        started.elapsed()
    );
}

/// A reader opening the index must not write it, so a status probe never takes a write lock.
#[test]
fn opening_the_index_twice_writes_nothing() {
    let f = Fixture::new();
    drop(f.index());
    let snapshot = || {
        let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(f.data.path())
            .unwrap()
            .map(|e| {
                let p = e.unwrap().path();
                (p.display().to_string(), fs::read(&p).unwrap())
            })
            .collect();
        files.sort();
        files
    };
    let before = snapshot();
    drop(f.index());
    assert_eq!(snapshot(), before);
}

/// A vault folder that is gone (unmounted, renamed) is an error, never a vault with no notes.
#[test]
fn a_missing_vault_folder_removes_nothing() {
    let f = Fixture::new();
    f.put("a.md", "kept\n");
    let vault = f.vault();
    let mut idx = f.index();
    idx.reindex(&vault, now()).unwrap();
    let away = f.vault.path().with_extension("away");
    fs::rename(f.vault.path(), &away).unwrap();
    let r = idx.reindex(&vault, now());
    fs::rename(&away, f.vault.path()).unwrap();
    assert!(r.is_err(), "{:?}", r.map(|r| r.removed));
    assert_eq!(idx.note_count().unwrap(), 1);
}

/// Run only as a child of `a_killed_reindex_resumes_clean`, which sets the paths and the abort.
#[test]
#[ignore]
fn reindex_child() {
    let vault = std::env::var_os("BRAIN_TEST_VAULT").unwrap();
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    let mut idx = Index::open(Path::new(&data)).unwrap();
    idx.reindex(&Vault::open(Path::new(&vault)).unwrap(), now())
        .unwrap();
}

#[test]
fn a_killed_reindex_resumes_clean() {
    let f = Fixture::new();
    for i in 0..450 {
        f.put(&format!("n{i:03}.md"), &format!("note number {i}\n"));
    }
    drop(f.index());
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["reindex_child", "--exact", "--ignored", "--nocapture"])
        .env("BRAIN_TEST_VAULT", f.vault.path())
        .env("BRAIN_TEST_DATA", f.data.path())
        .env("BRAIN_TEST_ABORT_AFTER_NOTES", "250")
        .status()
        .unwrap();
    assert!(!status.success(), "the child was meant to abort");
    let committed: i64 = f
        .sql()
        .query_row("SELECT count(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(committed, 200, "only whole batches survive the abort");

    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 450);
    let c = f.sql();
    let content: i64 = c
        .query_row("SELECT count(*) FROM notes_content", [], |r| r.get(0))
        .unwrap();
    assert_eq!(content, 450);
    c.execute(
        "INSERT INTO notes_fts(notes_fts) VALUES('integrity-check')",
        [],
    )
    .unwrap();
}

#[test]
fn a_newer_schema_is_refused() {
    let f = Fixture::new();
    drop(f.index());
    f.sql()
        .execute(
            "INSERT INTO schema_migrations(namespace, id, applied_at)
             VALUES ('index', '9999_newer', '2026-12-11T00:00:00Z')",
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
fn due_lists_my_kept_notes_by_review_date() {
    let f = Fixture::new();
    let note = |owner: &str, review: &str| {
        format!("---\ntitle: t {owner} {review}\nowner: {owner}\nreview: {review}\n---\nbody\n")
    };
    f.put("later.md", &note("riley", "2026-12-01"));
    f.put(
        "sooner.md",
        &note("riley", "2026-11-20").replacen("---\n", &format!("---\nid: {ID_A}\n"), 1),
    );
    f.put("hers.md", &note("dana", "2026-11-01"));
    f.put("0-inbox/new.md", &note("riley", "2026-11-01"));
    f.put("not-yet.md", &note("riley", "2027-01-01"));
    let mut idx = f.index();
    f.pass(&mut idx);
    let due = idx.due("riley", jiff::civil::date(2026, 12, 1)).unwrap();
    let paths: Vec<&str> = due.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, vec!["sooner.md", "later.md"]);
    assert_eq!(due[0].review, jiff::civil::date(2026, 11, 20));
    assert_eq!(due[0].title, "t riley 2026-11-20");
}

#[test]
fn the_index_file_is_private() {
    let f = Fixture::new();
    f.put("a.md", "x\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert!(f.db().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for entry in fs::read_dir(f.data.path()).unwrap() {
            let p = entry.unwrap().path();
            let mode = fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{} is {mode:o}", p.display());
        }
    }
}

#[test]
fn records_come_in_rowid_order() {
    let f = Fixture::new();
    let mut idx = f.index();
    let id = "0195f2e0-0000-7000-8000-0000000000b1";
    f.put("b.md", &format!("---\nid: {id}\n---\nthe heron price\n"));
    f.pass(&mut idx);
    fs::remove_file(f.vault.path().join("b.md")).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    // A later record that sorts first by path and also answers to the same id.
    f.store()
        .execute_batch(&format!(
            "CREATE TEMP TABLE twin AS SELECT * FROM notes WHERE path = 'b.md';
             UPDATE twin SET id = '0195f2e0-0000-7000-8000-0000000000a9', path = 'a.md';
             INSERT INTO notes SELECT * FROM twin;
             INSERT INTO ids(id, note) VALUES('{id}', '0195f2e0-0000-7000-8000-0000000000a9');"
        ))
        .unwrap();
    f.put(
        "c.md",
        &format!("---\nid: {id}\n---\nthe heron price, rewritten\n"),
    );
    f.pass(&mut idx);
    let held: String = f
        .store()
        .query_row("SELECT id FROM notes WHERE path = 'c.md'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, id);
}

/// What `brain floor accept` does: reads the floor `folder`'s file asks for, and records it.
fn accept(idx: &Index, vault: &Vault, folder: &str) -> anyhow::Result<()> {
    idx.accept_floor(vault, folder, &idx.floor_file(vault, folder)?)
}

/// ll-core keeps what it downloads in `.learning-loop` in the home folder when neither is set, so a
/// test that loads a model would write there.
#[test]
fn a_model_a_test_loads_is_kept_out_of_the_home_folder() {
    // Links followed in the part that is there, for a folder that is not made yet.
    let real = |dir: &Path| {
        let there = |p: &Path| Some(p.canonicalize().ok()?.join(dir.strip_prefix(p).ok()?));
        dir.ancestors()
            .find_map(there)
            .unwrap_or_else(|| dir.to_path_buf())
    };
    let theirs = real(&std::env::home_dir().unwrap().join(".learning-loop"));
    for name in ["LL_MODELS_DIR", "LL_ORT_DIR"] {
        let dir = std::env::var_os(name).filter(|dir| !dir.is_empty());
        let dir = PathBuf::from(dir.unwrap_or_else(|| {
            panic!("{name} is not set: run the tests with cargo, which reads .cargo/config.toml")
        }));
        assert!(
            !real(&dir).starts_with(&theirs),
            "{name} is {}",
            dir.display()
        );
    }
}
