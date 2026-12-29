//! Migrations are known by name within their namespace: a file from before names gets its names
//! without running its steps again, a step this brain does not know is from a newer one, and a
//! namespace sharing a file with another leaves the other's steps alone.

use std::path::Path;

use brain_index::db::{self, Durability, Migrations, Newer};
use brain_index::store::Updating;
use rusqlite::Connection;

/// Every first step makes `meta` bare, as brain's own do, so running one twice fails.
const A1: &str = "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL); CREATE TABLE a(x);";
const A2: &str = "CREATE TABLE a2(x);";
const A3: &str = "CREATE TABLE a3(x);";

const TWO: &Migrations = &Migrations {
    namespace: "a",
    steps: &[("0001_a", A1), ("0002_a", A2)],
};
const THREE: &Migrations = &Migrations {
    namespace: "a",
    steps: &[("0001_a", A1), ("0002_a", A2), ("0003_a", A3)],
};
const B: &Migrations = &Migrations {
    namespace: "b",
    steps: &[("0001_b", "CREATE TABLE b(x);")],
};

/// A file as a brain before names left it: the first `k` steps run and their count in `meta`.
fn before_names(path: &Path, steps: &[&str], k: usize) {
    let conn = Connection::open(path).unwrap();
    for sql in steps {
        conn.execute_batch(sql).unwrap();
    }
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [k.to_string()],
    )
    .unwrap();
    conn.execute("INSERT INTO a(x) VALUES ('kept')", [])
        .unwrap();
}

fn sql(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

fn names(path: &Path, namespace: &str) -> Vec<String> {
    let conn = sql(path);
    let mut stmt = conn
        .prepare("SELECT id FROM schema_migrations WHERE namespace = ?1 ORDER BY id")
        .unwrap();
    stmt.query_map([namespace], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn count(path: &Path) -> String {
    sql(path)
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn has_table(path: &Path, name: &str) -> bool {
    sql(path)
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
}

fn kept_copies(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("t.db.v"))
        .collect();
    found.sort();
    found
}

#[test]
fn a_file_from_before_names_gets_its_names_without_running_its_steps_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
    let kept: String = sql(&path)
        .query_row("SELECT x FROM a", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "kept");
}

#[test]
fn a_file_from_before_names_runs_only_the_steps_it_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1], 1);
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert!(has_table(&path, "a2"));
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
}

#[test]
fn a_new_file_records_every_step_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Normal).unwrap();
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a"]);
    assert_eq!(count(&path), "2");
}

#[test]
fn a_step_merged_in_below_one_already_run_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    const SKIPS_TWO: &Migrations = &Migrations {
        namespace: "a",
        steps: &[("0001_a", A1), ("0003_a", A3)],
    };
    db::open(&path, SKIPS_TWO, Durability::Normal).unwrap();
    db::open(&path, THREE, Durability::Normal).unwrap();
    assert!(has_table(&path, "a2"));
    assert_eq!(names(&path, "a"), ["0001_a", "0002_a", "0003_a"]);
}

#[test]
fn a_step_this_brain_does_not_know_is_from_a_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, THREE, Durability::Normal).unwrap();
    for refused in [
        db::open(&path, TWO, Durability::Normal).map(drop),
        db::open_current(&path, TWO, Durability::Full, std::time::Duration::ZERO).map(drop),
        db::attach(&db::open_memory().unwrap(), &path, "x", TWO),
    ] {
        let err = refused.unwrap_err();
        assert!(err.is::<Newer>(), "{err:#}");
    }
}

/// The count in `meta` is what a brain before names reads to refuse a newer file, so it is every
/// step run in the file, of every namespace.
#[test]
fn the_count_is_every_step_run_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, THREE, Durability::Normal).unwrap();
    assert_eq!(count(&path), "3");
    db::open(&path, B, Durability::Normal).unwrap();
    assert_eq!(count(&path), "4");
}

#[test]
fn a_newer_file_from_before_names_is_refused_and_left_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2, A3], 3);
    let err = db::open(&path, TWO, Durability::Normal).unwrap_err();
    assert!(err.is::<Newer>(), "{err:#}");
    assert!(!has_table(&path, "schema_migrations"));
    let err =
        db::open_current(&path, TWO, Durability::Full, std::time::Duration::ZERO).unwrap_err();
    assert!(err.is::<Newer>(), "{err:#}");
}

#[test]
fn another_namespace_in_the_same_file_runs_its_own_steps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Normal).unwrap();
    db::open(&path, B, Durability::Normal).unwrap();
    assert!(has_table(&path, "b"));
    assert_eq!(names(&path, "b"), ["0001_b"]);
    assert_eq!(count(&path), "3");
    db::open(&path, TWO, Durability::Normal).unwrap();
    db::open_current(&path, B, Durability::Full, std::time::Duration::ZERO).unwrap();
}

#[test]
fn a_reader_waits_for_a_file_behind_and_reads_one_from_before_names_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let behind = dir.path().join("behind.db");
    before_names(&behind, &[A1], 1);
    let err =
        db::open_current(&behind, TWO, Durability::Full, std::time::Duration::ZERO).unwrap_err();
    assert!(err.is::<Updating>(), "{err:#}");
    let err = db::attach(&db::open_memory().unwrap(), &behind, "x", TWO).unwrap_err();
    assert!(err.is::<Updating>(), "{err:#}");

    let current = dir.path().join("current.db");
    before_names(&current, &[A1, A2], 2);
    db::open_current(&current, TWO, Durability::Full, std::time::Duration::ZERO).unwrap();
    db::attach(&db::open_memory().unwrap(), &current, "x", TWO).unwrap();
    assert!(!has_table(&current, "schema_migrations"));
}

#[test]
fn a_copy_is_kept_only_when_a_step_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    before_names(&path, &[A1, A2], 2);
    db::open(&path, TWO, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), Vec::<String>::new());
    db::open(&path, THREE, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2"]);
}

#[test]
fn a_copy_is_numbered_by_every_step_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    db::open(&path, TWO, Durability::Full).unwrap();
    db::open(&path, B, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2"]);
    db::open(&path, THREE, Durability::Full).unwrap();
    assert_eq!(kept_copies(dir.path()), ["t.db.v2", "t.db.v3"]);
}

/// No steps, so only the file itself can make an open wait.
const NONE: &Migrations = &Migrations {
    namespace: "none",
    steps: &[],
};

const GATE: &str = "BRAIN_TEST_OPEN_EXISTING_GATE";

/// Runs `open` on a thread that stops at the openers' gate, after their look at the file and
/// before SQLite opens it, does `meanwhile` while it waits, and lets it go on.
pub(crate) fn at_the_gate<T: Send>(open: impl FnOnce() -> T + Send, meanwhile: impl FnOnce()) -> T {
    at_gate(GATE, open, meanwhile)
}

/// `at_the_gate`, at the gate `var` names.
pub(crate) fn at_gate<T: Send>(
    var: &'static str,
    open: impl FnOnce() -> T + Send,
    meanwhile: impl FnOnce(),
) -> T {
    let mut meanwhile = Some(meanwhile);
    at_gates(&[var], open, |_| meanwhile.take().unwrap()())
}

/// Lets a run through every gate it has not passed, so a step that fails at one fails the test
/// rather than leaves the run waiting.
struct LetThrough<'a>(&'a [std::path::PathBuf]);

impl Drop for LetThrough<'_> {
    fn drop(&mut self) {
        for gate in self.0 {
            // In this order: a run only ever renames a gate to its `.waiting`.
            let _ = std::fs::remove_file(gate);
            let _ = std::fs::remove_file(gate.with_extension("waiting"));
        }
    }
}

/// `at_gate`, for a run that stops at each gate `vars` names, in that order: `meanwhile` is told
/// which it waits at. A run that ends before it reaches one fails the test rather than hangs it.
pub(crate) fn at_gates<T: Send>(
    vars: &[&'static str],
    open: impl FnOnce() -> T + Send,
    mut meanwhile: impl FnMut(usize),
) -> T {
    let dir = tempfile::tempdir().unwrap();
    let gates: Vec<_> = (0..vars.len())
        .map(|stop| dir.path().join(format!("gate{stop}")))
        .collect();
    for gate in &gates {
        std::fs::write(gate, b"").unwrap();
    }
    std::thread::scope(|scope| {
        let _through = LetThrough(&gates);
        // Gated on the opening thread alone: other tests share this process under `cargo test`.
        let opening = scope.spawn(|| {
            let _gated: Vec<_> = vars
                .iter()
                .zip(&gates)
                .map(|(var, gate)| brain_platform::fs::gate_this_thread(var, gate))
                .collect();
            open()
        });
        for (stop, gate) in gates.iter().enumerate() {
            let waiting = gate.with_extension("waiting");
            while !waiting.exists() {
                assert!(!opening.is_finished(), "the open never reached gate {stop}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            meanwhile(stop);
            std::fs::remove_file(&waiting).unwrap();
        }
        opening.join().unwrap()
    })
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// Cuts the file at `path` to nothing, and its logs with it.
fn empty(path: &Path) {
    db::clear(path).unwrap();
    std::fs::write(path, b"").unwrap();
}

/// A database removed or cut to nothing while an open looks at it is never made again: the open
/// finds nothing and leaves nothing on disk, and SQLite never reads an empty file as a new one.
#[test]
fn open_existing_never_creates_missing_or_concurrently_removed_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let opened = |path: &Path| {
        let path = path.to_path_buf();
        move || db::open_existing(&path, TWO, Durability::Full).map(|c| c.is_some())
    };

    drop(db::open(&path, TWO, Durability::Normal).unwrap());
    let got = at_the_gate(opened(&path), || db::clear(&path).unwrap());
    assert!(!got.unwrap(), "a removed file opened");
    assert_eq!(files_in(dir.path()), Vec::<String>::new());

    drop(db::open(&path, TWO, Durability::Normal).unwrap());
    let got = at_the_gate(opened(&path), || empty(&path));
    assert!(!got.unwrap(), "a file cut to nothing opened");
    assert_eq!(files_in(dir.path()), ["t.db"]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);

    assert!(!opened(&path)().unwrap(), "an empty file opened");
    assert_eq!(files_in(dir.path()), ["t.db"]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);

    // The scrub's opener skips a copy removed under it, as rotation does.
    drop(db::open(&path, TWO, Durability::Normal).unwrap());
    let scrubbed = path.clone();
    let got = at_the_gate(
        move || {
            matches!(
                db::open_plain_for_scrub(&scrubbed),
                Ok(db::PlainTarget::Skip)
            )
        },
        || db::clear(&path).unwrap(),
    );
    assert!(got, "a removed copy was not skipped");
    assert_eq!(files_in(dir.path()), Vec::<String>::new());
    assert!(matches!(
        db::open_plain_for_scrub(&path).unwrap(),
        db::PlainTarget::Skip
    ));

    let folder = dir.path().join("folder.db");
    std::fs::create_dir(&folder).unwrap();
    assert!(db::open_existing(&folder, TWO, Durability::Full).is_err());
    #[cfg(unix)]
    {
        let real = dir.path().join("real.db");
        drop(db::open(&real, TWO, Durability::Normal).unwrap());
        let link = dir.path().join("link.db");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(db::open_existing(&link, TWO, Durability::Full).is_err());
    }
}

/// A reader opens as it is told to sync, and a file that is gone, removed under it or empty is
/// one being updated, whatever the steps.
#[test]
fn open_current_sets_requested_synchronous_mode_and_maps_missing_to_updating() {
    let zero = std::time::Duration::ZERO;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    drop(db::open(&path, TWO, Durability::Normal).unwrap());
    let sync = |d: Durability| -> i64 {
        db::open_current(&path, TWO, d, zero)
            .unwrap()
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(sync(Durability::Normal), 1);
    assert_eq!(sync(Durability::Full), 2);
    let conn = db::open_current(&path, TWO, Durability::Full, zero).unwrap();
    assert!(db::has_table(&conn, "a2").unwrap());
    assert!(!db::has_table(&conn, "b").unwrap());
    drop(conn);

    let updating = |got: anyhow::Result<()>| got.is_err_and(|e| e.is::<Updating>());
    let current = |path: &Path| {
        let path = path.to_path_buf();
        move || db::open_current(&path, NONE, Durability::Full, zero).map(drop)
    };
    let attached = |path: &Path| {
        let path = path.to_path_buf();
        move || db::attach(&db::open_memory().unwrap(), &path, "x", NONE)
    };
    let got = at_the_gate(current(&path), || db::clear(&path).unwrap());
    assert!(updating(got), "open_current of a removed file");
    assert_eq!(files_in(dir.path()), Vec::<String>::new());
    drop(db::open(&path, TWO, Durability::Normal).unwrap());
    let got = at_the_gate(attached(&path), || db::clear(&path).unwrap());
    assert!(updating(got), "attach of a removed file");
    assert_eq!(files_in(dir.path()), Vec::<String>::new());

    assert!(updating(current(&path)()), "open_current of a missing file");
    assert!(updating(attached(&path)()), "attach of a missing file");
    std::fs::write(&path, b"").unwrap();
    assert!(updating(current(&path)()), "open_current of an empty file");
    assert!(updating(attached(&path)()), "attach of an empty file");
    assert_eq!(files_in(dir.path()), ["t.db"]);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
}
