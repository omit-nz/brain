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
