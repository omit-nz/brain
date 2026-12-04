//! Who a shared-only search reaches: the folder the person chose, read from the store at once.

use std::fs;

use brain_index::{Hit, Index, Query, Scope, store, upgrade};
use brain_note::Disclosure;

use super::Fixture;

fn query<'a>(text: &'a str, scope: Scope) -> Query<'a> {
    Query {
        text,
        limit: 20,
        kinds: None,
        scope,
        rerank: false,
        today: super::today(),
    }
}

fn shared(idx: &Index, word: &str) -> Vec<String> {
    found(idx, word, Scope::SharedOnly)
        .into_iter()
        .map(|h| h.path)
        .collect()
}

fn found(idx: &Index, word: &str, scope: Scope) -> Vec<Hit> {
    let mut hits = idx.search(&query(word, scope), None).unwrap().hits;
    hits.sort_by(|a, b| a.path.cmp(&b.path));
    hits
}

/// A vault of one note each way, indexed with no folder chosen.
fn five() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put("a.md", "quokka alpha\n");
    f.put("b.md", "---\nvisibility: shared\n---\nquokka bravo\n");
    f.put("c.md", "---\nvisibility: listed\n---\nquokka charlie\n");
    f.put("0-inbox/d.md", "quokka delta\n");
    f.put("private/e.md", "quokka echo\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

#[test]
fn nothing_is_shared_with_no_folder() {
    let (_f, idx) = five();
    assert_eq!(shared(&idx, "quokka"), Vec::<String>::new());
    assert_eq!(found(&idx, "quokka", Scope::Mine).len(), 5);
    assert_eq!(idx.shared_folder().unwrap(), None);
}

#[test]
fn a_note_outside_the_shared_folder_is_private_whatever_it_says() {
    let f = Fixture::new();
    f.put("work/a.md", "---\nvisibility: shared\n---\nquokka\n");
    f.put("other/b.md", "---\nvisibility: shared\n---\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    assert_eq!(shared(&idx, "quokka"), ["work/a.md"]);
    let b = &found(&idx, "quokka", Scope::Mine)[0];
    assert_eq!(
        (b.path.as_str(), b.disclosure),
        ("other/b.md", Disclosure::Private)
    );
    assert_eq!(idx.shared_folder().unwrap().as_deref(), Some("work"));
}

#[test]
fn the_inbox_and_save_folder_are_never_shared() {
    let f = Fixture::new();
    for rel in [
        "brain/s.md",
        "0-inbox/i.md",
        "a/private/p.md",
        "a/inbox/q.md",
        "a/x.md",
        "root.md",
    ] {
        f.put(rel, "quokka\n");
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    f.store()
        .execute("UPDATE vaults SET save_folder = 'brain'", [])
        .unwrap();
    assert_eq!(shared(&idx, "quokka"), ["a/x.md", "root.md"]);
    // A change to the store is seen at once, with no pass.
    f.store()
        .execute("UPDATE vaults SET save_folder = 'a'", [])
        .unwrap();
    assert_eq!(shared(&idx, "quokka"), ["brain/s.md", "root.md"]);
}

#[test]
fn a_listed_note_is_listed_in_the_shared_folder_and_private_outside_it() {
    let f = Fixture::new();
    f.put("work/a.md", "---\nvisibility: listed\n---\nquokka\n");
    f.put("other/b.md", "---\nvisibility: listed\n---\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    let mine: Vec<_> = found(&idx, "quokka", Scope::Mine)
        .iter()
        .map(|h| (h.path.clone(), h.disclosure))
        .collect();
    assert_eq!(
        mine,
        [
            ("other/b.md".to_string(), Disclosure::Private),
            ("work/a.md".to_string(), Disclosure::Listed),
        ]
    );
    // Listed is findable by title and summary only, so it is not a shared-only hit.
    assert_eq!(shared(&idx, "quokka"), Vec::<String>::new());
}

#[test]
fn keep_and_skip_change_no_disclosure() {
    let f = Fixture::new();
    f.put("a.md", "quokka\n");
    f.put("b.md", "---\nvisibility: private\n---\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    let before = shared(&idx, "quokka");
    assert_eq!(before, ["a.md"]);
    for sql in [
        "UPDATE notes SET kept = 'kept'",
        "UPDATE notes SET kept = 'skipped'",
        "UPDATE notes SET status = 'open'",
    ] {
        f.store().execute(sql, []).unwrap();
        assert_eq!(shared(&idx, "quokka"), before, "{sql}");
    }
}

fn shared_work() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put("work/a.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    assert_eq!(shared(&idx, "quokka"), ["work/a.md"]);
    (f, idx)
}

#[test]
fn a_lost_store_shares_nothing() {
    let (f, idx) = shared_work();
    drop(idx);
    fs::remove_file(f.store_db()).unwrap();
    upgrade::ready(f.data.path(), &f.vault(), super::now()).unwrap();
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    assert_eq!(idx.shared_folder().unwrap(), None);
    assert_eq!(shared(&idx, "quokka"), Vec::<String>::new());
}

#[test]
fn a_restored_store_shares_nothing() {
    let (f, idx) = shared_work();
    store::copy_today(f.data.path(), super::today()).unwrap();
    drop(idx);
    fs::remove_file(f.store_db()).unwrap();
    upgrade::ready(f.data.path(), &f.vault(), super::now()).unwrap();
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    assert_eq!(idx.shared_folder().unwrap(), None);
    assert_eq!(shared(&idx, "quokka"), Vec::<String>::new());
}

#[test]
fn an_unreadable_store_shares_nothing() {
    let (f, idx) = shared_work();
    drop(idx);
    fs::write(f.store_db(), b"0123456789").unwrap();
    assert!(Index::open(f.data.path()).is_err());
}

#[test]
fn the_index_holds_no_unscoped_shared_view() {
    let f = Fixture::new();
    f.put("a.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let views =
        |f: &Fixture| f.count("SELECT count(*) FROM sqlite_master WHERE name = 'notes_shared'");
    assert_eq!(views(&f), 0);
    // An index of schema 1, which holds the old view, loses it when it is opened.
    drop(idx);
    fs::remove_file(f.db()).unwrap();
    let first = &brain_index::db::INDEX_MIGRATIONS[..1];
    drop(brain_index::db::open(&f.db(), first, brain_index::db::Durability::Normal).unwrap());
    assert_eq!(views(&f), 1);
    drop(Index::open(f.data.path()).unwrap());
    assert_eq!(views(&f), 0);
}

#[test]
fn shared_count_counts_by_the_same_rule() {
    let f = Fixture::new();
    for rel in ["work/a.md", "work/b.md", "work/private/c.md", "other/d.md"] {
        f.put(rel, "quokka\n");
    }
    f.put("work/e.md", "---\nvisibility: private\n---\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let counted = idx.shared_count("work").unwrap();
    assert_eq!(idx.shared_count("").unwrap(), 3);
    f.share(Some("work"));
    assert_eq!(shared(&idx, "quokka").len(), counted);
    assert_eq!(counted, 2);
}

/// The records owed a purge, by path.
fn owed(f: &Fixture) -> Vec<String> {
    let store = f.store();
    let mut st = store
        .prepare("SELECT path FROM notes WHERE purge_owed_at IS NOT NULL ORDER BY path")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Settles the purges a test has seen, so the next assertion reads only new ones.
fn purged(f: &Fixture) {
    f.store()
        .execute("UPDATE notes SET purge_owed_at = NULL", [])
        .unwrap();
}

fn put_all(f: &Fixture, dir: &str, n: usize) {
    for i in 0..n {
        f.put(&format!("{dir}/n{i}.md"), &format!("quokka number {i}\n"));
    }
}

#[test]
fn upgrading_purges_no_trace() {
    let f = Fixture::new();
    let notes: Vec<(String, String)> = (0..10)
        .map(|i| (format!("n{i}.md"), format!("quokka number {i}\n")))
        .collect();
    let notes: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    crate::upgrade::old_brain(&f, &notes);
    upgrade::ready(f.data.path(), &f.vault(), super::now()).unwrap();
    let mut idx = Index::open(f.data.path()).unwrap();
    for _ in 0..2 {
        assert_eq!(f.pass(&mut idx).gone, Vec::<uuid::Uuid>::new());
    }
    assert_eq!(owed(&f), Vec::<String>::new());
}

#[test]
fn share_and_share_off_purge_nothing() {
    let f = Fixture::new();
    put_all(&f, "work", 3);
    let mut idx = f.index();
    f.pass(&mut idx);
    for folder in [Some("work"), Some("other"), None, Some("work"), Some("")] {
        f.share(folder);
        assert_eq!(
            f.pass(&mut idx).gone,
            Vec::<uuid::Uuid>::new(),
            "{folder:?}"
        );
    }
}

#[test]
fn a_note_edited_to_private_has_its_traces_purged() {
    let f = Fixture::new();
    put_all(&f, "work", 2);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    f.pass(&mut idx);
    f.put(
        "work/n0.md",
        "---\nvisibility: private\n---\nquokka number 0\n",
    );
    f.pass(&mut idx);
    assert_eq!(owed(&f), ["work/n0.md"]);
    purged(&f);
    f.pass(&mut idx);
    assert_eq!(owed(&f), Vec::<String>::new());
}

#[test]
fn a_note_moved_out_of_the_shared_folder_has_its_traces_purged() {
    let f = Fixture::new();
    put_all(&f, "work", 2);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    f.pass(&mut idx);
    fs::create_dir_all(f.vault.path().join("work/sub")).unwrap();
    fs::create_dir_all(f.vault.path().join("other")).unwrap();
    fs::rename(
        f.vault.path().join("work/n0.md"),
        f.vault.path().join("work/sub/n0.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    assert_eq!(owed(&f), Vec::<String>::new(), "a move inside the folder");
    fs::rename(
        f.vault.path().join("work/n1.md"),
        f.vault.path().join("other/n1.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    assert_eq!(owed(&f), ["other/n1.md"]);
}

#[test]
fn a_note_deleted_from_the_shared_folder_is_owed_after_two_passes() {
    let f = Fixture::new();
    put_all(&f, "work", 2);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    f.pass(&mut idx);
    fs::remove_file(f.vault.path().join("work/n0.md")).unwrap();
    f.pass(&mut idx);
    assert_eq!(owed(&f), Vec::<String>::new());
    f.pass(&mut idx);
    assert_eq!(owed(&f), ["work/n0.md"]);
}

#[test]
fn a_note_that_was_never_shared_is_never_owed_by_a_move_or_an_edit() {
    let f = Fixture::new();
    put_all(&f, "other", 2);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    f.pass(&mut idx);
    f.put(
        "other/n0.md",
        "---\nvisibility: private\n---\nquokka number 0\n",
    );
    fs::rename(
        f.vault.path().join("other/n1.md"),
        f.vault.path().join("other/moved.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    assert_eq!(owed(&f), Vec::<String>::new());
}

#[test]
fn renaming_the_shared_folder_owes_a_purge_for_its_notes() {
    let f = Fixture::new();
    put_all(&f, "work", 3);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("work"));
    f.pass(&mut idx);
    fs::rename(f.vault.path().join("work"), f.vault.path().join("work2")).unwrap();
    f.pass(&mut idx);
    assert_eq!(owed(&f), ["work2/n0.md", "work2/n1.md", "work2/n2.md"]);
    purged(&f);
    f.pass(&mut idx);
    assert_eq!(owed(&f), Vec::<String>::new());
}
