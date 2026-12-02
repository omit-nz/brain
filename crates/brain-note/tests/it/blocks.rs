use brain_note::blocks;

fn whole(raw: &str) -> String {
    blocks(raw).expect("cuts").render()
}

#[test]
fn a_note_is_cut_and_put_back_byte_for_byte() {
    for raw in [
        "---\nid: a\ntitle: t\n---\nbody\n",
        "\u{feff}---\r\nid: a\r\nreview: 2026-12-01\r\n---\r\nbody\r\n",
        "---\n# a comment first\nid: a\n# about title\n\ntitle: t\ntags:\n  - x\n  - y\nnote: |\n  text\n---\nbody",
        "no frontmatter\nat all\n",
        "---\n---\nbody\n",
        "---  \nid: a\n---  \nbody\n",
        "",
    ] {
        assert_eq!(whole(raw), raw, "{raw:?}");
    }
}

#[test]
fn each_key_keeps_the_lines_that_follow_it() {
    let b =
        blocks("---\n# lead\nid: a\n# about title\n\ntitle: t\ntags:\n  - x\n---\nbody\n").unwrap();
    assert_eq!(b.open, "---\n# lead\n");
    let keys: Vec<&str> = b.items.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["id", "title", "tags"]);
    assert_eq!(b.items[0].1, "id: a\n# about title\n\n");
    assert_eq!(b.items[2].1, "tags:\n  - x\n");
    assert_eq!(b.body, "body\n");
}

#[test]
fn a_note_with_no_frontmatter_has_all_body() {
    let b = blocks("hello\n").unwrap();
    assert!(b.open.is_empty() && b.items.is_empty() && b.close.is_empty());
    assert_eq!(b.body, "hello\n");
}

#[test]
fn broken_or_repeating_frontmatter_is_not_cut() {
    assert!(blocks("---\nid: a\nbody that never closes\n").is_none());
    assert!(blocks("---\nvisibility: private\nvisibility: shared\n---\nx\n").is_none());
}
