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

use crate::{Fixture, Midnight};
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

/// A release before `brain.db` kept its record in `store.db`, which only the Stage A upgrade folds
/// in: until then a writer refuses the folder and makes nothing. The stores a reader of this
/// release may already have made on a new folder are not that.
#[test]
fn pre_phase0_store_db_is_not_overwritten_before_stage_a() {
    let plant: [(&str, Change); 3] = [
        ("store.db", |data| {
            let store = brain_index::store::MIGRATIONS;
            drop(db::open(&data.join(files::STORE), store, db::Durability::Full).unwrap());
        }),
        ("store.made", |data| {
            fs::write(data.join(files::MADE), "").unwrap()
        }),
        ("store-copies", |data| {
            fs::create_dir(data.join(files::COPIES)).unwrap();
            fs::write(data.join(files::COPIES).join("1.2026-12-01.db"), "").unwrap();
        }),
    ];
    for (what, plant) in plant {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        plant(f.data.path());
        let before = data_names(&f);
        let err = ready(f.data.path(), &f.vault(), crate::now()).unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "pre-Phase-0 store.db awaits Stage A upgrade",
            "{what}"
        );
        assert_eq!(data_names(&f), before, "{what}");
    }
    // Once this release's record is here, a store.db beside it is not its upgrade to wait for.
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade(&f);
    fs::write(data_file(&f, files::STORE), "").unwrap();
    upgrade(&f);
    // An index with notes left by a release before the store is not upgraded from over the store
    // that release's successor made.
    let f = Fixture::new();
    with_six(&f);
    let store = brain_index::store::MIGRATIONS;
    drop(db::open(&data_file(&f, files::STORE), store, db::Durability::Full).unwrap());
    let before = data_names(&f);
    let err = ready(f.data.path(), &f.vault(), crate::now()).unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "pre-Phase-0 store.db awaits Stage A upgrade",
        "old index beside store.db"
    );
    assert_eq!(data_names(&f), before, "old index beside store.db");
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
        ..Parsed::default()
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
