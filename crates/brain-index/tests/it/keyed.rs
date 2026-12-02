use std::fs;

use brain_index::db::{open, open_keyed, open_readonly};

const KEY: [u8; 32] = [7; 32];
const OTHER: [u8; 32] = [9; 32];
const SCHEMA: &[&str] = &[
    "CREATE TABLE t(v TEXT NOT NULL); CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
];
const CANARY: &str = "canary-9f3a7c1e-visible-text";

fn bytes_of(dir: &std::path::Path) -> Vec<u8> {
    let mut all = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        all.extend(fs::read(e.unwrap().path()).unwrap());
    }
    all
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn keyed_open_order() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("s").join("s.db");
    let c = open_keyed(&path, SCHEMA, &KEY).unwrap();
    c.execute("INSERT INTO t VALUES ('x')", []).unwrap();
    drop(c);
    let c = open_keyed(&path, SCHEMA, &KEY).unwrap();
    let v: String = c.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(v, "x");
}

#[test]
fn wrong_key_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("s.db");
    drop(open_keyed(&path, SCHEMA, &KEY).unwrap());
    let err = open_keyed(&path, SCHEMA, &OTHER).unwrap_err();
    assert!(format!("{err:#}").contains("s.db"), "{err:#}");
}

#[test]
fn plain_open_of_keyed_file_fails() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("s.db");
    drop(open_keyed(&path, SCHEMA, &KEY).unwrap());
    assert!(open(&path, SCHEMA).is_err());
}

#[test]
fn screen_file_holds_no_plain_bytes() {
    let keyed = tempfile::tempdir().unwrap();
    let c = open_keyed(&keyed.path().join("s.db"), SCHEMA, &KEY).unwrap();
    c.execute("INSERT INTO t VALUES (?1)", [CANARY]).unwrap();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    assert!(!contains(&bytes_of(keyed.path()), CANARY));
    drop(c);
    assert!(!contains(&bytes_of(keyed.path()), CANARY));

    // The same insert into a plain database is visible, so the check above can fail.
    let plain = tempfile::tempdir().unwrap();
    let c = open(&plain.path().join("p.db"), SCHEMA).unwrap();
    c.execute("INSERT INTO t VALUES (?1)", [CANARY]).unwrap();
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    assert!(contains(&bytes_of(plain.path()), CANARY));
}

#[test]
fn readonly_open_creates_nothing() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("nope").join("x.db");
    assert!(open_readonly(&missing).is_err());
    assert!(!d.path().join("nope").exists());

    let path = d.path().join("x.db");
    drop(open(&path, SCHEMA).unwrap());
    let before = (
        fs::read(&path).unwrap(),
        fs::metadata(&path).unwrap().modified().unwrap(),
    );
    let names: Vec<_> = fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let c = open_readonly(&path).unwrap();
    let n: i64 = c
        .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    assert!(c.execute("INSERT INTO t VALUES ('x')", []).is_err());
    drop(c);
    let after = (
        fs::read(&path).unwrap(),
        fs::metadata(&path).unwrap().modified().unwrap(),
    );
    assert_eq!(before, after);
    let now: Vec<_> = fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), now.len());
}
