//! What `cache.db` takes of the verdicts a release before it kept in a file of their own.

use brain_index::db;
use brain_reflex::{CACHE_VERDICTS_MIGRATIONS, LEGACY};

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

#[test]
fn legacy_targets_exist_in_the_new_namespace() {
    let there = tables_of(CACHE_VERDICTS_MIGRATIONS);
    for (new, old) in LEGACY.tables {
        assert!(
            there.iter().any(|t| t == new),
            "{old} goes to no table {new}"
        );
    }
}
