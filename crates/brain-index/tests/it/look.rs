//! The look before the first upgrade: a folder of an earlier release starts when it is plainly
//! healthy, and is otherwise refused as it was.

use std::fs;
use std::path::Path;

use brain_index::db::{self, Durability};
use brain_index::fold::{self, Legacy};
use brain_index::store::Updating;
use brain_index::upgrade::{ExtraFold, ready, ready_with};
use brain_index::{copies, files, look, sessions};
use rusqlite::Connection;

use crate::fold::{BRAIN_HOURS, HOURS, break_a_page, column};
use crate::{Fixture, now};

const RECORDS: [Legacy<'static>; 3] = [fold::STORE, fold::TRANSCRIPTS, fold::ACTIVITY];

/// `legacy`'s file as the last release before `brain.db` made it, closed.
fn released(f: &Fixture, legacy: &Legacy<'_>) {
    let path = f.data.path().join(legacy.file);
    drop(db::open(&path, legacy.steps, Durability::Full).unwrap());
}

fn sql(f: &Fixture, file: &str, sql: &str) {
    Connection::open(f.data.path().join(file))
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

fn put(f: &Fixture, name: &str, bytes: &[u8]) {
    let path = f.data.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Every file of the data folder and what it holds, less the logs a read may make.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with("-wal") || name.ends_with("-shm") {
            continue;
        }
        if path.is_dir() {
            let inside = snapshot(&path);
            out.extend(inside.into_iter().map(|(n, b)| (format!("{name}/{n}"), b)));
            out.push((format!("{name}/"), Vec::new()));
        } else {
            out.push((name, fs::read(&path).unwrap()));
        }
    }
    out.sort();
    out
}

type Plant = fn(&Fixture);

#[test]
fn a_folder_with_a_fault_is_refused_by_name_and_left_as_it_was() {
    let cases: [(&str, &str, Plant); 21] = [
        ("junk", "not-a-database in store.db", |f| {
            put(f, files::STORE, &b"not a database ".repeat(400));
        }),
        ("newer", "steps-newer in store.db", |f| {
            released(f, &fold::STORE);
            sql(
                f,
                files::STORE,
                "UPDATE meta SET value = '4' WHERE key = 'schema_version'",
            );
        }),
        ("a step unknown", "steps-newer in store.db", |f| {
            released(f, &fold::STORE);
            sql(
                f,
                files::STORE,
                "UPDATE schema_migrations SET id = '0000_later'
                 WHERE id = (SELECT min(id) FROM schema_migrations)",
            );
        }),
        ("table", "table-missing in activity.db", |f| {
            released(f, &fold::ACTIVITY);
            sql(f, files::ACTIVITY, "DROP TABLE gaps");
        }),
        ("index", "file-damaged in activity.db", |f| {
            released(f, &fold::ACTIVITY);
            sql(
                f,
                files::ACTIVITY,
                "CREATE TABLE junk(a, b);
                 CREATE INDEX junk_i ON junk(a);
                 INSERT INTO junk VALUES (1, 2);
                 PRAGMA writable_schema = ON;
                 UPDATE sqlite_master SET sql = 'CREATE INDEX junk_i ON junk(b)'
                 WHERE name = 'junk_i';",
            );
        }),
        ("marker", "record-gone in store.db", |f| {
            put(f, files::MADE, b"");
        }),
        ("emptied", "record-gone in store.db", |f| {
            put(f, files::STORE, b"");
            put(f, "store-copies/1.2026-12-01.db", b"");
        }),
        ("uncounted", "no-step-count in transcripts.db", |f| {
            sql(f, files::TRANSCRIPTS, "CREATE TABLE t(x)");
        }),
        ("no step run", "no-step-count in store.db", |f| {
            released(f, &fold::STORE);
            sql(
                f,
                files::STORE,
                "UPDATE meta SET value = '0' WHERE key = 'schema_version'",
            );
        }),
        ("a null count", "no-step-count in store.db", |f| {
            sql(
                f,
                files::STORE,
                "CREATE TABLE meta(key, value); INSERT INTO meta VALUES ('schema_version', NULL);",
            );
        }),
        ("a count kept as a number", "steps-newer in store.db", |f| {
            sql(
                f,
                files::STORE,
                "CREATE TABLE meta(key, value); INSERT INTO meta VALUES ('schema_version', 9);",
            );
        }),
        ("work", "work-not-folded in work.db", |f| {
            sql(
                f,
                "work.db",
                "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);",
            );
        }),
        ("work copies", "work-not-folded in work-copies", |f| {
            fs::create_dir(f.data.path().join("work-copies")).unwrap();
            sql(
                f,
                "work-copies/1.2026-12-01.db",
                "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);",
            );
        }),
        (
            "junk work copy",
            "not-a-database in work-copies/2.2026-12-02.db",
            |f| {
                put(f, "work-copies/1.2026-12-01.db", b"");
                let junk = b"not a database ".repeat(400);
                put(f, "work-copies/2.2026-12-02.db", &junk);
            },
        ),
        (
            "damaged work copy, empty graph",
            "file-damaged in work-copies/1.2026-12-01.db",
            |f| {
                put(f, "work.db", b"");
                fs::create_dir(f.data.path().join("work-copies")).unwrap();
                let copy = "work-copies/1.2026-12-01.db";
                sql(f, copy, "CREATE TABLE work_nodes(id);");
                break_a_page(&f.data.path().join(copy));
            },
        ),
        (
            "junk work copy beside a set aside graph",
            "not-a-database in work-copies/1.2026-12-01.db",
            |f| {
                put(f, "work.db.unreadable-1", b"junk");
                let junk = b"not a database ".repeat(400);
                put(f, "work-copies/1.2026-12-01.db", &junk);
            },
        ),
        (
            "work aside",
            "work-not-folded in work.db.unreadable-1 (",
            |f| {
                put(f, "work.db.unreadable-1", b"junk");
            },
        ),
        (
            "work aside, empty graph",
            "work-not-folded in work.db.unreadable-1 (",
            |f| {
                sql(f, "work.db", "CREATE TABLE work_nodes(id)");
                sql(
                    f,
                    "work.db.unreadable-1",
                    "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);",
                );
            },
        ),
        (
            "junk work aside, empty graph",
            "work-not-folded in work.db.unreadable-1 (",
            |f| {
                sql(f, "work.db", "CREATE TABLE work_nodes(id)");
                put(f, "work.db.unreadable-1", b"junk");
            },
        ),
        ("cut short", "not-a-database in activity.db", |f| {
            cut_store(f);
            put(f, files::ACTIVITY, &b"not a database ".repeat(400));
        }),
        ("one of several", "not-a-database in activity.db", |f| {
            released(f, &fold::STORE);
            put(f, files::ACTIVITY, &b"not a database ".repeat(400));
        }),
    ];
    for (what, fault, plant) in cases {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        plant(&f);
        let before = snapshot(f.data.path());
        let err = ready(f.data.path(), &f.vault(), now()).expect_err(what);
        let said = format!("{err:#}");
        assert!(said.contains(fault), "{what}: {said}");
        assert_eq!(snapshot(f.data.path()), before, "{what}");
    }
}

/// The old release restores a record from its daily copies, so with none it is not promised to: it
/// starts a new one from the notes.
#[test]
fn the_old_release_is_named_only_where_it_has_a_copy_to_restore() {
    let promise = "it restores the record";
    let anew = "install brain 0.14.1 over this folder and let it start once: it starts a new record \
                from the notes";
    for (copy, promised) in [(false, false), (true, true)] {
        let f = Fixture::new();
        put(&f, files::MADE, b"");
        if copy {
            put(&f, "store-copies/1.2026-12-01.db", b"");
        }
        let err = ready(f.data.path(), &f.vault(), now()).unwrap_err();
        let said = format!("{err:#}");
        assert!(said.contains("record-gone in store.db"), "{said}");
        assert_eq!(said.contains(promise), promised, "{said}");
        assert_eq!(said.contains("no daily copy"), !promised, "{said}");
        assert_eq!(said.contains(anew), !promised, "{said}");
    }
}

/// No notes hold hours, so the old release is not named for them: their marker is what refuses.
#[test]
fn a_folder_refused_for_hours_with_no_copy_starts_once_their_marker_is_moved_out() {
    let hours = [ExtraFold {
        migrations: BRAIN_HOURS,
        carry_on_rebuild: None,
        legacy: Some(HOURS),
    }];
    for emptied in [false, true] {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        released(&f, &fold::STORE);
        put(&f, files::HOURS_MADE, b"");
        if emptied {
            put(&f, files::HOURS, b"");
        }
        let start = || ready_with(f.data.path(), &f.vault(), now(), &hours, &[]);

        let said = format!("{:#}", start().expect_err("hours are gone"));

        assert!(said.contains("record-gone in hours.db"), "{said}");
        assert!(said.contains("no daily copy"), "{said}");
        assert!(
            said.contains("move hours.made out of the folder and brain starts"),
            "{said}"
        );
        assert!(!said.contains("0.14.1"), "{said}");

        fs::remove_file(f.data.path().join(files::HOURS_MADE)).unwrap();
        start().expect("a start with no marker");
        assert_eq!(f.fts("alpha"), ["a.md"]);
    }
}

/// The one file that keeps the folder from starting is a graph set aside, so it is the one named, and
/// moving it out is all that is asked.
#[test]
fn a_folder_refused_for_a_graph_set_aside_starts_once_that_file_is_moved_out() {
    let aside = "work.db.unreadable-1700000000";
    let junk: Plant = |f| put(f, "work.db.unreadable-1700000000", b"junk");
    let nodes: Plant = |f| {
        sql(
            f,
            "work.db.unreadable-1700000000",
            "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);",
        );
    };
    let cases: [(&str, Plant, &str); 2] = [
        ("junk", junk, "cannot be read"),
        ("one that holds a node", nodes, "1 nodes"),
    ];
    for (what, plant, why) in cases {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        released(&f, &fold::STORE);
        put(&f, "work.db", b"");
        put(&f, "work.db.unreadable-1600000000", b"");
        plant(&f);

        let err = ready(f.data.path(), &f.vault(), now()).expect_err(what);

        let said = format!("{err:#}");
        for words in [
            format!("in {aside} ("),
            why.to_string(),
            "move that file out of the folder and brain starts".to_string(),
        ] {
            assert!(said.contains(&words), "{what}: {said}");
        }
        for other in ["in work.db (", "1600000000", "work-copies"] {
            assert!(!said.contains(other), "{what}: {said}");
        }

        let out = tempfile::tempdir().unwrap();
        fs::copy(f.data.path().join(aside), out.path().join(aside)).unwrap();
        fs::remove_file(f.data.path().join(aside)).unwrap();
        ready(f.data.path(), &f.vault(), now()).expect(what);
        assert_eq!(f.fts("alpha"), ["a.md"], "{what}");
    }
}

/// Every file to move is named, beside the copies that refuse the folder on their own.
#[test]
fn each_graph_set_aside_is_named_beside_the_copies() {
    let f = Fixture::new();
    let node = "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);";
    fs::create_dir(f.data.path().join("work-copies")).unwrap();
    sql(&f, "work-copies/1.2026-12-01.db", node);
    put(&f, "work.db.unreadable-1", b"junk");
    sql(&f, "work.db.unreadable-2", node);

    let err = ready(f.data.path(), &f.vault(), now()).expect_err("three that may hold work");

    let said = format!("{err:#}");
    for place in [
        "work-copies",
        "work.db.unreadable-1",
        "work.db.unreadable-2",
    ] {
        let fault = format!("work-not-folded in {place} (");
        assert!(said.contains(&fault), "{said}");
    }
}

/// A store in the middle of a write that brain never finished: pages of it are in the file, and
/// its journal says how to take them back.
fn cut_store(f: &Fixture) {
    released(f, &fold::STORE);
    let from = f.data.path().join("writing.db");
    let store = f.data.path().join(files::STORE);
    fs::rename(&store, &from).unwrap();
    let conn = Connection::open(&from).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = DELETE;
         INSERT INTO meta VALUES ('kept', 'before the write');
         CREATE TABLE bulk(x);
         PRAGMA cache_size = 1;
         BEGIN;
         UPDATE meta SET value = 'never finished' WHERE key = 'kept';
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50)
         INSERT INTO bulk SELECT zeroblob(5000) FROM n;",
    )
    .unwrap();
    for end in ["", "-journal"] {
        fs::copy(
            format!("{}{end}", from.display()),
            format!("{}{end}", store.display()),
        )
        .unwrap();
    }
    drop(conn);
    for end in ["", "-journal", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", from.display()));
    }
    // Only a reader that may write can take the pages back.
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let read = Connection::open_with_flags(&store, flags).unwrap();
    let e = read
        .query_row("SELECT count(*) FROM meta", [], |r| r.get::<_, i64>(0))
        .unwrap_err();
    assert_eq!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::ReadOnly));
}

/// A process killed in a write leaves a journal, which the look rolls back in a copy of its own.
#[test]
fn a_store_cut_short_in_a_write_is_rolled_back_and_folded() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    cut_store(&f);

    ready(f.data.path(), &f.vault(), now()).unwrap();

    let brain = Connection::open(f.data.path().join(files::BRAIN)).unwrap();
    let kept = column(&brain, "SELECT value FROM meta WHERE key = 'kept'");
    assert_eq!(kept, ["before the write"]);
    assert!(!f.data.path().join(files::LOOK_COPIES).exists());
    assert_eq!(f.fts("alpha"), ["a.md"]);
}

/// A look cut short leaves its copies, which the next one takes away before it makes its own.
#[test]
fn what_a_cut_look_copied_is_taken_away() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    cut_store(&f);
    put(&f, "look-copies/store.db", b"cut short");

    ready(f.data.path(), &f.vault(), now()).unwrap();

    assert!(!f.data.path().join(files::LOOK_COPIES).exists());
}

/// The names in `f`'s data folder, logs with them.
fn every_name(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(f.data.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// One damaged page is enough, in each record brain-index folds, with the other two whole. A
/// release that closed its files left no log beside them, and the look leaves none either.
#[test]
fn a_damaged_page_in_any_record_refuses_the_folder() {
    for damaged in &RECORDS {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        for record in &RECORDS {
            released(&f, record);
        }
        break_a_page(&f.data.path().join(damaged.file));
        for record in &RECORDS {
            for end in ["-wal", "-shm"] {
                let _ = fs::remove_file(f.data.path().join(format!("{}{end}", record.file)));
            }
        }
        let before = (every_name(&f), snapshot(f.data.path()));
        let err = ready(f.data.path(), &f.vault(), now()).expect_err(damaged.file);
        let refused = err.downcast_ref::<look::Refused>().expect(damaged.file);
        let named: Vec<(&str, &str)> = refused
            .0
            .iter()
            .map(|fault| (fault.name, &*fault.file))
            .collect();
        assert_eq!(named, [("file-damaged", damaged.file)]);
        let after = (every_name(&f), snapshot(f.data.path()));
        assert_eq!(after.0, before.0, "{}", damaged.file);
        assert_eq!(after, before, "{}", damaged.file);
    }
}

/// A file another program holds says nothing of what is in it: the start fails with nothing
/// changed and calls it no fault, and the next one goes on.
#[test]
fn a_busy_file_is_no_fault_and_the_next_start_takes_it() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    for record in &RECORDS {
        released(&f, record);
    }
    let holder = Connection::open(f.data.path().join(files::ACTIVITY)).unwrap();
    holder
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE")
        .unwrap();
    let before = snapshot(f.data.path());

    let err = ready(f.data.path(), &f.vault(), now()).unwrap_err();

    assert!(!err.is::<look::Refused>(), "{err:#}");
    assert!(
        format!("{err:#}").contains("could not look at activity.db and has changed nothing"),
        "{err:#}"
    );
    assert_eq!(snapshot(f.data.path()), before);
    drop(holder);
    ready(f.data.path(), &f.vault(), now()).unwrap();
    assert_eq!(f.fts("alpha"), ["a.md"]);
}

/// What brain cannot reach is not called damaged, and nothing is made beside it.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_reached_is_no_fault() {
    let cases: [(&str, &str, Plant); 3] = [
        ("a folder", files::STORE, |f| {
            fs::create_dir(f.data.path().join(files::STORE)).unwrap();
            put(f, "store.db/inside", b"x");
        }),
        ("a link to nothing", "work.db", |f| {
            let data = f.data.path();
            std::os::unix::fs::symlink(data.join("none"), data.join("work.db")).unwrap();
        }),
        ("a link", files::STORE, |f| {
            released(f, &fold::STORE);
            let (at, to) = (f.data.path().join(files::STORE), f.data.path().join("real"));
            fs::rename(&at, &to).unwrap();
            std::os::unix::fs::symlink(&to, &at).unwrap();
        }),
    ];
    for (what, file, plant) in cases {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        plant(&f);
        let before = every_name(&f);
        let err = ready(f.data.path(), &f.vault(), now()).expect_err(what);
        assert!(!err.is::<look::Refused>(), "{what}: {err:#}");
        assert!(
            format!("{err:#}").contains(&format!("could not look at {file}")),
            "{what}: {err:#}"
        );
        assert_eq!(every_name(&f), before, "{what}");
    }
}

/// A mode that keeps brain from writing or reading its own file is put right, not refused.
#[cfg(unix)]
#[test]
fn a_store_of_any_mode_is_made_private_and_folded() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [0o400, 0o000] {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        released(&f, &fold::STORE);
        sql(
            &f,
            files::STORE,
            "INSERT INTO meta VALUES ('kept', 'by the old store')",
        );
        let store = f.data.path().join(files::STORE);
        for end in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{end}", store.display()));
        }
        fs::set_permissions(&store, fs::Permissions::from_mode(mode)).unwrap();

        ready(f.data.path(), &f.vault(), now()).unwrap_or_else(|e| panic!("{mode:o}: {e:#}"));

        let brain = Connection::open(f.data.path().join(files::BRAIN)).unwrap();
        let kept = column(&brain, "SELECT value FROM meta WHERE key = 'kept'");
        assert_eq!(kept, ["by the old store"], "{mode:o}");
        // Its stub is brain's own file, which root's leave to write any file does not hide.
        let now = fs::metadata(&store).unwrap().permissions().mode() & 0o777;
        assert_eq!(now, 0o600, "{mode:o}");
        assert_eq!(f.fts("alpha"), ["a.md"], "{mode:o}");
    }
}

/// A log no one may read keeps SQLite from its file as much as the file's own mode does. Root reads
/// any file, so only another user sees this fail.
#[cfg(unix)]
#[test]
fn a_store_whose_log_may_not_be_read_is_folded() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    released(&f, &fold::STORE);
    let store = f.data.path().join(files::STORE);
    let writer = Connection::open(&store).unwrap();
    writer
        .set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )
        .unwrap();
    writer
        .execute_batch("INSERT INTO meta VALUES ('kept', 'in the log')")
        .unwrap();
    drop(writer);
    let log = f.data.path().join(format!("{}-wal", files::STORE));
    assert!(fs::metadata(&log).unwrap().len() > 0);
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();

    ready(f.data.path(), &f.vault(), now()).unwrap();

    let brain = Connection::open(f.data.path().join(files::BRAIN)).unwrap();
    let kept = column(&brain, "SELECT value FROM meta WHERE key = 'kept'");
    assert_eq!(kept, ["in the log"]);
}

#[test]
fn a_healthy_folder_of_an_earlier_release_is_folded() {
    let cases: [(&str, Plant); 10] = [
        ("names that are no work copy's", |f| {
            released(f, &fold::STORE);
            put(f, "work-copies/old/x", b"x");
            sql(
                f,
                "work-copies/mine.db",
                "CREATE TABLE work_nodes(id); INSERT INTO work_nodes VALUES (1);",
            );
        }),
        ("a copies folder with no copy", |f| {
            released(f, &fold::ACTIVITY);
            put(f, "store-copies/.DS_Store", b"x");
        }),
        ("a journal of a work graph set aside", |f| {
            released(f, &fold::STORE);
            put(f, "work.db.unreadable-1-journal", b"junk");
        }),
        ("an empty work graph set aside", |f| {
            released(f, &fold::STORE);
            sql(f, "work.db", "CREATE TABLE work_nodes(id)");
            put(f, "work.db.unreadable-1", b"");
            sql(f, "work.db.unreadable-2", "CREATE TABLE work_nodes(id)");
        }),
        ("what is no work copy", |f| {
            released(f, &fold::STORE);
            put(f, "work-copies/1.2026-12-01.db", b"");
            for name in [
                ".DS_Store",
                "2.2026-12-02.db.tmp.1",
                "1.2026-12-01.db-wal",
                "mine.db",
                "2.old.db",
            ] {
                put(f, &format!("work-copies/{name}"), b"cut short");
            }
        }),
        ("every record", |f| {
            for record in &RECORDS {
                released(f, record);
            }
        }),
        ("before the store", |f| {
            released(f, &fold::ACTIVITY);
            released(f, &fold::TRANSCRIPTS);
        }),
        ("empty files", |f| {
            put(f, files::ACTIVITY, b"");
            put(f, "work.db", b"");
        }),
        ("an empty copies folder", |f| {
            fs::create_dir(f.data.path().join(files::COPIES)).unwrap();
        }),
        ("a work graph with no node", |f| {
            released(f, &fold::STORE);
            sql(f, "work.db", "CREATE TABLE work_nodes(id)");
        }),
    ];
    for (what, plant) in cases {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        plant(&f);
        ready(f.data.path(), &f.vault(), now()).expect(what);
        assert!(f.data.path().join(files::BRAIN_MADE).exists(), "{what}");
        assert_eq!(f.fts("alpha"), ["a.md"], "{what}");
    }
}

/// A folder that had its upgrade is not looked at again, whatever stands under an old name.
#[test]
fn an_upgraded_folder_that_lost_its_record_is_not_looked_at() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    released(&f, &fold::STORE);
    ready(f.data.path(), &f.vault(), now()).unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(f.data.path().join(format!("{}{end}", files::BRAIN)));
    }
    put(&f, "work.db.unreadable-1", b"junk");
    ready(f.data.path(), &f.vault(), now()).unwrap();
    assert_eq!(f.fts("alpha"), ["a.md"]);
}

/// The notes are still there, so a stub that no longer reads does not keep the record from being
/// made again from them: it is set aside.
#[test]
fn an_upgraded_folder_that_lost_its_record_and_whose_stub_is_damaged_starts() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    released(&f, &fold::STORE);
    ready(f.data.path(), &f.vault(), now()).unwrap();
    for name in [files::BRAIN, files::STORE] {
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(f.data.path().join(format!("{name}{end}")));
        }
    }
    let _ = fs::remove_dir_all(f.data.path().join(files::BRAIN_COPIES));
    let junk = b"not a database ".repeat(400);
    put(&f, files::STORE, &junk);

    ready(f.data.path(), &f.vault(), now()).unwrap();

    assert_eq!(f.fts("alpha"), ["a.md"]);
    let aside = copies::set_aside(f.data.path(), files::STORE);
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(fs::read(f.data.path().join(&aside[0])).unwrap(), junk);
}

/// Every read of what the person chose says a writer has still to take `f`'s record.
fn awaited(f: &Fixture, what: &str) {
    let err = sessions::skipped_in(f.data.path()).expect_err(what);
    assert!(err.is::<Updating>(), "{what}: {err:#}");
    let err = sessions::recorded(f.data.path()).expect_err(what);
    assert!(err.is::<Updating>(), "{what}: {err:#}");
}

/// A refused folder may leave folders out of past sessions, or have them off, so no reader may
/// take it that nothing was chosen.
#[test]
fn what_was_chosen_is_not_read_as_nothing_before_the_upgrade() {
    for record in [fold::TRANSCRIPTS, fold::STORE] {
        let f = Fixture::new();
        released(&f, &record);
        awaited(&f, record.file);
    }
    // Nor one whose sessions and store are gone, which shows only by what stands beside them.
    for sign in [
        files::HOURS,
        files::ACTIVITY,
        files::MADE,
        files::HOURS_MADE,
        "work.db",
        "work.db.unreadable-1",
        // A start cut before its marker, or a marker lost since.
        files::BRAIN,
        "brain-copies/1.2026-12-01.db",
    ] {
        let f = Fixture::new();
        put(&f, sign, b"");
        awaited(&f, sign);
    }
    let f = Fixture::new();
    assert!(sessions::recorded(f.data.path()).unwrap().is_none());
    assert!(sessions::skipped_in(f.data.path()).unwrap().is_empty());
}
