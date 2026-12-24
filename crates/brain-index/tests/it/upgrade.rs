//! The upgrade from a release before the store: every id and vector kept, no note written.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use brain_index::HashEmbedder;
use brain_index::people::{Name, Scope, Verdict, acknowledge_loss, may_record};
use brain_index::store::Updating;
use brain_index::upgrade::{Carry, ExtraFold, Upgraded, ready, ready_with};
use brain_index::{Index, activity, db, files, sessions, store};
use brain_note::{Note, Place, Vault};
use brain_platform::fs::{ThreadGate, gate_this_thread};
use ll_core::embed::{EmbeddingProvider, ModelConfig};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, params};

use crate::{Fixture, Midnight, fold};
use brain_platform::clock::{Clock, FixedClock, SystemClock};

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
    upgrade_on(f, &SystemClock).0
}

/// An upgrade, and the day it wrote, the clock read once as `Fixture::pass_on` reads it.
fn upgrade_on(
    f: &Fixture,
    clock: &dyn Clock,
) -> (Option<brain_index::upgrade::Upgraded>, jiff::civil::Date) {
    let at = clock.now();
    let up = ready(f.data.path(), &f.vault(), at).unwrap();
    (up, at.to_zoned(jiff::tz::TimeZone::system()).date())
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
            "---\nowner: riley\nconfirmed: 2026-11-01\nreview: 2027-02-01\nstatus: open\n---\n# Pricing\nwe fire by the week\n",
        )],
    );
    let (up, today) = upgrade_on(&f, &SystemClock);
    up.unwrap();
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
    let today = today.to_string();
    let s = |v: &str| Some(v.to_string());
    assert_eq!(
        row,
        [
            s("riley"),
            s("riley"),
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
    assert!(words.1.contains("we fire by the week"), "{}", words.1);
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
pub(crate) fn cut(f: &Fixture, point: &str) {
    cut_in(f, "upgrade::upgrade_child", point);
}

/// Runs the ignored test `child` over the folders of `f`, and stops it at `point`.
fn cut_in(f: &Fixture, child: &str, point: &str) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([child, "--exact", "--ignored", "--nocapture"])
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
    assert!(data_file(f, files::CACHE).exists());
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
    assert!(!data_file(&f, files::BRAIN).exists());
    assert!(data_file(&f, files::OLD_INDEX).exists());
    finished_whole(&f);
}

#[test]
fn a_crash_after_the_store_keeps_every_vector() {
    for point in ["store-renamed", "index-built"] {
        let f = Fixture::new();
        with_six(&f);
        cut(&f, point);
        assert!(data_file(&f, files::BRAIN).exists(), "{point}");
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
    assert!(!data_file(&f, files::BRAIN_MADE).exists());
    upgrade(&f);
    assert!(data_file(&f, files::BRAIN_MADE).exists());
}

#[test]
fn leftovers_are_cleared() {
    let f = Fixture::new();
    with_six(&f);
    upgrade(&f);
    let left = [
        "brain.db.building",
        "brain.db.building-wal",
        "cache.db.building",
        "cache.db.building-shm",
        "brain.db.tmp.4242",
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
    assert!(data_file(&f, files::BRAIN).is_file());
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
    fs::copy(data_file(&f, "other.db-wal"), data_file(&f, "cache.db-wal")).unwrap();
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
        let _ = fs::remove_file(format!("{}{end}", data_file(&f, files::BRAIN).display()));
    }
    old_brain(&f, &[]);
    upgrade(&f);
    assert_eq!(record_ids(&f), ids);
}

#[test]
fn a_store_marker_beside_an_old_index_migrates() {
    let f = Fixture::new();
    with_six(&f);
    fs::write(data_file(&f, files::BRAIN_MADE), "").unwrap();
    // A daily copy too: an index.db with notes still migrates (spec: "always migrates").
    let copies = data_file(&f, files::BRAIN_COPIES);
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
    assert!(data_file(&f, files::BRAIN).exists());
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
    assert!(!data_file(&f, files::BRAIN).exists());
    fs::remove_file(f.vault.path().join(".brain")).unwrap();
    upgrade(&f).unwrap();
    assert!(data_file(&f, files::BRAIN).exists());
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
    drop(
        db::open(
            &data_file(&f, files::BRAIN),
            &brain_index::store::MIGRATIONS.first(0),
            db::Durability::Full,
        )
        .unwrap(),
    );
    assert!(fs::metadata(data_file(&f, files::BRAIN)).unwrap().len() > 0);
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    Index::open(f.data.path()).unwrap();
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
    // One that names no steps at all, beside its marker, is migrated too.
    let f = Fixture::new();
    f.put("a.md", "a note\n");
    Connection::open(data_file(&f, files::BRAIN))
        .unwrap()
        .execute_batch("CREATE TABLE t(x)")
        .unwrap();
    fs::write(data_file(&f, files::BRAIN_MADE), "").unwrap();
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    Index::open(f.data.path()).unwrap();
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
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
        let _ = fs::remove_file(format!("{}{end}", data_file(&f, files::BRAIN).display()));
    }
    fs::write(data_file(&f, files::BRAIN), b"").unwrap();
    upgrade(&f);
    assert_eq!(record_ids(&f), ids);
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
        let _ = fs::remove_file(format!("{}{end}", data_file(f, files::BRAIN).display()));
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
    fs::write(data_file(&f, files::BRAIN), GARBAGE).unwrap();
    fs::write(data_file(&f, "brain.db-wal"), b"a log of the fault").unwrap();
    upgrade(&f);
    let aside = brain_index::store::set_aside(f.data.path());
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(aside[0].starts_with("brain.db.unreadable-"), "{aside:?}");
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
    fs::write(data_file(&f, files::BRAIN), GARBAGE).unwrap();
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
        fs::write(data_file(&f, files::BRAIN), text).unwrap();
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
    let store = data_file(&f, files::BRAIN);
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
    let store = data_file(&f, files::BRAIN);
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
            "INSERT INTO schema_migrations(namespace, id, applied_at)
             VALUES ('store', '9999_newer', '2026-12-11T00:00:00Z')",
            [],
        )
        .unwrap();
    assert!(ready(f.data.path(), &f.vault(), crate::now()).is_err());
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
    let newer: i64 = one(
        &f.store(),
        "SELECT count(*) FROM schema_migrations WHERE id = '9999_newer'",
        [],
    );
    assert_eq!(newer, 1);
}

/// A daily copy and a log beside a record are brain's own too: one this user may not write would
/// otherwise fail every start that rebuilds or opens it.
#[cfg(unix)]
#[test]
fn a_daily_copy_and_a_log_that_may_not_be_written_are_made_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    released(&f, "0.9.0");
    let day = daily_copy(&f, files::HOURS, files::HOURS_COPIES, 10);
    let copy = data_file(&f, files::HOURS_COPIES).join(format!("1.{day}.db"));
    out_of_step_meta(&copy);
    lose(&f, files::HOURS);
    fs::write(data_file(&f, files::HOURS), "").unwrap();
    let log = data_file(&f, &format!("{}-wal", files::ACTIVITY));
    fs::write(&log, "").unwrap();
    for path in [&copy, &log] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o400)).unwrap();
    }
    let modes = |f: &Fixture| -> Vec<(String, u32)> {
        let mut all = Vec::new();
        let mut dirs = vec![f.data.path().to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let meta = fs::symlink_metadata(entry.path()).unwrap();
                if meta.is_dir() {
                    dirs.push(entry.path());
                } else {
                    let name = entry
                        .path()
                        .strip_prefix(f.data.path())
                        .unwrap()
                        .display()
                        .to_string();
                    all.push((name, meta.permissions().mode() & 0o777));
                }
            }
        }
        all
    };

    start(&f);

    let shut: Vec<_> = modes(&f)
        .into_iter()
        .filter(|(_, mode)| mode & 0o200 == 0)
        .collect();
    assert!(shut.is_empty(), "{shut:?}");
    assert_eq!(
        kept_before_rebuild(&f),
        [format!(
            "{}.1.{day}.db.before-rebuild-1",
            files::HOURS_COPIES
        )]
    );
}

#[cfg(unix)]
#[test]
fn a_store_that_may_not_be_opened_is_not_moved_aside() {
    use std::os::unix::fs::PermissionsExt;
    let (f, ids) = copied_vault();
    let store = data_file(&f, files::BRAIN);
    fs::set_permissions(&store, fs::Permissions::from_mode(0o000)).unwrap();
    // brain makes its own file its own again before it opens it.
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    let mode = fs::metadata(&store).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    assert!(brain_index::store::set_aside(f.data.path()).is_empty());
    assert_eq!(record_ids(&f), ids);
}

#[cfg(unix)]
#[test]
fn a_cache_that_may_not_be_opened_does_not_stop_a_start() {
    use std::os::unix::fs::PermissionsExt;
    let (f, ids) = copied_vault();
    let cache = data_file(&f, files::CACHE);
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o000)).unwrap();
    ready(f.data.path(), &f.vault(), crate::now()).unwrap();
    let mode = fs::metadata(&cache).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    assert_eq!(f.fts("alpha"), ["a.md"]);
    assert_eq!(record_ids(&f), ids);
}

/// A file made unreadable after a writer's start is made owner-only again by the next reader
/// that opens it, as its open makes it, rather than shutting every reader out until the next
/// start.
#[cfg(unix)]
fn reader_opens_locked(name: &str, open: impl Fn(&Path) -> anyhow::Result<()>) {
    use std::os::unix::fs::PermissionsExt;
    let (f, ids) = copied_vault();
    let path = data_file(&f, name);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    open(f.data.path()).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{name}: {mode:o}");
    assert_eq!(f.fts("alpha"), ["a.md"]);
    assert_eq!(record_ids(&f), ids);
}

#[cfg(unix)]
#[test]
fn a_cache_that_may_not_be_opened_opens_for_the_index() {
    reader_opens_locked(files::CACHE, |data| Index::open(data).map(drop));
}

#[cfg(unix)]
#[test]
fn a_store_that_may_not_be_opened_opens_for_the_index() {
    reader_opens_locked(files::BRAIN, |data| Index::open(data).map(drop));
}

#[cfg(unix)]
#[test]
fn a_store_that_may_not_be_opened_opens_for_a_copy() {
    reader_opens_locked(files::BRAIN, |data| {
        brain_index::store::Store::open_current(data, std::time::Duration::from_secs(1)).map(drop)
    });
}

// After a restore, a confirmation the copy never saw.

/// The one instant a restore test counts its days from and reads its vault at, so midnight in the
/// middle of one shifts nothing.
struct At(jiff::Timestamp);

impl At {
    fn read(clock: &dyn Clock) -> At {
        At(clock.now())
    }

    fn days_ago(&self, n: i64) -> jiff::civil::Date {
        let day = self.0.to_zoned(jiff::tz::TimeZone::system()).date();
        day.checked_sub(jiff::Span::new().days(n)).unwrap()
    }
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
fn restored_over(at: &At, before: &[(&str, String)], after: &[&[(&str, String)]]) -> Fixture {
    let f = Fixture::new();
    for (rel, text) in before {
        f.put(rel, text);
    }
    upgrade_on(&f, &FixedClock(at.0));
    pass_at(&f, at.0);
    brain_index::store::copy_today(f.data.path(), at.days_ago(5)).unwrap();
    for notes in after {
        for (rel, text) in *notes {
            f.put(rel, text);
        }
        pass_at(&f, at.0);
    }
    lose_logs(&f);
    fs::remove_file(data_file(&f, files::BRAIN)).unwrap();
    upgrade_on(&f, &FixedClock(at.0));
    pass_at(&f, at.0);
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
fn a_restore_test_counts_its_days_from_the_instant_it_reads_at() {
    let at = At::read(&Midnight::default());
    let held = [("a.md", "---\nstatus: open\n---\nplain\n".to_string())];
    let f = restored_over(&at, &held, &[]);
    let dated: String = one(&f.store(), "SELECT status_at FROM notes", []);
    assert_eq!(dated, at.days_ago(0).to_string());
}

#[test]
fn a_confirmation_newer_than_the_copy_takes_no_words() {
    let at = At::read(&SystemClock);
    let held = [
        ("old.md", confirmed(at.days_ago(30), "old words")),
        ("plain.md", "plain words\n".to_string()),
    ];
    let given = [
        ("old.md", confirmed(at.days_ago(1), "old words")),
        ("plain.md", confirmed(at.days_ago(2), "plain words")),
        // The copy's day and the restore's day are both in doubt.
        ("new.md", confirmed(at.days_ago(5), "new words")),
        ("today.md", confirmed(at.days_ago(0), "today words")),
    ];
    let edited = [
        ("old.md", confirmed(at.days_ago(1), "old words, edited")),
        ("plain.md", confirmed(at.days_ago(2), "plain words, edited")),
        ("new.md", confirmed(at.days_ago(5), "new words, edited")),
        ("today.md", confirmed(at.days_ago(0), "today words, edited")),
    ];
    let f = restored_over(&at, &held, &[&given, &edited]);
    for rel in ["old.md", "plain.md", "new.md", "today.md"] {
        assert_eq!(words_of(&f, rel), None, "{rel}");
    }
}

#[test]
fn a_confirmation_in_the_copy_keeps_its_words() {
    let at = At::read(&SystemClock);
    let held = [("a.md", confirmed(at.days_ago(30), "the words confirmed"))];
    let edited = [("a.md", confirmed(at.days_ago(30), "words written since"))];
    let f = restored_over(&at, &held, &[&edited]);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("the words confirmed"));
}

#[test]
fn a_confirmation_from_before_the_copy_takes_its_words() {
    let at = At::read(&SystemClock);
    let after = [("a.md", confirmed(at.days_ago(6), "the words"))];
    let f = restored_over(&at, &[], &[&after]);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("the words"));
}

#[test]
fn a_confirmation_after_the_restore_takes_its_words() {
    let at = At::read(&SystemClock);
    let held = [("a.md", "plain\n".to_string())];
    let f = restored_over(&at, &held, &[]);
    let tomorrow = at.0 + jiff::SignedDuration::from_hours(24);
    f.put("a.md", &confirmed(at.days_ago(-1), "confirmed again"));
    pass_at(&f, tomorrow);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("confirmed again"));
    // A line from the doubtful days, put back over a later confirmation, changes nothing.
    f.put("a.md", &confirmed(at.days_ago(2), "other words"));
    pass_at(&f, tomorrow);
    assert_eq!(words_of(&f, "a.md").as_deref(), Some("confirmed again"));
}

/// The names in the data folder, logs left out.
fn data_names(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(f.data.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    names.sort();
    names
}

fn namespaces(path: &Path) -> Vec<String> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare("SELECT DISTINCT namespace FROM schema_migrations ORDER BY namespace")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn legacy_folded(f: &Fixture) -> Option<String> {
    use rusqlite::OptionalExtension;
    f.store()
        .query_row(
            "SELECT value FROM meta WHERE key = 'legacy_folded'",
            [],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
}

#[test]
fn the_day_an_upgrade_wrote_holds_across_midnight() {
    let f = Fixture::new();
    f.put("a.md", "---\nstatus: open\n---\nalpha\n");
    let (_, day) = upgrade_on(&f, &Midnight::default());
    let dated: String = one(&f.store(), "SELECT status_at FROM notes", []);
    assert_eq!(dated, day.to_string());
}

#[test]
fn a_fresh_home_creates_only_brain_db_and_cache_db() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    assert!(upgrade(&f).is_none());
    assert_eq!(
        data_names(&f),
        [files::BRAIN, files::BRAIN_MADE, files::CACHE]
    );
    assert_eq!(legacy_folded(&f).as_deref(), Some("1"));
    assert_eq!(
        namespaces(&data_file(&f, files::BRAIN)),
        ["activity", "sessions", "store"]
    );
    assert_eq!(
        namespaces(&data_file(&f, files::CACHE)),
        ["index", "sessions_cache"]
    );
    let store = brain_index::store::Store::open(f.data.path()).unwrap();
    assert_eq!(store.synchronous_mode().unwrap(), 2);
    let current =
        brain_index::store::Store::open_current(f.data.path(), std::time::Duration::from_secs(1))
            .unwrap();
    assert_eq!(current.synchronous_mode().unwrap(), 2);
    assert_eq!(f.fts("alpha"), ["a.md"]);
    assert!(Index::open(f.data.path()).is_ok(), "a reader answers");
}

/// Something done to the file or folder at a path.
type Change = fn(&Path);

/// A release before `brain.db` kept its record in `store.db`: a writer folds it, and makes nothing
/// over it, not even from an older index left beside it, whose notes that store already holds.
#[test]
fn a_pre_phase0_store_is_folded_not_overwritten() {
    let plant: [(&str, Change); 4] = [
        ("store.db", |data| {
            let store = brain_index::store::LEGACY_STORE_MIGRATIONS;
            drop(db::open(&data.join(files::STORE), store, db::Durability::Full).unwrap());
        }),
        ("store.made", |data| {
            fs::write(data.join(files::MADE), "").unwrap()
        }),
        ("store-copies", |data| {
            fs::create_dir(data.join(files::COPIES)).unwrap();
            fs::write(data.join(files::COPIES).join("1.2026-12-01.db"), "").unwrap();
        }),
        ("old index beside store.db", |data| {
            let store = brain_index::store::LEGACY_STORE_MIGRATIONS;
            drop(db::open(&data.join(files::STORE), store, db::Durability::Full).unwrap());
        }),
    ];
    for (what, plant) in plant {
        let f = Fixture::new();
        if what == "old index beside store.db" {
            with_six(&f);
        } else {
            f.put("a.md", "alpha\n");
        }
        plant(f.data.path());
        // A row only the planted store holds.
        let store = data_file(&f, files::STORE);
        if store.exists() {
            Connection::open(&store)
                .unwrap()
                .execute("INSERT INTO meta(key, value) VALUES ('kept', 'there')", [])
                .unwrap();
        }
        let planted = store.exists();

        upgrade(&f);

        let kept: i64 = one(
            &f.store(),
            "SELECT count(*) FROM meta WHERE key = 'kept'",
            [],
        );
        assert_eq!(kept, i64::from(planted), "{what}");
        assert!(data_file(&f, files::BRAIN_MADE).exists(), "{what}");
        assert!(fold::is_stub(&store), "{what}");
        assert!(!data_file(&f, files::OLD_INDEX).exists(), "{what}");
        assert!(!f.fts("alpha").is_empty(), "{what}");
    }
    // Once this release's record is here, an empty store.db beside it holds nothing to fold.
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    fs::write(data_file(&f, files::STORE), "").unwrap();
    upgrade(&f);
    for live in [files::HOURS, "activity.db", "transcripts.db"] {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        let path = data_file(&f, live);
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE t(x)")
            .unwrap();
        upgrade(&f);
        assert!(data_file(&f, files::BRAIN_MADE).exists(), "{live}");
        assert_eq!(f.fts("alpha"), ["a.md"], "{live}");
    }
}

fn is_updating<T>(opened: anyhow::Result<T>) -> bool {
    opened.err().is_some_and(|e| e.is::<Updating>())
}

/// Every reader of `brain.db` finds it updating, and none makes a file.
fn readers_make_nothing(f: &Fixture, what: &str) {
    let data = f.data.path();
    assert!(
        is_updating(brain_index::store::Store::open(data)),
        "{what}: Store::open"
    );
    let current = brain_index::store::Store::open_current(data, std::time::Duration::from_secs(1));
    assert!(is_updating(current), "{what}: Store::open_current");
    assert!(is_updating(Index::open(data)), "{what}: Index::open");
    for end in ["-wal", "-shm"] {
        let log = data_file(f, &format!("{}{end}", files::BRAIN));
        assert!(!log.exists(), "{what}: {}", log.display());
    }
}

/// `brain.db` is lost while `brain-copies` holds a copy: no reader makes one, and the writer's
/// start brings back the copy; with no copy that reads, it walks the vault again, keeping every
/// note's own id.
#[test]
fn non_writer_after_brain_db_loss_creates_no_file_and_writer_restores_from_copy() {
    let (f, ids) = copied_vault();
    let brain = data_file(&f, files::BRAIN);

    lose_logs(&f);
    fs::remove_file(&brain).unwrap();
    readers_make_nothing(&f, "deleted");
    assert!(!brain.exists());
    upgrade(&f);
    assert_eq!(record_ids(&f), ids, "deleted");

    lose_logs(&f);
    fs::write(&brain, b"").unwrap();
    readers_make_nothing(&f, "empty");
    assert_eq!(fs::metadata(&brain).unwrap().len(), 0);
    upgrade(&f);
    assert_eq!(record_ids(&f), ids, "empty");

    // A file whose namespaces hold no record of the notes is no record of them: set aside whole.
    lose_logs(&f);
    fs::remove_file(&brain).unwrap();
    for m in [
        brain_index::sessions::BRAIN_SESSIONS_MIGRATIONS,
        brain_index::activity::BRAIN_ACTIVITY_MIGRATIONS,
    ] {
        drop(db::open(&brain, m, db::Durability::Full).unwrap());
    }
    upgrade(&f);
    let aside = brain_index::store::set_aside(f.data.path());
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        namespaces(&data_file(&f, &aside[0])),
        ["activity", "sessions"]
    );
    assert_eq!(record_ids(&f), ids, "without the store namespace");

    // No copy reads: the vault is walked as for a new record, each note keeping its own id.
    let f = Fixture::new();
    f.put("a.md", &format!("---\nid: {ONE}\n---\nalpha\n"));
    f.put("b.md", &format!("---\nid: {TWO}\n---\nbeta\n"));
    upgrade(&f);
    let copies = data_file(&f, files::BRAIN_COPIES);
    fs::create_dir(&copies).unwrap();
    fs::write(copies.join("1.2026-12-01.db"), GARBAGE).unwrap();
    lose_logs(&f);
    fs::remove_file(data_file(&f, files::BRAIN)).unwrap();
    fs::remove_file(data_file(&f, files::BRAIN_MADE)).unwrap();
    upgrade(&f);
    assert_eq!(
        record_ids(&f),
        [
            ("a.md".to_string(), ONE.to_string()),
            ("b.md".to_string(), TWO.to_string())
        ]
    );
    assert_eq!(legacy_folded(&f).as_deref(), Some("1"));
    assert!(data_file(&f, files::BRAIN_MADE).exists());
}

/// Spoils every page of `path` after the first, so its header still reads.
fn spoil_pages(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    let page = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    bytes[page..].fill(0xAB);
    fs::write(path, &bytes).unwrap();
}

/// The index is a cache: one SQLite cannot read is cleared and made again from the vault and the
/// record, which stays as it was, and nothing of it is kept aside.
#[test]
fn unreadable_or_corrupt_cache_db_is_cleared_and_rebuilt_preserving_brain_db() {
    let spoil: [(&str, Change); 2] = [
        ("not a database", |cache| {
            fs::write(cache, GARBAGE).unwrap();
            let mut wal = cache.as_os_str().to_owned();
            wal.push("-wal");
            fs::write(wal, b"a log of the fault").unwrap();
        }),
        ("spoiled pages", spoil_pages),
    ];
    for (what, spoil) in spoil {
        let (f, ids) = copied_vault();
        let cache = data_file(&f, files::CACHE);
        for end in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{end}", cache.display()));
        }
        let brain = brain_platform::fs::file_id(&data_file(&f, files::BRAIN)).unwrap();
        spoil(&cache);
        upgrade(&f);
        assert_eq!(
            one::<String>(&f.sql(), "PRAGMA quick_check", []),
            "ok",
            "{what}"
        );
        assert_eq!(f.fts("alpha"), ["a.md"], "{what}");
        assert_eq!(record_ids(&f), ids, "{what}");
        assert_eq!(
            brain_platform::fs::file_id(&data_file(&f, files::BRAIN)).unwrap(),
            brain,
            "{what}"
        );
        assert!(
            brain_index::store::set_aside(f.data.path()).is_empty(),
            "{what}"
        );
        let kept: Vec<String> = data_names(&f)
            .into_iter()
            .filter(|n| n.starts_with(files::CACHE) && n.as_str() != files::CACHE)
            .collect();
        assert!(kept.is_empty(), "{what}: {kept:?}");
        Index::open(f.data.path()).unwrap();
    }
}

const EXTRA_ONE: &str = "CREATE TABLE extra_rows(x TEXT NOT NULL);";
const EXTRA_TWO: &str = "INSERT INTO extra_rows VALUES ('second step');";
const EXTRA_THREE: &str = "INSERT INTO extra_rows VALUES ('third step');";
const EXTRA_STEPS: [(&str, &str); 3] = [
    ("0001_extra", EXTRA_ONE),
    ("0002_extra", EXTRA_TWO),
    ("0003_extra", EXTRA_THREE),
];

/// A namespace a later part of brain adds to `brain.db`, at its first `n` steps.
fn extra_brain(n: usize) -> db::Migrations<'static> {
    db::Migrations {
        namespace: "extra_brain",
        steps: &EXTRA_STEPS[..n],
    }
}

/// The same, in `cache.db`.
fn extra_cache(n: usize) -> db::Migrations<'static> {
    db::Migrations {
        namespace: "extra_cache",
        steps: &EXTRA_STEPS[..n],
    }
}

fn extra_rows(path: &Path) -> Vec<String> {
    let c = Connection::open(path).unwrap();
    let mut st = c.prepare("SELECT x FROM extra_rows ORDER BY x").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Copies `extra_rows` from a `cache.db` being replaced into its rebuild.
fn carry(from: &Connection, to: &Connection) -> anyhow::Result<()> {
    let rows: Vec<String> = from
        .prepare("SELECT x FROM extra_rows WHERE x LIKE 'kept%'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for x in rows {
        to.execute("INSERT INTO main.extra_rows(x) VALUES (?1)", [x])?;
    }
    Ok(())
}

/// Every namespace of both files is brought up to date by a writer's start: when the files are
/// made, when they are there, and when `brain.db` comes back from a copy; and a rebuilt `cache.db`
/// keeps what its namespaces carry over.
#[test]
fn writer_ready_migrates_new_step_on_non_store_namespace_and_after_restore() {
    use brain_index::upgrade::{Carry, ExtraFold, ready_with};
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let start = |n: usize, carried: bool| {
        let (brain, cache) = (extra_brain(n), extra_cache(n));
        let carry: &Carry = &carry;
        ready_with(
            f.data.path(),
            &f.vault(),
            crate::now(),
            &[ExtraFold {
                migrations: &brain,
                carry_on_rebuild: None,
                legacy: None,
            }],
            &[ExtraFold {
                migrations: &cache,
                carry_on_rebuild: carried.then_some(carry),
                legacy: None,
            }],
        )
        .unwrap();
    };
    let (brain, cache) = (data_file(&f, files::BRAIN), data_file(&f, files::CACHE));

    start(1, true);
    assert_eq!(extra_rows(&brain), Vec::<String>::new(), "made");
    assert_eq!(extra_rows(&cache), Vec::<String>::new(), "made");

    Connection::open(&cache)
        .unwrap()
        .execute(
            "INSERT INTO extra_rows VALUES ('kept across a rebuild')",
            [],
        )
        .unwrap();
    start(2, true);
    assert_eq!(extra_rows(&brain), ["second step"], "there");
    assert_eq!(
        extra_rows(&cache),
        ["kept across a rebuild", "second step"],
        "there"
    );

    brain_index::store::copy_today(f.data.path(), crate::today()).unwrap();
    lose_logs(&f);
    fs::remove_file(&brain).unwrap();
    let migration_copies = || -> Vec<String> {
        data_names(&f)
            .into_iter()
            .filter(|n| n.starts_with(&format!("{}.v", files::BRAIN)))
            .collect()
    };
    let before = migration_copies();
    start(3, true);
    assert_eq!(
        extra_rows(&brain),
        ["second step", "third step"],
        "restored"
    );
    // Migrated before it was put in place, so no copy of it from before the step is kept.
    assert_eq!(migration_copies(), before);

    // An index no pass finished is made again, carrying what its namespaces keep.
    Connection::open(&cache)
        .unwrap()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    start(3, true);
    assert_eq!(
        extra_rows(&cache),
        ["kept across a rebuild", "second step", "third step"],
        "rebuilt"
    );
    assert_eq!(f.fts("alpha"), ["a.md"]);
    // Without a carry, nothing of the old file is kept.
    Connection::open(&cache)
        .unwrap()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    start(3, false);
    assert_eq!(
        extra_rows(&cache),
        ["second step", "third step"],
        "rebuilt with no carry"
    );
}

/// An index no pass finished is built again with the vectors of the one it replaces, and one only
/// another namespace wrote is built over.
#[test]
fn an_unfinished_index_is_rebuilt_keeping_its_vectors() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    upgrade(&f);
    let mut idx = Index::open(f.data.path()).unwrap();
    let made = idx
        .embed_pending(&HashEmbedder::new(8), 16, crate::today())
        .unwrap();
    assert_eq!(made.done, 2);
    drop(idx);
    f.sql()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    upgrade(&f);
    let mut idx = Index::open(f.data.path()).unwrap();
    let e = idx
        .embed_pending(&Refuses(HashEmbedder::new(8)), 16, crate::today())
        .unwrap();
    assert_eq!((e.done, e.pending), (0, 0));
    drop(idx);

    let cache = data_file(&f, files::CACHE);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", cache.display()));
    }
    let sessions = brain_index::sessions::CACHE_SESSIONS_MIGRATIONS;
    drop(db::open(&cache, sessions, db::Durability::Normal).unwrap());
    upgrade(&f);
    assert_eq!(f.fts("alpha"), ["a.md"]);
}

/// A rebuilt cache carries what was said, but nothing `brain.db` has fenced since it was said:
/// the old file still holds it.
#[test]
fn a_rebuilt_cache_keeps_the_sessions_and_nothing_deleted() {
    use brain_index::sessions::{Exchange, Parsed, Sessions, Switch};

    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    let at = crate::now();
    let said = |uuid: &str, cwd: &str, word: &str| Exchange {
        uuid: uuid.into(),
        records: vec![uuid.into()],
        session: format!("s-{uuid}"),
        cwd: Some(cwd.into()),
        branch: None,
        at,
        until: at,
        agent: false,
        typed: false,
        text: format!("glaze {word}"),
        title: Some(format!("title {word}")),
    };
    let mut store = Sessions::open(f.data.path(), at, "1").unwrap();
    store.set_switch(Switch::On).unwrap();
    let parsed = Parsed {
        exchanges: vec![
            said("record", "/work/kiln", "qzvxrecord"),
            said("session", "/work/kiln", "qzvxsession"),
            said("days", "/work/attic", "qzvxdays"),
            said("skip", "/work/shed", "qzvxskip"),
            said("kept", "/work/kiln", "celadon"),
            said("late", "/work/kiln", "qzvxlate"),
        ],
        titles: vec![("s-kept".into(), "Glazes".into(), 2)],
        withheld: 0,
        agents: false,
    };
    store
        .take_file(Path::new("a.jsonl"), (1, 1), &parsed)
        .unwrap();
    drop(store);
    // A fence written while no writer ran: the next start takes what it keeps out.
    let brain = rusqlite::Connection::open(data_file(&f, files::BRAIN)).unwrap();
    brain
        .execute(
            "INSERT INTO session_tombstones(kind, value, made) VALUES ('record', 'late', 1)",
            [],
        )
        .unwrap();
    drop(brain);
    upgrade(&f);
    let count = |sql: &str| -> i64 {
        rusqlite::Connection::open(data_file(&f, files::CACHE))
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(
        count("SELECT count(*) FROM session_exchanges WHERE uuid = 'late'"),
        0
    );
    assert_eq!(count("SELECT count(*) FROM session_exchanges"), 5);
    let day = brain_index::sessions::day_of(at).to_string();
    let brain = rusqlite::Connection::open(data_file(&f, files::BRAIN)).unwrap();
    brain
        .execute_batch(&format!(
            "INSERT INTO session_tombstones(kind, value, last, folder, made) VALUES
                 ('record', 'record', '', '', 1), ('session', 's-session', '', '', 1),
                 ('days', '{day}', '{day}', '/work/attic', 1);
             INSERT INTO session_skips(folder) VALUES ('/work/shed');"
        ))
        .unwrap();
    drop(brain);
    f.sql()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    upgrade(&f);

    let cache = rusqlite::Connection::open(data_file(&f, files::CACHE)).unwrap();
    let column = |sql: &str| -> Vec<String> {
        let mut st = cache.prepare(sql).unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(column("SELECT uuid FROM session_exchanges"), ["kept"]);
    assert_eq!(column("SELECT record FROM session_records"), ["kept"]);
    assert_eq!(column("SELECT session FROM session_seen"), ["s-kept"]);
    assert_eq!(column("SELECT title FROM session_titles"), ["Glazes"]);
    assert_eq!(column("SELECT file FROM session_reads"), ["a.jsonl"]);
    assert_eq!(
        column("SELECT text FROM session_exchanges_fts WHERE session_exchanges_fts MATCH 'glaze'"),
        ["glaze celadon"]
    );
    assert_eq!(
        column("SELECT value FROM fence_meta WHERE key = 'fence_mirror_complete'"),
        ["1"]
    );
    assert_eq!(
        column("SELECT folder FROM fence_session_skips"),
        ["/work/shed"]
    );
    drop(cache);
    let bytes = fs::read(data_file(&f, files::CACHE)).unwrap();
    for word in [
        "qzvxrecord",
        "qzvxsession",
        "qzvxdays",
        "qzvxskip",
        "qzvxlate",
    ] {
        assert!(
            !bytes.windows(word.len()).any(|w| w == word.as_bytes()),
            "{word}"
        );
    }

    // A cache made before sessions lived there starts all the same.
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", data_file(&f, files::CACHE).display()));
    }
    drop(
        db::open(
            &data_file(&f, files::CACHE),
            db::INDEX_MIGRATIONS,
            db::Durability::Normal,
        )
        .unwrap(),
    );
    upgrade(&f);
    assert_eq!(f.fts("alpha"), ["a.md"]);
}

/// A rebuild does not mark as done the scrub a cut delete still owes a store set aside, and a
/// kept file that cannot be scrubbed does not stop the start.
#[test]
fn a_rebuild_scrubs_what_is_set_aside_before_marking_the_mirror() {
    use brain_index::sessions::{CACHE_SESSIONS_MIGRATIONS, Sessions};

    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    let aside = data_file(&f, "transcripts-set-aside-2026-11-20.db");
    drop(db::open(&aside, CACHE_SESSIONS_MIGRATIONS, db::Durability::Full).unwrap());
    rusqlite::Connection::open(&aside)
        .unwrap()
        .execute(
            "INSERT INTO session_exchanges(uuid, session, at, until, agent, typed, text)
             VALUES ('u1', 's1', 1, 1, 0, 0, 'glaze shelf')",
            [],
        )
        .unwrap();
    rusqlite::Connection::open(data_file(&f, files::BRAIN))
        .unwrap()
        .execute(
            "INSERT INTO session_tombstones(kind, value, made) VALUES ('session', 's1', 1)",
            [],
        )
        .unwrap();
    let archive = data_file(&f, files::LEGACY_ARCHIVE);
    fs::create_dir(&archive).unwrap();
    let odd = archive.join("odd.db");
    rusqlite::Connection::open(&odd)
        .unwrap()
        .execute_batch("CREATE TABLE exchanges(x); CREATE TABLE records(x)")
        .unwrap();
    f.sql()
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    upgrade(&f);
    fs::remove_file(&odd).unwrap();
    Sessions::open(f.data.path(), crate::now(), "1").unwrap();
    let held: i64 = rusqlite::Connection::open(&aside)
        .unwrap()
        .query_row("SELECT count(*) FROM session_exchanges", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
}

// Stage A through a writer's start: what a release before `brain.db` left, folded by `ready_with`.

/// A writer's start with the namespaces the daemon adds, and what each takes of an old file.
fn start_at(data: &Path, vault: &Vault) -> anyhow::Result<Option<Upgraded>> {
    let carry: &Carry = &fold::carry_verdicts;
    ready_with(
        data,
        vault,
        crate::now(),
        &[ExtraFold {
            migrations: fold::BRAIN_HOURS,
            carry_on_rebuild: None,
            legacy: Some(fold::HOURS),
        }],
        &[ExtraFold {
            migrations: fold::CACHE_VERDICTS,
            carry_on_rebuild: Some(carry),
            legacy: Some(fold::VERDICTS),
        }],
    )
}

fn start(f: &Fixture) -> Option<Upgraded> {
    start_at(f.data.path(), &f.vault()).unwrap()
}

/// Run only as a child of the crash tests of `start`.
#[test]
#[ignore]
fn start_child() {
    let vault = std::env::var_os("BRAIN_TEST_VAULT").unwrap();
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    start_at(Path::new(&data), &Vault::open(Path::new(&vault)).unwrap()).unwrap();
}

/// The releases whose data folder a writer starts on. 0.10.0, 0.11.1 and 0.12.0 leave what 0.9.0
/// leaves, with the store's two partial indexes: no step was added after it.
const RELEASES: [&str; 6] = ["0.6.0", "0.8.0", "0.9.0", "0.10.0", "0.11.1", "0.12.0"];

fn two_notes() -> [(&'static str, String); 2] {
    [
        ("a.md", format!("---\nid: {ONE}\n---\nalpha\n")),
        ("b.md", format!("---\nid: {TWO}\n---\nbeta\n")),
    ]
}

fn put_notes(f: &Fixture) {
    for (rel, text) in two_notes() {
        f.put(rel, &text);
    }
}

/// Runs `sql` in a database at `path` made by `steps`, in the form a release before `brain.db`
/// wrote: its count of steps in `meta`, and no names.
fn released_file(path: &Path, steps: &db::Migrations, n: usize, sql: &str) {
    let c = Connection::open(path).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL").unwrap();
    for (_, step) in &steps.steps[..n] {
        c.execute_batch(step).unwrap();
    }
    c.execute_batch(&format!(
        "INSERT INTO meta(key, value) VALUES ('schema_version', '{n}'); {sql}"
    ))
    .unwrap();
}

/// `store.db` as a release left it for the vault of `f`: the record this build makes of the same
/// vault, in that release's tables, sharing the whole vault, with `store.made` beside it.
fn released_store(f: &Fixture) {
    let scratch = tempfile::tempdir().unwrap();
    ready(scratch.path(), &f.vault(), crate::now()).unwrap();
    let path = data_file(f, files::STORE);
    released_file(&path, store::LEGACY_STORE_MIGRATIONS, 3, "");
    let c = Connection::open(&path).unwrap();
    let made = scratch.path().join(files::BRAIN);
    c.execute("ATTACH DATABASE ?1 AS made", [made.to_str().unwrap()])
        .unwrap();
    for table in ["vaults", "sources", "notes", "ids", "history"] {
        c.execute(
            &format!("INSERT INTO main.{table} SELECT * FROM made.{table}"),
            [],
        )
        .unwrap();
    }
    c.execute("UPDATE vaults SET shared_folder = ''", [])
        .unwrap();
    fs::write(data_file(f, files::MADE), "").unwrap();
}

/// The data folder of `f` as `release` left it, for a vault of two notes.
fn released(f: &Fixture, release: &str) {
    let (activity, transcripts) = match release {
        "0.6.0" => (2, 1),
        "0.8.0" => (4, 1),
        _ => (5, 2),
    };
    if release == "0.6.0" {
        let notes = two_notes();
        old_brain(f, &[(notes[0].0, &notes[0].1), (notes[1].0, &notes[1].1)]);
    } else {
        put_notes(f);
        released_store(f);
        released_file(
            &data_file(f, files::INDEX_2),
            db::INDEX_MIGRATIONS,
            2,
            "INSERT INTO meta(key, value) VALUES ('model', 'hash');",
        );
        drop(fold::old_verdicts(f));
    }
    drop(fold::old(f, files::ACTIVITY, activity));
    let said = fold::old(f, files::TRANSCRIPTS, transcripts);
    fold::said(&said, "u1", "s1", "/work/a", "the quokka said once");
    if !matches!(release, "0.6.0" | "0.8.0") {
        drop(fold::old(f, files::HOURS, 1));
    }
    if !matches!(release, "0.6.0" | "0.8.0" | "0.9.0") {
        Connection::open(data_file(f, files::STORE))
            .unwrap()
            .execute_batch(
                "CREATE INDEX notes_review ON notes(review) WHERE review IS NOT NULL;
                 CREATE INDEX notes_said ON notes(said) WHERE said IS NOT NULL;",
            )
            .unwrap();
    }
}

fn brain_column(f: &Fixture, sql: &str) -> Vec<String> {
    fold::column(&f.store(), sql)
}

fn cache_column(f: &Fixture, sql: &str) -> Vec<String> {
    fold::column(&Connection::open(f.db()).unwrap(), sql)
}

fn notice(f: &Fixture, kind: &str) -> bool {
    !brain_column(
        f,
        &format!("SELECT value FROM meta WHERE key = 'notice.{kind}'"),
    )
    .is_empty()
}

fn archived_index_copies(f: &Fixture) -> Vec<String> {
    fs::read_dir(data_file(f, files::LEGACY_ARCHIVE))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(files::INDEX_2))
        .collect()
}

/// What holds of the folder of `release` once a start has finished it.
fn upgraded_whole(f: &Fixture, release: &str, what: &str) {
    let what = format!("{release}: {what}");
    assert!(data_file(f, files::BRAIN_MADE).exists(), "{what}");
    assert_eq!(legacy_folded(f).as_deref(), Some("1"), "{what}");
    for name in fold::NAMES {
        let path = data_file(f, name);
        assert!(fold::is_stub(&path), "{what}: {name} is no stub");
        assert!(
            fs::metadata(&path).unwrap().len() <= 64 * 1024,
            "{what}: {name}"
        );
    }
    assert!(!data_file(f, files::MADE).exists(), "{what}");
    assert!(archived_index_copies(f).is_empty(), "{what}");
    assert_eq!(
        record_ids(f),
        [
            ("a.md".to_string(), ONE.to_string()),
            ("b.md".to_string(), TWO.to_string())
        ],
        "{what}"
    );
    // 0.6.0 kept no record of what was shared, so nothing is.
    let shared: Option<String> = one(&f.store(), "SELECT shared_folder FROM vaults", []);
    let was = (release != "0.6.0").then(String::new);
    assert_eq!(shared, was, "{what}: sharing");
    assert!(!notice(f, store::FENCE_LOSS), "{what}");
    assert!(!fold::paused(&f.store()), "{what}");
    assert_eq!(
        brain_column(f, "SELECT value FROM session_meta WHERE key = 'switch'"),
        ["on"],
        "{what}"
    );
    assert_eq!(
        cache_column(
            f,
            "SELECT text FROM session_exchanges_fts WHERE session_exchanges_fts MATCH 'quokka'"
        ),
        ["the quokka said once"],
        "{what}"
    );
    assert_eq!(
        brain_column(f, "SELECT CAST(n AS TEXT) FROM activity_counts"),
        ["4"],
        "{what}"
    );
    let verdicts = cache_column(f, "SELECT label FROM reflex_verdicts");
    let hours = brain_column(f, "SELECT name FROM clients");
    match release {
        "0.6.0" => assert!(verdicts.is_empty() && hours.is_empty(), "{what}"),
        "0.8.0" => {
            assert_eq!(verdicts, ["right"], "{what}");
            assert!(hours.is_empty(), "{what}");
        }
        _ => {
            assert_eq!(verdicts, ["right"], "{what}");
            assert_eq!(hours, ["Client One"], "{what}");
        }
    }
    let indexes = brain_column(
        f,
        "SELECT name FROM sqlite_master WHERE name IN ('notes_review', 'notes_said')",
    );
    assert_eq!(indexes.len(), 2, "{what}");
    assert!(Index::open(f.data.path()).is_ok(), "{what}");
    assert_eq!(f.fts("alpha"), ["a.md"], "{what}");
}

fn a_folder_of_each_upgrades(releases: &[&str]) {
    for &release in releases {
        let f = Fixture::new();
        released(&f, release);
        start(&f);
        upgraded_whole(&f, release, "first start");
        start(&f);
        upgraded_whole(&f, release, "second start");
    }
}

#[test]
fn a_folder_of_each_release_up_to_0_9_upgrades() {
    a_folder_of_each_upgrades(&RELEASES[..3]);
}

#[test]
fn a_folder_of_each_release_after_0_9_upgrades() {
    a_folder_of_each_upgrades(&RELEASES[3..]);
}

fn a_cut_upgrade_finishes(points: [&str; 3]) {
    for point in points {
        let f = Fixture::new();
        released(&f, "0.9.0");
        cut_in(&f, "upgrade::start_child", point);
        start(&f);
        upgraded_whole(&f, "0.9.0", point);
    }
}

#[test]
fn an_upgrade_cut_in_its_fold_finishes() {
    a_cut_upgrade_finishes(["fold-before-commit", "fold-before-seal", "fold-committed"]);
}

#[test]
fn an_upgrade_cut_at_its_stubs_finishes() {
    a_cut_upgrade_finishes(["stub:store.db", "stubbed:store.db", "stubs-done"]);
}

#[test]
fn an_upgrade_cut_in_its_cache_finishes() {
    a_cut_upgrade_finishes(["legacy-added", "cache-sealed", "legacy-folded"]);
}

/// `ready` names no hours, so an `hours.db` is a record the fold did not take: the start stops
/// there, with the doors still shut, whether the store came from a fold or from the vault.
#[test]
fn a_record_the_start_did_not_take_holds_brain_made() {
    for with_store in [true, false] {
        let f = Fixture::new();
        put_notes(&f);
        if with_store {
            released_store(&f);
        }
        drop(fold::old(&f, files::HOURS, 1));

        let err = ready(f.data.path(), &f.vault(), crate::now()).unwrap_err();

        let said = format!("{err:#}");
        assert!(
            said.contains("has not finished upgrading"),
            "{with_store}: {said}"
        );
        assert!(!data_file(&f, files::BRAIN_MADE).exists(), "{with_store}");
        assert!(!fold::is_stub(&data_file(&f, files::HOURS)), "{with_store}");
        start(&f);
        assert_eq!(
            brain_column(&f, "SELECT name FROM clients"),
            ["Client One"],
            "{with_store}"
        );
        assert!(data_file(&f, files::BRAIN_MADE).exists(), "{with_store}");
    }
}

/// A store that was made and is gone, with no copy to bring back: what each old cache holds is
/// still taken, though the record of the notes is made from the vault.
#[test]
fn a_lost_store_still_takes_what_each_old_cache_holds() {
    for file in [files::TRANSCRIPTS, files::VERDICTS, files::INDEX_2] {
        let f = Fixture::new();
        put_notes(&f);
        fs::write(data_file(&f, files::MADE), "").unwrap();
        // The hash of a note's text, by which its vector is kept.
        let scratch = tempfile::tempdir().unwrap();
        ready(scratch.path(), &f.vault(), crate::now()).unwrap();
        let hash: String = one(
            &Connection::open(scratch.path().join(files::CACHE)).unwrap(),
            "SELECT hex(text_hash) FROM notes ORDER BY text_hash LIMIT 1",
            [],
        );
        match file {
            files::TRANSCRIPTS => {
                let said = fold::old(&f, file, 2);
                fold::said(&said, "u1", "s1", "/work/a", "the quokka said once");
            }
            files::VERDICTS => drop(fold::old_verdicts(&f)),
            _ => released_file(
                &data_file(&f, file),
                db::INDEX_MIGRATIONS,
                2,
                &format!(
                    "INSERT INTO meta(key, value) VALUES ('model', 'hash');
                     INSERT INTO vectors VALUES ('hash', 1, x'{hash}', x'00', '2026-01-01');"
                ),
            ),
        }

        start(&f);

        match file {
            files::TRANSCRIPTS => assert_eq!(
                cache_column(&f, "SELECT uuid FROM session_exchanges"),
                ["u1"]
            ),
            files::VERDICTS => assert_eq!(
                cache_column(&f, "SELECT label FROM reflex_verdicts"),
                ["right"]
            ),
            _ => assert_eq!(
                cache_column(&f, "SELECT hex(text_hash) FROM vectors"),
                [hash]
            ),
        }
    }
}

fn sam() -> [Name; 1] {
    [Name::new("Sam Example").unwrap()]
}

fn recording(f: &Fixture) -> Verdict {
    may_record(
        &store::Store::open(f.data.path()).unwrap(),
        &sam(),
        Scope::Record,
    )
}

/// What a start that could not be sure leaves: nobody is recorded until the person answers,
/// past sessions are paused, nothing is shared and the gap is open. Answering it holds.
fn assert_failed_closed(f: &Fixture, what: &str) {
    assert_eq!(recording(f), Verdict::Declined, "{what}");
    assert!(notice(f, store::FENCE_LOSS), "{what}");
    assert!(fold::paused(&f.store()), "{what}");
    let shared: Option<String> = one(&f.store(), "SELECT shared_folder FROM vaults", []);
    assert_eq!(shared, None, "{what}");
    assert!(
        !brain_column(f, "SELECT value FROM meta WHERE key = 'restored.gap'").is_empty(),
        "{what}"
    );
    let left: Vec<String> = data_names(f)
        .into_iter()
        .filter(|n| n.ends_with(".lost"))
        .collect();
    assert!(left.is_empty(), "{what}: {left:?}");
    assert!(acknowledge_loss(&store::Store::open(f.data.path()).unwrap()).unwrap());
    start(f);
    assert_eq!(recording(f), Verdict::Allow, "{what}: said again");
}

/// `store.db` as it is now, kept as the daily copy of `days` ago.
fn daily_copy(f: &Fixture, file: &str, dir: &str, days: i64) -> String {
    let day = crate::today() - jiff::Span::new().days(days);
    fs::create_dir_all(data_file(f, dir)).unwrap();
    let to = data_file(f, dir).join(format!("1.{day}.db"));
    Connection::open(data_file(f, file))
        .unwrap()
        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
    day.to_string()
}

fn lose(f: &Fixture, file: &str) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data_file(f, &format!("{file}{end}")));
    }
}

/// A copy from before someone said no does not hold it, so what comes back from one records
/// nobody until the person answers. With a whole set aside `brain.db` there too, which would
/// vouch for a lost `brain.db`, it still does: that one never held what `store.db` was told.
#[test]
fn a_legacy_store_restored_from_an_old_copy_fails_closed() {
    for set_aside in [false, true] {
        let f = Fixture::new();
        put_notes(&f);
        released_store(&f);
        let copied = daily_copy(&f, files::STORE, files::COPIES, 10);
        Connection::open(data_file(&f, files::STORE))
            .unwrap()
            .execute_batch(
                "INSERT INTO people VALUES ('p1', 'Sam Example', 'person', 'user', 't');
                 INSERT INTO person_names
                 VALUES ('p1:samexample', 'p1', 'Sam Example', 'samexample', 'user');
                 INSERT INTO person_facts
                 VALUES ('f1', 'p1', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '');",
            )
            .unwrap();
        lose(&f, files::STORE);
        if set_aside {
            let aside = data_file(&f, "brain.db.unreadable-1");
            for m in [
                store::MIGRATIONS,
                sessions::BRAIN_SESSIONS_MIGRATIONS,
                activity::BRAIN_ACTIVITY_MIGRATIONS,
                fold::BRAIN_HOURS,
            ] {
                drop(db::open(&aside, m, db::Durability::Normal).unwrap());
            }
        }

        start(&f);

        let gap = brain_column(&f, "SELECT value FROM meta WHERE key = 'restored.gap'");
        assert!(gap[0].starts_with(&copied), "{set_aside}: {gap:?}");
        assert_eq!(record_ids(&f)[0].1, ONE, "{set_aside}");
        assert_failed_closed(&f, &format!("set aside {set_aside}"));
    }
}

/// A damaged record gives way to a copy, and what still reads of who said no since is kept.
#[test]
fn a_damaged_legacy_store_keeps_what_it_still_says_over_its_copy() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    daily_copy(&f, files::STORE, files::COPIES, 10);
    let path = data_file(&f, files::STORE);
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO people VALUES ('p1', 'Sam Example', 'person', 'user', 't');
             INSERT INTO person_names
             VALUES ('p1:samexample', 'p1', 'Sam Example', 'samexample', 'user');
             INSERT INTO person_facts
             VALUES ('f1', 'p1', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '');",
        )
        .unwrap();
    fold::break_table(&path, "history");

    start(&f);

    assert!(acknowledge_loss(&store::Store::open(f.data.path()).unwrap()).unwrap());
    assert_eq!(recording(&f), Verdict::Declined);
}

/// What an earlier release set aside and then answered for itself is not said again: only a
/// record found gone now is read from what was set aside.
#[test]
fn a_healthy_folder_takes_nothing_from_an_older_set_aside_store() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    let aside = data_file(&f, "store.db.unreadable-1");
    released_file(
        &aside,
        store::LEGACY_STORE_MIGRATIONS,
        3,
        "INSERT INTO people VALUES ('p1', 'Sam Example', 'person', 'user', 't');
         INSERT INTO person_names
         VALUES ('p1:samexample', 'p1', 'Sam Example', 'samexample', 'user');
         INSERT INTO person_facts
         VALUES ('f1', 'p1', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '');",
    );

    start(&f);

    assert_eq!(recording(&f), Verdict::Allow);
    assert!(!notice(&f, store::FENCE_LOSS));
}

/// A `brain.db` lost after the upgrade, where no store was ever folded, still holds a record of
/// every note before the first pass.
#[test]
fn a_lost_brain_db_beside_the_stubs_is_built_from_the_vault() {
    let f = Fixture::new();
    released(&f, "0.6.0");
    start(&f);
    lose(&f, files::BRAIN);
    fs::remove_dir_all(data_file(&f, files::BRAIN_COPIES)).unwrap();

    start(&f);

    assert_eq!(record_ids(&f).len(), 2);
}

/// The marker or the copies show there was a store, so its absence is a loss and not a new
/// install.
#[test]
fn a_store_with_only_its_marker_or_copies_is_lost_not_fresh() {
    let inputs: [(&str, Change); 3] = [
        ("marker only", |data| {
            fs::write(data.join(files::MADE), "").unwrap()
        }),
        ("copies only", |data| {
            fs::create_dir(data.join(files::COPIES)).unwrap();
            fs::write(data.join(files::COPIES).join("1.2026-12-01.db"), GARBAGE).unwrap();
        }),
        ("empty file", |data| {
            fs::write(data.join(files::MADE), "").unwrap();
            fs::write(data.join(files::STORE), "").unwrap();
        }),
    ];
    for (what, plant) in inputs {
        let f = Fixture::new();
        put_notes(&f);
        plant(f.data.path());

        start(&f);

        // Each note keeps the id its file holds.
        assert_eq!(record_ids(&f)[1].1, TWO, "{what}");
        assert_failed_closed(&f, what);
    }
    let f = Fixture::new();
    put_notes(&f);
    start(&f);
    assert_eq!(recording(&f), Verdict::Allow);
    assert!(!fold::paused(&f.store()));
    assert!(!data_file(&f, files::LEGACY_ARCHIVE).exists());
}

/// A record SQLite cannot read, with daily copies beside it, is set aside and the newest copy that
/// reads takes its place; with none that reads, the start still finishes. The bytes are kept.
#[test]
fn an_unreadable_legacy_file_with_copies_never_fails_every_start() {
    for (file, dir) in [
        (files::STORE, files::COPIES),
        (files::HOURS, files::HOURS_COPIES),
    ] {
        for whole in [true, false] {
            let what = format!("{file}, a whole copy: {whole}");
            let f = Fixture::new();
            released(&f, "0.9.0");
            if whole {
                daily_copy(&f, file, dir, 1);
            } else {
                fs::create_dir(data_file(&f, dir)).unwrap();
                fs::write(data_file(&f, dir).join("1.2026-12-01.db"), GARBAGE).unwrap();
            }
            lose(&f, file);
            fs::write(data_file(&f, file), GARBAGE).unwrap();

            start(&f);

            let aside: Vec<String> = data_names(&f)
                .into_iter()
                .filter(|n| n.starts_with(&format!("{file}.unreadable-")))
                .collect();
            assert_eq!(aside.len(), 1, "{what}: {aside:?}");
            assert_eq!(
                fs::read(data_file(&f, &aside[0])).unwrap(),
                GARBAGE,
                "{what}"
            );
            assert!(data_file(&f, files::BRAIN_MADE).exists(), "{what}");
            let clients = brain_column(&f, "SELECT name FROM clients");
            let kept = whole || file == files::STORE;
            assert_eq!(clients.is_empty(), !kept, "{what}");
            assert!(fold::paused(&f.store()), "{what}");
            start(&f);
        }
    }
}

/// Hours switched off stay off: the copy that comes back says so.
#[test]
fn a_lost_hours_record_is_restored_with_hours_still_off() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    Connection::open(data_file(&f, files::HOURS))
        .unwrap()
        .execute("UPDATE settings SET value = 'off' WHERE key = 'hours'", [])
        .unwrap();
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);

    start(&f);

    assert_eq!(
        brain_column(&f, "SELECT value FROM settings WHERE key = 'hours'"),
        ["off"]
    );
    assert_eq!(brain_column(&f, "SELECT name FROM clients"), ["Client One"]);
    assert!(fold::paused(&f.store()));
    assert!(notice(&f, store::FENCE_LOSS));
}

/// The run after a cut one sees the loss again, so it does not take the sharing that `store.db`
/// still records for what the person chose since.
#[test]
fn a_cut_start_after_a_lost_record_leaves_sharing_off() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    Connection::open(data_file(&f, files::STORE))
        .unwrap()
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);

    cut_in(&f, "upgrade::start_child", "stub:store.db");
    assert!(!fold::is_stub(&data_file(&f, files::STORE)));
    start(&f);

    assert_failed_closed(&f, "a cut run");
}

/// What the person answers once a door may write holds: the marks are gone before `brain.made`,
/// so a run cut there does not fail closed a second time.
#[test]
fn a_run_cut_once_the_doors_open_keeps_what_the_person_chose_since() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);

    cut_in(&f, "upgrade::start_child", "brain-made");
    assert!(acknowledge_loss(&store::Store::open(f.data.path()).unwrap()).unwrap());
    f.store()
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    start(&f);

    assert_eq!(recording(&f), Verdict::Allow);
    let shared: Option<String> = one(&f.store(), "SELECT shared_folder FROM vaults", []);
    assert_eq!(shared.as_deref(), Some("work"));
}

/// A store another holds cannot be read, which is not a store that holds nothing: the start
/// fails and makes no `brain.db` from the vault over it. With no marker and no copies, nothing
/// reads the store before the start asks whether it holds a record.
#[test]
fn a_held_store_is_not_taken_for_none() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    fs::remove_file(data_file(&f, files::MADE)).unwrap();
    let held = Connection::open(data_file(&f, files::STORE)).unwrap();
    held.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT")
        .unwrap();

    let done = start_at(f.data.path(), &f.vault());
    drop(held);

    assert!(done.is_err());
    assert!(!data_file(&f, files::BRAIN).exists());
}

/// A daily copy cut to nothing, by a power loss as it was written, reads as whole to SQLite. It is
/// passed over for the older copy that holds the record, never restored as an empty one.
#[test]
fn an_empty_daily_copy_is_passed_over_for_an_older_whole_one() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    let day = crate::today() - jiff::Span::new().days(1);
    fs::write(
        data_file(&f, files::HOURS_COPIES).join(format!("2.{day}.db")),
        b"",
    )
    .unwrap();
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);

    start(&f);

    assert_eq!(brain_column(&f, "SELECT name FROM clients"), ["Client One"]);
}

/// Going back and forward again, as `docs/going-back.md` does, with `cache.db` kept: what past
/// sessions said under the new release is there alone, and is kept set aside beside what the
/// earlier release recorded meanwhile, but for a session that release deleted.
#[test]
fn coming_forward_sets_aside_the_words_said_since_the_upgrade() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    start(&f);
    Connection::open(f.db())
        .unwrap()
        .execute(
            "INSERT INTO session_exchanges(uuid, session, at, until, agent, typed, text)
             VALUES ('since', 's2', 2, 2, 0, 0, 'the wombat said since'),
                    ('gone', 's3', 3, 3, 0, 0, 'the dingo said since')",
            [],
        )
        .unwrap();
    go_back(&f);
    // The earlier release records a session meanwhile.
    let back = Connection::open(data_file(&f, files::TRANSCRIPTS)).unwrap();
    fold::said(&back, "back", "s9", "/work/b", "the numbat said back");
    // And a session said since the upgrade is deleted there: it stays deleted.
    back.execute(
        "INSERT INTO tombstones(kind, value, made) VALUES ('session', 's3', 1)",
        [],
    )
    .unwrap();
    drop(back);
    come_forward(&f);

    start(&f);

    let words = cache_column(&f, "SELECT text FROM session_exchanges ORDER BY text");
    assert_eq!(words, ["the numbat said back", "the quokka said once"]);
    assert_eq!(
        held_in(&f, &stores_aside(&f)),
        ["the quokka said once", "the wombat said since"]
    );
}

/// Going back, as `docs/going-back.md` does: each stub's newest copy in its place.
fn go_back(f: &Fixture) {
    let archive = data_file(f, files::LEGACY_ARCHIVE);
    let kept = names_in(&archive);
    for name in [
        files::STORE,
        files::HOURS,
        files::TRANSCRIPTS,
        files::ACTIVITY,
        files::VERDICTS,
        files::INDEX_2,
    ] {
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(data_file(f, &format!("{name}{end}")));
        }
        let newest = kept
            .iter()
            .filter_map(|k| match k.strip_prefix(name) {
                Some("") => Some((0, k)),
                Some(n) => n.strip_prefix('.')?.parse::<u64>().ok().map(|n| (n, k)),
                None => None,
            })
            .max();
        if let Some((_, copy)) = newest {
            fs::copy(archive.join(copy), data_file(f, name)).unwrap();
        }
    }
}

/// Coming forward, as `docs/going-back.md` does: the record set aside, its copies in the archive,
/// `cache.db` kept.
fn come_forward(f: &Fixture) {
    // As the script does, a second nothing already has.
    let sec = (1_700_000_000..)
        .find(|sec| !data_file(f, &format!("{}.unreadable-{sec}", files::BRAIN)).exists())
        .unwrap();
    let copies = data_file(f, files::BRAIN_COPIES);
    if copies.exists() {
        let archive = data_file(f, files::LEGACY_ARCHIVE);
        fs::rename(&copies, archive.join(format!("brain-copies.{sec}"))).unwrap();
    }
    fs::remove_file(data_file(f, files::BRAIN_MADE)).unwrap();
    for end in ["-shm", "-wal", ""] {
        let from = data_file(f, &format!("{}{end}", files::BRAIN));
        if from.exists() {
            let to = format!("{}.unreadable-{sec}{end}", files::BRAIN);
            fs::rename(from, data_file(f, &to)).unwrap();
        }
    }
}

/// A folder upgraded from a release where agents were read, with one exchange of an agent's.
fn upgraded_with_an_agents_words() -> Fixture {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let old = Connection::open(data_file(&f, files::TRANSCRIPTS)).unwrap();
    fold::said(&old, "agent", "s7", "/work/a", "the lemur said by an agent");
    old.execute_batch(
        "UPDATE exchanges SET agent = 1 WHERE uuid = 'agent';
         INSERT OR REPLACE INTO meta VALUES ('agents', '1');",
    )
    .unwrap();
    drop(old);
    start(&f);
    f
}

fn past_sessions(f: &Fixture) -> sessions::Sessions {
    sessions::Sessions::open(f.data.path(), crate::now(), env!("CARGO_PKG_VERSION")).unwrap()
}

fn words(f: &Fixture) -> Vec<String> {
    cache_column(f, "SELECT text FROM session_exchanges ORDER BY text")
}

#[test]
fn coming_forward_brings_back_nothing_agents_said_once_unticked() {
    let f = upgraded_with_an_agents_words();
    past_sessions(&f).set_agents(false).unwrap();
    assert_eq!(words(&f), ["the quokka said once"]);

    go_back(&f);
    come_forward(&f);
    start(&f);

    assert_eq!(words(&f), ["the quokka said once"]);
}

/// Every store of words set aside in the data folder.
fn stores_aside(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = data_names(f)
        .into_iter()
        .filter(|n| n.starts_with("transcripts-set-aside-") && n.ends_with(".db"))
        .collect();
    names.sort();
    names
}

/// Whether `transcripts.db` is an earlier release's own, and no stub.
fn words_file_is_live(f: &Fixture) -> bool {
    let path = data_file(f, files::TRANSCRIPTS);
    path.exists()
        && fold::column(
            &Connection::open(path).unwrap(),
            "SELECT value FROM meta WHERE key = 'schema_version'",
        ) != ["999"]
}

/// Whether `cache.db` holds words of past sessions.
fn words_held(f: &Fixture) -> bool {
    let held = "SELECT name FROM sqlite_master WHERE name = 'session_exchanges'";
    f.db().exists() && !cache_column(f, held).is_empty() && !words(f).is_empty()
}

/// The first start over what a release left, and one cut anywhere along it, sets no words aside:
/// no run of it finds an earlier release's `transcripts.db` with words already in `cache.db`.
#[test]
fn an_ordinary_upgrade_sets_no_words_aside() {
    let mut met_live = 0;
    let cuts = [
        None,
        Some("fold-before-commit"),
        Some("fold-before-seal"),
        Some("fold-committed"),
        Some("stub:transcripts.db"),
        Some("stubbed:transcripts.db"),
        Some("stubs-done"),
        Some("legacy-added"),
        Some("cache-sealed"),
        Some("legacy-folded"),
    ];
    for (release, cut) in ["0.6.0", "0.8.0"]
        .map(|release| (release, None))
        .into_iter()
        .chain(cuts.map(|cut| ("0.9.0", cut)))
    {
        let what = format!("{release}, cut at {cut:?}");
        let f = Fixture::new();
        released(&f, release);
        if let Some(point) = cut {
            cut_in(&f, "upgrade::start_child", point);
        }
        // What the next start finds, which is what it goes by.
        let live = words_file_is_live(&f);
        met_live += usize::from(live);
        assert!(!(live && words_held(&f)), "{what}");

        start(&f);
        start(&f);

        assert_eq!(stores_aside(&f), [""; 0], "{what}");
        let told = brain_column(&f, "SELECT value FROM meta WHERE key LIKE 'notice.%'");
        assert!(
            !told.iter().any(|t| t.contains("set-aside")),
            "{what}: {told:?}"
        );
        if release != "0.6.0" {
            assert_eq!(words(&f), ["the quokka said once"], "{what}");
        }
    }
    // Some cuts do leave the file live, so the line above was put to the test.
    assert!(met_live > 3, "{met_live}");
    // A lost record folds the copies again, over stubs.
    let f = upgraded_and_read_since();
    lose(&f, files::BRAIN);
    start(&f);
    assert_eq!(stores_aside(&f), [""; 0]);
    assert!(words(&f).contains(&"the wombat said since".to_string()));
}

/// What each store in `names` holds, in order.
fn held_in(f: &Fixture, names: &[String]) -> Vec<String> {
    let mut held: Vec<String> = names
        .iter()
        .flat_map(|name| {
            let c = Connection::open(data_file(f, name)).unwrap();
            fold::column(&c, "SELECT text FROM session_exchanges NOT INDEXED")
        })
        .collect();
    held.sort();
    held
}

/// The stores made since `before` was listed.
fn made_since(f: &Fixture, before: &[String]) -> Vec<String> {
    let mut names = stores_aside(f);
    names.retain(|n| !before.contains(n));
    names
}

fn told_of(f: &Fixture, name: &str) -> usize {
    brain_column(f, "SELECT value FROM meta WHERE key LIKE 'notice.%'")
        .iter()
        .map(|told| told.matches(name).count())
        .sum()
}

const SAID_SINCE: [&str; 3] = [
    "the lemur said by an agent",
    "the quokka said once",
    "the wombat said since",
];

/// A reset on the earlier release is recorded nowhere, so every word held is set aside: out of
/// search, kept, named once, and reached by what is deleted later.
#[test]
fn a_reset_on_the_earlier_release_has_the_words_set_aside() {
    for forward in [true, false] {
        let f = upgraded_and_read_since();
        go_back(&f);
        reset_on_the_earlier_release(&f, crate::today());
        let back = Connection::open(data_file(&f, files::TRANSCRIPTS)).unwrap();
        fold::said(&back, "back", "s9", "/work/b", "the numbat said back");
        drop(back);
        let theirs = stores_aside(&f);
        if forward {
            come_forward(&f);
        }

        start(&f);

        // A plain start takes no words of the earlier release's, as before.
        let taken: &[&str] = if forward {
            &["the numbat said back"]
        } else {
            &[]
        };
        assert_eq!(words(&f), taken, "forward: {forward}");
        // The session file read on this release is read again.
        let reads = cache_column(&f, "SELECT file FROM session_reads");
        assert!(
            !reads.contains(&"/work/a/s2.jsonl".to_string()),
            "{reads:?}"
        );
        let left = fs::read(f.db()).unwrap();
        assert!(!left.windows(6).any(|w| w == b"wombat"));
        let made = made_since(&f, &theirs);
        assert_eq!(made.len(), 1, "{made:?}");
        assert_eq!(held_in(&f, &made), SAID_SINCE);
        assert_eq!(told_of(&f, &made[0]), 1);
        let told = brain_column(&f, "SELECT value FROM meta WHERE key LIKE 'notice.%'");
        let extent = "files are gone will not be found by search";
        assert!(told.iter().any(|t| t.contains(extent)), "{told:?}");
        start(&f);
        assert_eq!(told_of(&f, &made[0]), 1);
        assert_eq!(made_since(&f, &theirs), made);
        // What is deleted afterwards leaves it too, and it gives nothing back to search.
        past_sessions(&f)
            .delete(
                &sessions::Which::Session("s2".to_string()),
                &Default::default(),
                crate::now(),
            )
            .unwrap();
        assert_eq!(held_in(&f, &made), SAID_SINCE[..2]);
        assert_eq!(words(&f), taken, "forward: {forward}");
    }
}

/// Each time an earlier release has run, what is held by then is set aside in a store of its own,
/// and a start with none in between sets nothing aside.
#[test]
fn back_and_forward_again_sets_aside_a_store_each_time() {
    let f = upgraded_and_read_since();
    go_back(&f);
    come_forward(&f);
    start(&f);
    let first = stores_aside(&f);
    assert_eq!(held_in(&f, &first), SAID_SINCE);
    assert_eq!(words(&f), SAID_SINCE[..2]);
    say_since(&f, "between", 3);
    start(&f);
    assert_eq!(stores_aside(&f), first);

    go_back(&f);
    come_forward(&f);
    start(&f);

    let second = made_since(&f, &first);
    assert_eq!(second.len(), 1, "{second:?}");
    assert_eq!(held_in(&f, &first), SAID_SINCE);
    assert!(held_in(&f, &second).contains(&"the between said since".to_string()));
    assert_eq!(words(&f), SAID_SINCE[..2]);
}

/// A start cut anywhere while the words are set aside loses none, brings none back, and still
/// says where they are.
#[test]
fn a_start_cut_while_the_words_are_set_aside_is_done_again() {
    for (forward, point) in [
        (true, "set-aside-copied"),
        (true, "fold-before-commit"),
        (true, "fold-before-seal"),
        (true, "words-aside-committed"),
        (true, "fold-committed"),
        (true, "stubbed:transcripts.db"),
        (true, "cache-sealed"),
        (false, "set-aside-copied"),
        (false, "fold-before-commit"),
        (false, "words-aside-committed"),
        (false, "fold-committed"),
        (false, "stubbed:transcripts.db"),
    ] {
        let what = format!("forward: {forward}, cut at {point}");
        let f = upgraded_and_read_since();
        go_back(&f);
        if forward {
            come_forward(&f);
        }
        cut_in(&f, "upgrade::start_child", point);

        start(&f);

        let taken: &[&str] = if forward { &SAID_SINCE[..2] } else { &[] };
        assert_eq!(words(&f), taken, "{what}");
        // One cut between the copy and its removal leaves a second store, which says the same.
        let made = stores_aside(&f);
        let told: Vec<&String> = made.iter().filter(|name| told_of(&f, name) > 0).collect();
        assert!(!told.is_empty(), "{what}: {made:?}");
        for name in told {
            assert_eq!(
                held_in(&f, std::slice::from_ref(name)),
                SAID_SINCE,
                "{what}"
            );
        }
    }
}

/// A damaged store set aside, as an earlier release's reset may leave one, stops no start.
#[test]
fn a_damaged_set_aside_store_stops_no_start() {
    for forward in [true, false] {
        let f = upgraded_and_read_since();
        go_back(&f);
        reset_on_the_earlier_release(&f, crate::today());
        let theirs = stores_aside(&f);
        spoil_pages(&data_file(&f, &theirs[0]));
        if forward {
            come_forward(&f);
        }

        start(&f);

        assert_eq!(words(&f), [""; 0], "forward: {forward}");
        assert_eq!(held_in(&f, &made_since(&f, &theirs)), SAID_SINCE);
    }
}

/// `brain transcripts reset` moves the words aside, and the copies of an earlier release's words
/// hold the older of them still.
#[test]
fn coming_forward_brings_back_nothing_that_was_reset() {
    let f = upgraded_with_an_agents_words();
    let aside = data_file(&f, "transcripts-set-aside-2026-12-01.db");
    past_sessions(&f).set_aside(&aside).unwrap();

    go_back(&f);
    // What the earlier release records after the reset is not what was reset.
    let back = Connection::open(data_file(&f, files::TRANSCRIPTS)).unwrap();
    fold::said(&back, "back", "s9", "/work/b", "the numbat said back");
    back.execute(
        "UPDATE exchanges SET at = at + 86400000, until = until + 86400000 WHERE uuid = 'back'",
        [],
    )
    .unwrap();
    drop(back);
    come_forward(&f);
    start(&f);

    assert_eq!(words(&f), ["the numbat said back"]);
    // So `brain transcripts on` reads every file again, as after a reset with no going back.
    assert_eq!(cache_column(&f, "SELECT file FROM session_reads"), [""; 0]);
}

/// The reset is told beside the words too, so a lost `brain.db` with no copy does not undo it.
#[test]
fn a_record_lost_after_a_reset_brings_back_nothing_that_was_reset() {
    let f = upgraded_with_an_agents_words();
    let aside = data_file(&f, "transcripts-set-aside-2026-12-01.db");
    past_sessions(&f).set_aside(&aside).unwrap();

    lose(&f, files::BRAIN);
    let _ = fs::remove_dir_all(data_file(&f, files::BRAIN_COPIES));
    start(&f);

    assert_eq!(words(&f), [""; 0]);
}

/// `brain transcripts reset` on an earlier release, which records it nowhere: the store it moves
/// the words to, named for the day, is all that says so.
fn reset_on_the_earlier_release(f: &Fixture, day: jiff::civil::Date) {
    let aside = data_file(f, &format!("transcripts-set-aside-{day}-1.db"));
    fs::rename(data_file(f, files::TRANSCRIPTS), &aside).unwrap();
    fs::copy(&aside, data_file(f, files::TRANSCRIPTS)).unwrap();
    Connection::open(data_file(f, files::TRANSCRIPTS))
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             DELETE FROM exchanges; DELETE FROM titles; DELETE FROM reads;
             INSERT OR REPLACE INTO meta VALUES ('switch', 'off');",
        )
        .unwrap();
}

/// Words said into `cache.db` after the upgrade, "the `uuid` said since" at `at`.
fn say_since(f: &Fixture, uuid: &str, at: i64) {
    Connection::open(f.db())
        .unwrap()
        .execute(
            "INSERT INTO session_exchanges(uuid, session, at, until, agent, typed, text)
             VALUES (?1, 's3', ?2, ?2, 0, 0, 'the ' || ?1 || ' said since')",
            rusqlite::params![uuid, at],
        )
        .unwrap();
}

/// A folder upgraded and then used: words said since, and a session file read.
fn upgraded_and_read_since() -> Fixture {
    let f = upgraded_with_an_agents_words();
    Connection::open(f.db())
        .unwrap()
        .execute_batch(
            "INSERT INTO session_exchanges(uuid, session, at, until, agent, typed, text)
             VALUES ('since', 's2', 2, 2, 0, 0, 'the wombat said since');
             INSERT INTO session_reads VALUES ('/work/a/s2.jsonl', 1, 1, 0);",
        )
        .unwrap();
    f
}

/// With no `transcripts.db` left, or one that cannot be read, the newest copy of it may be from
/// before a reset made on the earlier release, so it gives no words.
#[test]
fn coming_forward_with_no_store_to_read_brings_back_no_older_words() {
    for damaged in [false, true] {
        let f = upgraded_and_read_since();
        go_back(&f);
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(data_file(&f, &format!("{}{end}", files::TRANSCRIPTS)));
        }
        if damaged {
            fs::write(data_file(&f, files::TRANSCRIPTS), GARBAGE).unwrap();
        }
        come_forward(&f);

        start(&f);

        assert_eq!(words(&f), [""; 0], "damaged: {damaged}");
        assert_eq!(
            held_in(&f, &stores_aside(&f)),
            SAID_SINCE,
            "damaged: {damaged}"
        );
    }
}

/// Anything but the stub at `transcripts.db` in an upgraded folder, nothing included, is an
/// earlier release having run, whether or not the upgrade kept a copy of that file.
#[test]
fn no_stub_at_the_words_name_has_the_words_set_aside() {
    for (name, copied, forward) in [
        ("gone", true, false),
        ("empty", true, false),
        ("damaged", false, false),
        ("damaged", false, true),
        ("gone", false, true),
    ] {
        let what = format!("{name}, copied: {copied}, forward: {forward}");
        let f = Fixture::new();
        released(&f, "0.9.0");
        if !copied {
            fs::remove_file(data_file(&f, files::TRANSCRIPTS)).unwrap();
        }
        start(&f);
        say_since(&f, "wombat", 2);
        let held = words(&f);
        if forward {
            go_back(&f);
        }
        let path = data_file(&f, files::TRANSCRIPTS);
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(data_file(&f, &format!("{}{end}", files::TRANSCRIPTS)));
        }
        match name {
            "empty" => fs::write(path, "").unwrap(),
            "damaged" => fs::write(path, GARBAGE).unwrap(),
            _ => {}
        }
        if forward {
            come_forward(&f);
        }

        start(&f);

        assert_eq!(words(&f), [""; 0], "{what}");
        assert_eq!(held_in(&f, &stores_aside(&f)), held, "{what}");
    }
}

/// The words' name left with no file, as a reset cut after it moved them away leaves it.
fn cut_short_reset(f: &Fixture) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data_file(f, &format!("{}{end}", files::TRANSCRIPTS)));
    }
}

/// The first upgrade cut before the words' name had its stub, and then a reset on the earlier
/// release cut short: no start has finished, and the copy of the words is from before the reset.
#[test]
fn a_reset_cut_short_during_the_first_upgrade_brings_nothing_back() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    // A folder with no record to take after the words'.
    for file in [files::ACTIVITY, files::HOURS] {
        let _ = fs::remove_file(data_file(&f, file));
    }
    cut_in(&f, "upgrade::start_child", "stub:transcripts.db");
    assert!(words_file_is_live(&f));
    cut_short_reset(&f);

    start(&f);

    assert_eq!(words(&f), [""; 0]);
}

/// A reset cut short, met by a plain start after going back, is recorded: a record lost
/// afterwards brings back nothing of before it.
#[test]
fn a_reset_cut_short_met_by_a_plain_start_is_recorded() {
    let f = upgraded_and_read_since();
    go_back(&f);
    cut_short_reset(&f);
    start(&f);
    assert_eq!(words(&f), [""; 0]);

    lose(&f, files::BRAIN);
    let _ = fs::remove_dir_all(data_file(&f, files::BRAIN_COPIES));
    start(&f);

    assert_eq!(words(&f), [""; 0]);
}

/// What the fold found at the words' name is not asked a second time: a later look that fails
/// would read as an earlier release having run.
#[test]
fn the_fold_looks_at_the_words_name_once() {
    let f = upgraded_and_read_since();
    let words_db = data_file(&f, files::TRANSCRIPTS);
    let gate = data_file(&f, "gate");
    let waiting = gate.with_extension("waiting");
    fs::write(&gate, "").unwrap();
    let _gate = gate_this_thread("BRAIN_TEST_READ_ONLY_GATE", &gate);
    let done = std::sync::atomic::AtomicBool::new(false);
    let brain = [
        store::MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        activity::BRAIN_ACTIVITY_MIGRATIONS,
    ];
    let legacy = [
        brain_index::fold::STORE,
        brain_index::fold::TRANSCRIPTS,
        brain_index::fold::ACTIVITY,
    ];

    std::thread::scope(|s| {
        s.spawn(|| {
            let mut opens = 0;
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                if waiting.exists() {
                    opens += 1;
                    // The first is of `brain.db`; a second would be of the words' name.
                    if opens == 1 {
                        fs::write(&gate, "").unwrap();
                    } else {
                        fs::write(&words_db, GARBAGE).unwrap();
                    }
                    fs::remove_file(&waiting).unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let held = brain_index::fold::truth(f.data.path(), crate::now(), &brain, &legacy);
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        held.unwrap();
    });

    assert_eq!(stores_aside(&f), [""; 0]);
    assert_eq!(words(&f), SAID_SINCE);
}

/// A folder that never upgraded holds no copy of an earlier release's words. Where one has run
/// since and left its words file damaged, or the record is made anew beside what it wrote, the
/// words held are set aside all the same.
#[test]
fn a_folder_that_never_upgraded_still_has_the_words_set_aside() {
    for damaged in [true, false] {
        let f = Fixture::new();
        put_notes(&f);
        start(&f);
        say_since(&f, "wombat", 2);
        assert!(!data_file(&f, files::LEGACY_ARCHIVE).exists());
        if damaged {
            fs::write(data_file(&f, files::TRANSCRIPTS), GARBAGE).unwrap();
        } else {
            // An earlier release's own store, from which the fold makes the record again.
            released_store(&f);
            fs::remove_file(data_file(&f, files::BRAIN_MADE)).unwrap();
            let _ = fs::remove_dir_all(data_file(&f, files::BRAIN_COPIES));
            lose(&f, files::BRAIN);
        }

        start(&f);

        assert_eq!(words(&f), [""; 0], "damaged: {damaged}");
        assert_eq!(
            held_in(&f, &stores_aside(&f)),
            ["the wombat said since"],
            "damaged: {damaged}"
        );
    }
}

/// A log left beside the name of a store the person removed is not taken over by the next one.
#[test]
fn a_store_is_not_made_beside_a_removed_stores_log() {
    for end in ["-wal", "-shm", "-journal"] {
        let f = upgraded_and_read_since();
        let name = format!("transcripts-set-aside-{}.db{end}", crate::today());
        fs::write(data_file(&f, &name), "what was removed").unwrap();
        go_back(&f);

        start(&f);

        let left = fs::read(data_file(&f, &name)).ok();
        assert_eq!(left, Some(b"what was removed".to_vec()), "{end}");
        assert_eq!(held_in(&f, &stores_aside(&f)), SAID_SINCE, "{end}");
    }
}

/// A start that cannot finish the copy leaves no half made store behind at each try.
#[test]
fn a_copy_that_fails_leaves_no_store_behind() {
    let f = upgraded_and_read_since();
    go_back(&f);
    Connection::open(f.db())
        .unwrap()
        .execute_batch("DROP TABLE session_titles")
        .unwrap();

    assert!(start_at(f.data.path(), &f.vault()).is_err());

    assert_eq!(stores_aside(&f), [""; 0]);
}

/// A store made under the name of one the person removed says the same words of it, and is still
/// news.
#[test]
fn a_store_under_a_removed_stores_name_is_told_again() {
    let f = upgraded_and_read_since();
    go_back(&f);
    start(&f);
    let first = stores_aside(&f);
    f.store()
        .execute(
            "INSERT INTO meta(key, value)
             SELECT key || '.said.session', value FROM meta WHERE key = 'notice.legacy_written'",
            [],
        )
        .unwrap();
    fs::remove_file(data_file(&f, &first[0])).unwrap();
    say_since(&f, "between", 3);
    go_back(&f);

    start(&f);

    assert_eq!(stores_aside(&f), first);
    let said = brain_column(
        &f,
        "SELECT key FROM meta WHERE key LIKE '%.legacy_written.said.%'",
    );
    assert_eq!(said, [""; 0]);
}

/// What is held only in a store set aside is counted by a delete, once, and its session named.
#[test]
fn a_delete_counts_what_is_set_aside() {
    let f = upgraded_and_read_since();
    // As words read from a file are, under the session they were seen in.
    Connection::open(f.db())
        .unwrap()
        .execute_batch(
            "INSERT INTO session_seen(exchange, session)
             SELECT id, session FROM session_exchanges WHERE uuid = 'since'",
        )
        .unwrap();
    go_back(&f);
    start(&f);
    let session = sessions::Which::Session("s2".to_string());
    let days = sessions::Which::Days {
        from: "1969-12-31".parse().unwrap(),
        to: "1970-01-02".parse().unwrap(),
        folders: Vec::new(),
    };
    let counted = |which: &sessions::Which| {
        let found = past_sessions(&f)
            .preview(which, &Default::default())
            .unwrap();
        (found.sessions.contains(&"s2".to_string()), found.exchanges)
    };

    assert_eq!(counted(&session), (true, 1));
    assert!(counted(&days).0);
    let all = counted(&days).1;
    // Read again, it is in both and counted once.
    say_since(&f, "wombat", 2);
    Connection::open(f.db())
        .unwrap()
        .execute_batch("UPDATE session_exchanges SET uuid = 'since', session = 's2'")
        .unwrap();
    assert_eq!(counted(&days).1, all);
    let gone = past_sessions(&f)
        .delete(&days, &Default::default(), crate::now())
        .unwrap();
    assert_eq!(
        (gone.exchanges, gone.sessions.contains(&"s2".to_string())),
        (all, true)
    );
}

/// A `cache.db` that is no database is cleared and made again, whatever the fold takes.
#[test]
fn coming_forward_over_a_cache_that_is_no_database_makes_it_again() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    start(&f);
    go_back(&f);
    come_forward(&f);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(data_file(&f, &format!("{}{end}", files::CACHE)));
    }
    fs::write(f.db(), GARBAGE).unwrap();

    start(&f);

    assert_eq!(words(&f), ["the quokka said once"]);
}

fn names_in(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// A record lost and brought back is said, with the day of the copy it came from, or that none
/// read: the fold that fails closed for it speaks of sessions and recording, not of what it held.
#[test]
fn a_lost_record_is_said_with_what_brought_it_back() {
    for copied in [true, false] {
        let f = Fixture::new();
        released(&f, "0.9.0");
        let day = copied.then(|| daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3));
        fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
        lose(&f, files::HOURS);

        start(&f);

        let said = brain_column(
            &f,
            &format!(
                "SELECT value FROM meta WHERE key = 'notice.{}'",
                store::HOURS_RESTORED
            ),
        );
        let said = said.first().cloned().unwrap_or_default();
        assert!(said.contains(files::HOURS), "{copied}: {said:?}");
        // Nothing was left of it, so no file is said to be kept.
        assert!(!said.contains(".unreadable-"), "{copied}: {said:?}");
        match day {
            Some(day) => assert!(said.contains(&day), "{said}"),
            None => assert!(said.contains("no copy"), "{said}"),
        }
    }
}

/// What was left of a lost record is kept with its logs, so the notice speaks of files.
#[test]
fn a_lost_record_that_left_something_says_which_files_were_kept() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);
    fs::write(data_file(&f, files::HOURS), "not a database ".repeat(400)).unwrap();

    start(&f);

    let said = brain_column(
        &f,
        &format!(
            "SELECT value FROM meta WHERE key = 'notice.{}'",
            store::HOURS_RESTORED
        ),
    );
    let said = said.first().cloned().unwrap_or_default();
    assert!(
        said.contains("files whose names start hours.db.unreadable-"),
        "{said:?}"
    );
}

/// The log alone may hold what was written last: it is set aside, and the notice speaks of it.
#[test]
fn a_lost_record_that_left_only_its_log_says_it_was_kept() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);
    fs::write(data_file(&f, "hours.db-wal"), "what was written last").unwrap();

    start(&f);

    let said = brain_column(
        &f,
        &format!(
            "SELECT value FROM meta WHERE key = 'notice.{}'",
            store::HOURS_RESTORED
        ),
    );
    let said = said.first().cloned().unwrap_or_default();
    assert!(
        said.contains("files whose names start hours.db.unreadable-"),
        "{said:?}"
    );
    // No removal reaches a log with no file to go with.
    assert!(
        said.contains("may still hold what you have removed"),
        "{said:?}"
    );
}

/// A start cut once the restored copy is in place has no other word of the loss than its mark.
#[test]
fn a_restore_cut_once_the_copy_is_in_place_still_says_what_came_back() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let day = daily_copy(&f, files::HOURS, files::HOURS_COPIES, 3);
    fs::write(data_file(&f, files::HOURS_MADE), "").unwrap();
    lose(&f, files::HOURS);

    cut_in(&f, "upgrade::start_child", "legacy-sealed");
    assert!(data_file(&f, files::HOURS).exists(), "cut too early");
    start(&f);

    let said = brain_column(
        &f,
        &format!(
            "SELECT value FROM meta WHERE key = 'notice.{}'",
            store::HOURS_RESTORED
        ),
    );
    let said = said.first().cloned().unwrap_or_default();
    assert!(said.contains(files::HOURS), "{said:?}");
    assert!(said.contains(&day), "{said:?}");
}

/// The copy is in place and nothing has read it: the next start still knows it was one.
#[test]
fn a_restore_cut_before_the_fold_still_fails_closed() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    daily_copy(&f, files::STORE, files::COPIES, 10);
    lose(&f, files::STORE);

    cut_in(&f, "upgrade::start_child", "legacy-restored");
    assert!(data_file(&f, files::STORE).exists(), "cut too early");
    start(&f);

    // The restore that finished is not done over.
    assert_eq!(set_aside_of(&f, files::STORE), 0);
    assert_failed_closed(&f, "cut");
}

/// Who said no may be in a `store.db` nothing can read, marker or not: each note keeps the id its
/// file holds, and nobody is recorded until the person answers.
#[test]
fn a_folder_whose_store_cannot_be_read_is_walked_again_and_keeps_note_ids() {
    for marked in [true, false] {
        let f = Fixture::new();
        put_notes(&f);
        if marked {
            fs::write(data_file(&f, files::MADE), "").unwrap();
        }
        fs::write(data_file(&f, files::STORE), GARBAGE).unwrap();

        start(&f);

        assert_eq!(
            record_ids(&f),
            [
                ("a.md".to_string(), ONE.to_string()),
                ("b.md".to_string(), TWO.to_string())
            ],
            "{marked}"
        );
        assert_eq!(recording(&f), Verdict::Declined, "{marked}");
        assert!(fold::paused(&f.store()), "{marked}");
    }
}

/// Gives `index` of `table` in the database at `path` as many entries as the table has rows, none
/// of them its rows': `quick_check` counts them and says `ok`, so a release runs on.
fn out_of_step(path: &Path, table: &str, index: &str) {
    let c = Connection::open(path).unwrap();
    c.execute_batch(&format!(
        "CREATE TABLE bare(x); INSERT INTO bare SELECT 'other ' || row_number() OVER () FROM {table};
         CREATE INDEX bare_x ON bare(x);
         PRAGMA writable_schema = ON;
         UPDATE sqlite_master SET rootpage =
             (SELECT sum(rootpage) FROM sqlite_master WHERE name IN ('{index}', 'bare_x')) - rootpage
         WHERE name IN ('{index}', 'bare_x');"
    ))
    .unwrap();
    drop(c);
    let c = Connection::open(path).unwrap();
    let said = |check: &str| one::<String>(&c, &format!("PRAGMA {check}"), []);
    assert_eq!(said("quick_check"), "ok", "{index}");
    assert_ne!(said("integrity_check"), "ok", "{index}");
}

/// Two rows under one key of a unique index, which no rebuild of it can put right.
fn doubled(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE twice(a); INSERT INTO twice VALUES (1), (1);
             CREATE INDEX twice_a ON twice(a);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = 'CREATE UNIQUE INDEX twice_a ON twice(a)'
             WHERE name = 'twice_a';",
        )
        .unwrap();
}

/// A row its table's check forbids, which no rebuild of an index puts right.
fn unchecked(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             CREATE TABLE above(a CHECK (a > 0)); INSERT INTO above VALUES (0);",
        )
        .unwrap();
}

/// Sam Example says no to being recorded, in a `store.db` as a release left it.
fn declines(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO people VALUES ('p1', 'Sam Example', 'person', 'user', 't');
             INSERT INTO person_names
             VALUES ('p1:samexample', 'p1', 'Sam Example', 'samexample', 'user');
             INSERT INTO person_facts
             VALUES ('f1', 'p1', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '');",
        )
        .unwrap();
}

fn out_of_step_meta(path: &Path) {
    out_of_step(path, "meta", "sqlite_autoindex_meta_1");
}

/// One record of the index of `meta` given a header longer than itself, which `quick_check`
/// passes and `integrity_check` fails on with no row.
fn malformed_meta(path: &Path) {
    let c = Connection::open(path).unwrap();
    let root: i64 = one(
        &c,
        "SELECT rootpage FROM sqlite_master WHERE name = 'sqlite_autoindex_meta_1'",
        [],
    );
    let size: i64 = one(&c, "PRAGMA page_size", []);
    c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    drop(c);
    let mut bytes = fs::read(path).unwrap();
    let page = usize::try_from((root - 1) * size).unwrap();
    assert_eq!(bytes[page], 0x0a, "a leaf of an index");
    let cell = page + usize::from(u16::from_be_bytes([bytes[page + 8], bytes[page + 9]]));
    // The byte after the payload's length is the record header's.
    bytes[cell + 1] = 0x7f;
    fs::write(path, bytes).unwrap();
    let c = Connection::open(path).unwrap();
    assert_eq!(one::<String>(&c, "PRAGMA quick_check", []), "ok");
    let whole = c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0));
    assert!(whole.is_err(), "{whole:?}");
}

fn kept_before_rebuild(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(data_file(f, files::LEGACY_ARCHIVE))
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".before-rebuild-") && !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    names.sort();
    names
}

fn set_aside_of(f: &Fixture, file: &str) -> usize {
    let prefix = format!("{file}.unreadable-");
    data_names(f)
        .iter()
        .filter(|n| n.starts_with(&prefix) && !n.ends_with("-wal") && !n.ends_with("-shm"))
        .count()
}

/// Every name is a stub and the doors may write.
fn finished(f: &Fixture, what: &str) {
    assert!(data_file(f, files::BRAIN_MADE).exists(), "{what}");
    for name in fold::NAMES {
        assert!(fold::is_stub(&data_file(f, name)), "{what}: {name}");
    }
}

fn upgrades_whole_past_an_index_out_of_step(names: &[&str], other: (&str, &str, &str)) {
    let meta = names
        .iter()
        .map(|&file| (file, "meta", "sqlite_autoindex_meta_1"));
    for (file, table, index) in meta.chain([other]) {
        let f = Fixture::new();
        released(&f, "0.9.0");
        declines(&data_file(&f, files::STORE));
        if table == "notes" {
            Connection::open(data_file(&f, file))
                .unwrap()
                .execute_batch(
                    "INSERT INTO notes(note, path, hash, size, mtime_ns, title, tags, kind, place,
                                       disclosure, text_hash)
                     VALUES ('n1', 'a.md', x'01', 1, 0, 'a', '', 'knowledge', 'kept', 'private', x'02');",
                )
                .unwrap();
        }
        out_of_step(&data_file(&f, file), table, index);

        start(&f);

        upgraded_whole(&f, "0.9.0", &format!("{file} {index}"));
        assert_eq!(recording(&f), Verdict::Declined, "{file} {index}");
    }
}

#[test]
fn a_record_with_an_index_out_of_step_upgrades_whole() {
    let names = (files::STORE, "person_names", "person_names_by_folded");
    upgrades_whole_past_an_index_out_of_step(&fold::NAMES[..4], names);
}

#[test]
fn a_cache_with_an_index_out_of_step_upgrades_whole() {
    let notes = (files::INDEX_2, "notes", "notes_text_hash");
    upgrades_whole_past_an_index_out_of_step(&fold::NAMES[4..], notes);
}

/// The store is gone and made from the vault, so nothing later looks at the old caches but what
/// the start reads of them first.
#[test]
fn a_lost_store_reads_an_old_cache_past_an_index_out_of_step() {
    let f = Fixture::new();
    put_notes(&f);
    fs::write(data_file(&f, files::MADE), "").unwrap();
    let said = fold::old(&f, files::TRANSCRIPTS, 2);
    fold::said(&said, "u1", "s1", "/work/a", "the quokka said once");
    drop(said);
    out_of_step(
        &data_file(&f, files::TRANSCRIPTS),
        "meta",
        "sqlite_autoindex_meta_1",
    );

    start(&f);

    assert_eq!(
        cache_column(&f, "SELECT uuid FROM session_exchanges"),
        ["u1"]
    );
}

#[test]
fn a_record_whose_rows_disagree_is_set_aside_and_fails_closed() {
    for file in files::TRUTH {
        let f = Fixture::new();
        released(&f, "0.9.0");
        doubled(&data_file(&f, file));

        start(&f);

        finished(&f, file);
        assert_eq!(set_aside_of(&f, file), 1, "{file}");
        assert_eq!(recording(&f), Verdict::Declined, "{file}");
        assert!(notice(&f, store::FENCE_LOSS), "{file}");
        assert!(fold::paused(&f.store()), "{file}");
        start(&f);
        finished(&f, file);
        // No rebuild happened, so nothing is kept as though one had.
        assert!(kept_before_rebuild(&f).is_empty(), "{file}");
    }
}

#[test]
fn a_cache_whose_rows_disagree_never_blocks_the_upgrade() {
    for file in [files::VERDICTS, files::INDEX_2] {
        let f = Fixture::new();
        released(&f, "0.9.0");
        doubled(&data_file(&f, file));

        start(&f);

        finished(&f, file);
        assert_eq!(recording(&f), Verdict::Allow, "{file}");
        assert!(!fold::paused(&f.store()), "{file}");
        let verdicts = file == files::VERDICTS;
        assert_eq!(set_aside_of(&f, file), usize::from(verdicts), "{file}");
        assert_eq!(notice(&f, "legacy_unreadable"), verdicts, "{file}");
        assert!(archived_index_copies(&f).is_empty(), "{file}");
    }
}

/// A release's daily copy carries its index as it was, and is still the copy to bring back. Only
/// the copies the restore gets to are rebuilt.
#[test]
fn a_restore_takes_a_daily_copy_whose_index_is_out_of_step() {
    for damage in [out_of_step_meta, malformed_meta] {
        let f = Fixture::new();
        put_notes(&f);
        released_store(&f);
        let dir = data_file(&f, files::COPIES);
        let older = daily_copy(&f, files::STORE, files::COPIES, 20);
        let first = dir.join(format!("0.{older}.db"));
        fs::rename(dir.join(format!("1.{older}.db")), &first).unwrap();
        let copied = daily_copy(&f, files::STORE, files::COPIES, 10);
        damage(&first);
        damage(&dir.join(format!("1.{copied}.db")));
        lose(&f, files::STORE);
        fs::write(data_file(&f, files::STORE), "").unwrap();

        start(&f);

        let gap = brain_column(&f, "SELECT value FROM meta WHERE key = 'restored.gap'");
        assert!(gap[0].starts_with(&copied), "{gap:?}");
        let kept = kept_before_rebuild(&f);
        let name = format!("{}.1.{copied}.db.before-rebuild-1", files::COPIES);
        assert_eq!(kept, [name]);
    }
}

fn upgrades_past_a_malformed_index(names: &[&str]) {
    for &file in names {
        let f = Fixture::new();
        released(&f, "0.9.0");
        declines(&data_file(&f, files::STORE));
        malformed_meta(&data_file(&f, file));

        start(&f);

        upgraded_whole(&f, "0.9.0", file);
        assert_eq!(recording(&f), Verdict::Declined, "{file}");
    }
}

/// A damaged byte SQLite reports by failing its check rather than by a row: the rebuild still
/// runs.
#[test]
fn a_record_with_an_index_sqlite_calls_malformed_still_upgrades() {
    upgrades_past_a_malformed_index(&fold::NAMES[..4]);
}

#[test]
fn a_cache_with_an_index_sqlite_calls_malformed_still_upgrades() {
    upgrades_past_a_malformed_index(&fold::NAMES[4..]);
}

/// The rebuild rewrites a file in place, so what it held is kept first, and the person is told
/// once where.
#[test]
fn a_rebuild_keeps_the_file_as_it_was_and_says_so_once() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let path = data_file(&f, files::STORE);
    declines(&path);
    out_of_step(&path, "people", "sqlite_autoindex_people_1");
    // One kept before, with the log SQLite left beside it.
    let archive = data_file(&f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let earlier = format!("{}.before-rebuild-1", files::STORE);
    fs::write(archive.join(&earlier), "earlier").unwrap();
    fs::write(archive.join(format!("{earlier}-wal")), "").unwrap();

    start(&f);

    let kept = format!("{}.before-rebuild-2", files::STORE);
    assert_eq!(kept_before_rebuild(&f), [earlier.as_str(), kept.as_str()]);
    assert_eq!(fs::read(archive.join(&earlier)).unwrap(), b"earlier");
    let as_it_was = Connection::open(data_file(&f, files::LEGACY_ARCHIVE).join(&kept)).unwrap();
    let said: String = one(&as_it_was, "PRAGMA integrity_check", []);
    assert_ne!(said, "ok");
    let notice = || {
        brain_column(
            &f,
            "SELECT value FROM meta WHERE key = 'notice.legacy_rebuilt'",
        )
    };
    let told = notice();
    assert_eq!(told.len(), 1);
    assert!(
        told[0].contains(&format!("{}/{kept}.", files::LEGACY_ARCHIVE)),
        "{told:?}"
    );

    assert!(!told[0].contains("-wal"), "{told:?}");
    let doors = Index::open(f.data.path()).unwrap();
    let said = doors.notices(store::Door::Status).unwrap();
    let kind = store::LEGACY_REBUILT;
    assert!(said.iter().any(|(k, _)| *k == kind), "{said:?}");
    drop(doors);

    start(&f);

    assert_eq!(notice(), told);
}

/// The kept file still has the index that hid the row, and a delete looks rows up through it.
#[test]
fn a_forget_reaches_a_row_the_kept_files_index_hides() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let path = data_file(&f, files::STORE);
    let note = uuid::Uuid::parse_str(ONE).unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO confirmed_words VALUES ('{ONE}', 'a', 'the quokka words');"
        ))
        .unwrap();
    out_of_step(
        &path,
        "confirmed_words",
        "sqlite_autoindex_confirmed_words_1",
    );
    start(&f);
    let name = format!("{}.before-rebuild-1", files::STORE);
    assert_eq!(kept_before_rebuild(&f), [name.as_str()]);
    let kept = data_file(&f, files::LEGACY_ARCHIVE).join(name);

    brain_index::scrub::confirmed_words(f.data.path(), &[note]).unwrap();

    let kept = Connection::open(kept).unwrap();
    let left: i64 = one(
        &kept,
        "SELECT count(*) FROM confirmed_words NOT INDEXED",
        [],
    );
    assert_eq!(left, 0);
}

#[test]
fn a_kept_file_gone_bad_since_does_not_stop_a_forget() {
    let f = Fixture::new();
    let archive = data_file(&f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let mut bytes = b"SQLite format 3\0".to_vec();
    bytes.resize(8192, 0xff);
    fs::write(
        archive.join(format!("{}.before-rebuild-1", files::STORE)),
        bytes,
    )
    .unwrap();
    let note = uuid::Uuid::parse_str(ONE).unwrap();

    let done = brain_index::scrub::confirmed_words(f.data.path(), &[note]).unwrap();

    assert_eq!(done.skipped_unreadable, 1);
}

/// Passed by as unreadable it would keep what was to be forgotten.
#[test]
fn a_forget_fails_on_a_kept_file_another_holds() {
    let f = Fixture::new();
    let archive = data_file(&f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let held = archive.join(format!("{}.before-rebuild-1", files::STORE));
    let writer = Connection::open(held).unwrap();
    writer
        .execute_batch("CREATE TABLE t(a); BEGIN EXCLUSIVE; INSERT INTO t VALUES (1);")
        .unwrap();
    let note = uuid::Uuid::parse_str(ONE).unwrap();

    let done = brain_index::scrub::confirmed_words(f.data.path(), &[note]);

    assert!(done.is_err(), "{done:?}");
}

/// A kept file of a release, in WAL, holding one confirmed word under an index.
fn kept_word(f: &Fixture) -> PathBuf {
    let archive = data_file(f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let kept = archive.join(format!("{}.before-rebuild-1", files::STORE));
    word_under_an_index(&kept);
    kept
}

/// An archived store, which is changed as it is, holding one confirmed word under an index.
fn archived_word(f: &Fixture) -> PathBuf {
    let archive = data_file(f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let kept = archive.join(files::STORE);
    word_under_an_index(&kept);
    kept
}

/// `brain.db` as a start set it aside, holding one confirmed word under an index.
fn set_aside_word(f: &Fixture) -> PathBuf {
    let aside = data_file(f, &format!("{}.unreadable-1700000000", files::BRAIN));
    word_under_an_index(&aside);
    aside
}

fn word_under_an_index(path: &Path) {
    let c = Connection::open(path).unwrap();
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    c.execute_batch(&format!(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE confirmed_words(note TEXT, words TEXT);
         CREATE INDEX confirmed_words_by_note ON confirmed_words(note);
         INSERT INTO confirmed_words VALUES ('{ONE}', 'the quokka words');"
    ))
    .unwrap();
}

fn words_left(path: &Path) -> i64 {
    let c = Connection::open(path).unwrap();
    one(&c, "SELECT count(*) FROM confirmed_words NOT INDEXED", [])
}

fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    PathBuf::from(name)
}

fn forget_one(f: &Fixture) -> anyhow::Result<brain_index::scrub::ScrubOutcome> {
    let note = uuid::Uuid::parse_str(ONE).unwrap();
    brain_index::scrub::confirmed_words(f.data.path(), &[note])
}

/// Runs `act` once a run on this thread has come to the gate `var` after `passes` earlier
/// arrivals, holding the run there until `act` returns.
fn at_gate<T: Send + 'static>(
    var: &str,
    passes: usize,
    act: impl FnOnce() -> T + Send + 'static,
) -> (tempfile::TempDir, ThreadGate, JoinHandle<T>) {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    fs::write(&gate, b"").unwrap();
    let guard = gate_this_thread(var, &gate);
    let run = std::thread::spawn(move || {
        let waiting = gate.with_extension("waiting");
        let arrived = || {
            for _ in 0..3000 {
                if waiting.exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no run came to the gate");
        };
        for _ in 0..passes {
            arrived();
            fs::write(&gate, b"").unwrap();
            fs::remove_file(&waiting).unwrap();
        }
        arrived();
        // One that fails still lets the run on, so the test fails and does not hang.
        let done = std::thread::spawn(act).join();
        fs::remove_file(&waiting).unwrap();
        done.unwrap()
    });
    (dir, guard, run)
}

/// Deleted through an index no rebuild mends, the rows it hides would stay without a word.
#[test]
fn a_forget_says_a_kept_file_no_rebuild_mends() {
    let f = Fixture::new();
    let kept = kept_word(&f);
    out_of_step(&kept, "confirmed_words", "confirmed_words_by_note");
    doubled(&kept);

    let done = forget_one(&f).unwrap();

    assert_eq!(done.skipped_unreadable, 1);
    assert_eq!(done.changed, 0);
    assert!(kept.exists());
    // Said once a file, so the words must stand for a later removal too.
    assert!(
        done.warnings[0]
            .contains("may still hold what you have asked to have removed, now or later"),
        "{:?}",
        done.warnings
    );
    assert!(
        done.warnings.iter().all(|w| !w.contains("delete")),
        "{:?}",
        done.warnings
    );
}

/// A rebuild mends indexes only: a file SQLite still faults after one may hold rows the delete
/// never saw. What was found stays gone all the same.
#[test]
fn a_forget_says_a_kept_file_a_rebuild_leaves_faulted() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        out_of_step(&path, "confirmed_words", "confirmed_words_by_note");
        unchecked(&path);

        let done = forget_one(&f).unwrap();

        assert_eq!(words_left(&path), 0, "{}", path.display());
        assert_eq!(
            (done.changed, done.skipped_unreadable),
            (1, 1),
            "{}",
            path.display()
        );
    }
}

/// A set aside record is deleted from through its indexes too, and one of them may hide the row.
#[test]
fn a_forget_reaches_a_row_a_set_aside_files_index_hides() {
    let f = Fixture::new();
    let aside = set_aside_word(&f);
    out_of_step(&aside, "confirmed_words", "confirmed_words_by_note");

    let done = forget_one(&f).unwrap();

    assert_eq!(words_left(&aside), 0);
    assert_eq!((done.changed, done.skipped_unreadable), (1, 0));
}

/// Every file brain keeps is rebuilt before a delete looks its rows up, whatever its name: an
/// earlier release's daily copy, archived as it was and never checked, and a set aside transcripts
/// file.
#[test]
fn a_forget_reaches_a_row_any_kept_files_index_hides() {
    for kept in [
        format!(
            "{}/{}/1.2026-01-01.db",
            files::LEGACY_ARCHIVE,
            files::COPIES
        ),
        "transcripts-set-aside-1.db".to_string(),
    ] {
        let f = Fixture::new();
        let path = data_file(&f, &kept);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        word_under_an_index(&path);
        out_of_step(&path, "confirmed_words", "confirmed_words_by_note");

        let done = forget_one(&f).unwrap();

        assert_eq!(words_left(&path), 0, "{kept}");
        assert_eq!((done.changed, done.skipped_unreadable), (1, 0), "{kept}");
    }
}

#[test]
fn a_forget_says_a_set_aside_file_whose_hidden_row_it_cannot_take() {
    let f = Fixture::new();
    let aside = set_aside_word(&f);
    out_of_step(&aside, "confirmed_words", "confirmed_words_by_note");
    doubled(&aside);

    let done = forget_one(&f).unwrap();

    assert_eq!(words_left(&aside), 1);
    assert_eq!((done.changed, done.skipped_unreadable), (0, 1));
    assert!(
        done.warnings[0].contains("brain.db.unreadable-1700000000"),
        "{:?}",
        done.warnings
    );
}

/// No rebuild mends these, and what their indexes still find goes all the same. A row another
/// index hides would not, so each is named.
#[test]
fn a_forget_takes_what_it_can_find_in_a_file_no_rebuild_mends() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        doubled(&path);

        let done = forget_one(&f).unwrap();

        assert_eq!(words_left(&path), 0, "{}", path.display());
        assert_eq!(
            (done.changed, done.skipped_unreadable),
            (1, 1),
            "{}",
            path.display()
        );
    }
}

/// Without an index a rebuild reads no row, so the delete is what meets the damage.
#[test]
fn a_forget_says_a_set_aside_file_its_delete_cannot_read() {
    let f = Fixture::new();
    let aside = data_file(&f, &format!("{}.unreadable-1700000000", files::BRAIN));
    Connection::open(&aside)
        .unwrap()
        .execute_batch(&format!(
            "PRAGMA page_size = 4096;
             CREATE TABLE confirmed_words(note TEXT, words TEXT);
             INSERT INTO confirmed_words VALUES ('{ONE}', 'the quokka words');"
        ))
        .unwrap();
    // The second page is the table's only one.
    let mut spoiled = fs::read(&aside).unwrap();
    assert_eq!(spoiled.len(), 8192);
    spoiled[4096..].fill(0xAB);
    fs::write(&aside, &spoiled).unwrap();

    let done = forget_one(&f).unwrap();

    assert_eq!((done.changed, done.skipped_unreadable), (0, 1));
    assert_eq!(fs::read(&aside).unwrap(), spoiled);
}

/// Put in another's place, a file held open could not be replaced on Windows, and elsewhere
/// its holder would read and write on in a file that is gone.
#[test]
fn a_forget_changes_a_file_another_holds_open() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        out_of_step(&path, "confirmed_words", "confirmed_words_by_note");
        let holder = Connection::open(&path).unwrap();
        let words = "SELECT count(*) FROM confirmed_words NOT INDEXED";
        assert_eq!(one::<i64>(&holder, words, []), 1);

        let done = forget_one(&f).unwrap();

        assert_eq!((done.changed, done.skipped_unreadable), (1, 0));
        assert_eq!(one::<i64>(&holder, words, []), 0, "{}", path.display());
        let log = with_end(&path, "-wal");
        assert_eq!(fs::metadata(log).unwrap().len(), 0, "{}", path.display());
    }
}

/// A file another is writing cannot be judged: the forget fails, and names it for the person.
#[test]
fn a_forget_fails_on_a_file_another_is_writing() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch("DROP TABLE confirmed_words; BEGIN IMMEDIATE")
            .unwrap();

        let done = forget_one(&f);

        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let warnings = brain_index::scrub::warnings(&done);
        assert!(
            warnings.len() == 1 && warnings[0].contains(&name),
            "{done:?}"
        );
        assert!(
            warnings[0].contains("which brain could not change"),
            "{done:?}"
        );
        assert!(done.is_err(), "{done:?}");
    }
}

/// A file brain could not change is named once in its notice, however many removals fail on it,
/// so the one line says it may hold what is asked later too.
#[test]
fn a_file_brain_could_not_change_is_said_once_for_every_removal_after() {
    let f = Fixture::new();
    let path = set_aside_word(&f);
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("DROP TABLE confirmed_words; BEGIN IMMEDIATE")
        .unwrap();
    let record = Connection::open_in_memory().unwrap();
    record
        .execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT)")
        .unwrap();

    for _ in 0..2 {
        assert!(brain_index::scrub::tell(forget_one(&f), &record, "main").is_err());
    }

    let notice: String = one(&record, "SELECT value FROM meta", []);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(notice.matches(&name).count(), 1, "{notice}");
    assert!(notice.contains("now or later"), "{notice}");
}

/// Whether a checkpoint of the file behind `conn` answered busy.
fn checkpoint_busy(conn: &Connection, mode: &str) -> bool {
    one::<i64>(conn, &format!("PRAGMA wal_checkpoint({mode})"), []) != 0
}

/// Starts a checkpoint of `path` that is still running when this returns, and lasts until
/// `reader` ends half a second later.
fn hold_checkpoint(path: &Path, reader: Connection) -> JoinHandle<()> {
    let other = Connection::open(path).unwrap();
    let probe = Connection::open(path).unwrap();
    let checkpoint = std::thread::spawn(move || while checkpoint_busy(&other, "TRUNCATE") {});
    // A passive checkpoint waits for nothing, so it is busy only once the other one runs.
    while !checkpoint_busy(&probe, "PASSIVE") {}
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(reader);
        checkpoint.join().unwrap();
    })
}

/// SQLite answers busy at once, past the busy handler, while another checkpoint runs.
#[test]
fn a_forget_waits_out_another_checkpoint() {
    for target in [kept_word, archived_word] {
        let f = Fixture::new();
        let path = target(&f);
        let reader = Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM confirmed_words")
            .unwrap();
        let mut reader = Some(reader);
        let mut held = None;
        let started = Instant::now();

        let done = brain_index::scrub::in_every_target(f.data.path(), |conn| {
            let taken = conn.execute("DELETE FROM confirmed_words", [])?;
            held = Some(hold_checkpoint(&path, reader.take().unwrap()));
            Ok(taken)
        });

        // Sooner than the busy timeout: it asked again, and stopped once the log was clear.
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{}",
            path.display()
        );
        held.unwrap().join().unwrap();
        let done = done.unwrap();
        assert_eq!(done.warnings, Vec::<String>::new(), "{}", path.display());
        assert_eq!(done.changed, 1, "{}", path.display());
        assert_eq!(words_left(&path), 0, "{}", path.display());
    }
}

/// Another's checkpoint answers busy at once and a reader makes the busy handler wait: the two
/// are one busy timeout, not one each.
#[test]
fn a_log_is_waited_for_no_longer_than_one_busy_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);")
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM t")
        .unwrap();
    conn.execute_batch("INSERT INTO t VALUES (2)").unwrap();
    let other = Connection::open(&path).unwrap();
    other.busy_timeout(Duration::from_secs(4)).unwrap();
    let probe = Connection::open(&path).unwrap();
    let held = std::thread::spawn(move || {
        // A probe may hold the lock when it first asks, which is answered at once.
        loop {
            let asked = Instant::now();
            assert!(checkpoint_busy(&other, "TRUNCATE"));
            if asked.elapsed() > Duration::from_secs(1) {
                break;
            }
        }
    });
    while !checkpoint_busy(&probe, "PASSIVE") {
        std::thread::sleep(Duration::from_millis(1));
    }
    let started = Instant::now();

    let emptied = brain_index::db::clear_log(&conn).unwrap();

    let took = started.elapsed();
    assert!(!emptied);
    assert!(took < Duration::from_millis(7500), "{took:?}");
    // The connection waits as long as it did.
    assert_eq!(one::<i64>(&conn, "PRAGMA busy_timeout", []), 5000);
    held.join().unwrap();
}

/// A reader of an earlier state keeps a removal in the log, and the page it took out in the file.
/// The row is gone at the first try, so the next finds nothing to take and must not say done.
fn a_reader_keeps_the_words(kept: fn(&Fixture) -> PathBuf) {
    let f = Fixture::new();
    let path = kept(&f);
    Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let holds = |file: &Path| {
        let bytes = fs::read(file).unwrap_or_default();
        bytes.windows(6).any(|w| w == b"quokka")
    };
    assert!(holds(&path));
    let reader = Connection::open(&path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let count = "SELECT count(*) FROM confirmed_words";
    assert_eq!(one::<i64>(&reader, count, []), 1);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();

    for attempt in ["first", "again"] {
        let done = forget_one(&f);

        let warnings = brain_index::scrub::warnings(&done);
        assert!(
            warnings.len() == 1 && warnings[0].contains(&name),
            "{attempt}: {done:?}"
        );
        assert!(done.is_err(), "{attempt}: {done:?}");
        assert!(holds(&path), "{attempt}");
    }
    drop(reader);

    forget_one(&f).unwrap();

    assert!(!holds(&path) && !holds(&with_end(&path, "-wal")));
}

#[test]
fn a_forget_fails_while_a_reader_keeps_the_words_in_a_copy_from_before_a_rebuild() {
    a_reader_keeps_the_words(kept_word);
}

#[test]
fn a_forget_fails_while_a_reader_keeps_the_words_in_a_set_aside_file() {
    a_reader_keeps_the_words(set_aside_word);
}

#[test]
fn a_forget_fails_while_a_reader_keeps_the_words_in_an_archived_store() {
    a_reader_keeps_the_words(archived_word);
}

/// Two forgets may run at once: one that finds the file being written waits its turn.
#[test]
fn a_forget_waits_for_a_file_another_is_writing_briefly() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let held = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            writer.execute_batch("COMMIT").unwrap();
        });

        let done = forget_one(&f);

        held.join().unwrap();
        assert_eq!(done.unwrap().changed, 1, "{}", path.display());
        assert_eq!(words_left(&path), 0, "{}", path.display());
    }
}

/// A file with nothing to take out is not rebuilt: a rebuild would rewrite its broken index.
#[test]
fn a_forget_leaves_a_file_with_nothing_to_take_as_it_was() {
    for damaged in [kept_word, set_aside_word] {
        let f = Fixture::new();
        let path = damaged(&f);
        out_of_step(&path, "confirmed_words", "confirmed_words_by_note");
        let found = fs::read(&path).unwrap();
        let other = uuid::Uuid::now_v7();

        let done = brain_index::scrub::confirmed_words(f.data.path(), &[other]).unwrap();

        assert_eq!(done, brain_index::scrub::ScrubOutcome::default());
        assert!(fs::read(&path).unwrap() == found, "{}", path.display());
    }
}

/// One gone between the look for targets and its open holds nothing to tell of.
#[test]
fn a_forget_says_nothing_of_a_kept_file_gone_before_its_open() {
    let f = Fixture::new();
    let kept = kept_word(&f);
    let (_dir, _gate, held) = at_gate("BRAIN_TEST_OPEN_EXISTING_GATE", 0, move || {
        fs::remove_file(kept).unwrap();
    });

    let done = forget_one(&f).unwrap();

    held.join().unwrap();
    assert_eq!(done, brain_index::scrub::ScrubOutcome::default());
}

/// A `store.db` with an index out of step, which its first rebuild is made to leave faulted.
fn out_of_step_store(f: &Fixture) -> PathBuf {
    released(f, "0.9.0");
    let path = data_file(f, files::STORE);
    declines(&path);
    out_of_step(&path, "people", "sqlite_autoindex_people_1");
    path
}

/// A name in the archive is taken whatever it is, a link to nothing too: the copy from before
/// a rebuild goes to the next number, and the link stays as it was.
#[cfg(unix)]
#[test]
fn a_copy_from_before_a_rebuild_takes_no_name_a_link_holds() {
    let f = Fixture::new();
    out_of_step_store(&f);
    let archive = data_file(&f, files::LEGACY_ARCHIVE);
    fs::create_dir_all(&archive).unwrap();
    let link = archive.join(format!("{}.before-rebuild-1", files::STORE));
    std::os::unix::fs::symlink(f.data.path().join("nowhere"), &link).unwrap();

    start(&f);

    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        archive
            .join(format!("{}.before-rebuild-2", files::STORE))
            .is_file()
    );
}

/// Nothing was mended, so there is no rebuild to tell of and no copy from before one.
#[test]
fn a_rebuild_that_does_not_mend_keeps_no_copy_and_says_nothing() {
    let f = Fixture::new();
    let path = out_of_step_store(&f);
    let (_dir, _gate, faulted) = at_gate("BRAIN_TEST_REBUILT_GATE", 0, move || doubled(&path));

    start(&f);

    faulted.join().unwrap();
    assert_eq!(set_aside_of(&f, files::STORE), 1);
    assert!(kept_before_rebuild(&f).is_empty());
    assert!(!notice(&f, "legacy_rebuilt"));
}

/// The file was rewritten whether or not its check could run after, so what it was stays kept.
#[test]
fn a_rebuild_whose_check_is_held_keeps_its_copy() {
    let f = Fixture::new();
    let path = out_of_step_store(&f);
    let (_dir, _gate, held) = at_gate("BRAIN_TEST_REBUILT_GATE", 0, move || {
        let c = Connection::open(path).unwrap();
        c.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT")
            .unwrap();
        c
    });

    let done = start_at(f.data.path(), &f.vault());

    drop(held.join().unwrap());
    assert!(done.is_err(), "{done:?}");
    let name = format!("{}.before-rebuild-1", files::STORE);
    assert_eq!(kept_before_rebuild(&f), [name]);
}

/// Daily copies of two records go by the same names, so what is kept of one says whose it is.
#[test]
fn a_rebuilt_daily_copy_is_kept_and_said_under_its_records_name() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let mut day = String::new();
    for (file, dir) in [
        (files::STORE, files::COPIES),
        (files::HOURS, files::HOURS_COPIES),
    ] {
        day = daily_copy(&f, file, dir, 10);
        out_of_step_meta(&data_file(&f, dir).join(format!("1.{day}.db")));
        lose(&f, file);
        fs::write(data_file(&f, file), "").unwrap();
    }

    start(&f);

    let copies = [files::HOURS_COPIES, files::COPIES].map(|dir| format!("{dir}.1.{day}.db"));
    let kept = copies
        .clone()
        .map(|name| format!("{name}.before-rebuild-1"));
    assert_eq!(kept_before_rebuild(&f), kept);
    let told = brain_column(
        &f,
        "SELECT value FROM meta WHERE key = 'notice.legacy_rebuilt'",
    );
    for name in copies {
        assert!(
            told[0].contains(&format!("brain found {name},")),
            "{told:?}"
        );
    }
}

/// A release's store runs in WAL, so a write since the set aside may have moved only its log.
#[test]
fn a_record_written_to_its_log_after_a_set_aside_is_not_replaced_by_a_copy() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    daily_copy(&f, files::STORE, files::COPIES, 10);
    let path = data_file(&f, files::STORE);
    let c = Connection::open(&path).unwrap();
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    c.execute_batch(
        "PRAGMA wal_autocheckpoint = 0;
         INSERT INTO ids SELECT 'said-since', id FROM notes LIMIT 1",
    )
    .unwrap();
    drop(c);
    let mark = data_file(&f, &files::lost(files::STORE));
    fs::write(&mark, "").unwrap();
    let written = fs::metadata(with_end(&path, "-wal"))
        .unwrap()
        .modified()
        .unwrap();
    let ago = |file: &Path, seconds: u64| {
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(written - Duration::from_secs(seconds))
            .unwrap();
    };
    ago(&path, 7200);
    ago(&mark, 3600);

    start(&f);

    assert_eq!(set_aside_of(&f, files::STORE), 0);
    let since = brain_column(&f, "SELECT id FROM ids WHERE id = 'said-since'");
    assert_eq!(since, ["said-since"]);
}

/// SQLite makes a log in its file's mode: checked as found, a read-only file would leave one no
/// later start could write.
#[cfg(unix)]
#[test]
fn a_read_only_file_of_a_release_is_made_ones_own_before_it_is_checked() {
    use std::os::unix::fs::PermissionsExt;
    for name in fold::NAMES {
        let f = Fixture::new();
        released(&f, "0.9.0");
        let path = data_file(&f, name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();

        start(&f);

        upgraded_whole(&f, "0.9.0", name);
    }
}

/// A start that failed after the set aside leaves the mark empty. What a release wrote under the
/// name since then is its record now, not what was being set aside.
#[test]
fn a_record_written_after_a_set_aside_is_not_replaced_by_a_copy() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    daily_copy(&f, files::STORE, files::COPIES, 10);
    let mark = data_file(&f, &files::lost(files::STORE));
    fs::write(&mark, "").unwrap();
    let written = fs::metadata(data_file(&f, files::STORE))
        .unwrap()
        .modified()
        .unwrap();
    let before = written - std::time::Duration::from_secs(3600);
    let marked = fs::File::options().write(true).open(&mark).unwrap();
    marked.set_modified(before).unwrap();
    Connection::open(data_file(&f, files::STORE))
        .unwrap()
        .execute(
            "INSERT INTO ids SELECT 'said-since', id FROM notes LIMIT 1",
            [],
        )
        .unwrap();

    start(&f);

    assert_eq!(set_aside_of(&f, files::STORE), 0);
    let since = brain_column(&f, "SELECT id FROM ids WHERE id = 'said-since'");
    assert_eq!(since, ["said-since"]);
    // The record was lost once, so it still fails closed for it.
    assert!(notice(&f, store::FENCE_LOSS));
    assert!(fold::paused(&f.store()));
}

/// The no is in a row the index of `people` does not hold, said after the copy was made.
#[test]
fn a_no_an_index_hides_survives_the_file_being_set_aside() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    daily_copy(&f, files::STORE, files::COPIES, 10);
    let path = data_file(&f, files::STORE);
    declines(&path);
    out_of_step(&path, "people", "sqlite_autoindex_people_1");
    doubled(&path);

    start(&f);

    assert!(acknowledge_loss(&store::Store::open(f.data.path()).unwrap()).unwrap());
    assert_eq!(recording(&f), Verdict::Declined);
}

#[test]
fn a_record_another_is_writing_is_waited_for_not_set_aside() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    let path = data_file(&f, files::TRANSCRIPTS);
    out_of_step(&path, "meta", "sqlite_autoindex_meta_1");
    let writer = Connection::open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    assert!(start_at(f.data.path(), &f.vault()).is_err());

    assert_eq!(set_aside_of(&f, files::TRANSCRIPTS), 0);
    assert!(!fold::is_stub(&path));
    drop(writer);
    start(&f);
    upgraded_whole(&f, "0.9.0", "once it let go");
}

#[test]
fn old_vectors_that_cannot_be_read_never_block_the_upgrade() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    Connection::open(data_file(&f, files::INDEX_2))
        .unwrap()
        .execute_batch("DROP TABLE vectors; CREATE TABLE vectors(model TEXT);")
        .unwrap();

    start(&f);

    upgraded_whole(&f, "0.9.0", "no vectors");
}

#[test]
fn an_old_index_that_cannot_be_read_never_blocks_the_upgrade() {
    let f = Fixture::new();
    released(&f, "0.6.0");
    fold::break_table(&data_file(&f, files::OLD_INDEX), "embeddings");

    start(&f);

    finished(&f, "0.6.0");
    assert_eq!(record_ids(&f).len(), 2);
}

/// A start cut once the store was made says, when it runs again, the vectors it kept.
#[test]
fn an_upgrade_from_0_6_cut_after_its_store_says_how_many_vectors_it_kept() {
    let f = Fixture::new();
    released(&f, "0.6.0");
    cut_in(&f, "upgrade::start_child", "store-renamed");

    let up = start(&f).expect("the vectors kept are said");

    assert_eq!(up.vectors_kept, 2);
    // It counted no notes in this run, and does not say none were kept.
    assert_eq!(up.to_string(), "2 vectors kept");
}

#[test]
fn an_upgrade_from_0_6_says_how_many_vectors_it_kept() {
    let f = Fixture::new();
    released(&f, "0.6.0");

    let up = start(&f).unwrap();

    assert_eq!(up.vectors_kept, 2);
    assert_eq!(up.to_string(), "2 notes, 2 ids kept, 2 vectors kept");
}

/// A set aside cut between the log and the file leaves one that reads and lacks what the log
/// held. A look at it since may have left an empty log, which holds no write.
#[test]
fn a_set_aside_cut_short_is_done_again() {
    for empty_log in [false, true] {
        let f = Fixture::new();
        put_notes(&f);
        released_store(&f);
        let copied = daily_copy(&f, files::STORE, files::COPIES, 10);
        let mark = data_file(&f, &files::lost(files::STORE));
        fs::write(&mark, "").unwrap();
        if empty_log {
            let log = with_end(&data_file(&f, files::STORE), "-wal");
            fs::write(&log, "").unwrap();
            let marked = fs::metadata(&mark).unwrap().modified().unwrap();
            fs::File::options()
                .write(true)
                .open(&log)
                .unwrap()
                .set_modified(marked + Duration::from_secs(3600))
                .unwrap();
        }

        start(&f);

        assert_eq!(set_aside_of(&f, files::STORE), 1, "{empty_log}");
        let gap = brain_column(&f, "SELECT value FROM meta WHERE key = 'restored.gap'");
        assert!(gap[0].starts_with(&copied), "{gap:?}");
    }
}

/// An index short of entries is what a release itself cannot read, and may be all that says a
/// table lost rows: rebuilding it would erase that, so a copy takes the file's place.
#[test]
fn a_record_a_release_cannot_read_either_is_restored_not_rebuilt() {
    let f = Fixture::new();
    put_notes(&f);
    released_store(&f);
    let copied = daily_copy(&f, files::STORE, files::COPIES, 10);
    let path = data_file(&f, files::STORE);
    declines(&path);
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE bare(x); CREATE INDEX bare_x ON bare(x);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET rootpage =
                 (SELECT sum(rootpage) FROM sqlite_master
                  WHERE name IN ('person_names_by_folded', 'bare_x')) - rootpage
             WHERE name IN ('person_names_by_folded', 'bare_x');",
        )
        .unwrap();

    start(&f);

    assert_eq!(set_aside_of(&f, files::STORE), 1);
    let gap = brain_column(&f, "SELECT value FROM meta WHERE key = 'restored.gap'");
    assert!(gap[0].starts_with(&copied), "{gap:?}");
    assert!(kept_before_rebuild(&f).is_empty());
}

/// One SQLite cannot even check, its index sorting by an order nobody has, is damaged like any
/// other.
#[test]
fn a_record_sqlite_cannot_check_is_set_aside_and_fails_closed() {
    let f = Fixture::new();
    released(&f, "0.9.0");
    Connection::open(data_file(&f, files::ACTIVITY))
        .unwrap()
        .execute_batch(
            "CREATE TABLE odd(a); INSERT INTO odd VALUES ('x'), ('y'); CREATE INDEX odd_a ON odd(a);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = 'CREATE INDEX odd_a ON odd(a COLLATE unheard)'
             WHERE name = 'odd_a';",
        )
        .unwrap();

    start(&f);

    finished(&f, "unchecked");
    assert_eq!(set_aside_of(&f, files::ACTIVITY), 1);
    assert!(fold::paused(&f.store()));
}

/// Looked at while it cannot be made one's own, a read-only file is left with a log no later
/// start can write, long after what stopped the change is gone.
#[cfg(target_os = "macos")]
#[test]
fn a_releases_file_that_cannot_be_made_ones_own_is_not_looked_at() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    released(&f, "0.9.0");
    let path = data_file(&f, files::STORE);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let flag = |set: &str| {
        let done = std::process::Command::new("chflags")
            .arg(set)
            .arg(&path)
            .status();
        assert!(done.unwrap().success(), "chflags {set}");
    };
    flag("uchg");

    let stopped = start_at(f.data.path(), &f.vault());

    flag("nouchg");
    let said = format!("{:#}", stopped.unwrap_err());
    assert!(said.contains("store.db owner-only"), "{said}");
    start(&f);
    upgraded_whole(&f, "0.9.0", files::STORE);
}

/// A write cut short outside WAL leaves a journal that the next open has to remove, and one left
/// read-only stops that.
#[cfg(unix)]
#[test]
fn a_read_only_journal_of_a_cut_write_does_not_stop_the_upgrade() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    released(&f, "0.9.0");
    let path = data_file(&f, files::STORE);
    let journal = data_file(&f, &format!("{}-journal", files::STORE));
    let c = Connection::open(&path).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 1;
         CREATE TABLE filler(x); BEGIN;
         INSERT INTO filler
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200)
         SELECT randomblob(2000) FROM n",
    )
    .unwrap();
    // The files as a process killed here leaves them.
    let cut = [&path, &journal].map(|p| fs::read(p).unwrap());
    drop(c);
    fs::write(&path, &cut[0]).unwrap();
    fs::write(&journal, &cut[1]).unwrap();
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o400)).unwrap();

    start(&f);

    finished(&f, "0.9.0");
}
