//! A note's lowercased file stem is stored with it, so a name is looked up in an index and a
//! search never reads every note to resolve one.

use std::fs;

use brain_index::db::{self, Durability};

use super::Fixture;

#[test]
fn a_note_is_stored_with_its_stem() {
    let f = Fixture::new();
    f.put("Clients/Über Plan.md", "quince\n");
    f.put("root.md", "quince\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let stem = |path: &str| -> String {
        f.sql()
            .query_row("SELECT stem FROM notes WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .unwrap()
    };
    assert_eq!(stem("Clients/Über Plan.md"), "über plan");
    assert_eq!(stem("root.md"), "root");
}

#[test]
fn a_moved_note_takes_its_new_stem() {
    let f = Fixture::new();
    f.put(
        "a.md",
        "---\nid: 0195f2e0-0000-7000-8000-00000000000a\n---\nquince\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    fs::rename(f.vault.path().join("a.md"), f.vault.path().join("Ö.md")).unwrap();
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes"), 1);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE stem = 'ö'"), 1);
}

#[test]
fn an_index_from_before_stems_is_given_them_in_place() {
    let f = Fixture::new();
    let before = &db::INDEX_MIGRATIONS.first(3);
    let conn = db::open(&f.db(), before, Durability::Normal).unwrap();
    for (n, path) in ["Dir/ÜBER.md", "plain.md", "no-extension"]
        .into_iter()
        .enumerate()
    {
        conn.execute(
            "INSERT INTO notes(note, path, hash, size, mtime_ns, title, tags, kind, place,
                               disclosure, text_hash)
             VALUES (?1, ?2, x'00', 1, 1, 't', '[]', 'knowledge', 'kept', 'private', x'00')",
            rusqlite::params![format!("n{n}"), path],
        )
        .unwrap();
    }
    drop(conn);
    db::open(&f.db(), db::INDEX_MIGRATIONS, Durability::Normal).unwrap();
    let stems: Vec<String> = {
        let c = f.sql();
        let mut st = c.prepare("SELECT stem FROM notes ORDER BY path").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(stems, ["über", "no-extension", "plain"]);
}

#[test]
fn a_brain_from_before_stems_refuses_the_index_that_has_them() {
    let f = Fixture::new();
    db::open(&f.db(), db::INDEX_MIGRATIONS, Durability::Normal).unwrap();
    let err =
        db::open(&f.db(), &db::INDEX_MIGRATIONS.first(3), Durability::Normal).expect_err("refused");
    assert!(err.downcast_ref::<db::Newer>().is_some(), "{err:#}");
}
