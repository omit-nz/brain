use brain_sync::document::NoteDoc;
use proptest::prelude::*;

fn doc(text: &str, actor: &[u8]) -> NoteDoc {
    NoteDoc::create(text, "n.md", 100, actor, 1).unwrap()
}

/// `a` and `b` each hold what the other sent.
fn exchange(a: &mut NoteDoc, b: &mut NoteDoc, ca: &[u8], cb: &[u8]) {
    if !ca.is_empty() {
        b.apply(ca).unwrap();
    }
    if !cb.is_empty() {
        a.apply(cb).unwrap();
    }
}

/// Two documents of one note, made on the first and handed to the second.
fn pair(text: &str) -> (NoteDoc, NoteDoc) {
    let mut a = doc(text, b"a");
    let b = NoteDoc::load(&a.save(), b"b").unwrap();
    (a, b)
}

#[test]
fn a_file_round_trips_byte_for_byte() {
    for raw in [
        "---\nid: a\ntitle: t\n---\nbody\n",
        "\u{feff}---\r\nid: a\r\nreview: 2026-12-01\r\n---\r\nbody\r\n",
        "---\n# lead\nid: a\n# about title\n\ntitle: t\ntags:\n  - x\n---\nbody",
        "no frontmatter\n",
        "---\nnever closes\n",
        "",
    ] {
        assert_eq!(doc(raw, b"a").render().text, raw, "{raw:?}");
    }
}

#[test]
fn changes_to_different_keys_both_survive() {
    let (mut a, mut b) = pair("---\nid: x\ntitle: t\nreview: 2026-01-01\n---\nbody\n");
    let h = a.heads();
    let ca = a
        .edit(
            &h,
            "---\nid: x\ntitle: t\nreview: 2026-06-01\n---\nbody\n",
            "n.md",
            100,
            10,
        )
        .unwrap();
    let cb = b
        .edit(
            &h,
            "---\nid: x\ntitle: new\nreview: 2026-01-01\n---\nbody\n",
            "n.md",
            100,
            11,
        )
        .unwrap();
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    let want = "---\nid: x\ntitle: new\nreview: 2026-06-01\n---\nbody\n";
    assert_eq!(a.render().text, want);
    assert_eq!(b.render().text, want);
}

#[test]
fn for_one_key_the_later_clock_wins() {
    for (ca_clock, cb_clock, want) in [(10, 20, "shared"), (20, 10, "private")] {
        let (mut a, mut b) = pair("---\nvisibility: listed\n---\nx\n");
        let h = a.heads();
        let ca = a
            .edit(
                &h,
                "---\nvisibility: private\n---\nx\n",
                "n.md",
                1,
                ca_clock,
            )
            .unwrap();
        let cb = b
            .edit(&h, "---\nvisibility: shared\n---\nx\n", "n.md", 1, cb_clock)
            .unwrap();
        exchange(&mut a, &mut b, &ca.changes, &cb.changes);
        let text = format!("---\nvisibility: {want}\n---\nx\n");
        assert_eq!(a.render().text, text);
        assert_eq!(b.render().text, text);
    }
}

#[test]
fn a_key_added_on_both_is_written_once() {
    let (mut a, mut b) = pair("---\nid: x\n---\nx\n");
    let h = a.heads();
    let ca = a
        .edit(
            &h,
            "---\nid: x\nconfirmed: 2026-12-01\n---\nx\n",
            "n.md",
            1,
            10,
        )
        .unwrap();
    let cb = b
        .edit(
            &h,
            "---\nid: x\nconfirmed: 2026-12-02\n---\nx\n",
            "n.md",
            1,
            20,
        )
        .unwrap();
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    let want = "---\nid: x\nconfirmed: 2026-12-02\n---\nx\n";
    assert_eq!(a.render().text, want);
    assert_eq!(b.render().text, want);
}

#[test]
fn removing_a_key_does_not_remove_a_later_change_to_it() {
    let (mut a, mut b) = pair("---\nvisibility: shared\n---\nx\n");
    let h = a.heads();
    let ca = a.edit(&h, "---\n---\nx\n", "n.md", 1, 10).unwrap();
    let cb = b
        .edit(&h, "---\nvisibility: private\n---\nx\n", "n.md", 1, 20)
        .unwrap();
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    let want = "---\nvisibility: private\n---\nx\n";
    assert_eq!(a.render().text, want);
    assert_eq!(b.render().text, want);
}

#[test]
fn an_edit_at_old_heads_keeps_what_arrived_meanwhile() {
    // The file on disk is `base`; a change from elsewhere has arrived but is not on disk yet.
    let (mut a, mut b) = pair("one\n\ntwo\n");
    let base = a.heads();
    let remote = b
        .edit(&base, "one\n\ntwo\n\nremote\n", "n.md", 1, 5)
        .unwrap();
    a.apply(&remote.changes).unwrap();
    assert!(a.render().text.contains("remote"));
    // The person saves `base` plus a line; the edit is measured against the bytes on disk.
    let mine = a.edit(&base, "one\n\ntwo\n\nmine\n", "n.md", 1, 6).unwrap();
    let text = a.render().text;
    assert!(text.contains("remote") && text.contains("mine"), "{text:?}");
    // and a second save, measured against the first one's own base
    let again = a
        .edit(&mine.base, "one\n\ntwo\n\nmine\n\nmore\n", "n.md", 1, 7)
        .unwrap();
    let text = a.render().text;
    assert!(
        text.contains("remote") && text.contains("mine") && text.contains("more"),
        "{text:?}"
    );
    assert!(!again.changes.is_empty());
}

#[test]
fn an_edit_with_no_difference_sends_nothing() {
    let mut a = doc("---\nid: x\n---\nbody\n", b"a");
    let h = a.heads();
    let e = a
        .edit(&h, "---\nid: x\n---\nbody\n", "n.md", 100, 9)
        .unwrap();
    assert!(e.changes.is_empty());
}

#[test]
fn the_merged_time_is_the_later() {
    let (mut a, mut b) = pair("x\n");
    let h = a.heads();
    let ca = a.edit(&h, "x\na\n", "n.md", 100, 1).unwrap();
    let cb = b.edit(&h, "x\nb\n", "n.md", 200, 2).unwrap();
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    assert_eq!(a.render().modified_ns, 200);
    assert_eq!(b.render().modified_ns, 200);
}

#[test]
fn one_paragraph_changed_twice_overlaps_and_two_do_not() {
    let base = "one\n\ntwo\n\nthree\n";
    let (mut a, mut b) = pair(base);
    let h = a.heads();
    let ca = a
        .edit(&h, "one\n\ntwo changed by a\n\nthree\n", "n.md", 1, 1)
        .unwrap();
    let cb = b
        .edit(&h, "one\n\ntwo changed by b\n\nthree\n", "n.md", 1, 2)
        .unwrap();
    let (ours, theirs) = (ca.base.clone(), cb.base.clone());
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    assert!(a.overlap(&h, &ours, &theirs));

    let (mut a, mut b) = pair(base);
    let h = a.heads();
    let ca = a
        .edit(&h, "one changed\n\ntwo\n\nthree\n", "n.md", 1, 1)
        .unwrap();
    let cb = b
        .edit(&h, "one\n\ntwo\n\nthree changed\n", "n.md", 1, 2)
        .unwrap();
    let (ours, theirs) = (ca.base.clone(), cb.base.clone());
    exchange(&mut a, &mut b, &ca.changes, &cb.changes);
    assert!(!a.overlap(&h, &ours, &theirs));
}

proptest! {
    #[test]
    fn documents_that_saw_all_changes_agree(
        edits in proptest::collection::vec((0usize..2, "[a-z]{3,6}"), 1..8),
        swap in any::<bool>(),
    ) {
        let (mut a, mut b) = pair("start\n");
        let mut sent_a = Vec::new();
        let mut sent_b = Vec::new();
        let mut clock = 1u64;
        for (who, word) in &edits {
            clock += 1;
            let (d, out) = if *who == 0 { (&mut a, &mut sent_a) } else { (&mut b, &mut sent_b) };
            let h = d.heads();
            let text = format!("{}{}\n", d.render().text, word);
            let e = d.edit(&h, &text, "n.md", clock as i64, clock).unwrap();
            if !e.changes.is_empty() { out.push(e.changes); }
        }
        let (first, second) = if swap { (&sent_a, &sent_b) } else { (&sent_b, &sent_a) };
        let _ = (first, second);
        for c in &sent_a { b.apply(c).unwrap(); }
        for c in &sent_b { a.apply(c).unwrap(); }
        prop_assert_eq!(a.render().text, b.render().text);
        // every word either computer wrote is in the result
        let text = a.render().text;
        for (_, word) in &edits { prop_assert!(text.contains(word.as_str())); }
    }
}
