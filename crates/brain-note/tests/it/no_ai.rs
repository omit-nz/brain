fn kept(raw: &str) -> bool {
    brain_note::kept_from_ai(&brain_note::Split::parse(raw))
}

#[test]
fn every_spelling_of_the_tag_keeps_a_note_from_ai() {
    for raw in [
        "---\ntags: [no-ai]\n---\nx\n",
        "---\ntags:\n  - client\n  - No-AI\n---\nx\n",
        "---\ntags: client, no-ai\n---\nx\n",
        "---\ntags: client no-ai\n---\nx\n",
        "---\ntags: \"#no-ai\"\n---\nx\n",
        "text with #no-ai in it\n",
        "ends with #NO-AI.\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn doubt_about_tags_keeps_a_note_from_ai() {
    for raw in [
        "---\ntags: [a]\ntags: [b]\n---\nx\n",
        "---\ntags: |\n  no\n---\nx\n",
        "---\n  tags: [no-ai]\n---\nx\n",
        "---\nTags: [a]\n---\nx\n",
        "---\nnever closed\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn other_words_do_not_keep_a_note_from_ai() {
    for raw in [
        "plain\n",
        "---\ntags: [no-air, ai]\n---\nx\n",
        "we say no-ai without the mark, and #no-airline\n",
        "---\ntitle: x\n---\nbody\n",
    ] {
        assert!(!kept(raw), "{raw:?}");
    }
}
