//! The look before the first upgrade: a folder of an earlier release starts when it is plainly
//! healthy, and is otherwise refused as it was.

use std::fs;
use std::path::Path;

use brain_index::db::{self, Durability};
use brain_index::fold::{self, Legacy};
use brain_index::store::Updating;
use brain_index::upgrade::ready;
use brain_index::{files, sessions};
use rusqlite::Connection;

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
    let cases: [(&str, &str, Plant); 11] = [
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

#[test]
fn a_healthy_folder_of_an_earlier_release_is_folded() {
    let cases: [(&str, Plant); 5] = [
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

/// A refused folder may leave folders out of past sessions, so no reader may take it that none
/// is.
#[test]
fn folders_left_out_are_not_read_as_none_before_the_upgrade() {
    for record in [fold::TRANSCRIPTS, fold::STORE] {
        let f = Fixture::new();
        released(&f, &record);
        let err = sessions::skipped_in(f.data.path()).expect_err(record.file);
        assert!(err.is::<Updating>(), "{}: {err:#}", record.file);
    }
    let f = Fixture::new();
    assert!(sessions::skipped_in(f.data.path()).unwrap().is_empty());
}
