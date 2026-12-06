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
fn tags_that_yaml_reads_another_way_keep_a_note_from_ai() {
    for raw in [
        "---\nx: &t [no-ai]\ntags: *t\n---\nx\n",
        "---\ntags: !!set {no-ai}\n---\nx\n",
        "---\nx: &t no-ai\ntags: [client, *t]\n---\nx\n",
        "---\nx: &t no-ai\ntags:\n  - *t\n---\nx\n",
        "---\ntags: \"no\\x2dai\"\n---\nx\n",
        "---\ntags:\n  - \"no\\u002dai\"\n---\nx\n",
        "---\ntags: [client,\nno-ai]\n---\nx\n",
        "---\ntags: [\nno-ai\n]\n---\nx\n",
        "---\ntags: \"client,\nno-ai\"\n---\nx\n",
        "---\ntags: client,\nno-ai\n---\nx\n",
        "---\ntags:\n[no-ai]\n---\nx\n",
        "---\ntags: [#client, \"no\\x2dai\"]\n---\nx\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn the_singular_tag_key_is_read_too() {
    for raw in [
        "---\ntag: no-ai\n---\nx\n",
        "---\ntag: [client, no-ai]\n---\nx\n",
        "---\ntag:\n  - no-ai\n---\nx\n",
        "---\nx: &t no-ai\ntag: *t\n---\nx\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
    for raw in [
        "---\ntag: v1\n---\nx\n",
        "---\nrelease:\n  tag: v1\n---\nx\n",
    ] {
        assert!(!kept(raw), "{raw:?}");
    }
}

#[test]
fn other_words_do_not_keep_a_note_from_ai() {
    for raw in [
        "plain\n",
        "---\ntags: [no-air, ai]\n---\nx\n",
        "we say no-ai without the mark, and #no-airline\n",
        "---\ntitle: x\n---\nbody\n",
        "---\ntags: [client, 2026]\n---\nx\n",
        "---\ntags:\n---\nx\n",
        "---\ntitle: a: b\ntags: [client]\n---\nx\n",
        "---\ntags: [#client, #work/notes]\n---\nx\n",
        "---\ntags:\n- client\n# note: kept apart\nsource: a: b\n---\nx\n",
    ] {
        assert!(!kept(raw), "{raw:?}");
    }
}
