//! What `add` and `refresh` take in and keep.

use super::*;

#[test]
fn add_stores_tier_due_and_claim_fields() {
    let mut g = graph();
    let claim = Claim {
        done_check: Some("  the menu is printed\n"),
        ..WHOLE
    };
    let added = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "print the menu",
        Some("full"),
        Some(DATE + 5),
        claim,
    )
    .unwrap();
    assert_eq!(added.version, Some(g.version(&added.node)));
    let view = show(g.conn(), &added.node, NOW).unwrap().unwrap();
    assert_eq!(view.node.title, "print the menu");
    assert_eq!(view.node.state, "queued");
    assert_eq!(view.node.owner, "sam");
    assert_eq!(view.node.last_moved, NOW);
    assert_eq!(view.tier, "full");
    assert_eq!(view.due, Some(DATE + 5));
    assert_eq!(view.target, "the bakery menu");
    assert_eq!(view.target_date, Some(DATE));
    assert_eq!(view.done_check, "the menu is printed");

    let bare = verbs::add(&mut g.work, me(), NOW, "bare", None, None, KEPT).unwrap();
    let view = show(g.conn(), &bare.node, NOW).unwrap().unwrap();
    assert_eq!((view.tier.as_str(), view.due), ("brief", None));
    assert_eq!((view.node.owner.as_str(), view.target_date), ("", None));

    let said = g.refuses(|g| verbs::add(&mut g.work, me(), NOW, "x", Some("huge"), None, KEPT));
    assert!(said.contains("tier"), "{said}");
}

#[test]
fn refresh_changes_only_the_given_fields_in_one_undoable_batch() {
    let mut g = graph();
    let id = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "print the menu",
        Some("full"),
        Some(DATE + 5),
        WHOLE,
    )
    .unwrap()
    .node;
    let part = g.add("draw the cover");
    let whole = g.add("open the bakery");
    g.link(&part, "blocks", &id).unwrap();
    g.link(&id, "serves", &whole).unwrap();
    let before = g.row(&id);
    let mut expected = show(g.conn(), &id, NOW).unwrap().unwrap();
    let made = g.refresh(&id).unwrap();
    expected.node.version += 1;
    expected.node.title = "print the lunch menu".into();
    expected.node.owner = "noor".into();
    expected.done_check = "copies at each table".into();
    assert_eq!(made.node, id);
    assert_eq!(made.version, Some(expected.node.version));
    assert_eq!(show(g.conn(), &id, NOW + 1).unwrap().unwrap(), expected);
    assert!(g.moves(&id).is_empty());
    let log = g.strings("SELECT verb FROM changes WHERE batch = ?1", &made.batch.0);
    assert_eq!(log, ["refresh"]);
    assert_eq!((g.version(&part), g.version(&whole)), (1, 1));
    let undone = g.undo(&made).unwrap();
    assert_eq!(undone.version, Some(expected.node.version + 1));
    assert_eq!(g.row(&id), before);
}

#[test]
fn a_refresh_that_changes_nothing_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    let fields = Refresh::default();
    let said = g.refuses(|g| verbs::refresh(&mut g.work, me(), NOW, &id, 0, fields));
    assert!(said.contains("give a title"), "{said}");
}

#[test]
fn a_blank_title_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    for blank in BLANK {
        let said = g.refuses(|g| verbs::add(&mut g.work, me(), NOW, blank, None, None, WHOLE));
        assert!(said.contains("title"), "{blank:?}: {said}");
        let fields = Refresh {
            title: Some(blank),
            ..REVISED
        };
        let said = g.refuses(|g| verbs::refresh(&mut g.work, me(), NOW, &id, 0, fields));
        assert!(said.contains("title"), "{blank:?}: {said}");
    }
}
