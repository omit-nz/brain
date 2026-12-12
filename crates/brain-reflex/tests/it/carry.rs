use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use brain_index::db::{self, Durability};
use brain_reflex::{CACHE_VERDICTS_MIGRATIONS, carry};
use rusqlite::Connection;

static WAITING: AtomicBool = AtomicBool::new(false);

fn wait(_: i32) -> bool {
    WAITING.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(10));
    true
}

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
    let (new_path, mut new) = made("new.db");
    let blocker = Connection::open(&new_path).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    new.busy_handler(Some(wait)).unwrap();

    let carried = std::thread::spawn(move || carry(&old, &new));
    let started = Instant::now();
    while !WAITING.load(Ordering::SeqCst) {
        assert!(!carried.is_finished(), "it was not held");
        assert!(started.elapsed().as_secs() < 30, "it never wrote");
        std::thread::sleep(Duration::from_millis(5));
    }
    Connection::open(&old_path)
        .unwrap()
        .execute_batch(verdict)
        .unwrap();
    blocker.execute_batch("COMMIT").unwrap();
    carried.join().unwrap().unwrap();

    let ids: Vec<i64> = blocker
        .prepare("SELECT id FROM reflex_verdicts ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids, [1]);
}
