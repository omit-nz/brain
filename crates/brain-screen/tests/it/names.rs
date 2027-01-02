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
        ("Re: jo@mailhost.example", HELD),
        // A name begins a word.
        ("Putui Glassworks - a", None),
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
        client("and", &["Ruru & Sons™"]),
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
        "Ruru and Sons - quote.md",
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

/// Typed against a name: every key cap, every number that is no decimal digit, and every
/// character of no letter category that decomposes to a number, a letter or a digit.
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
    let marks = [client("marks", &["\u{1f512}", "!!!"])];
    assert_eq!(titled(&marks, "\u{1f512} quote.md"), HELD);
    // Each row names something, not only the list as a whole.
    let never = [client("tui", &[]), client("zed", &[])];
    let gone = load(&never, &Ok(directory()));
    assert_eq!(gone.err(), Some(Unreadable { what: "never" }));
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
        client("r", &["Я+"]),
    ]);
    for (title, gated) in [
        ("main.c - Editor", None),
        ("~/C++/a.txt", HELD),
        ("A+ - quote.md", HELD),
        // A letter alone is the whole name, found as a word.
        ("Q - quote.md", HELD),
        ("quick.md - Editor", None),
        ("i++ - Editor", None),
        ("a.md - Editor", None),
        // No word in another alphabet either.
        ("Я дома", None),
        ("Я+ - Files", HELD),
    ] {
        assert_eq!(held.title(title), gated, "{title}");
    }
}

#[test]
fn a_letter_beside_any_symbol_is_held_as_written() {
    for name in ["Z*", "Z#", "Z$", "Z^", "Z°", "Z:", "Z!", "Z%", "Z\u{20e3}"] {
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
    // Nor inside another word: 투인서 begins with the jamo of 투이.
    let row = [client("k", &["투이"])];
    assert_eq!(titled(&row, "투인서 - Editor"), None);
    assert_eq!(titled(&row, "투이 - Editor"), HELD);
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
fn a_never_clients_project_word_gates() {
    let held = rules(&[client("tui", &[])]);
    assert_eq!(held.title("Harbour Refit - plan.md"), HELD);
    // Neither word of it alone, and no one word sign, which may be an ordinary word.
    // Nor a sign of another kind.
    for title in [
        "Harbour - plan.md",
        "Refit - plan.md",
        "Roofing - plan.md",
        "Node.js - plan.md",
        "gutters - plan",
        "north wing - plan.md",
    ] {
        assert_eq!(held.title(title), None, "{title}");
    }
}

/// A sign may need another reading than the one it folds to, so one is enough.
#[test]
fn a_title_with_a_sign_that_folds_to_a_letter_or_digit_is_gated_while_a_client_is_listed() {
    let row = [client("s", &["Studio 5"])];
    for title in [
        "Moa\u{2122} plan",
        "\u{2116}5 Cafe - plan",
        "Studio \u{277a} - plan",
        "1\u{200b}\u{20e3}Acme",
        "\u{ffbe}\u{ffc2}\u{ffa4}\u{ad6d}",
    ] {
        assert_eq!(titled(&row, title), HELD, "{title}");
        assert_eq!(titled(&[], title), None, "{title}");
    }
    // Joiners, half and full width letters, a letter that decomposes in a script written without
    // spaces, accents typed apart, a spacing mark, an ampersand and signs that fold to nothing can be read.
    for title in [
        "\u{645}\u{6cc}\u{200c}\u{631}\u{648}\u{645}",
        "\u{ff83}\u{ff9e}\u{ff70}\u{ff80}\u{ff8d}\u{ff9e}\u{ff70}\u{ff7d}",
        "\u{ff30}\u{ff2c}\u{ff21}\u{ff2e}",
        "\u{e04}\u{e33}\u{e16}\u{e32}\u{e21}",
        "\u{915}\u{93e}\u{92e}",
        "Moa \u{ff06} Tui",
        "Cafe\u{301}",
        "gutters - plan",
        "\u{1f3e0} Plan\u{ae}",
    ] {
        assert_eq!(titled(&row, title), None, "{title}");
    }
}

#[test]
fn a_hidden_character_does_not_split_or_join_a_name() {
    let held = rules(&[client("tui", &[]), client("m", &["!!!"])]);
    for title in [
        "Tui\u{200b}Glassworks",
        "Tui Glass\u{ad}works",
        "!\u{200b}!! - a",
        "Tui Glass\u{3164}works",
        "Tui Glass\u{2065}works",
    ] {
        assert_eq!(held.title(title), HELD, "{title}");
    }
}

#[test]
fn a_name_is_found_past_what_is_no_part_of_it() {
    for (name, title) in [
        // Hidden in the listed name: read as a space and as nothing.
        ("Moa\u{200b}Signs", "Moa Signs"),
        ("Moa\u{200b}Signs", "MoaSigns"),
        // A stroke that stretches a word, in the title or the name.
        ("محمد", "محـــمد"),
        ("محـمد", "محمد"),
        ("ߞߊ", "ߞ\u{7fa}ߊ"),
        // Around a letter and its symbol.
        ("(C++)", "C++ - a"),
        ("\u{2460} C++", "C++ - a"),
        ("C++", "c++ - a"),
        ("...", "... - a"),
    ] {
        assert_eq!(
            titled(&[client("k", &[name])], title),
            HELD,
            "{name}: {title}"
        );
    }
}

#[test]
fn a_single_letter_or_symbol_name_is_found_as_it_shows() {
    for (name, title) in [
        // A letter of a script written without spaces is a word by itself.
        ("王+", "王 - Files"),
        ("\u{260e}\u{fe0f}", "\u{260e} - Files"),
        ("\u{ac00}+", "\u{ac00} - Files"),
        // Old Korean, whose jamo make no syllable, with a particle written against it.
        (
            "\u{1112}\u{119e}\u{11ab}",
            "\u{1112}\u{119e}\u{11ab}의 견적",
        ),
        (
            "\u{1112}\u{119e}\u{11ab}",
            "\u{1112}\u{119e}\u{11ab}\u{1100}\u{119e} - a",
        ),
        (
            "\u{1112}\u{119e}\u{11ab}",
            "\u{1100}\u{119e}\u{1112}\u{119e}\u{11ab} - a",
        ),
    ] {
        assert_eq!(titled(&[client("k", &[name])], title), HELD, "{name}");
    }
}

/// "For" and "and" are written against the next word, in its script or before a Latin one.
#[test]
fn a_name_is_found_behind_a_word_written_against_it() {
    for (name, title) in [
        ("نجمة", "فاتورة لنجمة"),
        ("כוכב", "חשבונית לכוכב"),
        ("Acme", "חשבונית לAcme"),
        ("Acme", "فاتورة لAcme"),
        ("شركة النور", "عقد لشركة النور"),
        // Behind "for" the article loses its first letter.
        ("النور", "فاتورة للنور"),
        ("النور", "عقد والنور"),
        // A name of the article's two letters beside a symbol keeps both.
        ("آل+", "آل - a"),
    ] {
        assert_eq!(titled(&[client("k", &[name])], title), HELD, "{title}");
    }
    // The name's own words keep their space.
    let row = [client("k", &["شركة النور"])];
    assert_eq!(titled(&row, "شركةالنور"), None);
    // Only an article loses its alef: another name's first letter stays.
    assert_eq!(titled(&[client("k", &["احمد"])], "محمد"), None);
}

/// Thai and Lao am decompose, and are still letters of their words: what is left of a name
/// without one is not the name.
#[test]
fn a_letter_that_decomposes_to_an_accent_stays_in_its_word() {
    for (name, other) in [("ทองคำ", "ทอง"), ("ໜອງ", "ຂອງ")] {
        let row = [client("k", &[name])];
        assert_eq!(titled(&row, &format!("{name} - Editor")), HELD, "{name}");
        assert_eq!(titled(&row, &format!("{other} - Editor")), None, "{name}");
    }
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
