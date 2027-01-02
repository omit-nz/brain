//! Stage A of the upgrade: the records of a release before `brain.db` folded into it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use brain_index::fold::{self, Held, Legacy};
use brain_index::people::{Name, Scope, Verdict, acknowledge_loss, may_record};
use brain_index::store::Store;
use brain_index::{Index, activity, copies, db, files, look, scrub, sessions, store, upgrade};
use rusqlite::Connection;
use rusqlite::config::DbConfig;

use crate::{Fixture, Midnight, now};
use brain_platform::clock::{Clock, SystemClock};

// brain-index cannot depend on brain-hours, so its steps are read from where it keeps them.
const LEGACY_HOURS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours",
        include_str!("../../../brain-hours/migrations/0001_hours.sql"),
    )],
};
pub(crate) const BRAIN_HOURS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours_truth",
        include_str!("../../../brain-hours/migrations/brain_hours/0001_hours_truth.sql"),
    )],
};
pub(crate) const HOURS: Legacy<'static> = Legacy {
    file: files::HOURS,
    steps: LEGACY_HOURS,
    copies: Some(files::HOURS_COPIES),
    made: Some(files::HOURS_MADE),
    tables: &[
        ("hours_meta", "meta"),
        ("clients", "clients"),
        ("client_domains", "client_domains"),
        ("client_contacts", "client_contacts"),
        ("projects", "projects"),
        ("project_signs", "project_signs"),
        ("settings", "settings"),
        ("hour_spans", "hour_spans"),
        ("weeks", "weeks"),
    ],
};

/// Every table `brain.db` takes from each file, by its name there and in the file. Listed here
/// apart from the fold's own lists, so a table left out of one of those is missed.
const TAKEN: [(&str, &[(&str, &str)]); 4] = [
    (
        "store.db",
        &[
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
    ),
    ("hours.db", HOURS.tables),
    (
        "transcripts.db",
        &[
            ("session_meta", "meta"),
            ("session_tombstones", "tombstones"),
            ("session_skips", "skips"),
            ("session_buried", "buried"),
        ],
    ),
    (
        "activity.db",
        &[
            ("activity_meta", "meta"),
            ("activity_counts", "counts"),
            ("gaps", "gaps"),
            ("activity_sends", "sends"),
            ("misses", "misses"),
            ("slips", "slips"),
            ("room_shown", "shown"),
        ],
    ),
];

/// A row for every table of every file, parents before children.
const ROWS: &[(&str, &str, &str)] = &[
    ("store.db", "meta", "('share.offs', '3')"),
    (
        "store.db",
        "vaults",
        "('v1', '/vault', NULL, '0-inbox', 'work', 1)",
    ),
    (
        "store.db",
        "sources(id, vault, kind, name, path)",
        "(7, 'v1', 'home', 'home', '')",
    ),
    (
        "store.db",
        "notes(id, source, path, size, mtime_ns, file_hash, words_hash, here, first_seen)",
        "('n1', 7, 'a.md', 1, 2, x'00', x'01', 1, '2026-01-01'),
         ('n2', 7, 'b.md', 3, 4, x'02', x'03', 1, '2026-01-02')",
    ),
    ("store.db", "ids", "('i1', 'n1')"),
    (
        "store.db",
        "history(id, note, at, what, new_path, who)",
        "(5, 'n1', 't', 'new', 'a.md', 'pass')",
    ),
    ("store.db", "confirmed_words", "('n1', 'title', 'body')"),
    (
        "store.db",
        "supersessions",
        "(3, 'n1', 'n2', 'corrects', 'command', 'accepted', 't')",
    ),
    (
        "store.db",
        "people",
        "('p1', 'Person One', 'person', 'user', '2026-01-01T00:00:00Z')",
    ),
    (
        "store.db",
        "person_names",
        "('p1:person one', 'p1', 'Person One', 'person one', 'user')",
    ),
    (
        "store.db",
        "person_facts",
        "('f1', 'p1', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '')",
    ),
    ("hours.db", "meta", "('note', 'kept')"),
    ("hours.db", "clients", "('c1', 'Client One', 1)"),
    ("hours.db", "client_domains", "('c1', 'example.com')"),
    ("hours.db", "client_contacts", "('c1', 'one@example.com')"),
    ("hours.db", "projects", "('j1', 'c1', 'Project', 1)"),
    ("hours.db", "project_signs", "('j1', 'word', 'kiln')"),
    ("hours.db", "settings", "('hours', 'on')"),
    (
        "hours.db",
        "hour_spans",
        "('k1', 1, 2, 'c1', 'j1', 0, 'editor', 'person', NULL, 'c1', 3)",
    ),
    ("hours.db", "weeks", "('2026-01-05', 1, 2)"),
    (
        "transcripts.db",
        "meta",
        "('switch', 'on'), ('days', '30'), ('agents', '1')",
    ),
    (
        "transcripts.db",
        "tombstones",
        "('record', 'r1', '', '', 1)",
    ),
    ("transcripts.db", "skips", "('/work/shed')"),
    ("transcripts.db", "buried", "('a.jsonl', 1, 2)"),
    (
        "activity.db",
        "meta",
        "('usage_first_day', '2026-01-01'), ('slips_since', '2026-01-02')",
    ),
    (
        "activity.db",
        "counts",
        "('2026-01-01', 'search', 'mcp', 4)",
    ),
    (
        "activity.db",
        "gaps",
        "(1, 't', 'mcp', 'why', 'area', NULL)",
    ),
    (
        "activity.db",
        "sends",
        "('2026-01-01', 't', x'00', 'sig', 'sent')",
    ),
    (
        "activity.db",
        "misses",
        "(1, 't', 'mcp', 'buried', 'q', 'e', 'tr', 'src', NULL)",
    ),
    (
        "activity.db",
        "slips",
        "(1, 't', 'src', 'unshown', 'ask', 'room', 'asker', 'owes', 't', 'title', 'rel',
          NULL, NULL, NULL)",
    ),
    ("activity.db", "shown", "('ask', 'owes', 't')"),
];

fn brain() -> [&'static db::Migrations<'static>; 4] {
    [
        store::MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        activity::BRAIN_ACTIVITY_MIGRATIONS,
        BRAIN_HOURS,
    ]
}

fn legacy() -> [Legacy<'static>; 4] {
    [fold::STORE, HOURS, fold::TRANSCRIPTS, fold::ACTIVITY]
}

fn of(file: &str) -> Legacy<'static> {
    legacy().into_iter().find(|l| l.file == file).unwrap()
}

fn run_at(data: &Path) -> anyhow::Result<Held> {
    // With the work graph, as the binary folds it: a folder with no `work.db` reads the same.
    let brain = [&brain()[..], &[BRAIN_WORK]].concat();
    let legacy = [&legacy()[..], &[WORK]].concat();
    fold::truth(data, now(), &brain, &legacy)
}

/// A run, and the day it wrote, the clock read once as `Fixture::pass_on` reads it.
fn run_on(data: &Path, clock: &dyn Clock) -> (Held, jiff::civil::Date) {
    let at = clock.now();
    let held = fold::truth(data, at, &brain(), &legacy()).unwrap();
    (held, at.to_zoned(jiff::tz::TimeZone::system()).date())
}

fn run(f: &Fixture) -> Held {
    run_at(f.data.path()).unwrap()
}

/// `file` as a release before `brain.db` left it after its first `steps` steps, with a row in
/// every table it then had, all still in the log the returned connection keeps.
fn old(f: &Fixture, file: &str, steps: usize) -> Connection {
    let legacy = of(file);
    let c = Connection::open(f.data.path().join(file)).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0")
        .unwrap();
    let steps = steps.min(legacy.steps.steps.len());
    for (_, sql) in &legacy.steps.steps[..steps] {
        c.execute_batch(sql).unwrap();
    }
    c.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [steps.to_string()],
    )
    .unwrap();
    for (_, table, rows) in ROWS.iter().filter(|r| r.0 == file) {
        if db::has_table(&c, table.split('(').next().unwrap()).unwrap() {
            c.execute_batch(&format!("INSERT INTO {table} VALUES {rows}"))
                .unwrap();
        }
    }
    c
}

/// Every file at its last release's steps, closed, so each is whole in itself.
fn all_old(f: &Fixture) {
    for l in legacy() {
        drop(old(f, l.file, 3.max(l.steps.steps.len())));
    }
}

fn open(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.busy_timeout(Duration::ZERO).unwrap();
    c
}

fn brain_db(f: &Fixture) -> Connection {
    open(&f.data.path().join(files::BRAIN))
}

fn dump(c: &Connection, sql: &str) -> Vec<String> {
    let mut st = c.prepare(sql).unwrap();
    let n = st.column_count();
    let mut out: Vec<String> = st
        .query_map([], |r| {
            let row: Vec<String> = (0..n)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect();
            Ok(row.join(" | "))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    out.sort();
    out
}

pub(crate) fn column(c: &Connection, sql: &str) -> Vec<String> {
    let mut st = c.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn folded(f: &Fixture) -> Vec<String> {
    column(
        &brain_db(f),
        "SELECT key FROM meta WHERE key LIKE 'folded:%' ORDER BY key",
    )
}

const ALL_FOLDED: [&str; 5] = [
    "folded:activity.db",
    "folded:hours.db",
    "folded:store.db",
    "folded:transcripts.db",
    "folded:work.db",
];

/// The names in `dir`, logs aside, in order.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    names.sort();
    names
}

fn archive(f: &Fixture) -> PathBuf {
    f.data.path().join(files::LEGACY_ARCHIVE)
}

fn legacy_bytes(f: &Fixture) -> Vec<Vec<u8>> {
    legacy()
        .iter()
        .map(|l| fs::read(f.data.path().join(l.file)).unwrap())
        .collect()
}

/// What `sql` leaves in the database at `path`, made with the steps of `brain.db` when new.
fn in_brain(path: &Path, sql: &str) {
    for m in brain() {
        drop(db::open(path, m, db::Durability::Normal).unwrap());
    }
    open(path).execute_batch(sql).unwrap();
}

fn write_made(f: &Fixture) {
    fs::write(f.data.path().join(files::BRAIN_MADE), b"").unwrap();
}

fn remove_db(path: &Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", path.display()));
    }
}

/// What the stubs of the next step of the upgrade leave under a legacy name.
fn stub(path: &Path) {
    remove_db(path);
    open(path)
        .execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO meta VALUES ('schema_version', '999');",
        )
        .unwrap();
}

/// An index that no longer holds what its table does, which SQLite's integrity check says and a
/// copy of the file would hide.
fn break_index(path: &Path) {
    let c = open(path);
    c.execute_batch(
        "CREATE TABLE junk(a, b);
         CREATE INDEX junk_i ON junk(a);
         INSERT INTO junk VALUES (1, 2);
         PRAGMA writable_schema = ON;
         UPDATE sqlite_master SET sql = 'CREATE INDEX junk_i ON junk(b)' WHERE name = 'junk_i';",
    )
    .unwrap();
}

#[test]
fn a_fold_carries_every_row_of_every_table() {
    let lists = legacy().map(|l| l.steps.steps.len());
    for steps in 1..=*lists.iter().max().unwrap() {
        let f = Fixture::new();
        // The store had a third step last, and the fourth only brain.db ever ran.
        let held_open: Vec<(&str, Connection)> = legacy()
            .iter()
            .map(|l| {
                let steps = match l.file {
                    "store.db" => steps.min(3),
                    _ => steps,
                };
                (l.file, old(&f, l.file, steps))
            })
            .collect();
        for (file, _) in &held_open {
            let log = f.data.path().join(format!("{file}-wal"));
            assert!(fs::metadata(log).unwrap().len() > 0, "{file}: not in a log");
        }

        let held = run(&f);

        let brain = brain_db(&f);
        for (file, pairs) in TAKEN {
            let was = &held_open.iter().find(|h| h.0 == file).unwrap().1;
            for (new, table) in pairs {
                if !db::has_table(was, table).unwrap() {
                    continue;
                }
                let columns = column(
                    was,
                    &format!("SELECT '\"' || name || '\"' FROM pragma_table_info('{table}')"),
                )
                .join(", ");
                let count = match *table {
                    "meta" => " WHERE key != 'schema_version'",
                    _ => "",
                };
                let expected = dump(was, &format!("SELECT {columns} FROM {table}{count}"));
                let among = match *new {
                    "meta" => " WHERE key IN ('share.offs')",
                    _ => "",
                };
                let found = dump(&brain, &format!("SELECT {columns} FROM {new}{among}"));
                // No release wrote an hours_meta row, but one there is carried.
                assert!(!expected.is_empty(), "{steps}: {file} {table} has no row");
                assert_eq!(found, expected, "{steps}: {file} {table}");
            }
        }
        assert_eq!(folded(&f), ALL_FOLDED);

        let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(
            read,
            ["store.db", "hours.db", "transcripts.db", "activity.db"]
        );
        for r in &held.read {
            let lock = r.lock.as_ref().unwrap();
            let pragma = |name: &str| -> i64 {
                lock.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
                    .unwrap()
            };
            assert_eq!(
                (pragma("secure_delete"), pragma("foreign_keys")),
                (1, 0),
                "{}",
                r.file
            );
            let writing = open(&f.data.path().join(&r.file)).execute_batch("BEGIN IMMEDIATE");
            assert!(writing.is_err(), "{}: not held", r.file);
        }
        assert_eq!(
            names(&archive(&f)),
            [
                "activity.db.1",
                "hours.db.1",
                "store.db.1",
                "transcripts.db.1"
            ]
        );
        let copy = open(&archive(&f).join("activity.db.1"));
        assert_eq!(column(&copy, "SELECT query FROM gaps"), ["why"]);
        assert!(
            !names(f.data.path())
                .iter()
                .any(|n| n.contains(".upgrading")),
            "{:?}",
            names(f.data.path())
        );
    }
}

#[test]
fn a_fold_takes_the_steps_of_the_last_release_and_no_later_one() {
    let ids: Vec<&str> = fold::STORE.steps.steps.iter().map(|s| s.0).collect();
    assert_eq!(ids, ["0001_store", "0002_shown", "0003_people"]);
}

#[test]
fn a_row_that_differs_stops_the_fold() {
    let cases = [
        (
            "gaps",
            "CREATE TRIGGER t AFTER INSERT ON gaps BEGIN
                 UPDATE gaps SET query = 'other' WHERE id = new.id; END",
        ),
        // The same bytes as another type of value.
        (
            "gaps",
            "CREATE TRIGGER t AFTER INSERT ON gaps BEGIN
                 UPDATE gaps SET query = CAST(query AS BLOB) WHERE id = new.id; END",
        ),
        // The same bytes and types, parted elsewhere between two columns.
        (
            "gaps",
            "CREATE TRIGGER t AFTER INSERT ON gaps BEGIN
                 UPDATE gaps SET query = 'a', area = 'b' || char(3) || 'c' WHERE id = new.id; END",
        ),
        (
            "client_domains",
            "CREATE TRIGGER t AFTER INSERT ON client_domains BEGIN
                 INSERT INTO client_domains VALUES (new.client_id, 'more.example.com'); END",
        ),
        (
            "meta",
            "CREATE TRIGGER t AFTER INSERT ON meta WHEN new.key = 'share.offs' BEGIN
                 UPDATE meta SET value = '9' WHERE key = 'share.offs'; END",
        ),
    ];
    for (table, trigger) in cases {
        let f = Fixture::new();
        all_old(&f);
        open(&f.data.path().join(files::ACTIVITY))
            .execute(
                "UPDATE gaps SET query = 'a' || char(3) || 'b', area = 'c'",
                [],
            )
            .unwrap();
        let db_path = f.data.path().join(files::BRAIN);
        in_brain(&db_path, trigger);
        let before = legacy_bytes(&f);

        let err = format!("{:#}", run_at(f.data.path()).unwrap_err());

        assert!(
            err.contains(&format!("rows of {table}")),
            "{trigger}: {err}"
        );
        assert_eq!(folded(&f), Vec::<String>::new(), "{trigger}");
        let brain = brain_db(&f);
        for table in ["gaps", "clients", "vaults"] {
            assert_eq!(
                dump(&brain, &format!("SELECT * FROM {table}")),
                Vec::<String>::new(),
                "{trigger}"
            );
        }
        assert_eq!(names(&archive(&f)), Vec::<String>::new(), "{trigger}");
        assert!(
            !names(f.data.path())
                .iter()
                .any(|n| n.contains(".upgrading") || n.starts_with("brain.db.")),
            "{trigger}: {:?}",
            names(f.data.path())
        );
        assert_eq!(legacy_bytes(&f), before, "{trigger}");
    }
}

/// The steps that add the states run before the rows are there, so a fold reads the states itself:
/// a day already sent, or a slip already posted, must never look as if it still waits.
#[test]
fn what_a_fold_brings_in_is_in_the_state_its_record_says() {
    let f = Fixture::new();
    all_old(&f);
    open(&f.data.path().join(files::ACTIVITY))
        .execute_batch(
            "INSERT INTO sends VALUES ('2026-01-02', 't', x'00', 'sig', 'refused: 400');
             INSERT INTO sends VALUES ('2026-01-03', 't', x'00', 'sig', 'failed: 503');
             INSERT INTO sends VALUES ('2026-01-04', 't', x'00', 'sig', 'pending');
             INSERT INTO slips SELECT 2, at, source, kind, 'ask-2', room, asker, owes, asked_at,
                                      title, rel, what, 'room', 't' FROM slips WHERE id = 1;
             INSERT INTO slips SELECT 3, at, source, 'unanswered', ask, room, asker, owes,
                                      asked_at, title, rel, what, NULL, NULL
                               FROM slips WHERE id = 1;
             INSERT INTO slips SELECT 4, at, source, kind, 'ask-4', room, asker, owes, asked_at,
                                      title, rel, what, 'room', NULL FROM slips WHERE id = 1;",
        )
        .unwrap();
    run(&f);
    let states = |sql| column(&brain_db(&f), sql);
    assert_eq!(
        states("SELECT state FROM activity_sends ORDER BY day"),
        ["sent", "refused", "failed", "pending"]
    );
    assert_eq!(
        states("SELECT state FROM slips ORDER BY id"),
        ["pending", "posted", "kept", "posting"]
    );
}

#[test]
fn a_busy_legacy_file_folds_nothing() {
    let f = Fixture::new();
    all_old(&f);
    let holder = open(&f.data.path().join("transcripts.db"));
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();

    let err = format!("{:#}", run_at(f.data.path()).unwrap_err());

    assert!(err.contains("transcripts.db"), "{err}");
    // Not even the folder a copy goes in: every lock is taken before the first copy.
    assert!(!archive(&f).exists());
    assert!(!f.data.path().join(files::BRAIN).exists());
}

/// Run only as a child of the crash and full disk tests.
#[test]
#[ignore]
fn fold_child() {
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    run_at(Path::new(&data)).unwrap();
}

fn child(program: &mut Command, f: &Fixture) -> std::process::Output {
    child_of(program, "fold_child", f)
}

fn child_of(program: &mut Command, test: &str, f: &Fixture) -> std::process::Output {
    program
        .args([
            &format!("fold::{test}"),
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BRAIN_TEST_DATA", f.data.path())
        .env("BRAIN_TEST_VAULT", f.vault.path())
        .output()
        .unwrap()
}

/// Runs the fold in a child that `point` stops.
fn cut(f: &Fixture, point: &str) {
    cut_at(f, "fold_child", point);
}

/// Runs `test`, a child of this file, and stops it at `point`.
fn cut_at(f: &Fixture, test: &str, point: &str) {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.env("BRAIN_TEST_ABORT_AT", point);
    let out = child_of(&mut program, test, f);
    assert!(
        !out.status.success(),
        "the child was meant to abort at {point}"
    );
    assert_ne!(out.status.code(), Some(101), "the child failed: {out:?}");
}

#[test]
fn a_cut_fold_is_done_again() {
    for point in ["fold-before-commit", "fold-before-seal", "fold-committed"] {
        let f = Fixture::new();
        all_old(&f);
        let before = legacy_bytes(&f);
        cut(&f, point);
        assert_eq!(legacy_bytes(&f), before, "{point}");
        assert!(
            names(f.data.path()).contains(&"store.db.upgrading".to_string()),
            "{point}: not cut while folding"
        );
        let there = f.data.path().join(files::BRAIN).exists();
        assert_eq!(there, point == "fold-committed", "{point}");
        if there {
            assert_eq!(folded(&f), ALL_FOLDED, "{point}");
        }

        drop(run(&f));

        assert_eq!(folded(&f), ALL_FOLDED, "{point}");
        let brain = brain_db(&f);
        assert_eq!(column(&brain, "SELECT name FROM clients"), ["Client One"]);
        assert_eq!(column(&brain, "SELECT query FROM gaps"), ["why"]);
        assert_eq!(
            column(&brain, "SELECT id FROM notes ORDER BY id"),
            ["n1", "n2"]
        );
        assert!(
            !names(f.data.path())
                .iter()
                .any(|n| n.contains(".upgrading")),
            "{point}"
        );
        assert_eq!(names(&archive(&f)).len(), 8, "{point}");
    }
}

/// A full disk as a file size limit: a write past it fails.
#[cfg(unix)]
#[test]
fn a_full_disk_leaves_only_the_old_files() {
    let pad = |f: &Fixture, file: &str, bytes: usize| {
        open(&f.data.path().join(file))
            .execute_batch(&format!(
                "INSERT INTO meta VALUES ('pad', hex(zeroblob({})))",
                bytes / 2
            ))
            .unwrap();
    };
    // The last copy is past the limit, after three were written; then every file and copy is
    // under it and only brain.db, which holds them all, is past it.
    let cases: [&[(&str, usize)]; 2] = [
        &[("activity.db", 4_000_000)],
        &[
            ("store.db", 700_000),
            ("hours.db", 700_000),
            ("transcripts.db", 700_000),
            ("activity.db", 700_000),
        ],
    ];
    for pads in cases {
        let f = Fixture::new();
        all_old(&f);
        for (file, bytes) in pads {
            pad(&f, file, *bytes);
        }
        let before = legacy_bytes(&f);

        let mut limited = Command::new("sh");
        limited
            .args(["-c", "trap '' XFSZ; ulimit -f 2048; exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap());
        let out = child(&mut limited, &f);

        assert_eq!(out.status.code(), Some(101), "{pads:?}: {out:?}");
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("disk is full") || said.contains("disk I/O error"),
            "{said}"
        );
        assert_eq!(legacy_bytes(&f), before, "{pads:?}");
        assert_eq!(names(&archive(&f)), Vec::<String>::new(), "{pads:?}");
        assert_eq!(
            names(f.data.path()),
            [
                "activity.db",
                "hours.db",
                files::LEGACY_ARCHIVE,
                "store.db",
                "transcripts.db"
            ],
            "{pads:?}"
        );
    }
}

#[test]
fn a_corrupt_optional_file_is_set_aside() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "hours.db", 1));
    let garbage = "not a database ".repeat(400).into_bytes();
    fs::write(f.data.path().join("activity.db"), &garbage).unwrap();

    let held = run(&f);

    let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(read, ["store.db", "hours.db"]);
    let aside = copies::set_aside(f.data.path(), "activity.db");
    assert_eq!(aside.len(), 1);
    assert_eq!(fs::read(f.data.path().join(&aside[0])).unwrap(), garbage);
    assert!(!f.data.path().join("activity.db").exists());
    assert_eq!(
        column(&brain_db(&f), "SELECT name FROM clients"),
        ["Client One"]
    );
    drop(held);
    crate::make(f.data.path());
    let said = Index::open(f.data.path())
        .unwrap()
        .notices(store::Door::Status)
        .unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].1.contains("activity.db"), "{said:?}");
}

/// The integrity check only reads, so a corrupt file that cannot be written is still set aside.
#[cfg(unix)]
#[test]
fn a_corrupt_file_that_cannot_be_written_is_set_aside() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let activity = f.data.path().join("activity.db");
    fs::write(&activity, "not a database ".repeat(400)).unwrap();
    fs::set_permissions(&activity, fs::Permissions::from_mode(0o400)).unwrap();
    if fs::OpenOptions::new().write(true).open(&activity).is_ok() {
        eprintln!("this user writes a file of mode 400, so it cannot stand for one held");
        return;
    }

    drop(run(&f));

    assert_eq!(copies::set_aside(f.data.path(), "activity.db").len(), 1);
}

#[test]
fn a_corrupt_file_with_daily_copies_is_left_to_be_restored() {
    for copied in [false, true] {
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        let garbage = "not a database ".repeat(400).into_bytes();
        fs::write(f.data.path().join("hours.db"), &garbage).unwrap();
        let copies_dir = f.data.path().join(files::HOURS_COPIES);
        fs::create_dir(&copies_dir).unwrap();
        if copied {
            fs::write(copies_dir.join("1.2026-01-01.db"), b"a copy").unwrap();
        }

        let held = run_at(f.data.path());

        if copied {
            let err = format!("{:#}", held.unwrap_err());
            assert!(err.contains("hours.db"), "{err}");
            assert_eq!(fs::read(f.data.path().join("hours.db")).unwrap(), garbage);
            assert!(!f.data.path().join(files::BRAIN).exists());
        } else {
            drop(held.unwrap());
            assert_eq!(copies::set_aside(f.data.path(), "hours.db").len(), 1);
        }
    }
}

/// A notice that cannot be written keeps the file it is about for a later start.
#[cfg(unix)]
#[test]
fn a_read_only_brain_db_keeps_an_unreadable_verdicts_file_in_place() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let held = run(&f);
    let verdicts = f.data.path().join("verdicts.db");
    let garbage = "not a database ".repeat(400).into_bytes();
    fs::write(&verdicts, &garbage).unwrap();
    let brain = f.data.path().join(files::BRAIN);
    fs::set_permissions(&brain, fs::Permissions::from_mode(0o400)).unwrap();
    if fs::OpenOptions::new().write(true).open(&brain).is_ok() {
        eprintln!("this user writes a file of mode 400, so it cannot stand for one held");
        return;
    }

    let err = format!(
        "{:#}",
        fold::retire(f.data.path(), held, now()).unwrap_err()
    );

    assert!(err.contains("cannot be opened for writing"), "{err}");
    assert!(err.contains(&brain.display().to_string()), "{err}");
    assert!(err.contains("verdicts.db cannot be read"), "{err}");
    assert_eq!(fs::read(&verdicts).unwrap(), garbage);
    assert!(copies::set_aside(f.data.path(), "verdicts.db").is_empty());
}

/// A `brain.db` that cannot be written fails the fold, and the error says which file.
#[cfg(unix)]
#[test]
fn a_fold_into_a_read_only_brain_db_names_it() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(run(&f));
    drop(old(&f, "activity.db", 2));
    let brain = f.data.path().join(files::BRAIN);
    let mode = |m| fs::set_permissions(&brain, fs::Permissions::from_mode(m)).unwrap();
    mode(0o400);
    if fs::OpenOptions::new().write(true).open(&brain).is_ok() {
        eprintln!("this user writes a file of mode 400, so it cannot stand for one held");
        return;
    }
    mode(0o600);

    // Read only once the fold has made it owner-only, which it has by its first legacy open.
    let folded = crate::migrations::at_gate(
        "BRAIN_TEST_OPEN_EXISTING_GATE",
        || run_at(f.data.path()).map(drop),
        || mode(0o400),
    );
    let err = format!("{:#}", folded.unwrap_err());

    assert!(err.contains("cannot be opened for writing"), "{err}");
    assert!(
        err.contains(&format!("opening {}", brain.display())),
        "{err}"
    );
}

/// A link at `brain.db` is not an absent one: the notice has nowhere to go, so the file stays.
#[cfg(unix)]
#[test]
fn a_linked_brain_db_keeps_an_unreadable_verdicts_file_in_place() {
    let f = Fixture::new();
    let verdicts = f.data.path().join("verdicts.db");
    let garbage = "not a database ".repeat(400).into_bytes();
    fs::write(&verdicts, &garbage).unwrap();
    let brain = f.data.path().join(files::BRAIN);
    std::os::unix::fs::symlink(f.data.path().join("gone"), &brain).unwrap();

    let err = format!(
        "{:#}",
        fold::retire(f.data.path(), Held::default(), now()).unwrap_err()
    );

    assert!(
        err.contains(&format!("{} is a link", brain.display())),
        "{err}"
    );
    assert_eq!(fs::read(&verdicts).unwrap(), garbage);
    assert!(copies::set_aside(f.data.path(), "verdicts.db").is_empty());
}

/// What an older release wrote may hold a no that cannot be read, so sharing stops.
#[test]
fn a_file_unreadable_after_the_upgrade_stops_sharing() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join(files::BRAIN),
        "INSERT INTO vaults VALUES ('v1', '/vault', NULL, '0-inbox', 'work', 1)",
    );
    write_made(&f);
    fs::write(
        f.data.path().join("activity.db"),
        "not a database ".repeat(400),
    )
    .unwrap();

    drop(run(&f));

    let shared: Option<String> = brain_db(&f)
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared, None);
}

#[test]
fn a_06_folder_keeps_its_store_and_activity() {
    let f = Fixture::new();
    crate::upgrade::old_brain(&f, &[("a.md", "alpha\n"), ("b.md", "beta\n")]);
    drop(old(&f, "activity.db", 2));
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();
    let notes = dump(&brain_db(&f), "SELECT * FROM notes");
    assert_eq!(notes.len(), 2);

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT query FROM gaps"), ["why"]);
    assert_eq!(
        column(&brain, "SELECT kind FROM activity_counts"),
        ["search"]
    );
    assert_eq!(dump(&brain, "SELECT * FROM notes"), notes);
    assert_eq!(folded(&f), ALL_FOLDED);
    // What brain.db held before the fold.
    let kept: Vec<String> = names(f.data.path())
        .into_iter()
        .filter(|n| n.starts_with("brain.db.v"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let copy = open(&f.data.path().join(&kept[0]));
    assert_eq!(dump(&copy, "SELECT * FROM notes"), notes);
    assert_eq!(dump(&copy, "SELECT * FROM gaps"), Vec::<String>::new());
}

/// A folder from before the store has its `brain.db` made from the index, then its other records
/// folded in: a run cut between the two leaves the rest to the next, which drops none of it.
#[test]
fn a_06_folder_cut_once_its_store_is_made_is_finished_by_the_next_run() {
    let f = Fixture::new();
    crate::upgrade::old_brain(&f, &[("a.md", "alpha\n"), ("b.md", "beta\n")]);
    drop(old(&f, "activity.db", 2));
    crate::upgrade::cut(&f, "store-renamed");
    let there = |name: &str| f.data.path().join(name).exists();
    assert!(there(files::BRAIN) && there(files::OLD_INDEX));
    assert!(!there(files::BRAIN_MADE), "a door may write before the end");
    let notes = dump(&brain_db(&f), "SELECT id, path FROM notes");
    assert_eq!(notes.len(), 2);
    assert!(column(&brain_db(&f), "SELECT query FROM gaps").is_empty());

    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT query FROM gaps"), ["why"]);
    assert_eq!(dump(&brain, "SELECT id, path FROM notes"), notes);
    assert_eq!(folded(&f), ALL_FOLDED);
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 2);
    assert!(is_stub(&f.data.path().join("activity.db")));
    assert!(there(files::BRAIN_MADE) && !there(files::OLD_INDEX));
}

#[test]
fn a_later_copy_never_overwrites_an_earlier_one() {
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    fs::create_dir(archive(&f)).unwrap();
    fs::write(archive(&f).join("activity.db.9"), b"an earlier copy").unwrap();

    drop(run(&f));
    let tenth = fs::read(archive(&f).join("activity.db.10")).unwrap();
    open(&f.data.path().join("activity.db"))
        .execute("UPDATE gaps SET query = 'since'", [])
        .unwrap();
    drop(run(&f));

    assert_eq!(
        names(&archive(&f)),
        ["activity.db.10", "activity.db.11", "activity.db.9"]
    );
    assert_eq!(
        fs::read(archive(&f).join("activity.db.9")).unwrap(),
        b"an earlier copy"
    );
    assert_eq!(fs::read(archive(&f).join("activity.db.10")).unwrap(), tenth);
    assert_eq!(column(&brain_db(&f), "SELECT query FROM gaps"), ["since"]);
}

#[test]
fn the_newest_copy_is_the_one_that_was_folded() {
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    cut(&f, "fold-before-commit");
    open(&f.data.path().join("activity.db"))
        .execute("UPDATE gaps SET query = 'later'", [])
        .unwrap();
    cut(&f, "fold-before-commit");

    drop(run(&f));

    assert_eq!(column(&brain_db(&f), "SELECT query FROM gaps"), ["later"]);
    let copy = |n: u64| {
        column(
            &open(&archive(&f).join(format!("activity.db.{n}"))),
            "SELECT query FROM gaps",
        )
    };
    assert_eq!(
        (copy(1), copy(2), copy(3)),
        (
            vec!["why".to_string()],
            vec!["later".to_string()],
            vec!["later".to_string()]
        )
    );
}

#[test]
fn a_file_an_old_release_makes_for_an_absent_name_is_not_folded() {
    // A fresh install.
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();
    assert_eq!(folded(&f), ALL_FOLDED);
    brain_db(&f)
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    drop(old(&f, "hours.db", 1));

    let held = run(&f);

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT name FROM clients"), [""; 0]);
    let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(read, ["hours.db"]);
    assert!(held.read[0].lock.is_some());
    assert_eq!(names(&archive(&f)), ["hours.db.1"]);
    let shared: Option<String> = brain
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared, None);

    // An upgraded one.
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(run(&f));
    write_made(&f);
    drop(old(&f, "activity.db", 5));

    drop(run(&f));

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT kind FROM activity_counts"), [""; 0]);
    assert_eq!(column(&brain, "SELECT id FROM vaults"), ["v1"]);
    assert_eq!(folded(&f), ALL_FOLDED);
}

/// A name that cannot be read may hold records, so no `brain.db` is made beside it.
#[test]
fn a_fresh_record_is_not_made_beside_an_unreadable_file() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    fs::write(
        f.data.path().join("activity.db"),
        "not a database ".repeat(400),
    )
    .unwrap();
    let err = upgrade::ready(f.data.path(), &f.vault(), now()).unwrap_err();
    assert!(err.downcast_ref::<look::Refused>().is_some(), "{err:#}");
    assert!(!f.data.path().join(files::BRAIN).exists());
}

#[test]
fn a_main_build_folder_folds_its_hours_and_sessions() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join(files::BRAIN),
        "INSERT INTO meta VALUES ('legacy_folded', '1');
         INSERT INTO vaults VALUES ('v1', '/vault', NULL, '0-inbox', 'work', 1);
         INSERT INTO session_skips VALUES ('/main/skip');
         INSERT INTO session_meta VALUES ('switch', 'off');
         INSERT INTO settings VALUES ('hours', 'off');
         INSERT INTO activity_counts VALUES ('2026-02-01', 'main', '', 1);",
    );
    write_made(&f);
    drop(old(&f, "hours.db", 1));
    drop(old(&f, "transcripts.db", 2));

    drop(run(&f));

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT name FROM clients"), ["Client One"]);
    assert_eq!(
        column(&brain, "SELECT folder FROM session_skips ORDER BY folder"),
        ["/main/skip", "/work/shed"]
    );
    assert_eq!(
        column(&brain, "SELECT value FROM session_tombstones"),
        ["r1"]
    );
    assert_eq!(
        column(
            &brain,
            "SELECT value FROM session_meta WHERE key = 'switch'"
        ),
        ["off"]
    );
    assert_eq!(
        column(&brain, "SELECT value FROM settings WHERE key = 'hours'"),
        ["off"]
    );
    // A namespace with no file to read is left as it is.
    assert_eq!(column(&brain, "SELECT kind FROM activity_counts"), ["main"]);
    assert_eq!(column(&brain, "SELECT id FROM vaults"), ["v1"]);
    assert_eq!(folded(&f), ALL_FOLDED);
    assert_eq!(
        column(&brain, "SELECT key FROM meta WHERE key LIKE 'notice.%'"),
        [""; 0]
    );
}

/// The tables of `brain.db` that hold fences, and their copies beside the words, in one order.
const IN_BRAIN: [&str; 7] = [
    "session_meta",
    "session_tombstones",
    "session_skips",
    "session_buried",
    "people",
    "person_names",
    "person_facts",
];
const IN_MIRROR: [&str; 7] = [
    "fence_meta",
    "fence_session_tombstones",
    "fence_session_skips",
    "fence_session_buried",
    "fence_declined_people",
    "fence_declined_person_names",
    "fence_declined_person_facts",
];

/// A fence of every kind, written into the tables named in the order of `IN_BRAIN`.
fn fence_rows(of: [&str; 7]) -> String {
    let [meta, tombstones, skips, buried, people, names, facts] = of;
    format!(
        "INSERT INTO {meta} VALUES ('switch', 'off');
         INSERT INTO {tombstones} VALUES ('session', 's-other', '', '', 1);
         INSERT INTO {skips} VALUES ('/other');
         INSERT INTO {buried} VALUES ('other.jsonl', 1, 2);
         INSERT INTO {people}
             VALUES ('o', 'Person Other', 'person', 'user', '2026-01-01T00:00:00Z');
         INSERT INTO {names} VALUES ('o:n', 'o', 'Person Other', 'person other', 'user');
         INSERT INTO {facts} VALUES
             ('o:f', 'o', 'record', 'told', 'declined', '2026-01-01T00:00:00Z', '');"
    )
}

/// A `cache.db` whose copy of the fences holds `sql`.
fn mirror_of(f: &Fixture, sql: &str) {
    let cache = f.data.path().join(files::CACHE);
    drop(
        db::open(
            &cache,
            sessions::CACHE_SESSIONS_MIGRATIONS,
            db::Durability::Full,
        )
        .unwrap(),
    );
    open(&cache).execute_batch(sql).unwrap();
}

const MARKED: &str = "INSERT INTO fence_meta VALUES ('fence_mirror_complete', '1');";

/// Each fence `fence_rows` writes to a table of its own, as `brain.db` has it.
const FENCED: [(&str, &str, &str); 6] = [
    ("session_skips", "folder", "/other"),
    ("session_tombstones", "value", "s-other"),
    ("session_buried", "file", "other.jsonl"),
    ("people", "id", "o"),
    ("person_names", "id", "o:n"),
    ("person_facts", "id", "o:f"),
];

fn holds(c: &Connection, (table, column_of, id): (&str, &str, &str)) -> bool {
    let sql = format!("SELECT {column_of} FROM {table} WHERE {column_of} = '{id}'");
    !column(c, &sql).is_empty()
}

fn switch(c: &Connection) -> Vec<String> {
    column(c, "SELECT value FROM session_meta WHERE key = 'switch'")
}

pub(crate) fn paused(c: &Connection) -> bool {
    !column(c, "SELECT value FROM session_meta WHERE key = 'paused'").is_empty()
}

fn shared(c: &Connection) -> Option<String> {
    c.query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap()
}

/// Overwrites the first page of `table` in the database at `path`, so SQLite reads the rest of
/// the file and not it.
pub(crate) fn break_table(path: &Path, table: &str) {
    let c = open(path);
    let (page, size): (usize, usize) = c
        .query_row(
            "SELECT rootpage, (SELECT page_size FROM pragma_page_size) FROM sqlite_master
             WHERE name = ?1",
            [table],
            |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
        )
        .unwrap();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    drop(c);
    let mut bytes = fs::read(path).unwrap();
    bytes[(page - 1) * size..page * size].fill(0xab);
    fs::write(path, bytes).unwrap();
}

/// Gives the database at `path` a table no fold reads and then breaks it.
pub(crate) fn break_a_page(path: &Path) {
    open(path)
        .execute_batch("CREATE TABLE bulk(x); INSERT INTO bulk VALUES (zeroblob(20000));")
        .unwrap();
    break_table(path, "bulk");
}

/// When the lost `brain.db`'s copies were made: in January 2026.
const COPIED: i64 = 1_768_478_400;

#[test]
fn a_lost_brain_db_is_folded_from_the_newest_copies_as_a_restore() {
    let set_aside = fence_rows(IN_BRAIN) + "INSERT INTO settings VALUES ('hours', 'off');";
    for case in [
        "nothing",
        "mirror",
        "unmarked mirror",
        "broken mirror",
        "set aside",
        "unreadable set aside",
        "set aside without sessions",
    ] {
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        drop(old(&f, "activity.db", 5));
        drop(old(&f, "transcripts.db", 2));
        drop(run(&f));
        open(&f.data.path().join("activity.db"))
            .execute("UPDATE gaps SET query = 'later'", [])
            .unwrap();
        drop(run(&f));
        // The first copies are the oldest; the ones folded came ten days on.
        for name in names(&archive(&f)) {
            let later = if name.ends_with(".1") { 0 } else { 10 };
            fs::File::options()
                .write(true)
                .open(archive(&f).join(name))
                .unwrap()
                .set_modified(
                    std::time::UNIX_EPOCH + Duration::from_secs(COPIED as u64 + later * 86_400),
                )
                .unwrap();
        }
        for file in ["store.db", "activity.db", "transcripts.db"] {
            stub(&f.data.path().join(file));
        }
        remove_db(&f.data.path().join(files::BRAIN));
        write_made(&f);
        let cache = f.data.path().join(files::CACHE);
        let aside = f.data.path().join("brain.db.unreadable-1700000000");
        match case {
            "mirror" | "unmarked mirror" | "broken mirror" => {
                mirror_of(&f, &fence_rows(IN_MIRROR));
                if case != "unmarked mirror" {
                    open(&cache).execute_batch(MARKED).unwrap();
                }
                if case == "broken mirror" {
                    break_index(&cache);
                }
            }
            "set aside" => in_brain(&aside, &set_aside),
            "unreadable set aside" => {
                fs::write(&aside, "not a database ".repeat(400)).unwrap();
            }
            "set aside without sessions" => {
                drop(db::open(&aside, store::MIGRATIONS, db::Durability::Full).unwrap());
            }
            _ => {}
        }

        let (held, today) = run_on(f.data.path(), &SystemClock);

        assert!(held.read.iter().all(|r| r.lock.is_none()), "{case}");
        assert_eq!(held.read.len(), 3, "{case}");
        let brain = brain_db(&f);
        assert_eq!(
            column(&brain, "SELECT query FROM gaps"),
            ["later"],
            "{case}"
        );
        let shared: Option<String> = brain
            .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
            .unwrap();
        assert_eq!(shared, None, "{case}");
        let day = |at: jiff::Timestamp| at.to_zoned(jiff::tz::TimeZone::system()).date();
        let copied = day(jiff::Timestamp::from_second(COPIED).unwrap());
        assert_eq!(
            column(&brain, "SELECT value FROM meta WHERE key = 'restored.gap'"),
            [format!("{copied} {today}")],
            "{case}"
        );
        let paused = column(
            &brain,
            "SELECT value FROM session_meta WHERE key = 'paused'",
        );
        let whole = matches!(case, "mirror" | "set aside");
        assert_eq!(paused.is_empty(), whole, "{case}: {paused:?}");
        let told = column(
            &brain,
            "SELECT key FROM meta WHERE key = 'notice.fence_loss'",
        );
        assert_eq!(told.is_empty(), whole, "{case}: {told:?}");
        let there = matches!(
            case,
            "mirror" | "unmarked mirror" | "broken mirror" | "set aside"
        );
        for fence in FENCED {
            assert_eq!(holds(&brain, fence), there, "{case}: {}", fence.0);
        }
        assert_eq!(switch(&brain), [if there { "off" } else { "on" }], "{case}");
        assert_eq!(
            column(&brain, "SELECT value FROM settings WHERE key = 'hours'"),
            if case == "set aside" {
                &["off"][..]
            } else {
                &[]
            },
            "{case}"
        );
    }
}

#[test]
fn the_day_a_run_wrote_holds_across_midnight() {
    let f = Fixture::new();
    let garbage = "not a database ".repeat(400);
    fs::write(f.data.path().join("activity.db"), garbage).unwrap();
    fs::write(f.data.path().join("brain.db.unreadable-1"), "gone").unwrap();

    let (_, day) = run_on(f.data.path(), &Midnight::default());

    assert_eq!(
        column(
            &brain_db(&f),
            "SELECT value FROM meta WHERE key = 'restored.gap'"
        ),
        [format!("{day} {day}")]
    );
}

#[test]
fn a_restore_with_no_copy_to_date_it_opens_the_gap_today() {
    let f = Fixture::new();
    let garbage = "not a database ".repeat(400);
    fs::write(f.data.path().join("activity.db"), garbage).unwrap();
    fs::write(f.data.path().join("brain.db.unreadable-1"), "gone").unwrap();

    let (_, today) = run_on(f.data.path(), &SystemClock);

    assert_eq!(
        column(
            &brain_db(&f),
            "SELECT value FROM meta WHERE key = 'restored.gap'"
        ),
        [format!("{today} {today}")]
    );
}

#[test]
fn a_copy_that_does_not_read_whole_stops_the_fold() {
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    drop(run(&f));
    stub(&f.data.path().join("activity.db"));
    remove_db(&f.data.path().join(files::BRAIN));
    break_index(&archive(&f).join("activity.db.1"));

    let err = format!("{:#}", run_at(f.data.path()).unwrap_err());

    assert!(err.contains("does not read whole"), "{err}");
    assert!(!f.data.path().join(files::BRAIN).exists());
    assert_eq!(names(&archive(&f)), ["activity.db.1"]);
}

#[test]
fn a_stale_log_beside_an_upgrading_file_is_not_read() {
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    let other = Fixture::new();
    let kept = old(&other, "activity.db", 5);
    kept.execute("UPDATE gaps SET query = 'stale'", []).unwrap();
    fs::copy(
        other.data.path().join("activity.db-wal"),
        f.data.path().join("activity.db.upgrading-wal"),
    )
    .unwrap();

    drop(run(&f));

    assert_eq!(column(&brain_db(&f), "SELECT query FROM gaps"), ["why"]);
}

#[test]
fn what_a_cut_fold_left_is_removed() {
    let f = Fixture::new();
    fs::create_dir(archive(&f)).unwrap();
    let left = [
        f.data.path().join("hours.db.upgrading"),
        f.data.path().join("hours.db.upgrading.tmp.999"),
        archive(&f).join("store.db.3.tmp.999"),
    ];
    for path in &left {
        fs::write(path, b"words of a session").unwrap();
    }
    fs::write(archive(&f).join("store.db.2"), b"a whole copy").unwrap();

    let held = run(&f);

    assert!(held.read.is_empty());
    assert!(left.iter().all(|p| !p.exists()));
    assert_eq!(names(&archive(&f)), ["store.db.2"]);
}

#[test]
fn an_empty_file_is_not_folded() {
    let f = Fixture::new();
    fs::write(f.data.path().join("activity.db"), b"").unwrap();
    open(&f.data.path().join("transcripts.db"))
        .execute_batch("PRAGMA user_version = 1")
        .unwrap();
    stub(&f.data.path().join("hours.db"));

    assert!(run(&f).read.is_empty());
    assert!(!f.data.path().join(files::BRAIN).exists());

    // Nor is a brain.db cut to nothing anything to fold into but a new one.
    fs::write(f.data.path().join(files::BRAIN), b"").unwrap();
    drop(old(&f, "store.db", 3));
    let held = run(&f);

    let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(read, ["store.db"]);
    assert_eq!(names(&archive(&f)), ["store.db.1"]);
    assert_eq!(fs::read(f.data.path().join("activity.db")).unwrap(), b"");
}

/// A database no release wrote its count of steps in is not an earlier release's record.
#[test]
fn a_file_with_no_schema_version_is_not_folded() {
    for sql in [
        "CREATE TABLE other(x)",
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    ] {
        let f = Fixture::new();
        open(&f.data.path().join("activity.db"))
            .execute_batch(sql)
            .unwrap();
        in_brain(
            &f.data.path().join(files::BRAIN),
            "INSERT INTO activity_counts VALUES ('2026-02-01', 'kept', '', 1)",
        );

        let held = run(&f);

        assert!(held.read.is_empty(), "{sql}");
        assert_eq!(
            column(&brain_db(&f), "SELECT kind FROM activity_counts"),
            ["kept"],
            "{sql}"
        );
    }
}

#[test]
fn a_stub_is_not_read_again_while_brain_db_says_it_is_folded() {
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    drop(run(&f));
    stub(&f.data.path().join("activity.db"));
    brain_db(&f)
        .execute("UPDATE gaps SET query = 'asked since'", [])
        .unwrap();

    let held = run(&f);

    assert!(held.read.is_empty());
    assert_eq!(
        column(&brain_db(&f), "SELECT query FROM gaps"),
        ["asked since"]
    );
}

/// The way back and forward again: `brain.db` set aside by hand, `brain.made` gone.
#[test]
fn coming_forward_again_takes_the_fences_of_the_brain_db_set_aside() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join("brain.db.unreadable-1700000000"),
        "INSERT INTO session_skips VALUES ('/new')",
    );
    drop(old(&f, "store.db", 3));
    drop(old(&f, "transcripts.db", 2));

    drop(run(&f));

    let brain = brain_db(&f);
    assert_eq!(
        column(&brain, "SELECT folder FROM session_skips ORDER BY folder"),
        ["/new", "/work/shed"]
    );
    let shared: Option<String> = brain
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared, None);
    assert_eq!(
        column(&brain, "SELECT key FROM meta WHERE key = 'restored.gap'"),
        ["restored.gap"]
    );
}

/// Once the rows are committed the copies are what was folded, whatever fails after.
#[cfg(unix)]
#[test]
fn a_failure_after_the_commit_keeps_the_copies() {
    let f = Fixture::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let garbage = elsewhere.path().join("garbage");
    fs::write(&garbage, "not a database ".repeat(400)).unwrap();
    drop(old(&f, "store.db", 3));
    // A link is never renamed, so setting it aside fails.
    std::os::unix::fs::symlink(&garbage, f.data.path().join("activity.db")).unwrap();

    run_at(f.data.path()).unwrap_err();

    assert_eq!(folded(&f), ALL_FOLDED);
    assert_eq!(names(&archive(&f)), ["store.db.1"]);
}

/// A fold's copy of `brain.db` is this run's, so no later open in the run takes it away, though
/// it may be the first thing the process does with a database.
#[test]
fn the_copy_of_brain_db_outlives_the_run_that_made_it() {
    let f = Fixture::new();
    in_brain(&f.data.path().join(files::BRAIN), "SELECT 1");
    fs::write(
        f.data.path().join("activity.db"),
        "not a database ".repeat(400),
    )
    .unwrap();

    let out = child(&mut Command::new(std::env::current_exe().unwrap()), &f);

    assert!(out.status.success(), "{out:?}");
    assert!(
        names(f.data.path())
            .iter()
            .any(|n| n.starts_with("brain.db.v")),
        "{:?}",
        names(f.data.path())
    );
}

#[test]
fn an_archive_that_cannot_be_read_is_an_error() {
    let f = Fixture::new();
    fs::write(archive(&f), b"a file where the folder goes").unwrap();
    run_at(f.data.path()).unwrap_err();
}

#[test]
fn fences_from_both_sides_survive_a_round_trip() {
    let declined = |id: &str, name: &str, state: &str| {
        format!(
            "INSERT INTO people VALUES ('{id}', '{name}', 'person', 'user', '2026-01-01T00:00:00Z');
             INSERT INTO person_names VALUES ('{id}:n', '{id}', '{name}', '{name}', 'user');
             INSERT INTO person_facts VALUES
                 ('{id}:f', '{id}', 'record', 'told', '{state}', '2026-01-01T00:00:00Z', '');"
        )
    };
    // Gone back and forward again with the upgrade done, or cut before it was; and whichever
    // side had said no, the no stands.
    for (done, new_says_off) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("done {done}, new side off {new_says_off}");
        let (new, was) = if new_says_off {
            ("off", "on")
        } else {
            ("on", "off")
        };
        let f = Fixture::new();
        all_old(&f);
        drop(run(&f));
        if done {
            write_made(&f);
        }
        brain_db(&f)
            .execute_batch(&format!(
                "UPDATE session_meta SET value = '{new}' WHERE key = 'switch';
                 UPDATE settings SET value = '{new}' WHERE key = 'hours';
                 INSERT INTO session_skips VALUES ('/new');
                 INSERT INTO session_tombstones(kind, value, made) VALUES ('session', 's-new', 1);
                 INSERT INTO session_buried VALUES ('new.jsonl', 1, 2);
                 INSERT INTO meta VALUES ('own.key', 'kept');
                 {}",
                declined("new", "person new", "declined")
            ))
            .unwrap();
        open(&f.data.path().join("transcripts.db"))
            .execute_batch(&format!(
                "UPDATE meta SET value = '{was}' WHERE key = 'switch';
                 INSERT INTO meta VALUES ('paused', '1');
                 INSERT INTO skips VALUES ('/old');
                 INSERT INTO tombstones(kind, value, made) VALUES ('session', 's-old', 1);
                 INSERT INTO buried VALUES ('old.jsonl', 1, 2);"
            ))
            .unwrap();
        open(&f.data.path().join("hours.db"))
            .execute_batch(&format!(
                "UPDATE settings SET value = '{was}' WHERE key = 'hours';
                 INSERT INTO clients VALUES ('c2', 'Client Two', 1);"
            ))
            .unwrap();
        open(&f.data.path().join("store.db"))
            .execute_batch(&format!(
                "{}{}",
                declined("old", "person old", "declined"),
                declined("yes", "person yes", "granted")
            ))
            .unwrap();
        let cache = f.data.path().join(files::CACHE);
        drop(
            db::open(
                &cache,
                sessions::CACHE_SESSIONS_MIGRATIONS,
                db::Durability::Full,
            )
            .unwrap(),
        );
        open(&cache)
            .execute_batch("INSERT INTO fence_meta VALUES ('fence_mirror_complete', '1')")
            .unwrap();

        drop(run(&f));

        let brain = brain_db(&f);
        let value = |sql: &str| column(&brain, sql);
        assert_eq!(
            value("SELECT value FROM session_meta WHERE key = 'switch'"),
            ["off"],
            "{case}"
        );
        assert_eq!(
            value("SELECT value FROM settings WHERE key = 'hours'"),
            ["off"],
            "{case}"
        );
        assert_eq!(
            value("SELECT value FROM session_meta WHERE key = 'paused'"),
            ["1"],
            "{case}"
        );
        assert_eq!(
            value("SELECT folder FROM session_skips WHERE folder != '/work/shed' ORDER BY 1"),
            ["/new", "/old"],
            "{case}"
        );
        assert_eq!(
            value("SELECT value FROM session_tombstones WHERE kind = 'session' ORDER BY 1"),
            ["s-new", "s-old"],
            "{case}"
        );
        assert_eq!(
            value("SELECT file FROM session_buried WHERE file != 'a.jsonl' ORDER BY 1"),
            ["new.jsonl", "old.jsonl"],
            "{case}"
        );
        for table in ["people", "person_names", "person_facts"] {
            let ids = value(&format!("SELECT id FROM {table} ORDER BY id"));
            let of = |who: &str| ids.iter().any(|id| id.starts_with(who));
            assert!(of("new") && of("old"), "{case}: {table} {ids:?}");
            // A yes is no fence, so only a file that is folded brings it.
            assert_eq!(of("yes"), !done, "{case}: {table} {ids:?}");
        }
        // A file met after the upgrade finished gives only its fences.
        assert_eq!(
            value("SELECT id FROM clients ORDER BY id").len(),
            if done { 1 } else { 2 },
            "{case}"
        );
        assert_eq!(
            value("SELECT value FROM meta WHERE key = 'own.key'"),
            ["kept"],
            "{case}"
        );
        // The mirror lacks what was just added, so it no longer counts as whole.
        assert_eq!(
            column(&open(&cache), "SELECT value FROM fence_meta"),
            [""; 0],
            "{case}"
        );
    }
}

/// A `brain.db` lost after the upgrade, its files stubbed, whose fences only a mirror marked
/// whole holds.
fn lost() -> Fixture {
    let f = Fixture::new();
    let left = ["store.db", "activity.db", "transcripts.db"];
    drop(old(&f, "store.db", 3));
    drop(old(&f, "activity.db", 5));
    drop(old(&f, "transcripts.db", 2));
    drop(run(&f));
    for file in left {
        stub(&f.data.path().join(file));
    }
    remove_db(&f.data.path().join(files::BRAIN));
    write_made(&f);
    mirror_of(&f, &(fence_rows(IN_MIRROR) + MARKED));
    f
}

#[test]
fn a_fold_with_a_cache_leaves_the_note_that_the_copy_is_owed() {
    let f = lost();

    drop(run(&f));

    assert!(f.data.path().join(files::MIRROR_OWED).exists());
}

/// The fold holds `brain.db` meanwhile, so it does not wait long on a cache it cannot write.
#[test]
fn a_fold_does_not_wait_out_a_locked_cache() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    mirror_of(&f, MARKED);
    let writer = open(&f.data.path().join(files::CACHE));
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    let started = std::time::Instant::now();
    drop(run(&f));

    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "the fold took {took:?}");
}

#[test]
fn a_fold_takes_the_mark_from_a_cache_it_can_write() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    mirror_of(&f, MARKED);

    drop(run(&f));

    let cache = open(&f.data.path().join(files::CACHE));
    assert_eq!(column(&cache, "SELECT value FROM fence_meta"), [""; 0]);
}

#[test]
fn a_fold_takes_the_mark_from_a_cache_behind_this_brain() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    mirror_of(&f, MARKED);
    open(&f.data.path().join(files::CACHE))
        .execute_batch("DELETE FROM schema_migrations WHERE namespace = 'sessions_cache'")
        .unwrap();

    drop(run(&f));

    let cache = open(&f.data.path().join(files::CACHE));
    assert_eq!(column(&cache, "SELECT value FROM fence_meta"), [""; 0]);
}

#[cfg(unix)]
#[test]
fn a_fold_makes_a_read_only_brain_db_owner_writable() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(run(&f));
    drop(old(&f, "activity.db", 2));
    let brain = f.data.path().join(files::BRAIN);
    fs::set_permissions(&brain, fs::Permissions::from_mode(0o400)).unwrap();

    drop(run(&f));

    let mode = fs::metadata(&brain).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// The rows of each fence's copy beside the words, its mark aside.
fn mirror_rows(f: &Fixture) -> Vec<Vec<String>> {
    let cache = open(&f.data.path().join(files::CACHE));
    IN_MIRROR
        .iter()
        .map(|table| {
            let unmarked = match *table {
                "fence_meta" => " WHERE key != 'fence_mirror_complete'",
                _ => "",
            };
            dump(&cache, &format!("SELECT * FROM {table}{unmarked}"))
        })
        .collect()
}

/// A door that found an empty `brain.db` would copy it over the only fences left.
#[test]
fn a_lost_brain_db_never_exists_without_its_rows() {
    for point in ["fold-before-commit", "fold-before-seal"] {
        let f = lost();
        let held = mirror_rows(&f);
        cut(&f, point);

        let door = sessions::Sessions::open(f.data.path(), now(), "probe");

        assert_eq!(mirror_rows(&f), held, "{point}");
        assert!(door.is_err(), "{point}: a door opened");
        assert!(!f.data.path().join(files::BRAIN).exists(), "{point}");
        drop(run(&f));
        let brain = brain_db(&f);
        for fence in FENCED {
            assert!(holds(&brain, fence), "{point}: {}", fence.0);
        }
        assert_eq!(switch(&brain), ["off"], "{point}");
    }
}

/// A kill between SQLite's switch to WAL and the first migration leaves a file with no table.
#[test]
fn a_brain_db_with_no_migrations_is_built_again() {
    for left in ["PRAGMA journal_mode = WAL", "CREATE TABLE stray(x)"] {
        let f = Fixture::new();
        drop(old(&f, "activity.db", 5));
        open(&f.data.path().join(files::BRAIN))
            .execute_batch(left)
            .unwrap();

        run_at(f.data.path()).unwrap_or_else(|e| panic!("{left}: {e:#}"));

        assert_eq!(
            column(&brain_db(&f), "SELECT query FROM gaps"),
            ["why"],
            "{left}"
        );
        assert_eq!(folded(&f), ALL_FOLDED, "{left}");
    }
}

/// The way back walked, then `brain.db` deleted: every file is real, and `brain.db` is lost all
/// the same.
#[test]
fn a_brain_db_gone_after_the_upgrade_is_lost_though_every_file_is_real() {
    for (empty, mirrored) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("empty {empty}, mirrored {mirrored}");
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        drop(old(&f, "transcripts.db", 2));
        open(&f.data.path().join("store.db"))
            .execute("UPDATE vaults SET shared_folder = 'work'", [])
            .unwrap();
        write_made(&f);
        if empty {
            fs::write(f.data.path().join(files::BRAIN), b"").unwrap();
        }
        if mirrored {
            mirror_of(&f, &(fence_rows(IN_MIRROR) + MARKED));
        }

        drop(run(&f));

        let brain = brain_db(&f);
        for fence in FENCED {
            assert_eq!(holds(&brain, fence), mirrored, "{case}: {}", fence.0);
        }
        assert_eq!(
            switch(&brain),
            [if mirrored { "off" } else { "on" }],
            "{case}"
        );
        assert_eq!(paused(&brain), !mirrored, "{case}");
        assert_eq!(shared(&brain), None, "{case}");
        assert_eq!(
            column(&brain, "SELECT key FROM meta WHERE key = 'restored.gap'"),
            ["restored.gap"],
            "{case}"
        );
    }
}

#[test]
fn a_building_file_a_cut_run_left_is_cleared_before_use() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let building = f.data.path().join(files::building(files::BRAIN));
    in_brain(&building, "INSERT INTO session_skips VALUES ('/stale')");

    drop(run(&f));

    let brain = brain_db(&f);
    assert_eq!(column(&brain, "SELECT folder FROM session_skips"), [""; 0]);
    assert!(!building.exists());
}

/// What a cut fold leaves half built holds what `brain.db` would, so a delete reaches it.
#[test]
fn a_scrub_reaches_a_building_file_a_cut_run_left() {
    let note = "0198c000-0000-7000-8000-000000000001";
    for suffix in ["", ".v3"] {
        let f = Fixture::new();
        let building = f.data.path().join(files::building(files::BRAIN) + suffix);
        in_brain(
            &building,
            &format!(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO confirmed_words VALUES ('{note}', 'title', 'body');"
            ),
        );

        scrub::confirmed_words(f.data.path(), &[note.parse().unwrap()]).unwrap();

        assert_eq!(
            column(&open(&building), "SELECT note FROM confirmed_words"),
            [""; 0],
            "{suffix}"
        );
        // Half made and brain's own, so one SQLite cannot read goes.
        fs::write(&building, "not a database ".repeat(400)).unwrap();
        scrub::confirmed_words(f.data.path(), &[note.parse().unwrap()]).unwrap();
        assert!(!building.exists(), "{suffix}");
    }
}

#[test]
fn a_set_aside_brain_db_gives_every_fence_table_that_reads() {
    for missing in ["session_buried", "settings", "people"] {
        let f = Fixture::new();
        let aside = f.data.path().join("brain.db.unreadable-1700000000");
        in_brain(
            &aside,
            &(fence_rows(IN_BRAIN)
                + &format!(
                    "INSERT INTO settings VALUES ('hours', 'off');
                     PRAGMA foreign_keys = OFF;
                     DROP TABLE {missing};"
                )),
        );
        drop(old(&f, "store.db", 3));
        drop(old(&f, "transcripts.db", 2));

        drop(run(&f));

        let brain = brain_db(&f);
        for fence in FENCED {
            // A name or a fact goes in only with its person.
            let gone = fence.0 == missing || missing == "people" && fence.0.starts_with("person_");
            assert_eq!(holds(&brain, fence), !gone, "{missing}: {}", fence.0);
        }
        assert_eq!(switch(&brain), ["off"], "{missing}");
        assert_eq!(
            column(&brain, "SELECT value FROM settings WHERE key = 'hours'"),
            if missing == "settings" {
                &[][..]
            } else {
                &["off"]
            },
            "{missing}"
        );
        assert!(paused(&brain), "{missing}: counted whole");
        // The copy beside the words checks its keys, so one orphan would stop every copy after.
        write_made(&f);
        mirror_of(&f, "");
        sessions::Sessions::open(f.data.path(), now(), "probe")
            .unwrap_or_else(|e| panic!("{missing}: {e:#}"));
        assert_eq!(
            column(
                &open(&f.data.path().join(files::CACHE)),
                "SELECT folder FROM fence_session_skips ORDER BY folder"
            ),
            ["/other", "/work/shed"],
            "{missing}"
        );
    }
}

#[test]
fn a_mirror_gives_every_fence_table_that_reads() {
    for missing in ["fence_session_buried", "fence_declined_people"] {
        let f = lost();
        open(&f.data.path().join(files::CACHE))
            .execute_batch(&format!("PRAGMA foreign_keys = OFF; DROP TABLE {missing};"))
            .unwrap();

        drop(run(&f));

        let brain = brain_db(&f);
        for (fence, copy) in FENCED.iter().zip(&IN_MIRROR[1..]) {
            let gone = *copy == missing
                || missing == "fence_declined_people" && fence.0.starts_with("person_");
            assert_eq!(holds(&brain, *fence), !gone, "{missing}: {}", fence.0);
        }
        assert_eq!(switch(&brain), ["off"], "{missing}");
        assert!(paused(&brain), "{missing}: counted whole");
    }
}

/// `transcripts.db` and `activity.db` never had a copy, so a corrupt one is all there is.
#[test]
fn a_corrupt_file_with_no_copy_gives_its_fences_before_it_is_set_aside() {
    for broken in ["a page", "tombstones", "all of it"] {
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        drop(old(&f, "transcripts.db", 2));
        let path = f.data.path().join("transcripts.db");
        open(&path)
            .execute_batch(
                "UPDATE meta SET value = 'off' WHERE key = 'switch';
                 INSERT INTO meta VALUES ('paused', '1');",
            )
            .unwrap();
        // A file whose pause reads could not show that the fold pauses.
        if broken != "a page" {
            open(&path)
                .execute_batch("DELETE FROM meta WHERE key = 'paused'")
                .unwrap();
        }
        match broken {
            "a page" => break_a_page(&path),
            "tombstones" => break_table(&path, "tombstones"),
            _ => fs::write(&path, "not a database ".repeat(400)).unwrap(),
        }

        drop(run(&f));

        assert_eq!(
            copies::set_aside(f.data.path(), "transcripts.db").len(),
            1,
            "{broken}"
        );
        let brain = brain_db(&f);
        let read = broken != "all of it";
        let got = |sql: &str| column(&brain, sql);
        assert_eq!(
            got("SELECT folder FROM session_skips"),
            if read { &["/work/shed"][..] } else { &[] },
            "{broken}"
        );
        assert_eq!(
            got("SELECT file FROM session_buried"),
            if read { &["a.jsonl"][..] } else { &[] },
            "{broken}"
        );
        assert_eq!(
            got("SELECT value FROM session_tombstones"),
            if broken == "a page" { &["r1"][..] } else { &[] },
            "{broken}"
        );
        assert_eq!(
            switch(&brain),
            if read { &["off"][..] } else { &[] },
            "{broken}"
        );
        assert!(paused(&brain), "{broken}");
    }
}

/// Who said no is in `store.db`: with that unreadable and no copy, nobody is recorded until the
/// person answers, as after a lost `brain.db`.
#[test]
fn a_store_whose_fences_cannot_be_read_records_nobody_until_answered() {
    for broken in ["person_facts", "all of it"] {
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        drop(old(&f, "transcripts.db", 2));
        let path = f.data.path().join("store.db");
        match broken {
            "all of it" => fs::write(&path, "not a database ".repeat(400)).unwrap(),
            table => break_table(&path, table),
        }

        drop(run(&f));

        write_made(&f);
        let store = || Store::open(f.data.path()).unwrap();
        let sam = [Name::new("Sam Example").unwrap()];
        let asked = || may_record(&store(), &sam, Scope::Record);
        assert_eq!(asked(), Verdict::Declined, "{broken}");
        assert!(paused(&brain_db(&f)), "{broken}");
        assert!(acknowledge_loss(&store()).unwrap(), "{broken}");
        assert_eq!(asked(), Verdict::Allow, "{broken}");
    }
}

/// Every fence table read is what keeps past sessions from being paused.
#[test]
fn a_corrupt_file_whose_fences_all_read_pauses_nothing() {
    for (file, sql, then) in [
        (
            "transcripts.db",
            "SELECT 1",
            "SELECT folder FROM session_skips",
        ),
        (
            "store.db",
            "SELECT 1",
            "SELECT state FROM person_facts WHERE id = 'f1'",
        ),
        (
            "hours.db",
            "UPDATE settings SET value = 'off' WHERE key = 'hours'",
            "SELECT value FROM settings WHERE key = 'hours'",
        ),
    ] {
        let f = Fixture::new();
        drop(old(&f, "activity.db", 5));
        drop(old(&f, file, 3));
        let path = f.data.path().join(file);
        open(&path).execute_batch(sql).unwrap();
        break_a_page(&path);

        drop(run(&f));

        assert_eq!(copies::set_aside(f.data.path(), file).len(), 1, "{file}");
        let brain = brain_db(&f);
        assert_eq!(column(&brain, then).len(), 1, "{file}");
        assert!(!paused(&brain), "{file}");
    }
}

#[test]
fn a_set_aside_legacy_file_is_reached_by_a_scrub_and_named() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "transcripts.db", 2));
    break_a_page(&f.data.path().join("transcripts.db"));
    drop(run(&f));
    let aside = copies::set_aside(f.data.path(), "transcripts.db");
    let walked = scrub::walk_sqlite_targets(f.data.path());
    assert!(
        walked.contains(&(f.data.path().join(&aside[0]), false)),
        "{aside:?}: {walked:?}"
    );

    let f = Fixture::new();
    for file in files::TRUTH {
        let aside = f.data.path().join(format!("{file}.unreadable-1700000000"));
        fs::write(aside, "not a database ".repeat(400)).unwrap();
    }

    let outcome = scrub::confirmed_words(f.data.path(), &[]).unwrap();

    for file in files::TRUTH {
        assert!(
            outcome
                .warnings
                .iter()
                .any(|w| w.contains(&format!("{file}.unreadable-"))),
            "{file}: {:?}",
            outcome.warnings
        );
    }
}

#[test]
fn a_set_aside_brain_db_taken_whole_is_not_taken_again() {
    for whole in [true, false] {
        let f = Fixture::new();
        let aside = f.data.path().join("brain.db.unreadable-1700000000");
        let torn = if whole {
            ""
        } else {
            "DROP TABLE session_buried;"
        };
        in_brain(
            &aside,
            &format!("INSERT INTO session_skips VALUES ('/new'); {torn}"),
        );
        drop(old(&f, "store.db", 3));
        drop(old(&f, "transcripts.db", 2));
        drop(run(&f));
        write_made(&f);
        // The person lifts it, and an old release is then run again.
        brain_db(&f)
            .execute_batch(
                "DELETE FROM session_skips WHERE folder = '/new';
                 DELETE FROM session_meta WHERE key = 'paused';
                 UPDATE meta SET value = '2001-01-01 2001-01-02' WHERE key = 'restored.gap';",
            )
            .unwrap();
        drop(old(&f, "activity.db", 5));

        drop(run(&f));

        let brain = brain_db(&f);
        assert_eq!(
            holds(&brain, ("session_skips", "folder", "/new")),
            !whole,
            "whole {whole}"
        );
        let gap = column(&brain, "SELECT value FROM meta WHERE key = 'restored.gap'");
        assert_eq!(
            gap == ["2001-01-01 2001-01-02"],
            whole,
            "whole {whole}: {gap:?}"
        );
        assert_eq!(paused(&brain), !whole, "whole {whole}");
    }
}

/// One `brain.made` names was answered for when another `brain.db` was put in its place.
#[test]
fn a_damaged_brain_db_already_replaced_does_not_make_a_later_fold_a_lost_one() {
    let f = Fixture::new();
    let name = "brain.db.unreadable-1700000000";
    in_brain(&f.data.path().join(name), "DROP TABLE session_buried");
    drop(old(&f, "store.db", 3));
    drop(run(&f));
    fs::write(f.data.path().join(files::BRAIN_MADE), name).unwrap();
    // The person answers, and an old release is then run again.
    brain_db(&f)
        .execute_batch(
            "DELETE FROM session_meta WHERE key = 'paused';
             DELETE FROM meta WHERE key LIKE 'notice.fence_loss%';",
        )
        .unwrap();
    drop(old(&f, "activity.db", 5));

    drop(run(&f));

    let brain = brain_db(&f);
    assert!(!paused(&brain));
    let notice = "SELECT value FROM meta WHERE key = 'notice.fence_loss'";
    assert_eq!(column(&brain, notice), Vec::<String>::new());
}

/// Until `brain.made` is there a cut fold takes the vaults from their file again, with whatever
/// they shared before what the set aside `brain.db` may have recorded.
#[test]
fn a_cut_coming_forward_leaves_sharing_off() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join("brain.db.unreadable-1700000000"),
        "SELECT 1",
    );
    drop(old(&f, "store.db", 3));
    open(&f.data.path().join("store.db"))
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    cut(&f, "fold-committed");

    drop(run(&f));

    assert_eq!(shared(&brain_db(&f)), None);
}

/// The days a file says brain never saw are kept beside those the fold adds, also by the run
/// after a cut.
#[test]
fn a_cut_coming_forward_keeps_the_wider_gap() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join("brain.db.unreadable-1700000000"),
        "SELECT 1",
    );
    drop(old(&f, "store.db", 3));
    open(&f.data.path().join("store.db"))
        .execute(
            "INSERT OR REPLACE INTO meta VALUES ('restored.gap', '2020-01-01 2020-01-05')",
            [],
        )
        .unwrap();
    let gap = || {
        column(
            &brain_db(&f),
            "SELECT value FROM meta WHERE key = 'restored.gap'",
        )
    };

    let (held, today) = run_on(f.data.path(), &SystemClock);
    drop(held);
    let wide = [format!("2020-01-01 {today}")];
    assert_eq!(gap(), wide);
    // As a run cut before `brain.made` is: every file is still real.
    drop(run(&f));
    assert_eq!(gap(), wide);
}

/// One set aside `brain.db` that reads whole does not speak for another that does not: what was
/// deleted between them is in the second alone.
#[test]
fn one_whole_set_aside_brain_db_does_not_answer_for_a_damaged_one() {
    let f = Fixture::new();
    in_brain(
        &f.data.path().join("brain.db.unreadable-1700000000"),
        "INSERT INTO session_skips VALUES ('/older')",
    );
    in_brain(
        &f.data.path().join("brain.db.unreadable-1700000001"),
        "INSERT INTO session_skips VALUES ('/newer'); DROP TABLE session_tombstones",
    );
    drop(old(&f, "store.db", 3));
    drop(old(&f, "transcripts.db", 2));

    drop(run(&f));

    let brain = brain_db(&f);
    assert!(paused(&brain));
    for folder in ["/older", "/newer"] {
        assert!(
            holds(&brain, ("session_skips", "folder", folder)),
            "{folder}"
        );
    }
    assert_eq!(
        column(&brain, "SELECT key FROM meta WHERE key LIKE 'taken:%'"),
        ["taken:brain.db.unreadable-1700000000"]
    );
}

/// Agents' sessions turned off on an old release run again stay off.
#[test]
fn agents_turned_off_in_a_file_stays_off() {
    let f = Fixture::new();
    drop(old(&f, "transcripts.db", 2));
    drop(run(&f));
    write_made(&f);
    open(&f.data.path().join("transcripts.db"))
        .execute("UPDATE meta SET value = '0' WHERE key = 'agents'", [])
        .unwrap();

    drop(run(&f));

    assert_eq!(
        column(
            &brain_db(&f),
            "SELECT value FROM session_meta WHERE key = 'agents'"
        ),
        ["0"]
    );
}

/// The copy beside the words holds the switch however it stands, and of people only those who
/// said no.
#[test]
fn the_mirror_holds_what_brain_db_fences() {
    let f = Fixture::new();
    all_old(&f);
    drop(run(&f));
    brain_db(&f)
        .execute_batch(
            "INSERT INTO session_meta VALUES ('paused', '0');
             INSERT INTO people
                 VALUES ('y', 'Person Yes', 'person', 'user', '2026-01-01T00:00:00Z');
             INSERT INTO person_names VALUES ('y:n', 'y', 'Person Yes', 'person yes', 'user');
             INSERT INTO person_facts VALUES
                 ('y:f', 'y', 'record', 'told', 'granted', '2026-01-01T00:00:00Z', '');",
        )
        .unwrap();
    write_made(&f);
    mirror_of(&f, "");

    sessions::Sessions::open(f.data.path(), now(), "probe").unwrap();

    let brain = brain_db(&f);
    let of = |table: &str, rows: &str| dump(&brain, &format!("SELECT * FROM {table}{rows}"));
    let expected = [
        of(
            "session_meta",
            " WHERE key IN ('switch', 'paused', 'agents')",
        ),
        of("session_tombstones", ""),
        of("session_skips", ""),
        of("session_buried", ""),
        of("people", " WHERE id = 'p1'"),
        of("person_names", " WHERE person = 'p1'"),
        of("person_facts", " WHERE state = 'declined'"),
    ];
    assert!(expected.iter().all(|rows| !rows.is_empty()), "{expected:?}");
    assert_eq!(mirror_rows(&f), expected);
}

/// Only a place that may be damaged is read table by table: a fence that cannot be read on the
/// healthy path stops the fold.
#[test]
fn a_fence_that_cannot_be_read_on_the_healthy_path_stops_the_fold() {
    // brain.db's own, with no hours file to replace the table.
    let f = Fixture::new();
    drop(old(&f, "activity.db", 5));
    in_brain(
        &f.data.path().join(files::BRAIN),
        "DROP TABLE settings; CREATE TABLE settings(other TEXT);",
    );
    let err = format!("{:#}", run_at(f.data.path()).unwrap_err());
    assert!(err.contains("no such column"), "{err}");

    // A file's, when only its fences are taken.
    let f = Fixture::new();
    drop(old(&f, "transcripts.db", 2));
    drop(run(&f));
    write_made(&f);
    open(&f.data.path().join("transcripts.db"))
        .execute_batch("ALTER TABLE skips RENAME COLUMN folder TO other")
        .unwrap();
    let err = format!("{:#}", run_at(f.data.path()).unwrap_err());
    assert!(err.contains("no such column"), "{err}");
}

/// A run cut between the stubs, so with no `brain.made`, and then `brain.db` lost.
#[test]
fn a_stub_read_before_the_upgrade_finished_is_a_lost_brain_db() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "activity.db", 5));
    open(&f.data.path().join("store.db"))
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    drop(run(&f));
    stub(&f.data.path().join("activity.db"));
    remove_db(&f.data.path().join(files::BRAIN));

    drop(run(&f));

    let brain = brain_db(&f);
    assert_eq!(shared(&brain), None);
    assert!(paused(&brain));
    assert_eq!(
        column(&brain, "SELECT key FROM meta WHERE key = 'restored.gap'"),
        ["restored.gap"]
    );
}

// The stubs: what a release before `brain.db` finds under its names once they are folded.

/// Every name such a release kept a database under.
const NAMES: [&str; 7] = [
    "store.db",
    "hours.db",
    "work.db",
    "transcripts.db",
    "activity.db",
    "verdicts.db",
    "index-2.db",
];

// brain-index cannot depend on brain-reflex, so its steps are read from where it keeps them.
const LEGACY_VERDICTS: &db::Migrations = &db::Migrations {
    namespace: "verdicts",
    steps: &[(
        "0001_verdicts",
        include_str!("../../../brain-reflex/migrations/0001_verdicts.sql"),
    )],
};
// Nor on brain-work.
const LEGACY_WORK: &db::Migrations = &db::Migrations {
    namespace: "work",
    steps: &[
        (
            "0001_meta",
            include_str!("../../../brain-work/migrations/0001_meta.sql"),
        ),
        (
            "0002_batches",
            include_str!("../../../brain-work/migrations/0002_batches.sql"),
        ),
        (
            "0003_work",
            include_str!("../../../brain-work/migrations/0003_work.sql"),
        ),
        (
            "0004_wakes",
            include_str!("../../../brain-work/migrations/0004_wakes.sql"),
        ),
        (
            "0005_late",
            include_str!("../../../brain-work/migrations/0005_late.sql"),
        ),
        (
            "0006_waits",
            include_str!("../../../brain-work/migrations/0006_waits.sql"),
        ),
    ],
};
const BRAIN_WORK: &db::Migrations = &db::Migrations {
    namespace: "work",
    steps: &[
        (
            "0001_work",
            include_str!("../../../brain-work/migrations/brain_work/0001_work.sql"),
        ),
        (
            "0002_waits",
            include_str!("../../../brain-work/migrations/brain_work/0002_waits.sql"),
        ),
        (
            "0003_wakes_late",
            include_str!("../../../brain-work/migrations/brain_work/0003_wakes_late.sql"),
        ),
    ],
};
const WORK: Legacy<'static> = Legacy {
    file: files::WORK,
    steps: LEGACY_WORK,
    copies: Some(files::WORK_COPIES),
    made: None,
    tables: &[
        ("meta", "meta"),
        ("batches", "batches"),
        ("changes", "changes"),
        ("work_pools", "work_pools"),
        ("work_nodes", "work_nodes"),
        ("work_edges", "work_edges"),
        ("work_moves", "work_moves"),
        ("work_clears", "work_clears"),
        ("work_wakes", "work_wakes"),
        ("work_late_posts", "work_late_posts"),
        ("work_late", "work_late"),
    ],
};
const CACHE_VERDICTS: &db::Migrations = &db::Migrations {
    namespace: "verdicts",
    steps: &[(
        "0001_verdicts_cache",
        include_str!("../../../brain-reflex/migrations/cache_verdicts/0001_verdicts_cache.sql"),
    )],
};
const VERDICTS: Legacy<'static> = Legacy {
    file: "verdicts.db",
    steps: LEGACY_VERDICTS,
    copies: None,
    made: None,
    tables: &[
        ("reflex_meta", "meta"),
        ("reflex_verdicts", "verdicts"),
        ("reflex_verdict_sources", "verdict_sources"),
        ("reflex_picks", "picks"),
    ],
};

/// What `brain_reflex::carry` does: every verdict of a cache being replaced, into its rebuild.
fn carry_verdicts(from: &Connection, to: &Connection) -> anyhow::Result<()> {
    if !db::has_table(from, "reflex_verdicts")? {
        return Ok(());
    }
    for table in ["reflex_verdicts", "reflex_verdict_sources", "reflex_picks"] {
        let mut read = from.prepare(&format!("SELECT * FROM {table}"))?;
        let n = read.column_count();
        let slots = vec!["?"; n].join(", ");
        let mut rows = read.query([])?;
        while let Some(row) = rows.next()? {
            let values: Vec<rusqlite::types::Value> =
                (0..n).map(|i| row.get(i)).collect::<Result<_, _>>()?;
            to.execute(
                &format!("INSERT INTO {table} VALUES ({slots})"),
                rusqlite::params_from_iter(values),
            )?;
        }
    }
    // And the numbers it has given out, of rows it no longer holds too.
    let counted = "SELECT seq FROM sqlite_sequence WHERE name = 'reflex_verdicts'";
    if let Ok(seq) = from.query_row(counted, [], |r| r.get::<_, i64>(0)) {
        to.execute(
            "UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'reflex_verdicts'",
            [seq],
        )?;
    }
    Ok(())
}

fn stage_b(data: &Path, vault: &brain_note::Vault) -> anyhow::Result<()> {
    let carry: &upgrade::Carry = &carry_verdicts;
    fold::cache(
        data,
        vault,
        now(),
        &[upgrade::ExtraFold {
            migrations: CACHE_VERDICTS,
            carry_on_rebuild: Some(carry),
            legacy: Some(VERDICTS),
        }],
    )
    .map(drop)
}

fn retired(data: &Path) -> anyhow::Result<bool> {
    let held = run_at(data)?;
    fold::retire(data, held, now())
}

/// Stage A and the stubs, as a writer's start runs them, with every name done.
fn upgrade_all(f: &Fixture) {
    assert!(retired(f.data.path()).unwrap(), "a name is left");
}

/// A `verdicts.db` as brain 0.9.0 left it, with a labelled verdict, a pick and a source, and the
/// top number given out since purged.
fn old_verdicts(f: &Fixture) -> Connection {
    let c = Connection::open(f.data.path().join("verdicts.db")).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0")
        .unwrap();
    c.execute_batch(LEGACY_VERDICTS.steps[0].1).unwrap();
    c.execute_batch(
        "INSERT INTO meta VALUES ('schema_version', '1');
         INSERT INTO meta VALUES ('kept', 'verdict meta');
         INSERT INTO verdicts(id, reflex, version, backend, point, at, input_text, fired,
                              confidence, reason, acted, latency_ms, label)
         VALUES (1, 'nudge', 1, 'rule', 'prompt', 1, 'the old hook text', 1, 0.5, 'why', 1, 2,
                 'right'),
                (2, 'nudge', 1, 'rule', 'prompt', 2, 'purged later', 0, 0.5, 'why', 0, 2, NULL);
         DELETE FROM verdicts WHERE id = 2;
         INSERT INTO verdict_sources VALUES (1, 'note:n1');
         INSERT INTO picks VALUES (1, 0, 'k', 0.9, 'old pick text', 1, 'wrong');",
    )
    .unwrap();
    c
}

/// An `index-2.db`: a `cache.db` under its old name, holding `rows`.
fn old_index(f: &Fixture, rows: &str) {
    let path = f.data.path().join("index-2.db");
    let c = db::open(&path, db::INDEX_MIGRATIONS, db::Durability::Normal).unwrap();
    c.execute_batch(rows).unwrap();
}

/// What was said, as `transcripts.db` kept it: one exchange of `session` in `cwd`.
fn said(c: &Connection, uuid: &str, session: &str, cwd: &str, text: &str) {
    let at = now().as_millisecond();
    c.execute(
        "INSERT INTO exchanges(uuid, session, cwd, at, until, agent, text, title)
         VALUES (?1, ?2, ?3, ?4, ?4, 0, ?5, ?5)",
        rusqlite::params![uuid, session, cwd, at, text],
    )
    .unwrap();
    let id = c.last_insert_rowid();
    c.execute(
        "INSERT INTO records VALUES (?1, ?2, 1)",
        rusqlite::params![id, uuid],
    )
    .unwrap();
    c.execute(
        "INSERT INTO seen VALUES (?1, ?2)",
        rusqlite::params![id, session],
    )
    .unwrap();
    c.execute(
        "INSERT OR REPLACE INTO titles VALUES (?1, ?2, 2)",
        [session, &format!("title of {session}")],
    )
    .unwrap();
    c.execute(
        "INSERT OR REPLACE INTO reads VALUES (?1, 1, 2, 0)",
        [format!("{session}.jsonl")],
    )
    .unwrap();
}

/// Each name's database as an old release left it, with rows in every table it has.
fn everything_old(f: &Fixture) {
    all_old(f);
    let work = db::open(
        &f.data.path().join(files::WORK),
        LEGACY_WORK,
        db::Durability::Full,
    )
    .unwrap();
    work.execute_batch("INSERT INTO work_nodes(id, title, created_at) VALUES ('w1', 'a node', 1)")
        .unwrap();
    drop(work);
    let transcripts = open(&f.data.path().join("transcripts.db"));
    said(&transcripts, "u1", "s1", "/work/a", "the quokka said once");
    drop(transcripts);
    drop(old_verdicts(f));
    old_index(
        f,
        "INSERT INTO notes(note, path, hash, size, mtime_ns, title, tags, kind, place, disclosure,
                           text_hash)
         VALUES ('n1', 'a.md', x'00', 1, 1, 't', '', 'knowledge', 'kept', 'shared', x'00');
         INSERT INTO notes_content VALUES (1, 't', '', 'an indexed narwhal');
         INSERT INTO links VALUES (1, 'b');
         INSERT INTO vectors VALUES ('m', 1, x'00', x'00', '2026-01-01');
         INSERT INTO skipped VALUES ('c.md', 'why');",
    );
}

/// The schema of the database at `path`, and every row but what SQLite keeps for itself.
fn everything(path: &Path) -> Vec<String> {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut out = dump(
        &c,
        "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite%'",
    );
    for table in column(
        &c,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite%'
         ORDER BY name",
    ) {
        out.push(table.clone());
        out.extend(dump(&c, &format!("SELECT * FROM \"{table}\"")));
    }
    out
}

pub(crate) fn is_stub(path: &Path) -> bool {
    let Ok(c) = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return false;
    };
    column(
        &c,
        "SELECT name FROM sqlite_master WHERE name NOT LIKE 'sqlite%' AND type != 'trigger'",
    ) == ["meta"]
        && column(&c, "SELECT key || '=' || value FROM meta") == ["schema_version=999"]
}

fn newest_copy(f: &Fixture, file: &str) -> Option<PathBuf> {
    names(&archive(f))
        .iter()
        .filter_map(|n| n.strip_prefix(&format!("{file}."))?.parse::<u64>().ok())
        .max()
        .map(|n| archive(f).join(format!("{file}.{n}")))
}

/// Every file under `dir`, logs too, that holds `needle`.
fn holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(holding(&path, needle));
        } else if fs::read(&path)
            .unwrap()
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
        {
            out.push(path);
        }
    }
    out
}

fn notice(f: &Fixture, kind: &str) -> Vec<String> {
    column(
        &brain_db(f),
        &format!("SELECT value FROM meta WHERE key = 'notice.{kind}'"),
    )
}

/// The way back, as written: over each stub its newest copy, and every other stub gone.
fn go_back(f: &Fixture) {
    for name in NAMES {
        let path = f.data.path().join(name);
        if !is_stub(&path) {
            continue;
        }
        remove_db(&path);
        if let Some(copy) = newest_copy(f, name) {
            fs::copy(copy, &path).unwrap();
        }
    }
}

#[test]
fn a_stub_of_a_file_with_foreign_keys_and_full_text_is_written() {
    let f = Fixture::new();
    everything_old(&f);
    open(&f.data.path().join("verdicts.db"))
        .execute_batch("CREATE VIEW shown AS SELECT input_text FROM verdicts")
        .unwrap();
    for name in NAMES {
        assert!(!is_stub(&f.data.path().join(name)), "{name}");
    }
    let was: Vec<Vec<String>> = NAMES
        .iter()
        .map(|n| everything(&f.data.path().join(n)))
        .collect();

    upgrade_all(&f);

    for (name, was) in NAMES.iter().zip(was) {
        assert!(is_stub(&f.data.path().join(name)), "{name}");
        let copy = newest_copy(&f, name).unwrap_or_else(|| panic!("{name} has no copy"));
        assert_eq!(everything(&copy), was, "{name}");
    }
}

#[test]
fn an_old_release_refuses_every_stub() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    upgrade_all(&f);
    let releases: [(&str, &db::Migrations); 6] = [
        ("store.db", store::LEGACY_STORE_MIGRATIONS),
        ("hours.db", LEGACY_HOURS),
        ("transcripts.db", sessions::LEGACY_SESSIONS_MIGRATIONS),
        ("activity.db", activity::LEGACY_ACTIVITY_MIGRATIONS),
        ("verdicts.db", LEGACY_VERDICTS),
        ("index-2.db", db::INDEX_MIGRATIONS),
    ];
    let newer = |err: anyhow::Error, what: &str| {
        assert!(err.downcast_ref::<db::Newer>().is_some(), "{what}: {err:#}");
    };
    for (name, steps) in releases {
        let path = f.data.path().join(name);
        assert!(is_stub(&path), "{name}");
        newer(
            db::open(&path, steps, db::Durability::Full).expect_err(name),
            &format!("{name} open"),
        );
        newer(
            db::open_current(&path, steps, db::Durability::Full, Duration::ZERO).expect_err(name),
            &format!("{name} open_current"),
        );
        let conn = db::open_memory().unwrap();
        newer(
            db::attach(&conn, &path, "old", steps).expect_err(name),
            &format!("{name} attach"),
        );
        assert!(is_stub(&path), "{name}: changed by a refused open");
    }
}

#[test]
fn an_old_connection_held_open_cannot_write_after_the_stub() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let was = old(&f, "hours.db", 1);
    let mut prepared = was
        .prepare("INSERT INTO clients VALUES ('c9', 'Late Client', 1)")
        .unwrap();

    upgrade_all(&f);

    prepared.execute([]).unwrap_err();
    was.execute("INSERT INTO clients VALUES ('c8', 'Later', 1)", [])
        .unwrap_err();
    for sql in [
        "INSERT INTO meta VALUES ('k', 'v')",
        "UPDATE meta SET value = '1'",
        "DELETE FROM meta",
        "INSERT OR REPLACE INTO meta VALUES ('schema_version', '1')",
    ] {
        let err = was.execute(sql, []).unwrap_err().to_string();
        assert!(err.contains("update brain"), "{sql}: {err}");
    }
    assert!(is_stub(&f.data.path().join("hours.db")));
}

#[test]
fn an_absent_name_gets_a_stub() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    // What a log left beside a name with no file would be read into the new one as.
    let other = Fixture::new();
    let kept = old(&other, "activity.db", 5);
    fs::copy(
        other.data.path().join("activity.db-wal"),
        f.data.path().join("activity.db-wal"),
    )
    .unwrap();
    drop(kept);

    upgrade_all(&f);

    for name in NAMES {
        assert!(is_stub(&f.data.path().join(name)), "{name}");
        assert_eq!(
            newest_copy(&f, name).is_some(),
            name == "store.db",
            "{name}"
        );
    }
    assert!(
        !names(f.data.path()).iter().any(|n| n.contains(".building")),
        "{:?}",
        names(f.data.path())
    );
}

#[test]
fn a_fresh_install_gets_no_stub() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();
    let was = names(f.data.path());

    upgrade_all(&f);

    assert_eq!(names(f.data.path()), was);
}

/// Stage A does not copy it, having no count of steps in it, so its stub must.
#[test]
fn a_file_with_no_schema_version_is_copied_before_it_is_stubbed() {
    for sql in [
        "CREATE TABLE other(x); INSERT INTO other VALUES ('only here')",
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('note', 'only here')",
    ] {
        let f = Fixture::new();
        drop(old(&f, "store.db", 3));
        let path = f.data.path().join("activity.db");
        open(&path).execute_batch(sql).unwrap();
        fs::write(f.data.path().join("hours.db"), b"").unwrap();
        let was = everything(&path);

        upgrade_all(&f);

        assert!(is_stub(&path), "{sql}");
        assert_eq!(everything(&newest_copy(&f, "activity.db").unwrap()), was);
        // A file with no table holds nothing to keep.
        assert!(is_stub(&f.data.path().join("hours.db")), "{sql}");
        assert_eq!(newest_copy(&f, "hours.db"), None, "{sql}");
    }
}

fn len(path: PathBuf) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// A stub and its log as small as a stub is.
fn small(f: &Fixture, name: &str) -> bool {
    len(f.data.path().join(name)) <= 64 * 1024
        && len(f.data.path().join(format!("{name}-wal"))) == 0
}

/// A few megabytes of rows in `activity.db`.
fn big_activity(f: &Fixture) {
    let c = old(f, "activity.db", 5);
    c.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
         INSERT INTO gaps SELECT i, 't', 'mcp', hex(zeroblob(500)) || i, 'area', NULL FROM n;",
    )
    .unwrap();
}

#[test]
fn a_stub_is_under_64_kib() {
    let f = Fixture::new();
    big_activity(&f);
    drop(open(&f.data.path().join("activity.db")));
    let held_open = open(&f.data.path().join("activity.db"));
    assert!(
        len(f.data.path().join("activity.db")) + len(f.data.path().join("activity.db-wal"))
            > 2_000_000
    );

    upgrade_all(&f);

    for name in NAMES {
        assert!(small(&f, name), "{name}");
    }
    drop(held_open);
}

#[test]
fn a_stub_and_its_wal_hold_no_byte_of_the_old_text() {
    let f = Fixture::new();
    everything_old(&f);
    // Open throughout, as an old release would be, so the logs stay where they are.
    let held_open: Vec<Connection> = NAMES
        .iter()
        .map(|n| {
            let c = open(&f.data.path().join(n));
            column(&c, "SELECT name FROM sqlite_master");
            c
        })
        .collect();
    let needles = [
        "quokka",
        "narwhal",
        "the old hook text",
        "Client One",
        "Person One",
    ];
    for needle in needles {
        assert!(!holding(f.data.path(), needle).is_empty(), "{needle}");
    }

    upgrade_all(&f);

    for name in NAMES {
        for end in ["", "-wal"] {
            let bytes = fs::read(f.data.path().join(format!("{name}{end}"))).unwrap_or_default();
            for needle in needles {
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                    "{name}{end} holds {needle}"
                );
            }
        }
    }
    drop(held_open);
}

#[test]
fn a_busy_checkpoint_is_repeated_at_the_next_start() {
    let f = Fixture::new();
    big_activity(&f);
    let reader = open(&f.data.path().join("activity.db"));
    let held = run(&f);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM gaps")
        .unwrap();
    column(&reader, "SELECT query FROM gaps WHERE id = 1");

    assert!(fold::retire(f.data.path(), held, now()).unwrap());

    assert!(is_stub(&f.data.path().join("activity.db")));
    assert!(!small(&f, "activity.db"), "the reader did not hold the log");
    reader.execute_batch("ROLLBACK").unwrap();

    upgrade_all(&f);

    assert!(small(&f, "activity.db"));
    let bytes = fs::read(f.data.path().join("activity.db")).unwrap();
    assert!(!bytes.windows(3).any(|w| w == b"why"));
}

#[test]
fn a_vacuum_that_fails_leaves_the_fold_done_and_is_repeated() {
    let f = Fixture::new();
    big_activity(&f);
    cut_at(&f, "retire_child", "stubbed:activity.db");
    let path = f.data.path().join("activity.db");
    assert!(is_stub(&path) && !small(&f, "activity.db"));
    let held = run(&f);
    let writer = open(&path);
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    assert!(fold::retire(f.data.path(), held, now()).unwrap());

    assert!(!small(&f, "activity.db"), "nothing kept the vacuum off");
    drop(writer);
    upgrade_all(&f);
    assert!(small(&f, "activity.db"));
}

fn beside(f: &Fixture) {
    for (dir, marker) in [
        ("store-copies", "store.made"),
        ("hours-copies", "hours.made"),
    ] {
        fs::create_dir_all(f.data.path().join(dir)).unwrap();
        fs::write(f.data.path().join(marker), b"").unwrap();
    }
}

/// A daily copy of hours holding one client.
fn hours_copy(f: &Fixture, client: &str) {
    let dir = f.data.path().join("hours-copies");
    fs::create_dir_all(&dir).unwrap();
    let c = Connection::open(dir.join("1.2026-01-01.db")).unwrap();
    c.execute_batch(LEGACY_HOURS.steps[0].1).unwrap();
    c.execute("INSERT INTO clients VALUES ('c1', ?1, 1)", [client])
        .unwrap();
}

#[test]
fn a_second_trip_forward_keeps_both_copy_folders() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    beside(&f);
    hours_copy(&f, "First Client");

    upgrade_all(&f);

    let gone = ["store-copies", "store.made", "hours-copies", "hours.made"];
    assert!(gone.iter().all(|n| !f.data.path().join(n).exists()));
    assert!(gone.iter().all(|n| archive(&f).join(n).exists()));
    write_made(&f);
    go_back(&f);
    beside(&f);
    hours_copy(&f, "Second Client");

    upgrade_all(&f);

    assert!(gone.iter().all(|n| !f.data.path().join(n).exists()));
    assert_eq!(
        holding(&archive(&f).join("hours-copies"), "First Client").len(),
        1
    );
    assert_eq!(
        holding(&archive(&f).join("hours-copies.2"), "Second Client").len(),
        1
    );
    assert!(archive(&f).join("store-copies.2").exists());
    assert!(archive(&f).join("hours.made.2").exists() && archive(&f).join("store.made.2").exists());
    // A later delete reaches both, and takes no marker for a store it cannot read.
    let done = scrub::in_every_target(f.data.path(), &["clients"], |c| {
        c.execute("DELETE FROM clients", [])
    })
    .unwrap();
    assert_eq!(done.skipped_unreadable, 0, "{:?}", done.warnings);
    for name in ["First Client", "Second Client"] {
        assert_eq!(holding(&archive(&f), name), Vec::<PathBuf>::new());
    }
}

/// `brain.made` waits for `retire` to say every name is done, so it never says so with a daily
/// copy of hours outside the archive, where no delete reaches it.
#[test]
fn a_stub_that_fails_leaves_the_copy_folders_where_they_were() {
    let beside_names = ["store-copies", "store.made", "hours-copies", "hours.made"];
    // A cache file another process is writing, after the truth files are stubbed.
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old_verdicts(&f));
    beside(&f);
    let writer = open(&f.data.path().join("verdicts.db"));
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();

    let err = format!("{:#}", retired(f.data.path()).unwrap_err());

    assert!(err.contains("verdicts.db"), "{err}");
    assert!(beside_names.iter().all(|n| f.data.path().join(n).exists()));
    assert!(beside_names.iter().all(|n| !archive(&f).join(n).exists()));
    assert_eq!(newest_copy(&f, "verdicts.db"), None);
    drop(writer);
    upgrade_all(&f);
    assert!(beside_names.iter().all(|n| archive(&f).join(n).exists()));

    // A cache file whose commit a reader keeps off: its copy goes.
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old_verdicts(&f));
    let reader = open(&f.data.path().join("verdicts.db"));
    reader
        .execute_batch("PRAGMA journal_mode = DELETE")
        .unwrap();
    let held = run(&f);
    reader
        .execute_batch("BEGIN; SELECT * FROM verdicts")
        .unwrap();
    column(&reader, "SELECT input_text FROM verdicts");

    fold::retire(f.data.path(), held, now()).unwrap_err();

    assert_eq!(newest_copy(&f, "verdicts.db"), None);
    drop(reader);

    // The same of one that is no release's record.
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let reader = open(&f.data.path().join("verdicts.db"));
    reader
        .execute_batch("CREATE TABLE other(x); INSERT INTO other VALUES ('only here')")
        .unwrap();
    let held = run(&f);
    reader.execute_batch("BEGIN").unwrap();
    column(&reader, "SELECT x FROM other");

    fold::retire(f.data.path(), held, now()).unwrap_err();

    assert_eq!(newest_copy(&f, "verdicts.db"), None);
    drop(reader);

    // A held file whose commit a reader keeps off: the copies of it and of those not yet stubbed
    // go, and the stubbed keep theirs.
    let f = Fixture::new();
    all_old(&f);
    beside(&f);
    let path = f.data.path().join("transcripts.db");
    let reader = open(&path);
    reader
        .execute_batch("PRAGMA journal_mode = DELETE")
        .unwrap();
    let held = run(&f);
    reader.execute_batch("BEGIN; SELECT * FROM skips").unwrap();
    column(&reader, "SELECT folder FROM skips");

    fold::retire(f.data.path(), held, now()).unwrap_err();

    assert!(beside_names.iter().all(|n| f.data.path().join(n).exists()));
    assert_eq!(
        names(&archive(&f)),
        ["hours.db.1", "store.db.1"],
        "copies of files not stubbed stay"
    );
    assert!(is_stub(&f.data.path().join("store.db")));
    assert!(!is_stub(&path) && !is_stub(&f.data.path().join("activity.db")));
    drop(reader);
    upgrade_all(&f);
    assert_eq!(column(&brain_db(&f), "SELECT query FROM gaps"), ["why"]);
}

#[test]
fn a_file_made_after_truth_holds_brain_made_and_is_folded_next_start() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "activity.db", 5));
    let held = run(&f);
    // Open, so its rows stay in the log.
    let made_since = old(&f, "hours.db", 1);
    beside(&f);
    let was = fs::read(f.data.path().join("hours.db")).unwrap();

    assert!(!fold::retire(f.data.path(), held, now()).unwrap());

    assert_eq!(fs::read(f.data.path().join("hours.db")).unwrap(), was);
    drop(made_since);
    assert!(!is_stub(&f.data.path().join("hours.db")));
    assert_eq!(newest_copy(&f, "hours.db"), None);
    assert!(f.data.path().join("hours-copies").exists());
    assert!(is_stub(&f.data.path().join("store.db")));

    upgrade_all(&f);

    assert_eq!(
        column(&brain_db(&f), "SELECT name FROM clients"),
        ["Client One"]
    );
    assert!(!f.data.path().join("hours-copies").exists());
}

#[test]
fn a_planted_tmp_or_upgrading_file_is_removed() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    upgrade_all(&f);
    fs::create_dir_all(archive(&f).join("hours-copies")).unwrap();
    let left = [
        f.data.path().join("transcripts.db.upgrading"),
        f.data.path().join("verdicts.db.upgrading-wal"),
        f.data.path().join("brain.db.v1.tmp.999"),
        archive(&f).join("verdicts.db.1.tmp.999"),
        archive(&f)
            .join("hours-copies")
            .join("1.2026-01-01.db.tmp.999"),
    ];
    for path in &left {
        fs::write(path, b"words of a session").unwrap();
    }

    assert!(fold::retire(f.data.path(), Held::default(), now()).unwrap());

    for path in &left {
        assert!(!path.exists(), "{}", path.display());
    }
}

#[test]
fn an_unreadable_file_is_never_stubbed_over() {
    let garbage = "not a database ".repeat(400);
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    fs::write(f.data.path().join("verdicts.db"), &garbage).unwrap();
    fs::write(f.data.path().join("index-2.db"), &garbage).unwrap();

    upgrade_all(&f);

    // Verdicts cannot be made again, so they are kept; the index can.
    let aside = copies::set_aside(f.data.path(), "verdicts.db");
    assert_eq!(aside.len(), 1);
    assert_eq!(
        fs::read(f.data.path().join(&aside[0])).unwrap(),
        garbage.as_bytes()
    );
    assert_eq!(copies::set_aside(f.data.path(), "index-2.db"), [""; 0]);
    assert!(is_stub(&f.data.path().join("verdicts.db")));
    assert!(is_stub(&f.data.path().join("index-2.db")));
    assert!(notice(&f, "legacy_unreadable")[0].contains("verdicts.db"));
    assert!(
        scrub::walk_sqlite_targets(f.data.path())
            .iter()
            .any(|(path, deletable)| path.ends_with(&aside[0]) && !deletable)
    );

    // A record that cannot be read is left for the next start's fold to set aside.
    fs::remove_file(f.data.path().join("hours.db")).unwrap();
    fs::write(f.data.path().join("hours.db"), &garbage).unwrap();
    assert!(!fold::retire(f.data.path(), Held::default(), now()).unwrap());
    assert_eq!(
        fs::read(f.data.path().join("hours.db")).unwrap(),
        garbage.as_bytes()
    );
}

#[test]
fn a_file_real_again_after_brain_made_is_copied_stubbed_and_named() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "hours.db", 1));
    upgrade_all(&f);
    write_made(&f);
    assert_eq!(notice(&f, "legacy_written"), [""; 0]);
    go_back(&f);
    open(&f.data.path().join("hours.db"))
        .execute("INSERT INTO clients VALUES ('c2', 'Client Since', 1)", [])
        .unwrap();

    upgrade_all(&f);

    assert!(is_stub(&f.data.path().join("hours.db")));
    let said = notice(&f, "legacy_written");
    assert!(
        said[0].contains("hours.db") && said[0].contains("hours.db.2"),
        "{said:?}"
    );
    assert!(!said[0].contains("store.db"), "not written since: {said:?}");
    crate::make(f.data.path());
    let unsaid = Index::open(f.data.path())
        .unwrap()
        .notices(store::Door::Status)
        .unwrap();
    assert_eq!(
        unsaid.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        [store::LEGACY_WRITTEN]
    );
    assert_eq!(
        column(&brain_db(&f), "SELECT name FROM clients"),
        ["Client One"]
    );
    assert!(!holding(&archive(&f), "Client Since").is_empty());
}

/// A run cut after the rows are in `brain.db` meets the same files again, and no earlier
/// release wrote them.
#[test]
fn a_cut_between_the_fold_and_the_stubs_names_nothing() {
    for since in [false, true] {
        let f = Fixture::new();
        in_brain(&f.data.path().join(files::BRAIN), "SELECT 1");
        write_made(&f);
        drop(old(&f, "hours.db", 1));
        drop(old(&f, "transcripts.db", 2));
        cut(&f, "fold-committed");
        if since {
            said(
                &open(&f.data.path().join("transcripts.db")),
                "u2",
                "s2",
                "/work/b",
                "said after the cut",
            );
        }

        upgrade_all(&f);

        let said = notice(&f, "legacy_written");
        assert_eq!(said.len(), usize::from(since), "{since}: {said:?}");
        if since {
            assert!(said[0].contains("transcripts.db"), "{said:?}");
            assert!(!said[0].contains("hours.db"), "{said:?}");
        }
    }
}

#[test]
fn a_second_trip_back_gets_what_the_old_release_wrote() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old(&f, "activity.db", 5));
    upgrade_all(&f);
    assert!(is_stub(&f.data.path().join("activity.db")));
    write_made(&f);
    go_back(&f);
    open(&f.data.path().join("activity.db"))
        .execute("UPDATE gaps SET query = 'asked going back'", [])
        .unwrap();
    upgrade_all(&f);

    go_back(&f);

    assert_eq!(
        column(
            &open(&f.data.path().join("activity.db")),
            "SELECT query FROM gaps"
        ),
        ["asked going back"]
    );
}

#[test]
fn an_old_release_run_after_the_upgrade_leaves_sharing_off() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    upgrade_all(&f);
    write_made(&f);
    brain_db(&f)
        .execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    assert!(is_stub(&f.data.path().join("store.db")));
    go_back(&f);

    upgrade_all(&f);

    assert_eq!(shared(&brain_db(&f)), None);
    assert!(is_stub(&f.data.path().join("store.db")));
}

/// A verdict is labelled by its number, and a purged number is not given out again.
#[test]
fn the_old_numbers_are_kept_where_the_cache_has_none() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    made(&f);

    stage_b(f.data.path(), &f.vault()).unwrap();

    let c = cache_db(&f);
    assert_eq!(
        column(&c, "SELECT input_text FROM reflex_verdicts WHERE id = 1"),
        ["the old hook text"]
    );
    let seq: i64 = c
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'reflex_verdicts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seq, 2);
    // The second was said in a folder the file left out.
    assert_eq!(
        column(
            &c,
            "SELECT uuid FROM session_exchanges WHERE id IN (1, 2, 3) ORDER BY id"
        ),
        ["u1", "u3"]
    );
}

/// Run only as a child of the crash tests.
#[test]
#[ignore]
fn retire_child() {
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    retired(Path::new(&data)).unwrap();
}

/// A fold cut at `point` leaves each file as it was, or a stub with its copy, and the next run
/// finishes it.
fn cut_while_stubbing(point: &str) {
    // One name has no file, so its stub is built aside.
    let setup = |f: &Fixture| {
        everything_old(f);
        remove_db(&f.data.path().join("activity.db"));
    };
    let f = Fixture::new();
    setup(&f);
    beside(&f);
    let was: Vec<Option<Vec<String>>> = NAMES
        .iter()
        .map(|n| {
            let path = f.data.path().join(n);
            path.exists().then(|| everything(&path))
        })
        .collect();

    cut_at(&f, "retire_child", point);

    for (name, was) in NAMES.iter().zip(&was) {
        let path = f.data.path().join(name);
        match was {
            None => assert!(!path.exists() || is_stub(&path), "{point}: {name}"),
            Some(was) if is_stub(&path) => {
                let copy = newest_copy(&f, name).unwrap_or_else(|| panic!("{point}: {name}"));
                assert_eq!(&everything(&copy), was, "{point}: {name}");
            }
            Some(was) => assert_eq!(&everything(&path), was, "{point}: {name}"),
        }
    }
    if point != "stubs-done" {
        assert!(f.data.path().join("hours-copies").exists(), "{point}");
    }

    upgrade_all(&f);

    for name in NAMES {
        assert!(is_stub(&f.data.path().join(name)), "{point}: {name}");
    }
    assert_eq!(folded(&f), ALL_FOLDED, "{point}");
    assert_eq!(
        column(&brain_db(&f), "SELECT name FROM clients"),
        ["Client One"],
        "{point}"
    );
    assert_eq!(notice(&f, "legacy_written"), [""; 0], "{point}");
    assert!(!f.data.path().join("hours-copies").exists(), "{point}");
    assert!(!f.data.path().join(files::BRAIN_MADE).exists(), "{point}");
}

#[test]
fn a_fold_cut_before_a_stub_leaves_each_file_original_or_stub_with_its_copy() {
    for name in NAMES {
        cut_while_stubbing(&format!("stub:{name}"));
    }
}

#[test]
fn a_fold_cut_after_a_stub_leaves_each_file_original_or_stub_with_its_copy() {
    for name in NAMES {
        cut_while_stubbing(&format!("stubbed:{name}"));
    }
    cut_while_stubbing("stubs-done");
}

// Stage B: `cache.db` from the copies.

fn cache_db(f: &Fixture) -> Connection {
    open(&f.data.path().join(files::CACHE))
}

fn legacy_folded(f: &Fixture) -> bool {
    !column(
        &brain_db(f),
        "SELECT value FROM meta WHERE key = 'legacy_folded'",
    )
    .is_empty()
}

/// A 0.9.0 folder for the fixture's vault: its store's row names that folder.
fn old_store_here(f: &Fixture) {
    let c = old(f, "store.db", 3);
    c.execute(
        "UPDATE vaults SET path = ?1",
        [f.vault().root.to_str().unwrap()],
    )
    .unwrap();
    // A pass reads ids as the UUIDs they are, so the short ones of `ROWS` go.
    c.execute_batch(
        "PRAGMA foreign_keys = OFF;
         DELETE FROM person_facts; DELETE FROM person_names; DELETE FROM people;
         DELETE FROM supersessions; DELETE FROM confirmed_words; DELETE FROM history;
         DELETE FROM ids; DELETE FROM notes;
         UPDATE vaults SET id = '0190a000-0000-7000-8000-000000000001';
         UPDATE sources SET vault = '0190a000-0000-7000-8000-000000000001';",
    )
    .unwrap();
}

/// Stage A, the stubs, and `brain.made`, after which Stage B runs.
fn made(f: &Fixture) {
    upgrade_all(f);
    write_made(f);
}

#[test]
fn vectors_are_kept_not_made_again() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    let other = Fixture {
        vault: tempfile::tempdir().unwrap(),
        data: tempfile::tempdir().unwrap(),
    };
    other.put("a.md", "alpha\n");
    other.put("b.md", "beta\n");
    let mut idx = other.index();
    other.pass(&mut idx);
    let embedded = idx
        .embed_pending(&brain_index::HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    drop(idx);
    let model: String = open(&other.db())
        .query_row("SELECT value FROM meta WHERE key = 'model'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let was = dump(&open(&other.db()), "SELECT * FROM vectors");
    assert_eq!(was.len(), 2, "{embedded:?}");
    fs::copy(other.db(), f.data.path().join("index-2.db")).unwrap();
    old_store_here(&f);
    made(&f);

    stage_b(f.data.path(), &f.vault()).unwrap();

    let cache = cache_db(&f);
    assert_eq!(dump(&cache, "SELECT * FROM vectors"), was);
    assert_eq!(
        column(&cache, "SELECT path FROM notes ORDER BY path"),
        ["a.md", "b.md"]
    );
    let pending: i64 = cache
        .query_row("SELECT count(*) FROM notes WHERE embedded != 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(pending, 0);
    assert_eq!(
        column(&cache, "SELECT value FROM meta WHERE key = 'model'"),
        [model]
    );
    assert!(legacy_folded(&f));
    let daily = names(&f.data.path().join(files::BRAIN_COPIES));
    assert_eq!(daily.len(), 1, "{daily:?}");
    assert!(
        !column(
            &open(&f.data.path().join(files::BRAIN_COPIES).join(&daily[0])),
            "SELECT value FROM meta WHERE key = 'legacy_folded'"
        )
        .is_empty()
    );
}

#[test]
fn the_index_2_copy_goes_once_cache_db_is_sealed() {
    let f = Fixture::new();
    old_store_here(&f);
    old_index(&f, "SELECT 1");
    fs::create_dir(archive(&f)).unwrap();
    fs::copy(
        f.data.path().join("index-2.db"),
        archive(&f).join("index-2.db.1"),
    )
    .unwrap();
    made(&f);
    let copies = |f: &Fixture| {
        names(&archive(f))
            .into_iter()
            .filter(|n| n.starts_with("index-2.db"))
            .collect::<Vec<_>>()
    };
    assert_eq!(copies(&f), ["index-2.db.1", "index-2.db.2"]);
    cut_at(&f, "stage_b_child", "index-built");
    assert_eq!(copies(&f), ["index-2.db.1", "index-2.db.2"]);
    assert!(!legacy_folded(&f));

    stage_b(f.data.path(), &f.vault()).unwrap();

    assert_eq!(copies(&f), [""; 0]);
    assert!(newest_copy(&f, "store.db").is_some());
}

#[test]
fn an_index_2_rebuilt_after_stage_b_is_removed() {
    let f = Fixture::new();
    old_store_here(&f);
    made(&f);
    stage_b(f.data.path(), &f.vault()).unwrap();
    remove_db(&f.data.path().join("index-2.db"));
    old_index(
        &f,
        "INSERT INTO skipped VALUES ('c.md', 'the text of a narwhal')",
    );

    upgrade_all(&f);

    assert!(is_stub(&f.data.path().join("index-2.db")));
    assert_eq!(newest_copy(&f, "index-2.db"), None);
    assert_eq!(holding(f.data.path(), "narwhal"), Vec::<PathBuf>::new());
}

/// The words and verdicts the old files held, under the numbers a cache of its own gives.
fn old_words_and_verdicts(f: &Fixture) {
    let c = old(f, "transcripts.db", 2);
    said(&c, "u1", "s1", "/work/a", "the quokka said once");
    said(&c, "u2", "s2", "/work/shed", "a left out wombat");
    said(&c, "u3", "s3", "/work/b", "the deleted numbat");
    drop(c);
    drop(old_verdicts(f));
}

fn matching(c: &Connection, word: &str) -> usize {
    column(
        c,
        &format!(
            "SELECT text FROM session_exchanges_fts WHERE session_exchanges_fts MATCH '{word}'"
        ),
    )
    .len()
}

#[test]
fn a_session_deleted_before_stage_b_is_not_folded() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    made(&f);
    // As a delete leaves brain.db when there is no cache.db to take the words from.
    brain_db(&f)
        .execute(
            "INSERT INTO session_tombstones(kind, value, made) VALUES ('session', 's3', 1)",
            [],
        )
        .unwrap();
    cut_at(&f, "stage_b_child", "legacy-added");
    let building = f.data.path().join(files::building(files::CACHE));
    for (word, there) in [("quokka", true), ("wombat", false), ("numbat", false)] {
        let bytes = fs::read(&building).unwrap();
        let log = fs::read(format!("{}-wal", building.display())).unwrap_or_default();
        let held = |b: &[u8]| b.windows(word.len()).any(|w| w == word.as_bytes());
        assert_eq!(held(&bytes) || held(&log), there, "{word}");
    }

    stage_b(f.data.path(), &f.vault()).unwrap();

    let cache = cache_db(&f);
    assert_eq!(column(&cache, "SELECT uuid FROM session_exchanges"), ["u1"]);
    for (word, found) in [("quokka", 1), ("wombat", 0), ("numbat", 0)] {
        assert_eq!(matching(&cache, word), found, "{word}");
    }
    assert_eq!(column(&cache, "SELECT record FROM session_records"), ["u1"]);
    assert_eq!(column(&cache, "SELECT session FROM session_seen"), ["s1"]);
    assert_eq!(
        column(&cache, "SELECT title FROM session_titles"),
        ["title of s1"]
    );
    assert_eq!(
        column(&cache, "SELECT file FROM session_reads ORDER BY file"),
        ["s1.jsonl", "s2.jsonl", "s3.jsonl"]
    );
    assert_eq!(
        column(
            &cache,
            "SELECT value FROM fence_meta WHERE key = 'fence_mirror_complete'"
        ),
        ["1"]
    );
}

#[test]
fn stage_b_keeps_what_hooks_wrote_to_cache_db_before_it() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    // The new hook's reflex, backend and session, which no key makes one of.
    open(&f.data.path().join("verdicts.db"))
        .execute_batch("UPDATE verdicts SET session = 's1'")
        .unwrap();
    made(&f);
    let cache = f.data.path().join(files::CACHE);
    for steps in [
        db::INDEX_MIGRATIONS,
        sessions::CACHE_SESSIONS_MIGRATIONS,
        CACHE_VERDICTS,
    ] {
        drop(db::open(&cache, steps, db::Durability::Normal).unwrap());
    }
    open(&cache)
        .execute_batch(
            "INSERT INTO reflex_verdicts(reflex, version, backend, point, at, session,
                                         input_text, fired, confidence, reason, acted, latency_ms)
             VALUES ('nudge', 1, 'rule', 'prompt', 9, 's1', 'a new hook', 1, 0.5, 'why', 1, 2);
             -- Seven given out, and six since purged.
             UPDATE sqlite_sequence SET seq = 7 WHERE name = 'reflex_verdicts';
             INSERT INTO reflex_picks VALUES (1, 0, 'k', 0.9, 'new pick text', 1, NULL);
             INSERT INTO reflex_verdict_sources VALUES (1, 'note:n2');
             INSERT INTO session_exchanges(uuid, session, at, until, agent, text)
             VALUES ('h1', 's9', 9, 9, 0, 'a new dingo'),
                    ('u1', 's1', 9, 9, 0, 'the newer words of u1');
             INSERT INTO session_exchanges(uuid, session, at, until, agent, text)
             VALUES ('h2', 'deleted', 9, 9, 0, 'a fenced echidna');
             INSERT INTO session_records SELECT id, uuid, 1 FROM session_exchanges;",
        )
        .unwrap();
    brain_db(&f)
        .execute(
            "INSERT INTO session_tombstones(kind, value, made) VALUES ('session', 'deleted', 1)",
            [],
        )
        .unwrap();

    stage_b(f.data.path(), &f.vault()).unwrap();

    let c = cache_db(&f);
    assert_eq!(
        column(
            &c,
            "SELECT v.input_text || '/' || p.text || '/' || s.source || '/' ||
                    ifnull(v.label, '-') || '/' || ifnull(p.label, '-')
             FROM reflex_verdicts v
             JOIN reflex_picks p ON p.verdict_id = v.id
             JOIN reflex_verdict_sources s ON s.verdict_id = v.id
             ORDER BY v.id"
        ),
        [
            "a new hook/new pick text/note:n2/-/-",
            "the old hook text/old pick text/note:n1/right/wrong"
        ]
    );
    // The old row moves above every number this file has given out, and the number the old file
    // purged moves with it.
    assert_eq!(
        column(&c, "SELECT '' || id FROM reflex_verdicts ORDER BY id"),
        ["1", "8"]
    );
    let seq: i64 = c
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'reflex_verdicts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seq, 9);
    assert_eq!(
        column(&c, "SELECT value FROM reflex_meta WHERE key = 'kept'"),
        ["verdict meta"]
    );
    assert_eq!(
        column(
            &c,
            "SELECT uuid || ': ' || text FROM session_exchanges ORDER BY uuid"
        ),
        [
            "h1: a new dingo",
            "u1: the newer words of u1",
            "u3: the deleted numbat"
        ]
    );
    assert_eq!(
        column(
            &c,
            "SELECT e.uuid || '=' || r.record FROM session_records r
             JOIN session_exchanges e ON e.id = r.exchange ORDER BY 1"
        ),
        ["h1=h1", "u1=u1", "u3=u3"]
    );
    assert_eq!(matching(&c, "numbat"), 1);
    assert_eq!(matching(&c, "dingo"), 1);
    assert_eq!(matching(&c, "echidna"), 0);
    let orphans: i64 = c
        .query_row(
            "SELECT count(*) FROM session_records
             WHERE exchange NOT IN (SELECT id FROM session_exchanges)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphans, 0);
}

/// Run only as a child of the crash tests.
#[test]
#[ignore]
fn stage_b_child() {
    let data = std::env::var_os("BRAIN_TEST_DATA").unwrap();
    let vault = std::env::var_os("BRAIN_TEST_VAULT").unwrap();
    let vault = brain_note::Vault::open(Path::new(&vault)).unwrap();
    stage_b(Path::new(&data), &vault).unwrap();
}

/// What Stage B made of the words and verdicts, numbers and all.
fn carried(f: &Fixture) -> Vec<String> {
    let c = cache_db(f);
    [
        "SELECT * FROM reflex_verdicts",
        "SELECT * FROM reflex_picks",
        "SELECT * FROM reflex_verdict_sources",
        "SELECT * FROM session_exchanges",
        "SELECT * FROM session_records",
        "SELECT * FROM session_titles",
    ]
    .iter()
    .flat_map(|sql| dump(&c, sql))
    .collect()
}

#[test]
fn a_cut_stage_b_is_done_again() {
    let whole = {
        let f = Fixture::new();
        old_store_here(&f);
        old_words_and_verdicts(&f);
        made(&f);
        stage_b(f.data.path(), &f.vault()).unwrap();
        carried(&f).len()
    };
    for point in [
        "legacy-added",
        "index-built",
        "cache-sealed",
        "legacy-folded",
    ] {
        let f = Fixture::new();
        old_store_here(&f);
        old_words_and_verdicts(&f);
        made(&f);
        cut_at(&f, "stage_b_child", point);
        assert_eq!(legacy_folded(&f), point == "legacy-folded", "{point}");
        assert_eq!(
            f.data.path().join(files::CACHE).exists(),
            matches!(point, "cache-sealed" | "legacy-folded"),
            "{point}"
        );

        stage_b(f.data.path(), &f.vault()).unwrap();

        assert_eq!(carried(&f).len(), whole, "{point}");
        assert!(legacy_folded(&f), "{point}");
        assert!(
            !names(f.data.path())
                .iter()
                .any(|n| n.contains(".upgrading") || n.contains(".building")),
            "{point}: {:?}",
            names(f.data.path())
        );
    }
}

/// The words and verdicts a `cache.db` has already taken are not taken from the copies again,
/// which would bring back what was removed since.
#[test]
fn a_cache_that_took_the_copies_takes_them_once() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    made(&f);
    stage_b(f.data.path(), &f.vault()).unwrap();
    cache_db(&f)
        .execute_batch(
            "DELETE FROM reflex_verdicts; DELETE FROM session_exchanges;
             DELETE FROM session_titles;",
        )
        .unwrap();
    let lost = || {
        brain_db(&f)
            .execute("DELETE FROM meta WHERE key = 'legacy_folded'", [])
            .unwrap()
    };
    lost();

    stage_b(f.data.path(), &f.vault()).unwrap();

    assert_eq!(carried(&f).len(), 0, "{:?}", carried(&f));
    assert!(legacy_folded(&f));

    // Nor after a later start has made the index again.
    cache_db(&f)
        .execute("DELETE FROM meta WHERE key = 'index_ready'", [])
        .unwrap();
    let carry: &upgrade::Carry = &carry_verdicts;
    upgrade::ready_with(
        f.data.path(),
        &f.vault(),
        now(),
        &[upgrade::ExtraFold {
            migrations: BRAIN_HOURS,
            carry_on_rebuild: None,
            legacy: None,
        }],
        &[upgrade::ExtraFold {
            migrations: CACHE_VERDICTS,
            carry_on_rebuild: Some(carry),
            legacy: None,
        }],
    )
    .unwrap();
    lost();
    stage_b(f.data.path(), &f.vault()).unwrap();
    assert_eq!(carried(&f).len(), 0, "{:?}", carried(&f));

    // Once it says it is done, a cache.db that is gone is not made from the copies.
    remove_db(&f.data.path().join(files::CACHE));
    stage_b(f.data.path(), &f.vault()).unwrap();
    assert!(!f.data.path().join(files::CACHE).exists());
}

/// A copy of a file no release wrote its count of steps in is kept, and read by nothing.
#[test]
fn stage_b_reads_no_copy_that_is_no_record() {
    let f = Fixture::new();
    old_store_here(&f);
    open(&f.data.path().join("transcripts.db"))
        .execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .unwrap();
    made(&f);
    assert!(newest_copy(&f, "transcripts.db").is_some());

    stage_b(f.data.path(), &f.vault()).unwrap();

    assert!(legacy_folded(&f));
}

/// A data folder as v0.13.2 leaves it after `transcripts reset`, reading switched on again and a
/// session deleted: its delete never opened the store set aside, which still holds the words.
#[test]
fn an_upgrade_takes_a_deleted_session_out_of_the_store_0_13_2_set_aside() {
    // A store whose writer was stopped keeps its last words in its log, which is renamed with it.
    for in_log in [false, true] {
        let f = Fixture::new();
        old_store_here(&f);
        drop(old(&f, "hours.db", 1));
        drop(old(&f, "activity.db", 5));
        drop(old_verdicts(&f));
        let said_before = old(&f, "transcripts.db", 2);
        said_before
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, in_log)
            .unwrap();
        said(&said_before, "u1", "s1", "/work/a", "the deleted quokka");
        said(&said_before, "u2", "s2", "/work/b", "a kept wombat");
        drop(said_before);
        let aside = "transcripts-set-aside-2026-11-20.db";
        let data = f.data.path();
        for end in ["", "-wal", "-shm"] {
            let from = data.join(format!("transcripts.db{end}"));
            if from.exists() {
                fs::rename(from, data.join(format!("{aside}{end}"))).unwrap();
            }
        }
        assert_eq!(data.join(format!("{aside}-wal")).exists(), in_log);
        // The new store, and what that release's delete writes to it of a session not read since.
        old(&f, "transcripts.db", 2)
            .execute_batch(
                "INSERT INTO tombstones(kind, value, made) VALUES ('record', 'u1', 1);
                 INSERT INTO tombstones(kind, value, made) VALUES ('session', 's1', 1);",
            )
            .unwrap();
        assert!(!holding(data, "quokka").is_empty());

        made(&f);
        stage_b(data, &f.vault()).unwrap();

        assert_eq!(holding(data, "quokka"), Vec::<PathBuf>::new(), "{in_log}");
        assert!(holding(data, "wombat").contains(&data.join(aside)));
    }
}

#[test]
fn a_delete_reaches_the_copies_byte_for_byte() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    hours_copy(&f, "Removed Client");
    made(&f);
    stage_b(f.data.path(), &f.vault()).unwrap();
    assert!(!holding(&archive(&f), "numbat").is_empty());
    assert!(!holding(&archive(&f), "Removed Client").is_empty());

    let mut s = sessions::Sessions::open(f.data.path(), now(), "1").unwrap();
    s.delete(
        &sessions::Which::Session("s3".into()),
        &Default::default(),
        now(),
    )
    .unwrap();
    scrub::in_every_target(f.data.path(), &["clients"], |c| {
        c.execute("DELETE FROM clients WHERE name = 'Removed Client'", [])
    })
    .unwrap();

    assert_eq!(holding(f.data.path(), "numbat"), Vec::<PathBuf>::new());
    assert_eq!(
        holding(f.data.path(), "Removed Client"),
        Vec::<PathBuf>::new()
    );
    assert!(!holding(&archive(&f), "quokka").is_empty());
}

/// What `retire` keeps of a file no release wrote its count of steps in is no record to bring a
/// lost `brain.db` back from.
#[test]
fn a_lost_brain_db_reads_no_copy_that_is_no_record() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    open(&f.data.path().join("activity.db"))
        .execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .unwrap();
    made(&f);
    assert!(newest_copy(&f, "activity.db").is_some());
    remove_db(&f.data.path().join(files::BRAIN));

    upgrade_all(&f);

    assert_eq!(column(&brain_db(&f), "SELECT id FROM vaults"), ["v1"]);
}

/// An upgraded folder whose `brain.db` is gone, with no daily copy: each record is a stub, and the
/// rows of `files` are in the archive alone.
fn lost_with_an_archive(files: &[&str]) -> Fixture {
    let f = Fixture::new();
    for file in files {
        match *file {
            _ if f.data.path().join(file).exists() => {}
            "store.db" => old_store_here(&f),
            file => drop(old(&f, file, 9)),
        }
    }
    made(&f);
    remove_db(&f.data.path().join(files::BRAIN));
    f
}

/// The records brain-index and `hours_namespace` fold. `brain-work` holds its own.
fn folded_here() -> impl Iterator<Item = &'static str> {
    files::TRUTH.into_iter().filter(|file| *file != files::WORK)
}

/// What a writer's start gives `brain.db` beside brain-index's own.
fn hours_namespace() -> [upgrade::ExtraFold<'static>; 1] {
    [upgrade::ExtraFold {
        migrations: BRAIN_HOURS,
        carry_on_rebuild: None,
        legacy: Some(HOURS),
    }]
}

/// The doors may write as soon as `brain.db` is there, so a lost one is not made from the notes
/// while an archive still holds its rows: a fold that fails leaves none.
#[test]
fn a_lost_brain_db_is_not_made_before_its_archive_is_folded() {
    for file in folded_here() {
        let f = lost_with_an_archive(&[file]);
        f.put(
            "a.md",
            "---\nid: 0190a000-0000-7000-8000-00000000000a\n---\nbody\n",
        );
        let start = || {
            upgrade::ready_with(f.data.path(), &f.vault(), now(), &hours_namespace(), &[]).map(drop)
        };
        let copy = newest_copy(&f, file).unwrap();
        let whole = fs::read(&copy).unwrap();
        break_index(&copy);

        let said = format!("{:#}", start().unwrap_err());

        assert!(said.contains("does not read whole"), "{file}: {said}");
        assert!(!f.data.path().join(files::BRAIN).exists(), "{file}: made");

        remove_db(&copy);
        fs::write(&copy, whole).unwrap();
        start().unwrap();
        let brain = brain_db(&f);
        for (of, rows) in [
            (
                "store.db",
                "SELECT value FROM meta WHERE key = 'share.offs'",
            ),
            ("hours.db", "SELECT id FROM clients"),
            ("transcripts.db", "SELECT folder FROM session_skips"),
            ("activity.db", "SELECT query FROM gaps"),
        ] {
            assert_eq!(
                column(&brain, rows).len(),
                usize::from(of == file),
                "{file}: {rows}"
            );
        }
        assert_eq!(
            column(&brain, "SELECT id FROM notes WHERE here"),
            ["0190a000-0000-7000-8000-00000000000a"],
            "{file}"
        );
        assert_eq!(column(&brain, "SELECT id FROM vaults").len(), 1, "{file}");
        assert!(
            paused(&brain),
            "{file}: what it fenced since is not said lost"
        );
    }
}

/// With no notes folder to read, the archive is all there is to bring a lost `brain.db` back from,
/// and the start that reads the notes goes on from it.
#[test]
fn a_lost_brain_db_is_brought_back_from_its_archive_with_no_notes_folder() {
    for file in folded_here() {
        let f = lost_with_an_archive(&[file, "hours.db"]);
        f.put("a.md", "body\n");

        upgrade::record_with(f.data.path(), now(), &hours_namespace()).unwrap();

        let clients = "SELECT id FROM clients";
        assert_eq!(column(&brain_db(&f), clients), ["c1"], "{file}");
        let vaults = column(&brain_db(&f), "SELECT id FROM vaults");
        assert_eq!(vaults.len(), usize::from(file == "store.db"), "{file}");

        upgrade::ready_with(f.data.path(), &f.vault(), now(), &hours_namespace(), &[]).unwrap();

        let brain = brain_db(&f);
        assert_eq!(column(&brain, clients), ["c1"], "{file}");
        assert_eq!(column(&brain, "SELECT id FROM vaults").len(), 1, "{file}");
        assert_eq!(column(&brain, "SELECT path FROM notes"), ["a.md"], "{file}");
    }
}

/// Windows refuses to move a folder another process is in; a link, which is never renamed, is
/// refused here the same way.
#[cfg(unix)]
#[test]
fn a_move_that_fails_is_tried_again() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    beside(&f);
    let elsewhere = tempfile::tempdir().unwrap();
    let hours = f.data.path().join("hours-copies");
    fs::remove_dir(&hours).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), &hours).unwrap();

    let err = format!("{:#}", retired(f.data.path()).unwrap_err());

    assert!(err.contains("moving hours-copies"), "{err}");
    fs::remove_file(&hours).unwrap();
    fs::create_dir(&hours).unwrap();
    upgrade_all(&f);
    assert!(!hours.exists());
}

/// An earlier release may make a missing file between the look and the stub.
#[test]
fn a_file_made_while_its_stub_is_placed_is_left_to_the_next_start() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    beside(&f);
    let other = Fixture::new();
    drop(old(&other, "hours.db", 1));
    let held = run(&f);
    let gate = other.data.path().join("gate");
    fs::write(&gate, b"").unwrap();
    let _gate = brain_platform::fs::gate_this_thread("BRAIN_TEST_STUB_GATE", &gate);
    let (waiting, made, to) = (
        gate.with_extension("waiting"),
        other.data.path().join("hours.db"),
        f.data.path().join("hours.db"),
    );
    let release = std::thread::spawn(move || {
        for _ in 0..1000 {
            if waiting.exists() {
                fs::copy(&made, &to).unwrap();
                fs::remove_file(&waiting).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the stub was placed with no gate");
    });

    let done = fold::retire(f.data.path(), held, now()).unwrap();

    release.join().unwrap();
    assert!(!done);
    assert_eq!(
        column(
            &open(&f.data.path().join("hours.db")),
            "SELECT name FROM clients"
        ),
        ["Client One"]
    );
    assert!(f.data.path().join("hours-copies").exists());
}

/// The look that finds no file is what says a log beside the name is stale; one made after it
/// is another's, and keeps its log.
#[test]
fn a_log_made_while_a_stub_is_placed_is_not_removed() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let held = run(&f);
    let gate = f.data.path().join("gate");
    fs::write(&gate, b"").unwrap();
    let _gate = brain_platform::fs::gate_this_thread("BRAIN_TEST_STUB_GATE", &gate);
    let (waiting, to) = (
        gate.with_extension("waiting"),
        f.data.path().join("hours.db"),
    );
    let release = std::thread::spawn(move || {
        for _ in 0..1000 {
            if waiting.exists() {
                let theirs = Connection::open(&to).unwrap();
                theirs
                    .execute_batch(
                        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
                         CREATE TABLE t(x); INSERT INTO t VALUES ('theirs')",
                    )
                    .unwrap();
                fs::remove_file(&waiting).unwrap();
                return theirs;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the stub was placed with no gate");
    });

    let done = fold::retire(f.data.path(), held, now()).unwrap();

    let _theirs = release.join().unwrap();
    assert!(!done);
    assert_eq!(
        column(&open(&f.data.path().join("hours.db")), "SELECT x FROM t"),
        ["theirs"]
    );
}

/// A cut or a refusal between the two leaves the file where the next start finds and says it.
#[test]
fn an_unreadable_cache_is_said_before_it_is_moved() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let held = run(&f);
    fs::write(
        f.data.path().join("verdicts.db"),
        "not a database ".repeat(400),
    )
    .unwrap();
    brain_db(&f)
        .execute_batch(
            "CREATE TRIGGER no BEFORE INSERT ON meta WHEN NEW.key LIKE 'notice.%'
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();

    fold::retire(f.data.path(), held, now()).unwrap_err();

    assert!(copies::set_aside(f.data.path(), "verdicts.db").is_empty());
    brain_db(&f).execute_batch("DROP TRIGGER no").unwrap();
    upgrade_all(&f);
    assert_eq!(notice(&f, store::LEGACY_UNREADABLE).len(), 1);
}

/// A file half built holds the words and can be large, so a failed Stage B takes it away.
#[test]
fn a_stage_b_that_fails_leaves_nothing_half_built() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    made(&f);
    fs::write(
        newest_copy(&f, "verdicts.db").unwrap(),
        "not a database ".repeat(400),
    )
    .unwrap();

    stage_b(f.data.path(), &f.vault()).unwrap_err();

    assert!(
        !names(f.data.path()).iter().any(|n| n.contains(".building")),
        "{:?}",
        names(f.data.path())
    );
}

/// A folder with no record of its own to fold still has its caches copied and stubbed.
#[test]
fn a_folder_with_only_caches_is_stubbed() {
    let f = Fixture::new();
    drop(old_verdicts(&f));

    upgrade_all(&f);

    assert!(newest_copy(&f, "verdicts.db").is_some());
    for name in NAMES {
        assert!(is_stub(&f.data.path().join(name)), "{name}");
    }

    // With no `brain.db` there is nowhere to say that verdicts cannot be read, and a `brain.db`
    // cut while first made says nothing of the caches.
    for brain in [None, Some("")] {
        let f = Fixture::new();
        fs::write(
            f.data.path().join("verdicts.db"),
            "not a database ".repeat(400),
        )
        .unwrap();
        if let Some(bytes) = brain {
            fs::write(f.data.path().join(files::BRAIN), bytes).unwrap();
        }

        upgrade_all(&f);

        assert_eq!(copies::set_aside(f.data.path(), "verdicts.db").len(), 1);
    }
}

/// Windows deletes a file in its own time, and another process may delete one in any.
#[test]
fn a_file_gone_before_its_lock_is_left_to_the_next_start() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    drop(old_verdicts(&f));
    let held = run(&f);
    let gate = f.vault.path().join("gate");
    fs::write(&gate, b"").unwrap();
    let _gate = brain_platform::fs::gate_this_thread("BRAIN_TEST_OPEN_EXISTING_GATE", &gate);
    let (waiting, verdicts) = (
        gate.with_extension("waiting"),
        f.data.path().join("verdicts.db"),
    );
    let release = std::thread::spawn(move || {
        for _ in 0..1000 {
            if waiting.exists() {
                remove_db(&verdicts);
                fs::remove_file(&waiting).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no file was locked with the gate there");
    });

    let done = fold::retire(f.data.path(), held, now()).unwrap();

    release.join().unwrap();
    assert!(!done);
    upgrade_all(&f);
    assert!(is_stub(&f.data.path().join("verdicts.db")));
}

#[test]
fn every_file_set_aside_is_named_once() {
    let f = Fixture::new();
    let garbage = "not a database ".repeat(400);
    drop(old(&f, "store.db", 3));
    fs::write(f.data.path().join("activity.db"), &garbage).unwrap();
    fs::write(f.data.path().join("verdicts.db"), &garbage).unwrap();
    // Said, then cut before the file is moved, so the next run says it again.
    cut(&f, "fold-committed");

    upgrade_all(&f);

    let said = notice(&f, "legacy_unreadable").remove(0);
    for file in ["activity.db", "verdicts.db"] {
        let sentence = format!("could not read {file},");
        assert_eq!(said.matches(&sentence).count(), 1, "{said}");
    }
}

/// A copy that does not read whole is not kept, and nothing is stubbed over its file.
#[test]
fn a_copy_that_does_not_read_whole_is_not_stubbed_over() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    let path = f.data.path().join("verdicts.db");
    // Two rows under one key, which a quick check passes and an integrity check does not.
    open(&path)
        .execute_batch(
            "CREATE TABLE meta(key TEXT, value TEXT);
             CREATE INDEX meta_key ON meta(key);
             INSERT INTO meta VALUES ('schema_version', '1'), ('schema_version', '1');
             PRAGMA writable_schema = ON;
             UPDATE sqlite_master SET sql = 'CREATE UNIQUE INDEX meta_key ON meta(key)'
             WHERE name = 'meta_key';",
        )
        .unwrap();

    let err = format!("{:#}", retired(f.data.path()).unwrap_err());

    assert!(err.contains("does not read whole"), "{err}");
    assert!(!is_stub(&path));
    assert_eq!(newest_copy(&f, "verdicts.db"), None);
}

/// Stage B takes what reads, whatever else is in a copy's place or in the cache it replaces.
#[test]
fn stage_b_passes_over_what_holds_nothing_for_it() {
    for case in [
        "an index copy that is no database",
        "an index copy with no vectors",
        "a cache that is no database",
        "a cache of verdicts alone",
    ] {
        let f = Fixture::new();
        old_store_here(&f);
        made(&f);
        let copy = archive(&f).join("index-2.db.9");
        let cache = f.data.path().join(files::CACHE);
        match case {
            "an index copy that is no database" => {
                fs::write(&copy, "not a database ".repeat(400)).unwrap();
            }
            "an index copy with no vectors" => {
                open(&copy).execute_batch("CREATE TABLE other(x)").unwrap();
            }
            "a cache that is no database" => {
                fs::write(&cache, "not a database ".repeat(400)).unwrap();
            }
            _ => drop(db::open(&cache, CACHE_VERDICTS, db::Durability::Normal).unwrap()),
        }

        stage_b(f.data.path(), &f.vault()).unwrap_or_else(|e| panic!("{case}: {e:#}"));

        assert!(legacy_folded(&f), "{case}");
    }
}

/// A build with no verdicts of its own, as a bundle's is, still takes the words.
#[test]
fn stage_b_takes_the_words_with_no_other_namespace() {
    let f = Fixture::new();
    old_store_here(&f);
    old_words_and_verdicts(&f);
    made(&f);

    fold::cache(f.data.path(), &f.vault(), now(), &[]).unwrap();

    assert_eq!(matching(&cache_db(&f), "quokka"), 1);
}

/// Numbers given out and all since removed are not given out again.
#[test]
fn the_numbers_of_verdicts_all_purged_are_not_given_out_again() {
    let f = Fixture::new();
    old_store_here(&f);
    old_verdicts(&f)
        .execute_batch("PRAGMA foreign_keys = ON; DELETE FROM verdicts")
        .unwrap();
    made(&f);

    stage_b(f.data.path(), &f.vault()).unwrap();

    assert_eq!(
        column(
            &cache_db(&f),
            "SELECT name || ' ' || seq FROM sqlite_sequence WHERE name = 'reflex_verdicts'"
        ),
        ["reflex_verdicts 2"]
    );
}

/// Only the index is made again from the notes: what an earlier release writes to another file
/// after Stage B is copied like the first time.
#[test]
fn verdicts_written_after_stage_b_are_copied_before_their_stub() {
    let f = Fixture::new();
    old_store_here(&f);
    drop(old_verdicts(&f));
    made(&f);
    stage_b(f.data.path(), &f.vault()).unwrap();
    go_back(&f);
    open(&f.data.path().join("verdicts.db"))
        .execute("UPDATE verdicts SET input_text = 'written since'", [])
        .unwrap();

    upgrade_all(&f);

    assert!(is_stub(&f.data.path().join("verdicts.db")));
    let copy = newest_copy(&f, "verdicts.db").unwrap();
    assert_eq!(
        column(&open(&copy), "SELECT input_text FROM verdicts"),
        ["written since"]
    );
}

/// What is left of an old folder, however little, is taken: its names get stubs.
#[test]
fn a_folder_with_only_a_marker_or_an_archive_is_stubbed() {
    for left in ["store.made", files::LEGACY_ARCHIVE] {
        let f = Fixture::new();
        if left == "store.made" {
            fs::write(f.data.path().join(left), b"").unwrap();
        } else {
            fs::create_dir(f.data.path().join(left)).unwrap();
        }

        upgrade_all(&f);

        for name in NAMES {
            assert!(is_stub(&f.data.path().join(name)), "{left}: {name}");
        }
    }
}

#[test]
fn a_start_leaves_a_small_stub_unwritten() {
    let f = Fixture::new();
    drop(old(&f, "store.db", 3));
    upgrade_all(&f);
    let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
    for name in NAMES {
        fs::File::options()
            .write(true)
            .open(f.data.path().join(name))
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }

    upgrade_all(&f);

    for name in NAMES {
        let written = fs::metadata(f.data.path().join(name))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(written, long_ago, "{name}");
    }
}

/// A namespace with two numbered tables, each with rows that refer to it.
const PAIRED_TABLES: &str = "
    CREATE TABLE lists(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE list_items(list INTEGER NOT NULL REFERENCES lists(id), text TEXT NOT NULL,
                            PRIMARY KEY (list, text));
    CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE tag_uses(tag INTEGER NOT NULL REFERENCES tags(id), text TEXT NOT NULL,
                          PRIMARY KEY (tag, text));";

/// Its legacy file counts its steps in `meta`, as every release's did.
const PAIRED_OLD: &db::Migrations = &db::Migrations {
    namespace: "paired_old",
    steps: &[(
        "0001_meta",
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('schema_version', '1');",
    )],
};

#[test]
fn a_number_moves_only_the_rows_that_refer_to_it() {
    let cache_steps = &db::Migrations {
        namespace: "paired",
        steps: &[("0001_paired", PAIRED_TABLES)],
    };
    let f = Fixture::new();
    old_store_here(&f);
    made(&f);
    let copy = archive(&f).join("paired.db.1");
    drop(db::open(&copy, PAIRED_OLD, db::Durability::Normal).unwrap());
    let c = open(&copy);
    c.execute_batch(PAIRED_TABLES).unwrap();
    c.execute_batch(
        "INSERT INTO lists VALUES (1, 'a'), (2, 'b'), (3, 'c');
         INSERT INTO list_items VALUES (1, 'of a'), (2, 'of b'), (3, 'of c');
         INSERT INTO tags VALUES (1, 'x');
         INSERT INTO tag_uses VALUES (1, 'of x');",
    )
    .unwrap();
    drop(c);
    let cache = f.data.path().join(files::CACHE);
    drop(db::open(&cache, cache_steps, db::Durability::Normal).unwrap());
    open(&cache)
        .execute_batch(
            "INSERT INTO lists VALUES (1, 'new'); INSERT INTO list_items VALUES (1, 'of new');",
        )
        .unwrap();
    let carry: &upgrade::Carry = &|from, to| {
        to.execute_batch("INSERT INTO lists VALUES (1, 'new')")?;
        for text in column(from, "SELECT text FROM list_items") {
            to.execute("INSERT INTO list_items VALUES (1, ?1)", [text])?;
        }
        Ok(())
    };
    let tables = [
        ("lists", "lists"),
        ("list_items", "list_items"),
        ("tags", "tags"),
        ("tag_uses", "tag_uses"),
    ];

    fold::cache(
        f.data.path(),
        &f.vault(),
        now(),
        &[upgrade::ExtraFold {
            migrations: cache_steps,
            carry_on_rebuild: Some(carry),
            legacy: Some(Legacy {
                file: "paired.db",
                steps: PAIRED_OLD,
                copies: None,
                made: None,
                tables: &tables,
            }),
        }],
    )
    .unwrap();

    let c = cache_db(&f);
    assert_eq!(
        column(
            &c,
            "SELECT l.name || '/' || i.text FROM lists l JOIN list_items i ON i.list = l.id
             ORDER BY l.id"
        ),
        ["new/of new", "a/of a", "b/of b", "c/of c"]
    );
    assert_eq!(
        column(
            &c,
            "SELECT t.id || t.name || '/' || u.text FROM tags t JOIN tag_uses u ON u.tag = t.id"
        ),
        ["1x/of x"]
    );
}
