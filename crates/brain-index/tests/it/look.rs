//! The look before the first upgrade: a folder of an earlier release starts when it is plainly
//! healthy, and is otherwise refused as it was.

use std::fs;
use std::path::Path;

use brain_index::db::{self, Durability};
use brain_index::fold::{self, Legacy};
use brain_index::store::Updating;
use brain_index::upgrade::ready;
use brain_index::{files, look, sessions};
use rusqlite::Connection;

use crate::fold::{break_a_page, column};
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
    let cases: [(&str, &str, Plant); 14] = [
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
        ("work aside", "work-not-folded in work.db", |f| {
            put(f, "work.db.unreadable-1", b"junk");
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
    let cases: [(&str, Plant); 2] = [
        ("a folder", |f| {
            fs::create_dir(f.data.path().join(files::STORE)).unwrap();
            put(f, "store.db/inside", b"x");
        }),
        ("a link", |f| {
            released(f, &fold::STORE);
            let (at, to) = (f.data.path().join(files::STORE), f.data.path().join("real"));
            fs::rename(&at, &to).unwrap();
            std::os::unix::fs::symlink(&to, &at).unwrap();
        }),
    ];
    for (what, plant) in cases {
        let f = Fixture::new();
        f.put("a.md", "alpha\n");
        plant(&f);
        let before = snapshot(f.data.path());
        let err = ready(f.data.path(), &f.vault(), now()).expect_err(what);
        assert!(!err.is::<look::Refused>(), "{what}: {err:#}");
        assert!(
            format!("{err:#}").contains("could not look at store.db"),
            "{what}: {err:#}"
        );
        assert_eq!(snapshot(f.data.path()), before, "{what}");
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

#[test]
fn a_healthy_folder_of_an_earlier_release_is_folded() {
    let cases: [(&str, Plant); 6] = [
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
