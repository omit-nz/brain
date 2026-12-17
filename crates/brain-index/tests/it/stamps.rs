//! What a stamp is: the store's raising of one note, or one path with no note yet, to the tier of
//! the caller that wrote it.

use brain_index::stamps::Keyed;
use brain_index::store::Store;
use brain_index::{Asker, Query, Scope};
use brain_note::floor::{Caller, Tier};

use super::Fixture;

/// Every stamp: key, kind and tier, in key order.
fn rows(f: &Fixture) -> Vec<(String, String, String)> {
    let store = f.store();
    let mut st = store
        .prepare("SELECT key, kind, tier FROM stamps ORDER BY key")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn row(key: &str, kind: &str, tier: &str) -> (String, String, String) {
    (key.into(), kind.into(), tier.into())
}

#[test]
fn a_stamp_is_only_ever_raised_and_a_write_that_made_none_takes_none_back() {
    let f = Fixture::new();
    drop(f.index());
    let store = Store::open(f.data.path()).unwrap();
    assert!(
        store
            .stamp("notes/a.md", Keyed::Path, Tier::Commercial)
            .unwrap()
    );
    // A second write at the path made no stamp, so it has none to take back.
    assert!(
        !store
            .stamp("notes/a.md", Keyed::Path, Tier::Commercial)
            .unwrap()
    );
    store.stamp("notes/a.md", Keyed::Path, Tier::Owner).unwrap();
    store
        .stamp("notes/a.md", Keyed::Path, Tier::Commercial)
        .unwrap();
    assert_eq!(rows(&f), [row("notes/a.md", "path", "owner")]);
    store.unstamp("notes/a.md").unwrap();
    assert!(rows(&f).is_empty());
}

#[test]
fn the_pass_puts_a_stamp_on_both_the_note_and_its_path_and_keeps_the_higher() {
    let f = Fixture::new();
    f.put("notes/a.md", "quokka a\n");
    f.put("notes/b.md", "quokka b\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let (a, b) = (
        f.record_of("notes/a.md").unwrap(),
        f.record_of("notes/b.md").unwrap(),
    );
    let store = Store::open(f.data.path()).unwrap();
    for path in ["notes/a.md", "notes/b.md", "notes/ghost.md"] {
        store.stamp(path, Keyed::Path, Tier::Commercial).unwrap();
    }
    store.stamp(&b, Keyed::Note, Tier::Owner).unwrap();
    f.pass(&mut idx);
    let mut want = vec![
        row(&a, "note", "commercial"),
        row("notes/a.md", "path", "commercial"),
        row(&b, "note", "owner"),
        row("notes/b.md", "path", "owner"),
        // No note is there yet: the stamp waits for one.
        row("notes/ghost.md", "path", "commercial"),
    ];
    want.sort();
    assert_eq!(rows(&f), want);
    // The note at that path later is stamped by its identity.
    f.put("notes/ghost.md", "quokka ghost\n");
    f.pass(&mut idx);
    let ghost = f.record_of("notes/ghost.md").unwrap();
    assert!(rows(&f).contains(&row(&ghost, "note", "commercial")));
}

#[test]
fn the_note_at_a_path_is_found_by_its_id() {
    let f = Fixture::new();
    f.put("notes/a.md", "quokka a\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(
        idx.note_at("notes/a.md").unwrap(),
        f.record_of("notes/a.md")
    );
    assert_eq!(idx.note_at("notes/none.md").unwrap(), None);
}

#[test]
fn a_stamped_note_is_never_shared_whoever_asks() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("notes/derived.md", "quokka derived\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    let store = Store::open(f.data.path()).unwrap();
    let derived = f.record_of("notes/derived.md").unwrap();
    store
        .stamp(&derived, Keyed::Note, Tier::Commercial)
        .unwrap();
    store
        .stamp("notes/open.md", Keyed::Path, Tier::Owner)
        .unwrap();
    let shared = |idx: &brain_index::Index| -> Vec<String> {
        let q = Query {
            text: "quokka",
            limit: 20,
            kinds: None,
            scope: Scope::SharedOnly,
            rerank: false,
            include_rooms: false,
            today: super::today(),
        };
        idx.search(&q, None, None)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.path)
            .collect()
    };
    for asker in [
        Asker::Person,
        Asker::Tool(Caller {
            tier: Tier::Owner,
            provider: "anthropic".into(),
            person: None,
        }),
    ] {
        // Opened after the stamps were written, as a command or a call opens it.
        let idx = brain_index::Index::open(f.data.path()).unwrap();
        asker.apply(&idx).unwrap();
        assert!(shared(&idx).is_empty(), "{asker:?}: {:?}", shared(&idx));
        assert_eq!(idx.shared_count("").unwrap(), 0);
    }
}

#[test]
fn a_stamped_note_deleted_and_made_again_at_its_name_stays_stamped() {
    let f = Fixture::new();
    f.put("notes/a.md", "quokka first\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let store = Store::open(f.data.path()).unwrap();
    let a = f.record_of("notes/a.md").unwrap();
    store.stamp(&a, Keyed::Note, Tier::Commercial).unwrap();
    // Renamed and seen there, then deleted: the last name it had is the one that is remembered.
    std::fs::rename(
        f.vault.path().join("notes/a.md"),
        f.vault.path().join("notes/b.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    std::fs::remove_file(f.vault.path().join("notes/b.md")).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    // Put back with other words, as a sync or an undo does, with no hook to say who wrote them.
    f.put("notes/b.md", "quokka other\n");
    f.pass(&mut idx);
    let again = f.record_of("notes/b.md").unwrap();
    assert_ne!(again, a, "a new identity");
    assert!(
        rows(&f).contains(&row(&again, "note", "commercial")),
        "{:?}",
        rows(&f)
    );
}

#[test]
fn a_stamp_is_raised_by_every_higher_tier_and_by_no_lower_one() {
    let f = Fixture::new();
    drop(f.index());
    let store = Store::open(f.data.path()).unwrap();
    let tiers = [Tier::Consumer, Tier::Commercial, Tier::Owner];
    for (i, low) in tiers.into_iter().enumerate() {
        for high in tiers.into_iter().skip(i + 1) {
            let key = format!("{}-{}.md", low.as_str(), high.as_str());
            for tier in [low, high, low] {
                store.stamp(&key, Keyed::Path, tier).unwrap();
            }
            let want = row(&key, "path", high.as_str());
            assert!(rows(&f).contains(&want), "{:?}", rows(&f));
        }
    }
}

#[test]
fn a_stamp_spelled_another_way_is_met_by_a_quote_and_a_room_read() {
    let f = Fixture::new();
    f.put("rooms/kiln/post.md", "quokka post\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES ('Rooms/Kiln/Post.md', 'path', 'commercial')",
            [],
        )
        .unwrap();
    assert_eq!(
        idx.stamp_at("rooms/kiln/post.md").unwrap(),
        Some(Tier::Commercial)
    );
    // A path no normal form can be made of is read as the strictest stamp there is.
    assert_eq!(
        idx.stamp_at("rooms/../post.md").unwrap(),
        Some(Tier::Commercial)
    );
    idx.as_caller(Some(&Caller {
        tier: Tier::Consumer,
        provider: "google".into(),
        person: None,
    }))
    .unwrap();
    assert!(idx.stamp_hides("rooms/kiln/post.md").unwrap());
    assert!(!idx.stamp_hides("rooms/kiln/other.md").unwrap());
}
