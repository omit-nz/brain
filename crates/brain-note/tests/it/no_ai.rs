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
        "---\ntags: #no-ai\n---\nx\n",
        "---\ntags: [client] # no-ai\n---\nx\n",
        "---\ntags:\n- client\n- #no-ai\n---\nx\n",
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
        "---\ntitle: a: b\ntags: [client]\n---\nx\n",
        "---\ntags: [a]\ntitle: *bold* text\n---\nx\n",
        "---\ntopics: [#client]\n#--- |\ntags: no-ai\n---\nx\n",
        "---\ntopics: [#client]\n#--- >\ntags: [client, no-ai]\n---\nx\n",
        "---\n{topics: [#client],\n#a, \"\ntags: no-ai,\ny: \"}\n---\nx\n",
        "---\n{topics: [#client],\n#a, '\ntags: no-ai,\ny: '}\n---\nx\n",
        "---\n{topics: [#client],\n#a, [\ntags: no-ai,\n]}\n---\nx\n",
        "---\n{topics: [#client],\n#a, {\ntags: no-ai,\n}}\n---\nx\n",
        "---\ntags: {a: b}\n---\nx\n",
        "---\ntags: [#client, #work/notes]\n---\nx\n",
        "---\ntitle: x\n...\ntags: [a]\ntags: [b]\n---\nx\n",
        "---\n<<: {tags: no-ai}\n---\nx\n",
        "---\n<<: [{tags: [no-ai]}]\n---\nx\n",
        "---\n<<:\n  tags: no-ai\n---\nx\n",
        "---\n\u{feff}tags: no-ai\n---\nx\n",
        "---\ntags: [no-ai/private]\n---\nx\n",
        "---\ntags: no-ai/private\n---\nx\n",
        "body #no-ai/private\n",
        "a #a/no-ai b\n",
        "---\ntags: [x]\n---\n#work/no-ai\n",
        "---\n{topics: [#client],\n#a: \"\ntags: no-ai,\ny: \"}\n---\nx\n",
        "---\n{topics: [#client],\n#a: '\ntags: [client, no-ai],\ny: '}\n---\nx\n",
        "---\n{topics: [#client],\n#a: [\ntags: no-ai,\n]}\n---\nx\n",
        "---\n{topics: [#client],\n#a: {\ntags: no-ai,\n}}\n---\nx\n",
        "---\ntags:\n- client\n# note: kept apart\nsource: a: b\n---\nx\n",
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
        "- a root sequence\n",
        "---\ntags: [a]\n? [no-ai]\n: c\n---\nx\n",
        "---\ntags: [work/no-ai-policy]\n---\nx\n",
        "a #work/no-ai-policy b\n",
        "---\ntags: [a]\n...\ntags: [b]\n---\nx\n",
        "---\n- tags\n- no-ai\n---\nx\n",
        "---\ntags:\n---\nx\n",
    ] {
        assert!(!kept(raw), "{raw:?}");
    }
}

#[test]
fn a_key_spelled_any_way_yaml_reads_it_keeps_a_note_from_ai() {
    for raw in [
        "---\n\"tag\": no-ai\n---\nx\n",
        "---\n\"tag\": no-ai\ntitle: a: b\n---\nx\n",
        "---\n'tag': no-ai\n---\nx\n",
        "---\ntag : no-ai\n---\nx\n",
        "---\n{tag: no-ai}\n---\nx\n",
        "---\n  tag: no-ai\n  title: x\n---\nx\n",
        "---\n? tag\n: no-ai\n---\nx\n",
        "---\n!!set tags: no-ai\n---\nx\n",
        "---\n&a tags: no-ai\n---\nx\n",
        "---\n\"ta\\x67s\": no-ai\n---\nx\n",
        "---\ntags:\n- client\n-\t\"a: b\"\n- no-ai\n---\nx\n",
        "---\n&a tags: no-ai\ntitle: a: b\n---\nx\n",
        "---\n!!set tags: no-ai\ntitle: a: b\n---\nx\n",
        "---\n\"ta\\x67s\": no-ai\ntitle: a: b\n---\nx\n",
        "---\n&a tag: no-ai\ntitle: a: b\n---\nx\n",
        "---\ntitle: \"unclosed\n&a tags: no-ai\n---\nx\n",
        "---\ntitle: x\n...\n&a tags: no-ai\n---\nx\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn an_alias_chain_is_doubt_and_never_expanded() {
    let mut fm = String::from("tags: [&a0 [x, x, x, x, x, x, x, x, x, x]");
    for level in 1..12 {
        let before = level - 1;
        fm += &format!(
            ", &a{level} [{}]",
            vec![format!("*a{before}"); 10].join(", ")
        );
    }
    fm += "]";
    let raw = format!("---\n{fm}\n---\nx\n");
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(kept(&raw)));
    assert_eq!(
        answer.recv_timeout(std::time::Duration::from_secs(10)),
        Ok(true)
    );
}

/// Runs on a 2 MB stack, as a worker thread has, and must finish at once.
fn kept_on_a_small_stack(raw: String) -> bool {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || kept(&raw))
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn deep_nesting_is_doubt_and_costs_no_stack() {
    let started = std::time::Instant::now();
    for fm in [
        format!("foo:\n{}", "? ".repeat(5000)),
        format!("tags:\n{}", "- ".repeat(5000)),
        format!("other: {}", "[".repeat(5000)),
    ] {
        assert!(kept_on_a_small_stack(format!("---\n{fm}\n---\nx\n")));
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn nesting_within_reach_reads_as_written() {
    assert!(!kept("---\ntags: [a, [b, [c]]]\nx: {y: {z: 1}}\n---\nx\n"));
    assert!(kept("---\ntags: [a, [b, [no-ai]]]\n---\nx\n"));
}

#[test]
fn a_long_line_of_comment_marks_costs_no_time() {
    let started = std::time::Instant::now();
    let raw = format!("---\ntitle: x{}\n---\nx\n", " #".repeat(100_000));
    assert!(!kept(&raw));
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

/// Frontmatter that opens in a way this reader does not take may hold the tag: with the line ends
/// of an old Mac, or with a comment after its first fence.
#[test]
fn frontmatter_that_opens_another_way_is_kept_back() {
    for text in [
        "---\rtags: [no-ai]\r---\rwords\r",
        "\u{feff}---\rtags: [no-ai]\r---\rwords\r",
        "---\rtags: [no-ai]\r---\r\nwords\n",
        "--- # x\ntags: [no-ai]\n---\nwords\n",
        "---\t# x\ntags: [no-ai]\n---\nwords\n",
        "---\ntitle: x # a\r# no-ai\n---\nwords\n",
    ] {
        assert!(kept(text), "{text:?}");
    }
    for text in [
        "words\rmore\r",
        "---\r\ntitle: x\r\n---\r\nwords\r\n",
        "---\ntitle: x\n---\nwords\rmore\n",
        "--- \ntitle: x\n--- \nwords\n",
        "----\nwords\n",
        "---",
        "words\n\n--- x\n",
    ] {
        assert!(!kept(text), "{text:?}");
    }
}

/// Those of `texts` that are kept, so a failure names each that was not read as meant.
fn kept_of<'a>(texts: &[&'a str]) -> Vec<&'a str> {
    texts.iter().copied().filter(|t| kept(t)).collect()
}

/// A comment is words, so punctuation and emphasis beside the tag are no part of it.
#[test]
fn a_tag_in_a_comment_is_read_among_any_marks() {
    let held = [
        "---\ntitle: t\n# no-ai: client call\n---\nx\n",
        "---\ntitle: t\ntags: [client] # no-ai.\n---\nx\n",
        "---\ntitle: t\ntags: #no-ai; private\n---\nx\n",
        "---\ntitle: t\n# **#no-ai**\n---\nx\n",
        "---\ntitle: t\n# (#no-ai)\n---\nx\n",
        "---\ntitle: t\n# _#no-ai_\n---\nx\n",
        "---\ntitle: t\n# client/no-ai!\n---\nx\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "---\ntitle: t\n# no-airline.\n---\nx\n",
        "---\ntitle: t\n# _#no-airline_\n---\nx\n",
        "---\ntitle: t\n# (no-ai-policy)\n---\nx\n",
        "---\ntitle: t\n# no ai: words\n---\nx\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// Emphasis, a dash or another word with a slash before the mark is no part of the tag either.
#[test]
fn a_tag_in_the_body_is_read_whatever_is_joined_before_it() {
    let held = [
        "-#no-ai\n",
        "private/#no-ai\n",
        "_urgent_/_#no-ai_\n",
        "some _#no-ai_ words\n",
        "some __#no-ai__ words\n",
        "some #no-ai_ words\n",
        "_#no-ai_/private\n",
        "_#urgent_/_#no-ai_\n",
        "#urgent/_no-ai_\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "some #no-airline words\n",
        "some _#no-airline_ words\n",
        "some #no-ai_r words\n",
        "#urgent/#no-ai_r\n",
        "-#no-airline\n",
        "private/no-ai\n",
        "_no-ai_ and -no-ai\n",
        "no-ai/#other\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// A double hyphen is a dash typed with two keys, so it ends the tag and begins the next word.
#[test]
fn a_double_hyphen_beside_the_tag_is_no_part_of_it() {
    let held = [
        "#no-ai--held for the client\n",
        "#no-ai--\n",
        "words--#no-ai\n",
        "words---#no-ai---words\n",
        "#a--b/no-ai\n",
        "---\ntitle: t\n# client--no-ai--more\n---\nx\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "#no-airline--x\n",
        "words --no-ai\n",
        "pass--no-ai\n",
        "#no-ai-policy\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// A tag key with no space after its colon is no key to YAML, which reads the line as a string.
#[test]
fn a_tag_key_with_no_space_after_it_is_doubt() {
    let held = [
        "---\ntags:no-ai\n---\nx\n",
        "---\ntags:[no-ai]\n---\nx\n",
        "---\nTags:no-ai\n---\nx\n",
        "---\ntag:no-ai\n---\nx\n",
        "---\n# mine\ntags:no-ai\n---\nx\n",
        "---\ntitle: t\ntags:no-ai\n---\nx\n",
        "---\ntags:no-ai\ntitle: t\n---\nx\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "---\ntitle:no-ai\n---\nx\n",
        "---\na line of words\n---\nx\n",
        "---\ntagged:no-ai\n---\nx\n",
        "---\n- tags\n- no-ai\n---\nx\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// YAML folds lines with no space after their colons into one string, so a tag key is looked for
/// at the start of any word of it.
#[test]
fn a_tag_key_folded_into_a_line_above_it_is_doubt() {
    let held = [
        "---\ntitle:x\ntags:no-ai\n---\nx\n",
        "---\nwords\ntags:no-ai\n---\nx\n",
        "---\ntitle:x\ntag:[no-ai]\n---\nx\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "---\ntitle:x\nkind:rule\n---\nx\n",
        "---\nwords on tags and such\n---\nx\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// Punctuation or a dash beside the tag is no part of it under a tag key either.
#[test]
fn a_tag_in_a_tag_value_is_read_among_any_marks() {
    let held = [
        "---\ntags: no-ai;\n---\nx\n",
        "---\ntags: no-ai.\n---\nx\n",
        "---\ntags: [client, no-ai.]\n---\nx\n",
        "---\ntags: -no-ai\n---\nx\n",
        "---\ntags: client;no-ai\n---\nx\n",
        "---\ntag:\n  - (no-ai)\n---\nx\n",
    ];
    assert_eq!(kept_of(&held), held);
    let open = [
        "---\ntags: no-airline.\n---\nx\n",
        "---\ntags: [no-ai-policy]\n---\nx\n",
        "---\ntags: no ai\n---\nx\n",
    ];
    assert_eq!(kept_of(&open), [""; 0]);
}

/// The default a person is told for a new note is the filter's own, and what it does with one.
#[test]
fn the_filter_says_a_new_note_passes_unless_tagged() {
    let says: Vec<(&str, &str)> = brain_note::FILTERS
        .iter()
        .map(|f| (f.name, f.new_note))
        .collect();
    assert_eq!(says, [("no-ai", "a new note passes unless tagged")]);
    assert!(!kept("A note nobody tagged.\n"));
}

#[cfg(unix)]
#[test]
fn a_file_behind_a_linked_folder_is_not_one_the_walk_gives() {
    let vault = tempfile::tempdir().unwrap();
    let suppliers = vault.path().join("suppliers");
    std::fs::create_dir(&suppliers).unwrap();
    std::fs::write(suppliers.join("rate.md"), "quokka").unwrap();
    std::os::unix::fs::symlink(&suppliers, vault.path().join("linked")).unwrap();
    let vault = brain_note::Vault::open(vault.path()).unwrap();
    assert!(vault.gives(std::path::Path::new("suppliers/rate.md")));
    assert!(!vault.gives(std::path::Path::new("linked/rate.md")));
}

#[test]
fn a_folder_named_like_a_note_is_not_one_the_walk_gives() {
    let vault = tempfile::tempdir().unwrap();
    std::fs::create_dir(vault.path().join("rates.md")).unwrap();
    let vault = brain_note::Vault::open(vault.path()).unwrap();
    assert!(!vault.gives(std::path::Path::new("rates.md")));
}
