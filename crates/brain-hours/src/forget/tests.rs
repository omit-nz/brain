use brain_index::db::{self, Durability};

use super::FAMILY;
use crate::spans::SWEEP;
use crate::store::BRAIN_HOURS_MIGRATIONS;

/// A reading asks for its piece's rows once per piece, so the ask is a search of the key.
#[test]
fn the_family_of_a_key_is_searched_by_its_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brain.db");
    let conn = db::open(&path, BRAIN_HOURS_MIGRATIONS, Durability::Full).unwrap();
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {FAMILY}"))
        .unwrap();
    let plan: Vec<String> = stmt
        .query_map(["seg:screen:1:0"], |r| r.get(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let read = plan
        .iter()
        .find(|step| step.contains("hour_spans"))
        .unwrap();
    assert!(read.starts_with("SEARCH hour_spans"), "{plan:?}");
    assert!(read.contains("key>? AND key<?"), "{plan:?}");
}

/// The sweep reads a day's spans by the index of their start, not every span by the key's.
#[test]
fn the_sweep_searches_the_spans_by_their_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brain.db");
    let conn = db::open(&path, BRAIN_HOURS_MIGRATIONS, Durability::Full).unwrap();
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {SWEEP}"))
        .unwrap();
    let plan: Vec<String> = stmt
        .query_map([0, 1], |r| r.get(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let read = plan
        .iter()
        .find(|step| step.contains("hour_spans"))
        .unwrap();
    assert!(read.starts_with("SEARCH hour_spans"), "{plan:?}");
    assert!(read.contains("hour_spans_start"), "{plan:?}");
}
