//! Stage A of the upgrade: the records of a release before `brain.db` folded into it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use brain_index::fold::{self, Held, Legacy};
use brain_index::{Index, activity, copies, db, files, scrub, sessions, store, upgrade};
use rusqlite::Connection;

use crate::{Fixture, now};

// brain-index cannot depend on brain-hours, so its steps are read from where it keeps them.
const LEGACY_HOURS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours",
        include_str!("../../../brain-hours/migrations/0001_hours.sql"),
    )],
};
const BRAIN_HOURS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours_truth",
        include_str!("../../../brain-hours/migrations/brain_hours/0001_hours_truth.sql"),
    )],
};
const HOURS: Legacy<'static> = Legacy {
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
    fold::truth(data, now(), &brain(), &legacy())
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

fn column(c: &Connection, sql: &str) -> Vec<String> {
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

const ALL_FOLDED: [&str; 4] = [
    "folded:activity.db",
    "folded:hours.db",
    "folded:store.db",
    "folded:transcripts.db",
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
    program
        .args(["fold::fold_child", "--exact", "--ignored", "--nocapture"])
        .env("BRAIN_TEST_DATA", f.data.path())
        .output()
        .unwrap()
}

/// Runs the fold in a child that `point` stops.
fn cut(f: &Fixture, point: &str) {
    let out = child(
        Command::new(std::env::current_exe().unwrap()).env("BRAIN_TEST_ABORT_AT", point),
        f,
    );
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

    let held = run(&f);

    let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(read, ["activity.db"]);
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

/// A name that cannot be read when `brain.db` is made may hold records, so it is not marked.
#[test]
fn a_fresh_record_beside_an_unreadable_file_marks_nothing_folded() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    fs::write(
        f.data.path().join("activity.db"),
        "not a database ".repeat(400),
    )
    .unwrap();
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();
    assert_eq!(folded(&f), Vec::<String>::new());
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

fn paused(c: &Connection) -> bool {
    !column(c, "SELECT value FROM session_meta WHERE key = 'paused'").is_empty()
}

fn shared(c: &Connection) -> Option<String> {
    c.query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap()
}

/// Overwrites the first page of `table` in the database at `path`, so SQLite reads the rest of
/// the file and not it.
fn break_table(path: &Path, table: &str) {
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
fn break_a_page(path: &Path) {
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

        let held = run(&f);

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
        let today = day(now());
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
fn a_restore_with_no_copy_to_date_it_opens_the_gap_today() {
    let f = Fixture::new();
    let garbage = "not a database ".repeat(400);
    fs::write(f.data.path().join("activity.db"), garbage).unwrap();
    fs::write(f.data.path().join("brain.db.unreadable-1"), "gone").unwrap();

    drop(run(&f));

    let today = now().to_zoned(jiff::tz::TimeZone::system()).date();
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

    drop(run(&f));
    let today = now().to_zoned(jiff::tz::TimeZone::system()).date();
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
        of("session_meta", " WHERE key IN ('switch', 'paused')"),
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
