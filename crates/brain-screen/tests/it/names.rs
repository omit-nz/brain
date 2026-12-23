//! What the rules hold a window's names against: never clients and private folders in a title
//! or a document's path, and a client's domain in an address.

use brain_screen::{Gated, Kind, Never, Unreadable, read};

use crate::{Rows, browser, editor, never, on, probe, rules};

#[test]
fn a_client_is_gated_by_domain_name_or_contact_in_the_title() {
    let store = Rows {
        never: vec![never(Kind::Client, "tui")],
        ..Rows::default()
    };
    let rules = rules(&store);
    let title = |t: &str| {
        let mut p = probe(editor());
        p.window_title = [Some(t.into()), Some(t.into())].into();
        read(&mut p, &on(), &rules)
    };
    assert_eq!(title("quote.md - tui glassworks"), Err(Gated::Client));
    // A slug in a title writes the name's spaces as - or _.
    assert_eq!(title("tui-glassworks - Editor"), Err(Gated::Client));
    assert_eq!(title("~/jobs/Tui_Glassworks/quote.md"), Err(Gated::Client));
    assert!(title("tui-glassworkshop - Editor").is_ok());
    assert_eq!(
        title("Re: accounts@tuiglass.example - Draft"),
        Err(Gated::Client)
    );
    // A name inside a longer word is not the name; a client not on the list is read.
    assert!(title("Tui Glassworkshop - Made Up").is_ok());
    assert!(title("Kea Joinery - plan.md").is_ok());

    let url = |u: &str| {
        let mut p = probe(browser());
        p.browser_url = [Some(u.into())].into();
        read(&mut p, &on(), &rules)
    };
    assert_eq!(url("https://tuiglass.example/"), Err(Gated::Client));
    assert_eq!(
        url("https://crm.TUIGLASS.example:8443/a"),
        Err(Gated::Client)
    );
    assert!(url("https://nottuiglass.example/").is_ok());

    // Names fold as hours folds them: accents in either form, any space, any punctuation,
    // and a script written without spaces needs no space beside the name.
    let store = Rows {
        never: vec![
            never(Kind::Client, "tui"),
            client("ka", &["Kāinga Glassworks"]),
            client("jp", &["東京建設"]),
            never(Kind::Client, "kea"),
            client("mix", &["Ruru建設"]),
            client("space", &["Kea 工房"]),
            client("tm", &["Moa Signs™"]),
            client("osaka", &["大阪 建設"]),
            client("nagoya", &["名古屋建設"]),
            client("ko", &["키위건설"]),
            client("marks", &["!!!", "≠≠", "tuiglass.example"]),
        ],
        ..Rows::default()
    };
    let rules = crate::rules(&store);
    for t in [
        "Ka\u{304}inga Glassworks - Editor",
        "KĀINGA GLASSWORKS",
        "Tui\u{a0}Glassworks - Editor",
        "tui.glassworks - Editor",
        "東京建設の見積 - Editor",
        "見積の東京建設 - Editor",
        // A name in a spaced script, written against one without spaces.
        "Kea Joineryの見積 - Editor",
        "見積Kea Joinery",
        "Ruru建設の見積",
        // A name's own space beside such a script is not doubled, so it is found without one.
        "Kea工房 - Editor",
        // A trademark sign is not a letter of the name, on either side (gated at 31e13c04).
        "Tui Glassworks™ - Brand guide",
        "Moa Signs - quote.md",
        // Two names in an unspaced script, with a space or without; a Korean particle.
        "大阪建設の見積",
        "名古屋 建設の見積",
        "키위건설의 견적",
        // A name with no word, beside a domain, in either Unicode form (gated at 31e13c04).
        "!!! - quote.md",
        "=\u{338}=\u{338} - quote.md",
    ] {
        let mut p = probe(editor());
        p.window_title = [Some(t.into()), Some(t.into())].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Client), "{t}");
    }

    // A client's domain as it may be typed: an address, a wildcard, a leading dot, under www,
    // or with a path. Its host is found in an address and in a title alike.
    for form in [
        "https://tuiglass.example",
        "*.tuiglass.example",
        ".tuiglass.example",
        "www.tuiglass.example",
        "tuiglass.example/portal",
        "https://me@tuiglass.example",
        "@tuiglass.example",
    ] {
        let rules = crate::rules(&Rows {
            never: vec![client("typed", &[form])],
            ..Rows::default()
        });
        let mut p = probe(browser());
        p.browser_url = [Some("https://tuiglass.example/".into())].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Client), "{form}");
        let mut p = probe(editor());
        let title = "Invoices - tuiglass.example";
        p.window_title = [Some(title.into()), Some(title.into())].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Client), "{form}");
    }

    // A domain typed with an accent is the ASCII form a browser gives, for a client and a site.
    let rules = crate::rules(&Rows {
        never: vec![
            client("accent", &["kāinga.example"]),
            never(Kind::Site, "rūrū.example"),
        ],
        ..Rows::default()
    });
    let url = |u: &str| {
        let mut p = probe(browser());
        p.browser_url = [Some(u.into())].into();
        read(&mut p, &on(), &rules)
    };
    assert_eq!(url("https://xn--kinga-fwa.example/"), Err(Gated::Client));
    assert_eq!(
        url("https://xn--rr-guab.example/"),
        Err(Gated::Never(Kind::Site))
    );

    // A client's name is not its domain: one word with no dot covers no host. A blank name
    // names nothing, so it gates no window.
    let rules = crate::rules(&Rows {
        never: vec![client("one", &["Example"]), client("blank", &[" ", "Moa"])],
        ..Rows::default()
    });
    assert!(read(&mut probe(browser()), &on(), &rules).is_ok());

    // A client row whose names fold to no word is found by them as written.
    let rules = crate::rules(&Rows {
        never: vec![client("marks", &["🔒", "!!!"])],
        ..Rows::default()
    });
    let mut p = probe(editor());
    p.window_title = [Some("🔒 quote.md".into()), Some("🔒 quote.md".into())].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Client));
    // A row that names nothing at all still gates every window.
    let gone = Rows {
        never: vec![client("gone", &[])],
        ..Rows::default()
    };
    assert_eq!(
        crate::rules(&gone).err(),
        Some(Unreadable { what: "directory" })
    );
}

#[test]
fn a_one_letter_name_with_symbols_is_held_as_written() {
    let rules = rules(&Rows {
        never: vec![
            never(Kind::Folder, "C++"),
            never(Kind::Folder, "C*"),
            never(Kind::Folder, "Q"),
            client("plus", &["A+"]),
        ],
        ..Rows::default()
    });
    for (title, gated) in [
        ("main.c - Editor", None),
        ("Write a plan - Docs", None),
        ("~/C++/a.txt", Some(Gated::Folder)),
        ("A+ - quote.md", Some(Gated::Client)),
        // A letter alone is the whole name, found as a word.
        ("Q - quote.md", Some(Gated::Folder)),
        ("quick.md - Editor", None),
        ("i++ - Editor", None),
    ] {
        let mut p = probe(editor());
        p.window_title = [Some(title.into()), Some(title.into())].into();
        assert_eq!(read(&mut p, &on(), &rules).err(), gated, "{title}");
    }
}

/// What a window with this title is gated as, by these never rows.
fn titled(never: Vec<Never>, title: &str) -> Option<Gated> {
    let rules = rules(&Rows {
        never,
        ..Rows::default()
    });
    let mut p = probe(editor());
    p.window_title = [Some(title.into()), Some(title.into())].into();
    read(&mut p, &on(), &rules).err()
}

#[test]
fn a_folder_path_is_held_by_its_own_name_not_its_parents() {
    let notes = tempfile::tempdir().unwrap();
    let root = notes.path().join("Documents");
    std::fs::create_dir_all(root.join("🔒")).unwrap();
    std::fs::write(root.join("🔒/bank.txt"), "x").unwrap();
    std::fs::write(root.join("plan.txt"), "x").unwrap();
    let rules = rules(&Rows {
        never: vec![never(Kind::Folder, "Documents/🔒")],
        ..Rows::default()
    });
    let mut p = probe(editor());
    let title = "Documents - Files";
    p.window_title = [Some(title.into()), Some(title.into())].into();
    assert_eq!(read(&mut p, &on(), &rules).err(), None);
    for (doc, gated) in [("plan.txt", None), ("🔒/bank.txt", Some(Gated::Folder))] {
        let mut p = probe(editor());
        p.document = [Some(root.join(doc))].into();
        assert_eq!(read(&mut p, &on(), &rules).err(), gated, "{doc}");
    }
}

#[test]
fn a_folder_path_that_ends_in_a_dot_is_named_by_the_part_before_it() {
    let notes = tempfile::tempdir().unwrap();
    let archive = notes.path().join("Archive");
    std::fs::create_dir_all(&archive).unwrap();
    std::fs::write(archive.join("x.txt"), "x").unwrap();
    let key = format!("{}/.", archive.display());
    let row = || vec![never(Kind::Folder, &key)];
    assert_eq!(titled(row(), "plan.md - Editor"), None);
    assert_eq!(titled(row(), "Archive - Files"), Some(Gated::Folder));
    let rules = rules(&Rows {
        never: row(),
        ..Rows::default()
    });
    let mut p = probe(editor());
    p.document = [Some(archive.join("x.txt"))].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Folder));
}

#[test]
fn one_letter_with_a_symbol_is_no_word_in_another_alphabet() {
    let row = || vec![never(Kind::Folder, "Я+")];
    assert_eq!(titled(row(), "Я дома"), None);
    assert_eq!(titled(row(), "Я+ - Files"), Some(Gated::Folder));
}

#[test]
fn a_letter_beside_any_symbol_is_held_as_written() {
    for name in ["Z#", "Z$", "Z^", "Z°", "Z:", "Z!", "Z%", "Z\u{20e3}"] {
        let row = || vec![never(Kind::Folder, name)];
        assert_eq!(titled(row(), "z.md - Editor"), None, "{name}");
        let title = format!("{name} - Files");
        assert_eq!(titled(row(), &title), Some(Gated::Folder), "{name}");
    }
    // A longer name beside a symbol is a word of its own.
    let row = vec![never(Kind::Folder, "Zed+")];
    assert_eq!(titled(row, "zed - Files"), Some(Gated::Folder));
}

#[test]
fn a_mark_is_found_in_any_compatibility_form() {
    let found = [
        // The title types the sign full width or small.
        ("Z!", "Z\u{ff01} - Files"),
        ("5%", "5\u{ff05} - Files"),
        ("Z#", "Z\u{ff03} - Files"),
        ("Z$", "Z\u{fe69} - Files"),
        // The name is typed so, the title plain.
        ("Z\u{ff0b}", "Z+ - Files"),
        // And still as written: read plain, the kana voiced mark moves inside the accent.
        ("Z\u{b4}", "Z\u{b4}\u{ff9e} - Files"),
        // A hidden character between a letter and its accent: the mark is not folded again.
        ("e\u{200b}\u{301}!", "e\u{200b}\u{301}! - Files"),
    ];
    let missed: Vec<_> = (found.into_iter())
        .filter(|(name, title)| {
            titled(vec![never(Kind::Folder, name)], title) != Some(Gated::Folder)
        })
        .collect();
    assert_eq!(missed, []);
    for (name, title) in [("E!", "Plan E - Docs"), ("5%", "Chapter 5 - Docs")] {
        let row = vec![never(Kind::Folder, name)];
        assert_eq!(titled(row, title), None, "{name}");
    }
    // A name typed with a full width sign keeps the word it held.
    let row = vec![never(Kind::Folder, "E\u{ff01}")];
    assert_eq!(titled(row, "e.md - Editor"), Some(Gated::Folder));
    // A folder on a document's path is read as a title is.
    let notes = tempfile::tempdir().unwrap();
    let dir = notes.path().join("Z\u{ff01}");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x.txt"), "x").unwrap();
    let rules = rules(&Rows {
        never: vec![never(Kind::Folder, "Z!")],
        ..Rows::default()
    });
    let mut p = probe(editor());
    p.document = [Some(dir.join("x.txt"))].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Folder));
}

#[test]
fn a_korean_name_is_joined_only_between_hangul() {
    for (name, title) in [
        ("Kea 키위 건설", "Kea 키위건설"),
        ("키위 건설 Kea", "키위건설 Kea"),
    ] {
        let row = vec![client("k", &[name])];
        assert_eq!(titled(row, title), Some(Gated::Client), "{name}");
    }
    let row = vec![client("k", &["Moa Signs"])];
    assert_eq!(titled(row, "moasigns - Editor"), None);
}

#[test]
fn a_korean_name_is_not_found_inside_another_word() {
    // 기안서, a draft, begins with the jamo of 기아.
    let row = || vec![client("k", &["기아"])];
    assert_eq!(titled(row(), "기안서 - Editor"), None);
    assert_eq!(titled(row(), "기아 - Editor"), Some(Gated::Client));
}

/// A never client row that keeps `names`, whose id the directory does not hold.
fn client(key: &str, names: &[&str]) -> Never {
    Never {
        kind: Kind::Client,
        key: key.into(),
        names: names.iter().map(|n| n.to_string()).collect(),
    }
}

#[test]
fn a_private_folder_in_the_title_is_gated() {
    let store = Rows {
        never: vec![
            never(Kind::Folder, "Private Letters"),
            never(Kind::Folder, "🔒"),
        ],
        ..Rows::default()
    };
    let rules = rules(&store);
    for (title, gated) in [
        // A folder named with no word gates by its name as written.
        ("~/notes/🔒/bank.txt - Made Up", true),
        ("~/notes/private letters/bank.md - Made Up", true),
        ("Private Letters", true),
        ("Private Lettershead.md", false),
        ("Letters - Made Up", false),
    ] {
        let mut p = probe(editor());
        p.window_title = [Some(title.into()), Some(title.into())].into();
        let got = read(&mut p, &on(), &rules);
        assert_eq!(got.err() == Some(Gated::Folder), gated, "{title}");
    }
}

#[test]
fn a_document_under_a_floored_folder_or_tagged_no_ai_is_gated() {
    let notes = tempfile::tempdir().unwrap();
    let root = notes.path();
    std::fs::create_dir_all(root.join("clients/tui")).unwrap();
    std::fs::create_dir_all(root.join("journal")).unwrap();
    std::fs::create_dir_all(root.join("Private Letters")).unwrap();
    std::fs::write(
        root.join("clients/.brain-floor.toml"),
        "min_tier = \"commercial\"\n",
    )
    .unwrap();
    std::fs::write(root.join("clients/tui/quote.md"), "# Quote\n").unwrap();
    std::fs::write(
        root.join("journal/today.md"),
        "---\ntags: [no-ai]\n---\nA made-up day.\n",
    )
    .unwrap();
    std::fs::write(root.join("journal/body.md"), "A made-up day. #no-ai\n").unwrap();
    std::fs::write(
        root.join("journal/plain.md"),
        "---\ntags: [plan]\n---\nPlan.\n",
    )
    .unwrap();
    std::fs::write(root.join("Private Letters/a.txt"), "x").unwrap();
    for dir in [
        "Tui Glassworks",
        "work/tui glassworks 2026",
        "work/tui-glassworks",
        "work/Tui_Glassworks",
        "jobs/Kowhai-Rata Joinery",
        "jobs/Kowhai_Rata Joinery",
        "jobs/kowhai-rata.example",
        "jobs/kowhai_rata.example",
        "jobs/kowhai rata joinery",
        "Kea Joinery",
        "Tui Glassworks™ assets",
        "!!!",
        "store",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::create_dir_all(root.join("broken")).unwrap();
    std::fs::write(root.join("broken/.brain-floor.toml"), "not toml [").unwrap();
    std::fs::write(root.join("broken/plain.md"), "Plan.\n").unwrap();
    std::fs::create_dir_all(root.join("open")).unwrap();
    std::fs::write(root.join("open/plain.md"), "Plan.\n").unwrap();

    std::fs::create_dir_all(root.join("MÉDICAL")).unwrap();
    std::fs::create_dir_all(root.join("Me\u{301}dical")).unwrap();
    std::fs::create_dir_all(root.join("Archive")).unwrap();
    std::fs::create_dir_all(root.join("🔒")).unwrap();
    let big = "a".repeat(usize::try_from(brain_note::MAX_NOTE_BYTES).unwrap() + 1);
    std::fs::write(root.join("open/big.md"), big).unwrap();
    std::fs::write(
        root.join("store/3f9a"),
        "---\ntags: [no-ai]\n---\nA made-up day.\n",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("clients/tui"), root.join("link")).unwrap();
    // A note kept under a hash, reached by its name (gated at 31e13c04).
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("store/3f9a"), root.join("open/diary.md")).unwrap();

    let archive = root.join("Archive").to_string_lossy().into_owned();
    let store = Rows {
        never: vec![
            never(Kind::Folder, "Private Letters"),
            never(Kind::Folder, "Médical"),
            never(Kind::Folder, &archive),
            never(Kind::Folder, "🔒"),
            never(Kind::Client, "tui"),
            client("marks", &["!!!", "tuiglass.example"]),
            Never {
                kind: Kind::Client,
                key: "kr".into(),
                names: vec!["Kowhai-Rata Joinery".into(), "kowhai-rata.example".into()],
            },
        ],
        ..Rows::default()
    };
    let rules = rules(&store);
    let mut docs = vec![
        // A folder is a document too: a terminal's working folder.
        ("clients", true),
        ("work/tui-glassworks", true),
        // A private folder by its name in any case and either Unicode form, or by its path.
        ("MÉDICAL/x.txt", true),
        ("Me\u{301}dical/x.txt", true),
        ("Archive/x.txt", true),
        ("Archive", true),
        ("🔒/bank.txt", true),
        // A note too large to read is held back unread.
        ("open/big.md", true),
    ];
    // Reached through a link, a document is under the floor of where it is.
    if cfg!(unix) {
        docs.push(("link/quote.md", true));
        docs.push(("open/diary.md", true));
    }
    for (doc, gated) in docs.into_iter().chain([
        ("clients/tui/quote.md", true),
        ("journal/today.md", true),
        ("journal/body.md", true),
        // A floor file that cannot be read shuts out every seat.
        ("broken/plain.md", true),
        ("journal/plain.md", false),
        ("Private Letters/a.txt", true),
        // Named for a never client, with only the file's name in the title.
        ("Tui Glassworks/quote.txt", true),
        ("Tui Glassworks™ assets/quote.txt", true),
        ("!!!/quote.txt", true),
        ("work/tui glassworks 2026/plan.txt", true),
        ("work/tui-glassworks/quote.txt", true),
        ("work/Tui_Glassworks/quote.txt", true),
        // A hyphenated client name and domain, as written and with - read as _ or a space.
        ("jobs/Kowhai-Rata Joinery/quote.txt", true),
        ("jobs/Kowhai_Rata Joinery/quote.txt", true),
        ("jobs/kowhai-rata.example/quote.txt", true),
        ("jobs/kowhai_rata.example/quote.txt", true),
        ("jobs/kowhai rata joinery/quote.txt", true),
        ("Kea Joinery/quote.txt", false),
        ("open/plain.md", false),
        ("open/missing.md", true),
    ]) {
        let path = root.join(doc);
        if doc != "open/missing.md" && !path.exists() {
            std::fs::write(&path, "x").unwrap();
        }
        let mut p = probe(editor());
        p.document = [Some(root.join(doc))].into();
        let got = read(&mut p, &on(), &rules);
        assert_eq!(got.is_err(), gated, "{doc}: {got:?}");
        if let Err(why) = got {
            let client = doc.to_lowercase().contains("glassworks")
                || doc.contains("owhai")
                || doc.starts_with("!!!");
            let want = if client { Gated::Client } else { Gated::Folder };
            assert_eq!(why, want, "{doc}");
        }
    }
}

#[test]
fn a_private_folder_given_as_a_path_is_gated_by_its_name() {
    let notes = tempfile::tempdir().unwrap();
    let root = notes.path();
    std::fs::create_dir_all(root.join("clients/private")).unwrap();
    std::fs::write(root.join("clients/private/x.md"), "Plan.\n").unwrap();
    std::fs::write(root.join("x.txt"), "Plan.\n").unwrap();
    let archive = root.join("Archive").to_string_lossy().into_owned();
    let rules = rules(&Rows {
        never: vec![
            never(Kind::Folder, &archive),
            never(Kind::Folder, "clients/private"),
        ],
        ..Rows::default()
    });
    // Where no probe gives the document, the title names the folder by its name alone.
    let mut p = probe(editor());
    let title = "x.txt - Archive - Editor";
    p.window_title = [Some(title.into()), Some(title.into())].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Folder));
    let mut p = probe(editor());
    p.window_title = [Some("x.md".into()), Some("x.md".into())].into();
    p.document = [Some(root.join("clients/private/x.md"))].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Folder));
    let mut p = probe(editor());
    p.document = [Some(root.join("x.txt"))].into();
    assert!(read(&mut p, &on(), &rules).is_ok());

    // macOS keeps /tmp, /var and /etc under /private, which is no private folder of the person's;
    // /private itself is named for one.
    if cfg!(unix) {
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        std::fs::write(temp.path().join("x.txt"), "Plan.\n").unwrap();
        for (doc, gated) in [
            (temp.path().join("x.txt"), None),
            ("/etc/hosts".into(), None),
            ("/private".into(), Some(Gated::Folder)),
        ] {
            let mut p = probe(editor());
            p.document = [Some(doc.clone())].into();
            assert_eq!(read(&mut p, &on(), &rules).err(), gated, "{doc:?}");
        }
    }

    // The root folder holds every document.
    if cfg!(unix) {
        let rules = crate::rules(&Rows {
            never: vec![never(Kind::Folder, "/")],
            ..Rows::default()
        });
        let mut p = probe(editor());
        p.document = [Some(root.join("x.txt"))].into();
        assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Folder));
    }
}
