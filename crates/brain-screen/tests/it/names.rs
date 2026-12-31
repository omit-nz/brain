//! What a title is held against: the names, domains and contacts of the never clients.

use brain_screen::{Gated, Unreadable};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use crate::rows::{client, directory, load, rules, titled};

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
