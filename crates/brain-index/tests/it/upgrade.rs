//! The upgrade from a release before the store: every id and vector kept, no note written.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use brain_index::HashEmbedder;
use brain_index::store::Updating;
use brain_index::upgrade::ready;
use brain_index::{Index, db, files};
use brain_note::{Note, Place, Vault};
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use rusqlite::{Connection, params};

use crate::Fixture;

const ONE: &str = "0193b000-0000-7000-8000-000000000001";
const TWO: &str = "0193b000-0000-7000-8000-000000000002";
const THREE: &str = "0193b000-0000-7000-8000-000000000003";

/// Writes `notes` into the vault and an `index.db` beside the data as 0.6.0's reindex left it:
/// each note as parsed, with a vector made by the `hash` model from the text the pass embeds.
pub(crate) fn old_brain(f: &Fixture, notes: &[(&str, &str)]) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/index-0.6.0");
    let c = Connection::open(f.data.path().join(files::OLD_INDEX)).unwrap();
    for sql in ["0001_notes.sql", "0002_dates.sql"] {
        c.execute_batch(&fs::read_to_string(fixtures.join(sql)).unwrap())
            .unwrap();
    }
    let embedder = HashEmbedder::new(8);
    let mut held = std::collections::HashSet::new();
    for (rel, text) in notes {
        f.put(rel, text);
        let n = Note::parse(Path::new(rel), text, Place::Kept);
        // 0.6.0 gave an id to the first file that held it, and none to a copy.
        let uuid =
            n.id.map(|u| u.to_string())
                .filter(|u| held.insert(u.clone()));
        let tags = n.tags.join(" ");
        c.execute(
            "INSERT INTO notes(note_uuid, path, hash, size, mtime_ns, title, tags, kind, place,
                               disclosure, embedded)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, 'kept', ?8, 1)",
            params![
                uuid,
                rel,
                &n.hash[..],
                text.len() as i64,
                n.title,
                tags,
                n.kind.as_str(),
                n.disclosure.as_str()
            ],
        )
        .unwrap();
        let id = c.last_insert_rowid();
        c.execute(
            "INSERT INTO notes_content(id, title, tags, body) VALUES (?1, ?2, ?3, ?4)",
            params![id, n.title, tags, n.body],
        )
        .unwrap();
        let text = format!("{}\n{tags}\n{}", n.title, n.body);
        let vector = embedder.embed_batch(&[text]).unwrap().remove(0);
        let data: Vec<u8> = vector.iter().flat_map(|x| x.to_le_bytes()).collect();
        c.execute(
            "INSERT INTO embeddings(id, model, data) VALUES (?1, 'hash', ?2)",
            params![id, data],
        )
        .unwrap();
    }
}

fn upgrade(f: &Fixture) -> Option<brain_index::upgrade::Upgraded> {
    ready(f.data.path(), &f.vault(), crate::now()).unwrap()
}

fn one<T: rusqlite::types::FromSql>(c: &Connection, sql: &str, p: impl rusqlite::Params) -> T {
    c.query_row(sql, p, |r| r.get(0)).unwrap()
}

fn data_file(f: &Fixture, name: &str) -> PathBuf {
    f.data.path().join(name)
}

/// The bytes and modified time of every file in the vault.
fn files_of(f: &Fixture) -> Vec<(String, Vec<u8>, SystemTime)> {
    let mut out: Vec<_> = walk(f.vault.path())
        .into_iter()
        .map(|p| {
            let m = fs::metadata(&p).unwrap();
            let rel = p.strip_prefix(f.vault.path()).unwrap();
            (
                rel.to_string_lossy().into_owned(),
                fs::read(&p).unwrap(),
                m.modified().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

fn six_notes() -> Vec<(&'static str, String)> {
    vec![
        ("a.md", format!("---\nid: {ONE}\n---\nalpha\n")),
        ("b.md", format!("---\nid: {TWO}\n---\nbeta\n")),
        ("c.md", format!("---\nid: {THREE}\n---\ngamma\n")),
        ("d.md", "---\nid: abc\n---\ndelta\n".into()),
        // A copy of a.md that repeats its id, found first in walk order.
        ("0-copy.md", format!("---\nid: {ONE}\n---\nepsilon\n")),
        ("f.md", "zeta\n".into()),
    ]
}

fn with_six(f: &Fixture) {
    let notes = six_notes();
    // a.md comes before its copy in index.db, so it is the one 0.6.0 gave the id.
    let order = [0, 1, 2, 3, 4, 5];
    let pairs: Vec<(&str, &str)> = order.iter().map(|&i| (notes[i].0, &*notes[i].1)).collect();
    old_brain(f, &pairs);
}

fn record_ids(f: &Fixture) -> Vec<(String, String)> {
    let c = f.store();
    let mut st = c
        .prepare("SELECT path, id FROM notes ORDER BY path")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn an_upgraded_vault_keeps_every_id() {
    let f = Fixture::new();
    with_six(&f);
    let before = files_of(&f);
    let up = upgrade(&f).expect("an upgrade ran");
    assert_eq!((up.records, up.ids_kept), (6, 3));
    let ids: std::collections::HashMap<String, String> = record_ids(&f).into_iter().collect();
    assert_eq!(ids["a.md"], ONE, "the one index.db held keeps the id");
    assert_eq!(ids["b.md"], TWO);
    assert_eq!(ids["c.md"], THREE);
    assert_ne!(ids["0-copy.md"], ONE);
    assert_eq!(one::<i64>(&f.store(), "SELECT count(*) FROM ids", []), 0);
    let marked: Vec<_> = files_of(&f)
        .into_iter()
        .filter(|(name, ..)| name != ".brain")
        .collect();
    assert_eq!(marked, before, "no file written but the mark");
}

#[test]
fn an_upgrade_adds_only_the_vault_mark() {
    let f = Fixture::new();
    with_six(&f);
    let before = files_of(&f);
    upgrade(&f).unwrap();
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    let after = files_of(&f);
    let mark: Vec<_> = after.iter().filter(|(n, ..)| n == ".brain").collect();
    assert_eq!(mark.len(), 1);
    let rest: Vec<_> = after
        .iter()
        .filter(|(n, ..)| n != ".brain")
        .cloned()
        .collect();
    assert_eq!(rest, before);
}

/// An embedder that must never be asked: the upgrade keeps every vector.
struct Refuses(HashEmbedder);

impl EmbeddingProvider for Refuses {
    fn embed_batch(&self, _: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        panic!("the upgrade embedded a note");
    }

    fn config(&self) -> &ModelConfig {
        self.0.config()
    }
}

#[test]
fn the_upgrade_embeds_nothing() {
    let f = Fixture::new();
    with_six(&f);
    let up = upgrade(&f).unwrap();
    assert_eq!(up.vectors_kept, 6);
    let mut idx = Index::open(f.data.path()).unwrap();
    let e = idx
        .embed_pending(&Refuses(HashEmbedder::new(8)), 16, crate::today())
        .unwrap();
    assert_eq!((e.done, e.pending), (0, 0));
    for word in ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"] {
        assert_eq!(f.fts(word).len(), 1, "{word}");
    }
}

#[test]
fn confirmations_owners_and_reviews_come_from_the_lines() {
    let f = Fixture::new();
    old_brain(
        &f,
        &[(
            "a.md",
            "---\nowner: robin\nconfirmed: 2026-11-01\nreview: 2027-02-01\nstatus: open\n---\n# Pricing\nwe charge by the week\n",
        )],
    );
    upgrade(&f).unwrap();
    let row: [Option<String>; 9] = f
        .store()
        .query_row(
            "SELECT owner, line_owner, confirmed, line_confirmed, review, line_review, status,
                    line_status, status_at FROM notes",
            [],
            |r| {
                Ok([
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ])
            },
        )
        .unwrap();
    let today = crate::now()
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
        .to_string();
    let s = |v: &str| Some(v.to_string());
    assert_eq!(
        row,
        [
            s("robin"),
            s("robin"),
            s("2026-11-01"),
            s("2026-11-01"),
            s("2027-02-01"),
            s("2027-02-01"),
            s("open"),
            s("open"),
            s(&today)
        ]
    );
    let same: bool = one(
        &f.store(),
        "SELECT confirmed_hash = words_hash FROM notes",
        [],
    );
    assert!(same);
    let words: (String, String) = f
        .store()
        .query_row("SELECT title, body FROM confirmed_words", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(words.0, "Pricing");
    assert!(words.1.contains("we charge by the week"), "{}", words.1);
}

#[test]
fn a_pass_after_the_upgrade_changes_no_record() {
    let f = Fixture::new();
    with_six(&f);
    upgrade(&f).unwrap();
    let ids = record_ids(&f);
    let counts = |f: &Fixture| -> (i64, i64) {
        let c = f.store();
        (
            one(&c, "SELECT count(*) FROM ids", []),
            one(&c, "SELECT count(*) FROM history", []),
        )
    };
    let before = counts(&f);
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    assert_eq!(record_ids(&f), ids);
    assert_eq!(counts(&f), before);
}

/// Runs `ready` in a child that `point` stops.
fn cut(f: &Fixture, point: &str) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "upgrade::upgrade_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BRAIN_TEST_VAULT", f.vault.path())
        .env("BRAIN_TEST_DATA", f.data.path())
        .env("BRAIN_TEST_ABORT_AT", point)
        .status()
        .unwrap();
    assert!(!status.success(), "the child was meant to abort at {point}");
}

/// Run only as a child of the crash tests, which set the paths and the abort.
#[test]
#[ignore]
fn upgrade_child() {
    let vault = std::env::var_os("BRAIN_TEST_VAULT").unwrap();
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    ready(
        Path::new(&data),
        &Vault::open(Path::new(&vault)).unwrap(),
        crate::now(),
    )
    .unwrap();
}

/// After a cut and a run that finishes, every id and vector is kept and nothing waits.
fn finished_whole(f: &Fixture) {
    upgrade(f);
    assert!(data_file(f, files::INDEX).exists());
    assert!(!data_file(f, files::OLD_INDEX).exists());
    let ids: std::collections::HashMap<String, String> = record_ids(f).into_iter().collect();
    assert_eq!(ids["a.md"], ONE);
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 6);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 0"), 0);
}

#[test]
fn a_crash_mid_migration_leaves_no_store() {
    let f = Fixture::new();
    with_six(&f);
    cut(&f, "store-records:3");
    assert!(!data_file(&f, files::STORE).exists());
    assert!(data_file(&f, files::OLD_INDEX).exists());
    finished_whole(&f);
}

#[test]
fn a_crash_after_the_store_keeps_every_vector() {
    for point in ["store-renamed", "index-built"] {
        let f = Fixture::new();
        with_six(&f);
        cut(&f, point);
        assert!(data_file(&f, files::STORE).exists(), "{point}");
        assert!(data_file(&f, files::OLD_INDEX).exists(), "{point}");
        finished_whole(&f);
    }
}

#[test]
fn a_reader_sees_updating_until_the_index_is_complete() {
    let f = Fixture::new();
    with_six(&f);
    cut(&f, "index-built");
    let err = Index::open(f.data.path()).err().unwrap();
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
}

#[test]
fn a_store_with_no_marker_gets_one() {
    let f = Fixture::new();
    with_six(&f);
    cut(&f, "store-renamed");
    assert!(!data_file(&f, files::MADE).exists());
    upgrade(&f);
    assert!(data_file(&f, files::MADE).exists());
}

#[test]
fn leftovers_are_cleared() {
    let f = Fixture::new();
    with_six(&f);
    upgrade(&f);
    let left = [
        "store.db.building",
        "store.db.building-wal",
        "index-2.db.building",
        "index-2.db.building-shm",
        "store.db.tmp.4242",
    ];
    for name in left {
        fs::write(data_file(&f, name), "x").unwrap();
    }
    assert!(upgrade(&f).is_none());
    for name in left {
        assert!(!data_file(&f, name).exists(), "{name}");
    }
}

#[test]
fn an_old_index_held_open_does_not_stop_the_upgrade() {
    let f = Fixture::new();
    with_six(&f);
    let held = Connection::open(data_file(&f, files::OLD_INDEX)).unwrap();
    let _: i64 = one(&held, "SELECT count(*) FROM notes", []);
    assert!(upgrade(&f).is_some());
    if cfg!(windows) {
        assert!(data_file(&f, files::OLD_INDEX).exists());
        drop(held);
        upgrade(&f);
    }
    assert!(!data_file(&f, files::OLD_INDEX).exists());
}

#[test]
fn a_memory_holding_a_secret_gets_no_record() {
    let f = Fixture::new();
    // Confirmed, so a record would carry its words into confirmed_words.
    let secret = format!(
        "---\nconfirmed: 2026-11-01\n---\nheron PASSWORD={}\n",
        "q7".repeat(6)
    );
    old_brain(
        &f,
        &[("a.md", "alpha\n"), ("working-memory/proj/a.md", &secret)],
    );
    upgrade(&f);
    let paths: Vec<String> = record_ids(&f).into_iter().map(|(p, _)| p).collect();
    assert_eq!(paths, ["a.md"]);
    assert_eq!(
        one::<i64>(&f.store(), "SELECT count(*) FROM confirmed_words", []),
        0
    );
    assert_eq!(f.fts("heron"), Vec::<String>::new());
}

#[test]
fn a_new_vault_is_no_upgrade() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    assert!(upgrade(&f).is_none(), "no older release's index to upgrade");
    assert!(data_file(&f, files::STORE).is_file());
    assert_eq!(f.count("SELECT count(*) FROM notes"), 1);
}

#[test]
fn a_stale_wal_does_not_mask_a_sealed_database() {
    let f = Fixture::new();
    with_six(&f);
    cut(&f, "index-built");
    // A wal another database left, with frames SQLite would replay into the sealed index.
    let other = data_file(&f, "other.db");
    let c = Connection::open(&other).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
         CREATE TABLE t(x); INSERT INTO t VALUES (1);",
    )
    .unwrap();
    fs::copy(
        data_file(&f, "other.db-wal"),
        data_file(&f, "index-2.db-wal"),
    )
    .unwrap();
    drop(c);
    fs::remove_file(other).unwrap();
    upgrade(&f);
    assert_eq!(f.count("SELECT count(*) FROM notes"), 6);
}

#[test]
fn the_upgrade_run_twice_changes_nothing() {
    let f = Fixture::new();
    with_six(&f);
    upgrade(&f);
    let ids = record_ids(&f);
    let history: i64 = one(&f.store(), "SELECT count(*) FROM history", []);
    assert!(upgrade(&f).is_none());
    assert_eq!(record_ids(&f), ids);
    assert_eq!(
        one::<i64>(&f.store(), "SELECT count(*) FROM history", []),
        history
    );
}

#[test]
fn an_old_index_found_later_is_removed() {
    let f = Fixture::new();
    with_six(&f);
    upgrade(&f);
    // A 0.6.0 reader still running opens it again, empty.
    drop(Connection::open(data_file(&f, files::OLD_INDEX)).unwrap());
    assert!(upgrade(&f).is_none());
    assert!(!data_file(&f, files::OLD_INDEX).exists());
}

/// A 0.6.0 reader still running makes `index.db` again, with no notes: the store it lost is
/// restored from its copy, not built anew under new ids.
#[test]
fn an_empty_old_index_does_not_stop_a_restore() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    upgrade(&f);
    brain_index::store::copy_today(f.data.path(), crate::today()).unwrap();
    let ids = record_ids(&f);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", data_file(&f, files::STORE).display()));
    }
    old_brain(&f, &[]);
    upgrade(&f);
    assert_eq!(record_ids(&f), ids);
}

#[test]
fn a_store_marker_beside_an_old_index_migrates() {
    let f = Fixture::new();
    with_six(&f);
    fs::write(data_file(&f, files::MADE), "").unwrap();
    // A daily copy too: an index.db with notes still migrates (spec: "always migrates").
    let copies = data_file(&f, files::COPIES);
    fs::create_dir(&copies).unwrap();
    let copy = copies.join(format!("1.{}.db", crate::today()));
    drop(db::open(&copy, brain_index::store::MIGRATIONS, db::Durability::Full).unwrap());
    let up = upgrade(&f).expect("built from the walk");
    assert_eq!(up.ids_kept, 3);
}

/// Another computer syncing the vault upgrades its own data folder: until plan 2 reads `.brain`,
/// its vault id is its own.
#[test]
fn a_second_computer_migrates() {
    let f = Fixture::new();
    with_six(&f);
    f.put(
        ".brain",
        &mark("0193b000-0000-7000-8000-0000000000ff", false),
    );
    upgrade(&f).unwrap();
    assert!(data_file(&f, files::STORE).exists());
    assert_eq!(
        one::<String>(&f.store(), "SELECT id FROM vaults", []),
        "0193b000-0000-7000-8000-0000000000ff"
    );
    assert!(!one::<bool>(&f.store(), "SELECT made FROM vaults", []));
    let ids: std::collections::HashMap<String, String> = record_ids(&f).into_iter().collect();
    assert_eq!(ids["a.md"], ONE);
}

fn mark(id: &str, made: bool) -> String {
    format!("id = \"{id}\"\nmade = {made}\n")
}

#[test]
fn a_found_mark_is_kept() {
    let f = Fixture::new();
    with_six(&f);
    // The layout rule would call this vault one brain made.
    f.put("0-inbox/x.md", "x\n");
    f.put("working-memory/y.md", "y\n");
    f.put(
        ".brain",
        &mark("0193b000-0000-7000-8000-0000000000ff", false),
    );
    upgrade(&f).unwrap();
    assert!(!one::<bool>(&f.store(), "SELECT made FROM vaults", []));
}

#[test]
fn an_unreadable_mark_stops_the_migration_and_says_why() {
    let f = Fixture::new();
    with_six(&f);
    f.put(".brain", "id = \"x\"\n");
    let err = ready(f.data.path(), &f.vault(), crate::now()).unwrap_err();
    let said = format!("{err:#}");
    assert!(
        said.contains("brain cannot read .brain in") && said.contains("fix it or take it out"),
        "{said}"
    );
    assert!(!data_file(&f, files::STORE).exists());
    fs::remove_file(f.vault.path().join(".brain")).unwrap();
    upgrade(&f).unwrap();
    assert!(data_file(&f, files::STORE).exists());
}

/// A vault brain made is marked by the first start, before any pass.
#[test]
fn ready_marks_a_new_vault_from_its_record() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    let id: String = one(&f.store(), "SELECT id FROM vaults", []);
    let path = f.vault.path().join(".brain");
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains(&id), "{written}");
    // With the store and the index already there, ready alone writes a mark that was taken out,
    // and leaves one that names another vault.
    fs::remove_file(&path).unwrap();
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
    let another = mark("0193b000-0000-7000-8000-0000000000ff", false);
    fs::write(&path, &another).unwrap();
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), another);
}

/// A store a release behind is migrated by the writer's start, so the index opens over it.
#[test]
fn a_writer_start_migrates_a_store_behind_its_schema() {
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    // A store from before the first migration: a database, at schema 0.
    drop(db::open(&data_file(&f, files::STORE), &[], db::Durability::Full).unwrap());
    assert!(fs::metadata(data_file(&f, files::STORE)).unwrap().len() > 0);
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    Index::open(f.data.path()).unwrap();
}

/// A store cut to nothing, by a full disk or a crash, holds nothing: it is lost, and its copy
/// brings it back.
#[test]
fn an_empty_store_file_is_restored_from_its_copy() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    upgrade(&f);
    brain_index::store::copy_today(f.data.path(), crate::today()).unwrap();
    let ids = record_ids(&f);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", data_file(&f, files::STORE).display()));
    }
    fs::write(data_file(&f, files::STORE), b"").unwrap();
    upgrade(&f);
    assert_eq!(record_ids(&f), ids);
}

/// A store file brain cannot clear away is named in the error, so the person knows what to fix.
#[test]
fn a_log_that_cannot_be_removed_is_named() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    let wal = format!("{}-wal", data_file(&f, files::STORE).display());
    let _ = fs::remove_file(&wal);
    fs::create_dir(&wal).unwrap();
    fs::write(data_file(&f, files::STORE), b"").unwrap();
    let e = ready(f.data.path(), &f.vault(), crate::now()).unwrap_err();
    assert!(format!("{e:#}").contains("store.db-wal"), "{e:#}");
}

fn silent_notice(f: &Fixture) -> Option<String> {
    brain_index::store::Store::open(f.data.path())
        .unwrap()
        .meta("notice.silent_shared")
        .unwrap()
}

#[test]
fn the_upgrade_counts_only_notes_shared_by_silence() {
    let f = Fixture::new();
    old_brain(
        &f,
        &[
            ("bare.md", "no frontmatter\n"),
            (
                "tagged.md",
                "---\ntags: [x]\n---\nsays nothing of who may read it\n",
            ),
            ("a/private/x.md", "a folder 0.6.0 shared\n"),
            ("said.md", "---\nvisibility: shared\n---\nshared\n"),
            ("kept.md", "---\nvisibility: private\n---\nprivate\n"),
            ("0-inbox/in.md", "inbox\n"),
            ("private/p.md", "private folder\n"),
        ],
    );
    upgrade(&f);
    let said = silent_notice(&f).unwrap();
    assert!(
        said.starts_with("3 of your notes counted as shared only"),
        "{said}"
    );
    assert!(said.contains("Nothing is shared now."), "{said}");
}

#[test]
fn a_new_vault_has_no_upgrade_notice() {
    let f = Fixture::new();
    f.put("a.md", "says nothing\n");
    upgrade(&f);
    assert_eq!(silent_notice(&f), None);
}

#[test]
fn a_vault_with_nothing_silent_has_no_notice() {
    let f = Fixture::new();
    old_brain(
        &f,
        &[("said.md", "---\nvisibility: private\n---\nprivate\n")],
    );
    upgrade(&f);
    assert_eq!(silent_notice(&f), None);
}

#[test]
fn a_notice_said_at_one_door_is_still_unsaid_at_the_other() {
    use brain_index::store::{Door, SILENT_SHARED};
    let f = Fixture::new();
    old_brain(&f, &[("bare.md", "no frontmatter\n")]);
    upgrade(&f);
    let idx = Index::open(f.data.path()).unwrap();
    let text = idx.notice(SILENT_SHARED, Door::Status).unwrap().unwrap();
    idx.said(SILENT_SHARED, Door::Status, &text).unwrap();
    assert_eq!(idx.notice(SILENT_SHARED, Door::Status).unwrap(), None);
    assert!(idx.notice(SILENT_SHARED, Door::Session).unwrap().is_some());
    idx.said(SILENT_SHARED, Door::Session, &text).unwrap();
    assert_eq!(idx.notice(SILENT_SHARED, Door::Session).unwrap(), None);
}

const GARBAGE: &[u8] = b"not a database, a disk fault wrote over it";

fn lose_logs(f: &Fixture) {
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", data_file(f, files::STORE).display()));
    }
}

fn copied_vault() -> (Fixture, Vec<(String, String)>) {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    upgrade(&f);
    f.store()
        .execute("UPDATE vaults SET shared_folder = ''", [])
        .unwrap();
    brain_index::store::copy_today(f.data.path(), crate::today()).unwrap();
    let ids = record_ids(&f);
    lose_logs(&f);
    (f, ids)
}

#[test]
fn an_unreadable_store_is_moved_aside_and_restored() {
    let (f, ids) = copied_vault();
    fs::write(data_file(&f, files::STORE), GARBAGE).unwrap();
    fs::write(data_file(&f, "store.db-wal"), b"a log of the fault").unwrap();
    upgrade(&f);
    let aside = brain_index::store::set_aside(f.data.path());
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(aside[0].starts_with("store.db.unreadable-"), "{aside:?}");
    assert_eq!(fs::read(data_file(&f, &aside[0])).unwrap(), GARBAGE);
    assert_eq!(
        fs::read(data_file(&f, &format!("{}-wal", aside[0]))).unwrap(),
        b"a log of the fault"
    );
    assert_eq!(record_ids(&f), ids);
    let shared: Option<String> = one(&f.store(), "SELECT shared_folder FROM vaults", []);
    assert_eq!(shared, None, "the shared folder is never restored");
}

#[test]
fn an_unreadable_store_with_no_copy_starts_fresh_and_keeps_the_file() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    lose_logs(&f);
    fs::write(data_file(&f, files::STORE), GARBAGE).unwrap();
    upgrade(&f);
    let aside = brain_index::store::set_aside(f.data.path());
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(fs::read(data_file(&f, &aside[0])).unwrap(), GARBAGE);
    assert_eq!(record_ids(&f).len(), 1);
}

/// Two faults within one second keep two files.
#[test]
fn a_second_unreadable_store_does_not_replace_the_first() {
    let (f, _) = copied_vault();
    let now = crate::now();
    for text in [&b"first fault"[..], b"second fault"] {
        lose_logs(&f);
        fs::write(data_file(&f, files::STORE), text).unwrap();
        ready(f.data.path(), &f.vault(), now).unwrap();
    }
    let mut held: Vec<Vec<u8>> = brain_index::store::set_aside(f.data.path())
        .iter()
        .map(|n| fs::read(data_file(&f, n)).unwrap())
        .collect();
    held.sort();
    assert_eq!(held, [&b"first fault"[..], b"second fault"]);
}

/// A store whose pages are damaged but whose header reads is found by the check.
#[test]
fn a_store_that_fails_its_check_is_moved_aside() {
    let (f, ids) = copied_vault();
    let store = data_file(&f, files::STORE);
    let mut bytes = fs::read(&store).unwrap();
    let page = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    bytes[page..].fill(0xAB);
    fs::write(&store, &bytes).unwrap();
    upgrade(&f);
    assert_eq!(brain_index::store::set_aside(f.data.path()).len(), 1);
    assert_eq!(record_ids(&f), ids);
}

/// With its list of tables damaged SQLite answers no query, and says why with an error.
#[test]
fn a_store_whose_schema_is_damaged_is_moved_aside() {
    let (f, ids) = copied_vault();
    let store = data_file(&f, files::STORE);
    let mut bytes = fs::read(&store).unwrap();
    let page = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    bytes[100..page].fill(0xAB);
    fs::write(&store, &bytes).unwrap();
    upgrade(&f);
    assert_eq!(brain_index::store::set_aside(f.data.path()).len(), 1);
    assert_eq!(record_ids(&f), ids);
}

#[test]
fn a_store_from_a_newer_brain_is_not_moved_aside() {
    let (f, _) = copied_vault();
    f.store()
        .execute(
            "UPDATE meta SET value = '99' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    assert!(ready(f.data.path(), &f.vault(), crate::now()).is_err());
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
    let version: String = one(
        &f.store(),
        "SELECT value FROM meta WHERE key = 'schema_version'",
        [],
    );
    assert_eq!(version, "99");
}

#[cfg(unix)]
#[test]
fn a_store_that_may_not_be_opened_is_not_moved_aside() {
    use std::os::unix::fs::PermissionsExt;
    let (f, _) = copied_vault();
    let store = data_file(&f, files::STORE);
    fs::set_permissions(&store, fs::Permissions::from_mode(0o000)).unwrap();
    // brain makes its own file its own again as it opens it.
    let _ = ready(f.data.path(), &f.vault(), crate::now());
    assert!(store.is_file());
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
}

// After a restore, a confirmation the copy never saw.

fn days_ago(n: i64) -> jiff::civil::Date {
    crate::today()
        .checked_sub(jiff::Span::new().days(n))
        .unwrap()
}

fn confirmed(day: jiff::civil::Date, body: &str) -> String {
    format!("---\nconfirmed: {day}\n---\n{body}\n")
}

fn pass_at(f: &Fixture, now: jiff::Timestamp) {
    Index::open(f.data.path())
        .unwrap()
        .reindex(&f.vault(), now)
        .unwrap();
}

/// A store with `before` in it is copied five days ago; `after` is then written and read; the
/// store is lost and restored today, and the vault read again.
fn restored_over(before: &[(&str, String)], after: &[&[(&str, String)]]) -> Fixture {
    let f = Fixture::new();
    for (rel, text) in before {
        f.put(rel, text);
    }
    upgrade(&f);
    pass_at(&f, crate::now());
    brain_index::store::copy_today(f.data.path(), days_ago(5)).unwrap();
    for notes in after {
        for (rel, text) in *notes {
            f.put(rel, text);
        }
        pass_at(&f, crate::now());
    }
    lose_logs(&f);
    fs::remove_file(data_file(&f, files::STORE)).unwrap();
    upgrade(&f);
    pass_at(&f, crate::now());
    f
}

/// The body the confirmation of the note at `rel` is of, when brain holds one.
fn words_of(f: &Fixture, rel: &str) -> Option<String> {
    let c = f.store();
    let (hashed, body): (bool, Option<String>) = c
        .query_row(
            "SELECT n.confirmed_hash IS NOT NULL, w.body FROM notes n
             LEFT JOIN confirmed_words w ON w.note = n.id WHERE n.path = ?1",
            [rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        hashed,
        body.is_some(),
        "{rel}: a hash and its words go together"
    );
    body.map(|b| b.trim().to_string())
}

#[test]
fn a_confirmation_newer_than_the_copy_takes_no_words() {
    let held = [
        ("old.md", confirmed(days_ago(30), "old words")),
        ("plain.md", "plain words\n".to_string()),
    ];
    let given = [
        ("old.md", confirmed(days_ago(1), "old words")),
        ("plain.md", confirmed(days_ago(2), "plain words")),
        // The copy's day and the restore's day are both in doubt.
        ("new.md", confirmed(days_ago(5), "new words")),
        ("today.md", confirmed(days_ago(0), "today words")),
    ];
    let edited = [
        ("old.md", confirmed(days_ago(1), "old words, edited")),
        ("plain.md", confirmed(days_ago(2), "plain words, edited")),
        ("new.md", confirmed(days_ago(5), "new words, edited")),
        ("today.md", confirmed(days_ago(0), "today words, edited")),
    ];
    let f = restored_over(&held, &[&given, &edited]);
    for rel in ["old.md", "plain.md", "new.md", "today.md"] {
        assert_eq!(words_of(&f, rel), None, "{rel}");
    }
}

#[test]
fn a_confirmation_in_the_copy_keeps_its_words() {
    let held = [("a.md", confirmed(days_ago(30), "the words confirmed"))];
    let edited = [("a.md", confirmed(days_ago(30), "words written since"))];
    let f = restored_over(&held, &[&edited]);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("the words confirmed"));
}

#[test]
fn a_confirmation_from_before_the_copy_takes_its_words() {
    let after = [("a.md", confirmed(days_ago(6), "the words"))];
    let f = restored_over(&[], &[&after]);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("the words"));
}

#[test]
fn a_confirmation_after_the_restore_takes_its_words() {
    let held = [("a.md", "plain\n".to_string())];
    let f = restored_over(&held, &[]);
    let tomorrow = crate::now() + jiff::SignedDuration::from_hours(24);
    f.put("a.md", &confirmed(days_ago(-1), "confirmed again"));
    pass_at(&f, tomorrow);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("confirmed again"));
    // A line from the doubtful days, put back over a later confirmation, changes nothing.
    f.put("a.md", &confirmed(days_ago(2), "other words"));
    pass_at(&f, tomorrow);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("confirmed again"));
}
