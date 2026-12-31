//! What a title is held against: the names, domains and contacts of the never clients.

use brain_screen::{Gated, Kind, Rules, Unreadable};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use crate::rows::{client, directory, load, rules, titled};
use crate::store::{open, raw};

const HELD: Option<Gated> = Some(Gated::Client);

#[test]
fn a_client_is_gated_by_domain_name_or_contact_in_the_title() {
    let held = rules(&[client("tui", &[])]);
    for (title, gated) in [
        ("quote.md - tui glassworks", HELD),
        // A slug in a title writes the name's spaces as - or _.
        ("tui-glassworks - Editor", HELD),
        ("~/jobs/Tui_Glassworks/quote.md", HELD),
        ("Re: accounts@tuiglass.example - Draft", HELD),
        // A name inside a longer word is not the name; a client not on the list is read.
        ("tui-glassworkshop - Editor", None),
        ("Tui Glassworkshop - Made Up", None),
        ("Kea Joinery - plan.md", None),
    ] {
        assert_eq!(held.title(title), gated, "{title}");
    }
}

/// Names fold as hours folds them: accents in either form, any space, any punctuation, and a
/// script written without spaces needs no space beside the name.
#[test]
fn a_name_is_found_however_it_is_written() {
    let held = rules(&[
        client("tui", &[]),
        client("ka", &["Kāinga Glassworks"]),
        client("jp", &["東京建設"]),
        client("kea", &[]),
        client("mix", &["Ruru建設"]),
        client("space", &["Kea 工房"]),
        client("tm", &["Moa Signs™"]),
        client("osaka", &["大阪 建設"]),
        client("nagoya", &["名古屋建設"]),
        client("ko", &["키위건설"]),
        client("marks", &["!!!", "≠≠", "tuiglass.example"]),
    ]);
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
        // A trademark sign is not a letter of the name, on either side.
        "Tui Glassworks™ - Brand guide",
        "Moa Signs - quote.md",
        // Two names in an unspaced script, with a space or without; a Korean particle.
        "大阪建設の見積",
        "名古屋 建設の見積",
        "키위건설의 견적",
        // A name with no word, beside a domain, in either Unicode form.
        "!!! - quote.md",
        "=\u{338}=\u{338} - quote.md",
    ] {
        assert_eq!(held.title(t), HELD, "{t}");
    }
}

/// Every number and every character that decomposes to a letter or digit, and every key cap, but
/// the plain letters and decimal digits, typed against a name.
#[test]
fn no_sign_typed_against_a_never_name_lets_it_through() {
    use GeneralCategory::*;
    let plain = |c| {
        matches!(
            get_general_category(c),
            UppercaseLetter | LowercaseLetter | TitlecaseLetter | OtherLetter | DecimalNumber
        )
    };
    let number = |c| matches!(get_general_category(c), LetterNumber | OtherNumber);
    let signs = (char::MIN..=char::MAX).filter(|&c| {
        let decomposed = || std::iter::once(c).nfkd().filter(|&d| d != c);
        !plain(c) && (number(c) || decomposed().any(|d| plain(d) || number(d)))
    });
    let key_caps = "#*0123456789"
        .chars()
        .flat_map(|c| [format!("{c}\u{fe0f}\u{20e3}"), format!("{c}\u{20e3}")]);
    // Letters by category that are another letter drawn differently.
    let drawn = ["\u{aa}", "\u{ba}"].map(String::from);
    let held = rules(&[client("a", &["Acme"])]);
    let through: Vec<String> = (signs.map(String::from).chain(key_caps).chain(drawn))
        .flat_map(|sign| [format!("{sign}Acme"), format!("Acme{sign}")])
        .filter(|title| held.title(title) != HELD)
        .collect();
    assert_eq!(through, Vec::<String>::new());
}

/// Thai am decomposes, and is still a letter of its word: what is left of a name without it is
/// not the name.
#[test]
fn a_letter_that_decomposes_to_an_accent_stays_in_its_word() {
    let row = [client("th", &["ทองคำ"])];
    assert_eq!(titled(&row, "ทองคำ - Editor"), HELD);
    assert_eq!(titled(&row, "ทอง - Editor"), None);
}

/// A client's domain as it may be typed: an address, a wildcard, a leading dot, under www, or
/// with a path. Its host is found in a title.
#[test]
fn a_domain_is_found_in_a_title_however_it_was_typed() {
    for form in [
        "https://tuiglass.example",
        "*.tuiglass.example",
        ".tuiglass.example",
        "www.tuiglass.example",
        "tuiglass.example/portal",
        "https://me@tuiglass.example",
        "@tuiglass.example",
    ] {
        let title = "Invoices - tuiglass.example";
        assert_eq!(titled(&[client("typed", &[form])], title), HELD, "{form}");
    }
}

#[test]
fn a_client_the_directory_dropped_stays_gated_by_the_names_its_row_kept() {
    let held = rules(&[client(
        "gone",
        &[
            "Ruru Cartage",
            "rurucartage.example",
            "desk@rurucartage.example",
        ],
    )]);
    for title in [
        "Ruru Cartage - invoice.md",
        "ssh desk@rurucartage.example",
        "rurucartage.example - Files",
    ] {
        assert_eq!(held.title(title), HELD, "{title}");
    }
}

#[test]
fn a_blank_name_gates_nothing_and_a_row_that_names_nothing_gives_no_rules() {
    let blank = [client("blank", &[" ", "Moa"])];
    assert_eq!(titled(&blank, "Plan - Made Up"), None);
    // Names that fold to no word are found as written.
    let marks = [client("marks", &["🔒", "!!!"])];
    assert_eq!(titled(&marks, "🔒 quote.md"), HELD);
    let gone = load(&[client("gone", &[])], &Ok(directory()));
    assert_eq!(gone.err(), Some(Unreadable { what: "directory" }));
}

#[test]
fn an_unreadable_directory_gives_no_rules() {
    let unread = load(&[], &Err(anyhow::anyhow!("locked")));
    assert_eq!(unread.err(), Some(Unreadable { what: "directory" }));
}

#[test]
fn a_one_letter_name_with_symbols_is_held_as_written() {
    let held = rules(&[
        client("a", &["A+"]),
        client("c", &["C++"]),
        client("q", &["Q"]),
    ]);
    for (title, gated) in [
        ("main.c - Editor", None),
        ("~/C++/a.txt", HELD),
        ("A+ - quote.md", HELD),
        // A letter alone is the whole name, found as a word.
        ("Q - quote.md", HELD),
        ("quick.md - Editor", None),
        ("i++ - Editor", None),
    ] {
        assert_eq!(held.title(title), gated, "{title}");
    }
}

#[test]
fn one_letter_with_a_symbol_is_no_word_in_another_alphabet() {
    let row = [client("k", &["Я+"])];
    assert_eq!(titled(&row, "Я дома"), None);
    assert_eq!(titled(&row, "Я+ - Files"), HELD);
}

#[test]
fn a_letter_beside_any_symbol_is_held_as_written() {
    for name in ["Z#", "Z$", "Z^", "Z°", "Z:", "Z!", "Z%", "Z\u{20e3}"] {
        let row = [client("k", &[name])];
        assert_eq!(titled(&row, "z.md - Editor"), None, "{name}");
        assert_eq!(titled(&row, &format!("{name} - Files")), HELD, "{name}");
    }
    // A longer name beside a symbol is a word of its own.
    assert_eq!(titled(&[client("k", &["Zed+"])], "zed - Files"), HELD);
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
        .filter(|(name, title)| titled(&[client("k", &[name])], title) != HELD)
        .collect();
    assert_eq!(missed, []);
    for (name, title) in [("E!", "Plan E - Docs"), ("5%", "Chapter 5 - Docs")] {
        let row = [client("k", &[name])];
        assert_eq!(titled(&row, title), None, "{name}");
    }
    // A name typed with a full width sign keeps the word it held.
    let row = [client("k", &["E\u{ff01}"])];
    assert_eq!(titled(&row, "e.md - Editor"), HELD);
}

#[test]
fn a_korean_name_is_joined_only_between_hangul() {
    for (name, title) in [
        ("Kea 키위 건설", "Kea 키위건설"),
        ("키위 건설 Kea", "키위건설 Kea"),
    ] {
        let row = [client("k", &[name])];
        assert_eq!(titled(&row, title), HELD, "{name}");
    }
    let row = [client("k", &["Moa Signs"])];
    assert_eq!(titled(&row, "moasigns - Editor"), None);
}

#[test]
fn a_korean_name_is_not_found_inside_another_word() {
    // 기안서, a draft, begins with the jamo of 기아.
    let row = [client("k", &["기아"])];
    assert_eq!(titled(&row, "기안서 - Editor"), None);
    assert_eq!(titled(&row, "기아 - Editor"), HELD);
}

/// The title as it is typed gates by itself, and so does the reading with its signs as spaces.
#[test]
fn a_name_is_read_as_typed_and_with_its_signs_as_spaces() {
    let held = rules(&[client("a", &["Acme"])]);
    for title in [
        "ＡＣＭＥ",
        "ＡＣＭＥ™",
        "Acme\u{1f3fd}",
        "Acme\u{20e3}",
        "Ac\u{ad}me",
        "Ac\u{3164}me",
    ] {
        assert_eq!(held.title(title), HELD, "{title}");
    }
}

#[test]
fn a_korean_name_is_found_however_it_is_spaced() {
    for (name, title) in [
        ("키위건설", "키위 건설 견적"),
        ("키위건설", "주식회사키위건설 견적"),
        ("키위 종합 건설", "키위종합 건설 견적"),
        ("Kea 키위건설", "Kea 키위 건설"),
        ("Kea Joinery", "Kea Joinery의 견적"),
    ] {
        assert_eq!(
            titled(&[client("k", &[name])], title),
            HELD,
            "{name}: {title}"
        );
    }
}

#[test]
fn an_ampersand_is_still_the_word_and_beside_a_sign() {
    for (name, title) in [
        ("Kea & Moa™", "Kea and Moa - a"),
        ("Kea and Moa", "Kea & Moa™ - a"),
        ("Kea and Moa", "Kea \u{ff06} Moa\u{2464} - a"),
    ] {
        assert_eq!(
            titled(&[client("k", &[name])], title),
            HELD,
            "{name}: {title}"
        );
    }
}

#[test]
fn an_address_inside_a_longer_entry_is_held_by_itself() {
    for (entry, title) in [
        (
            "Jo Moa <jo@tuiglass.example>",
            "Draft - jo@tuiglass.example",
        ),
        ("Jo Moa <jo@tuiglass.example>", "Jo Moa - a"),
        ("mailto:jo@tuiglass.example", "Draft - jo@tuiglass.example"),
        ("tuiglass.example?x=1", "Invoices - tuiglass.example"),
        ("ftp://tuiglass.example", "Invoices - tuiglass.example"),
        (
            "tuiglass.example, moa.example",
            "Invoices - tuiglass.example",
        ),
    ] {
        assert_eq!(titled(&[client("k", &[entry])], title), HELD, "{entry}");
    }
    // An email's domain may be shared by many, and a name with a dot is no domain.
    let mail = [client("k", &["jo@tuiglass.example"])];
    assert_eq!(titled(&mail, "Invoices - tuiglass.example"), None);
    let dotted = [client("k", &["Dr. Kea/Moa"])];
    assert_eq!(titled(&dotted, "dr kea notes"), None);
}

#[test]
fn a_never_clients_project_word_gates() {
    let held = rules(&[client("tui", &[])]);
    assert_eq!(held.title("Harbour Refit - plan.md"), HELD);
    // Neither word of it alone, and no one word sign, which may be an ordinary word.
    for title in ["Harbour - plan.md", "Refit - plan.md", "Roofing - plan.md"] {
        assert_eq!(held.title(title), None, "{title}");
    }
}

/// Each sign might need another reading, so two different ones gate whatever they name.
#[test]
fn a_title_with_two_different_signs_is_gated_while_a_client_is_listed() {
    let row = [client("s", &["Studio 5"])];
    for title in ["Studio \u{2464}\u{2122}", "Plan\u{2122} m\u{b2}"] {
        assert_eq!(titled(&row, title), HELD, "{title}");
        assert_eq!(titled(&[], title), None, "{title}");
    }
    // One sign repeated, and signs that stand for no letter or digit, can be read.
    for title in [
        "Moa\u{2122} and Tui\u{2122}",
        "\u{1f3e0} Plan\u{ae} \u{2122}",
    ] {
        assert_eq!(titled(&row, title), None, "{title}");
    }
}

#[test]
fn a_single_letter_or_symbol_name_is_found_as_it_shows() {
    for (name, title) in [
        // A letter of a script written without spaces is a word by itself.
        ("王+", "王 - Files"),
        ("\u{260e}\u{fe0f}", "\u{260e} - Files"),
        ("xn--rr-guab.example", "rūrū.example - Files"),
    ] {
        assert_eq!(titled(&[client("k", &[name])], title), HELD, "{name}");
    }
}

#[test]
fn a_lao_letter_that_decomposes_stays_in_its_word() {
    let row = [client("l", &["ໜອງ"])];
    assert_eq!(titled(&row, "ໜອງ - Editor"), HELD);
    assert_eq!(titled(&row, "ຂອງ - Editor"), None);
}

#[test]
fn the_directory_gives_a_clients_domain_and_contact() {
    let held = rules(&[client("tui", &[])]);
    for title in ["tuiglass.example - Files", "accounts@tuiglass.example"] {
        assert_eq!(held.title(title), HELD, "{title}");
    }
}

#[test]
fn a_row_of_another_kind_names_no_client() {
    let mut app = client("tui", &[]);
    app.kind = Kind::App;
    assert_eq!(titled(&[app], "Tui Glassworks - Files"), None);
}

#[test]
fn an_unreadable_never_list_gives_no_rules() {
    let o = open();
    let bad = "INSERT INTO never (kind, key, names) VALUES ('client', 'x', 'not json')";
    raw(&o).execute(bad, []).unwrap();
    let read = Rules::load(&o.store, &Ok(directory()));
    assert_eq!(read.err(), Some(Unreadable { what: "never" }));
}

#[test]
fn the_rules_print_no_name() {
    let said = format!("{:?}", rules(&[client("tui", &["Moa Signs"])]));
    assert_eq!(said, "Rules { .. }");
}
