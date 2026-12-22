//! What `cache.db` takes of the verdicts a release before it kept in a file of their own.

use std::fs;

use brain_index::upgrade::{Carry, ExtraFold};
use brain_index::{activity, db, files, fold, sessions, store};
use brain_note::Vault;
use brain_reflex::{CACHE_VERDICTS_MIGRATIONS, LEGACY};
use rusqlite::Connection;

fn tables_of(migrations: &db::Migrations) -> Vec<String> {
    let conn = db::open_memory().unwrap();
    for (_, sql) in migrations.steps {
        conn.execute_batch(sql).unwrap();
    }
    conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite~_%' ESCAPE '~'
         ORDER BY name",
    )
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// A table the fold is not told of is left in the archive, rows and all.
#[test]
fn legacy_names_every_table_of_the_file() {
    let mut named: Vec<String> = LEGACY
        .tables
        .iter()
        .map(|(_, old)| old.to_string())
        .collect();
    named.sort();
    assert_eq!(named, tables_of(LEGACY.steps));
}

/// Each table goes to its own table of the new namespace, and every one of those is filled: two
/// mapped to one target would leave the other empty.
#[test]
fn legacy_targets_are_the_new_namespace_one_to_one() {
    let mut targets: Vec<String> = LEGACY
        .tables
        .iter()
        .map(|(new, _)| new.to_string())
        .collect();
    targets.sort();
    assert_eq!(targets, tables_of(CACHE_VERDICTS_MIGRATIONS));
}

fn rows(c: &Connection, sql: &str) -> Vec<String> {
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

fn columns(c: &Connection, table: &str) -> String {
    let names: Vec<String> = c
        .prepare("SELECT name FROM pragma_table_info(?1)")
        .unwrap()
        .query_map([table], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|c| format!("\"{}\"", c.unwrap()))
        .collect();
    names.join(", ")
}

/// The descriptor the daemon hands the fold, not a copy of it: a writer's start takes an old
/// verdicts file aside, and `cache.db` is built with every row of every table it maps, column for
/// column, and a purged number not given out again.
#[test]
fn the_exported_descriptor_takes_every_row_into_cache_db() {
    let data = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let now = jiff::Timestamp::from_second(1_796_000_000).unwrap();
    let old = Connection::open(data.path().join(LEGACY.file)).unwrap();
    for (_, sql) in LEGACY.steps.steps {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [LEGACY.steps.steps.len().to_string()],
    )
    .unwrap();
    old.execute_batch(
        "INSERT INTO meta VALUES ('kept', 'verdict meta');
         INSERT INTO verdicts(id, reflex, version, backend, point, at, input_text, fired,
                              confidence, reason, acted, latency_ms, label)
         VALUES (1, 'nudge', 1, 'rule', 'prompt', 1, 'hook words', 1, 0.5, 'why', 1, 2, 'right'),
                (2, 'nudge', 1, 'rule', 'prompt', 2, 'purged later', 0, 0.5, 'why', 0, 2, NULL);
         DELETE FROM verdicts WHERE id = 2;
         INSERT INTO verdict_sources VALUES (1, 'note:n1');
         INSERT INTO picks VALUES (1, 0, 'k', 0.9, 'pick text', 1, 'wrong');",
    )
    .unwrap();
    drop(old);

    // A store as setup makes it, then a writer's start: Stage A with nothing of brain-index's own
    // to fold, then Stage B.
    let brain = [
        store::MIGRATIONS,
        sessions::BRAIN_SESSIONS_MIGRATIONS,
        activity::BRAIN_ACTIVITY_MIGRATIONS,
    ];
    for migrations in brain {
        let path = data.path().join(files::BRAIN);
        drop(db::open(&path, migrations, db::Durability::Full).unwrap());
    }
    let held = fold::truth(data.path(), now, &brain, &[]).unwrap();
    assert!(fold::retire(data.path(), held, now).unwrap());
    fs::write(data.path().join(files::BRAIN_MADE), "").unwrap();
    let carry: &Carry = &brain_reflex::carry;
    fold::cache(
        data.path(),
        &Vault::open(vault.path()).unwrap(),
        now,
        &[ExtraFold {
            migrations: CACHE_VERDICTS_MIGRATIONS,
            carry_on_rebuild: Some(carry),
            legacy: Some(LEGACY),
        }],
    )
    .unwrap();

    let copy = fs::read_dir(data.path().join(files::LEGACY_ARCHIVE))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(LEGACY.file)
        })
        .expect("the old file is kept in the archive");
    let old = Connection::open(copy).unwrap();
    let cache = Connection::open(data.path().join(files::CACHE)).unwrap();
    for (new, table) in LEGACY.tables {
        let columns = columns(&old, table);
        let (skip, among) = match *table {
            "meta" => (" WHERE key != 'schema_version'", " WHERE key = 'kept'"),
            _ => ("", ""),
        };
        let expected = rows(&old, &format!("SELECT {columns} FROM {table}{skip}"));
        assert!(!expected.is_empty(), "{table} has no row");
        assert_eq!(
            rows(&cache, &format!("SELECT {columns} FROM {new}{among}")),
            expected,
            "{table} into {new}"
        );
    }
    let seq: i64 = cache
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'reflex_verdicts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(seq, 2);
}
