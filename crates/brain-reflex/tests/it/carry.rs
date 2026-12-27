use brain_index::db::{self, Durability};
use brain_reflex::{CACHE_VERDICTS_MIGRATIONS, carry};
use rusqlite::Connection;

/// A verdict written while the carry runs is not half carried: every table is read as it was at
/// one moment. The carry is held at its first write, after its first read, by a lock on the
/// rebuild.
#[test]
fn a_carry_reads_every_table_at_one_moment() {
    let dir = tempfile::tempdir().unwrap();
    let made = |name: &str| {
        let path = dir.path().join(name);
        let conn = db::open(&path, CACHE_VERDICTS_MIGRATIONS, Durability::Normal).unwrap();
        (path, conn)
    };
    let verdict = "INSERT INTO reflex_verdicts(reflex, version, backend, point, at, input_text,
        fired, confidence, reason, acted, latency_ms)
        VALUES ('r', 1, 'rule', 'prompt', 0, 'words', 1, 0.5, 'why', 0, 3)";
    let (old_path, old) = made("old.db");
    old.execute_batch(&format!(
        "INSERT INTO reflex_meta(key, value) VALUES ('k', 'v'); {verdict};"
    ))
    .unwrap();
    // Registered before the rebuild is opened, so its connection says when it has to wait.
    let new_path = dir.path().join("new.db");
    drop(made("new.db"));
    let blocker = Connection::open(&new_path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let held = std::rc::Rc::new(std::cell::Cell::new(false));
    let (came, path) = (held.clone(), old_path.clone());
    db::on_busy(move || {
        let meanwhile = Connection::open(&path).unwrap();
        meanwhile.execute_batch(verdict).unwrap();
        blocker.execute_batch("COMMIT").unwrap();
        came.set(true);
    });
    let (_, new) = made("new.db");
    carry(&old, &new).unwrap();
    assert!(held.get(), "it was not held");

    let ids: Vec<i64> = Connection::open(&new_path)
        .unwrap()
        .prepare("SELECT id FROM reflex_verdicts ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids, [1]);
}
