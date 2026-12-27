//! The entries that client records give, and when two entries are the same name. The reader of
//! the records is the caller's, since this crate sits below the one that keeps them.

use crate::fold::fold_compatible_keeping_accents;
use crate::list::{BREAKS, parts, unbulleted};

/// What one client record holds, each value as it is stored.
#[derive(Debug, Clone, Default)]
pub struct Record {
    pub name: String,
    pub domains: Vec<String>,
    pub contacts: Vec<String>,
    pub projects: Vec<String>,
}

/// Reads every client record, active and past, or says why it cannot.
pub type Records<'a> = &'a dyn Fn() -> Result<Vec<Record>, &'static str>;

/// The words a company name may end in that people leave off.
const LEGAL: &[&str] = &[
    "ltd",
    "limited",
    "inc",
    "incorporated",
    "llc",
    "llp",
    "lp",
    "plc",
    "gmbh",
    "ag",
    "bv",
    "nv",
    "pty",
    "co",
    "company",
    "corp",
    "corporation",
    "trust",
];

/// Domains anyone may hold an address at, which so name no client.
const FREE_MAIL: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "proton.me",
    "protonmail.com",
    "aol.com",
    "gmx.com",
    "xtra.co.nz",
];

/// `name` without what may follow its last word: signs, and a part in brackets such as a country.
fn untailed(name: &str) -> &str {
    let signs = |c: char| c.is_whitespace() || ",&;:/+-".contains(c);
    let mut kept = name.trim_end_matches(signs);
    while let Some((before, _)) = kept.strip_suffix(')').and_then(|k| k.rsplit_once('(')) {
        kept = before.trim_end_matches(signs);
    }
    kept
}

/// `name` without its trailing legal words, while three letters or digits are left.
fn short(name: &str) -> &str {
    let between = |c: char| c == ',' || c == '/' || c.is_whitespace();
    let mut kept = name.trim();
    loop {
        let bare = untailed(kept);
        let Some(at) = bare.rfind(between) else {
            break;
        };
        let word: String = bare[at..]
            .chars()
            .skip(1)
            .filter(|&c| c != '.')
            .flat_map(char::to_lowercase)
            .collect();
        let mut rest = untailed(&bare[..at]);
        // "and Company" is left off whole, as "& Co" is.
        if let Some((before, last)) = rest.rsplit_once(char::is_whitespace)
            && last.eq_ignore_ascii_case("and")
        {
            rest = untailed(before);
        }
        let enough = rest
            .chars()
            .filter(|c| c.is_alphanumeric())
            .nth(2)
            .is_some();
        if !LEGAL.contains(&word.as_str()) || !enough {
            break;
        }
        kept = rest;
    }
    kept
}

/// What ends one part of a contact and starts another.
const BETWEEN: [char; 10] = ['<', '>', '(', ')', '[', ']', ',', ';', '|', ':'];

/// The names between the signs of a contact.
fn names_in(written: &str) -> Vec<String> {
    // A dash with space on both sides starts a role; one inside a name has none.
    let written = written.replace(" - ", ";").replace(" \u{2013} ", ";");
    let mut names = Vec::new();
    for (place, part) in written.split_inclusive(BETWEEN).enumerate() {
        let words: Vec<&str> = part
            .trim_end_matches(BETWEEN)
            .split_whitespace()
            .filter(|word| !word.contains('@') && !word.chars().any(char::is_numeric))
            .collect();
        let name = words.join(" ");
        let name = name.trim_matches('"').trim();
        // After the first part a lone word is more often "work" or "mobile" than a name. A script
        // that writes a name unspaced is kept.
        let lone = words.len() == 1 && name.contains(|c: char| c.is_ascii_alphabetic());
        // Before a colon stands a label such as "Work email", or a name, each word of it capital.
        let labels = part.ends_with(':')
            && (lone || words.iter().any(|w| w.starts_with(char::is_lowercase)));
        if !(labels || lone && place > 0) {
            names.push(name.into());
        }
    }
    names
}

/// Whether a contact's value is long enough to list: three letters or digits, or two where one is
/// past the Latin alphabets, since a script may write a whole name so.
fn long_enough(value: &str) -> bool {
    let signs = || value.chars().filter(|c| c.is_alphanumeric());
    let needed = if signs().any(|c| c > '\u{24f}') { 2 } else { 3 };
    signs().nth(needed - 1).is_some()
}

/// A contact is one untyped string: a mail address, a name, or what is neither, a phone number
/// among them. One that holds an address may hold several, with names around them.
fn contact(written: &str, into: &mut Vec<String>) {
    let written = written.trim();
    let mut names: Vec<String> = Vec::new();
    if !written.contains('@') {
        if written.chars().any(char::is_numeric) {
            return;
        }
        // Whole as written, unless it is a label alone, and each name in it.
        if !written.ends_with(':') {
            names.push(written.into());
        }
    } else if let Some((before, _)) = written.split_once('<')
        && !before.contains(['@', '(', ';'])
        && !before.chars().any(char::is_numeric)
        && !before.trim_end().ends_with(':')
    {
        // What a mail client writes before `<` is a name, whatever signs it holds.
        names.push(before.trim().trim_matches('"').trim().into());
    }
    names.extend(names_in(written));
    for (index, name) in names.iter().enumerate() {
        if name.chars().any(char::is_alphabetic)
            && long_enough(name)
            && !names[..index].contains(name)
        {
            into.push(name.clone());
        }
    }
    let addresses = written
        .split(|c: char| c.is_whitespace() || BETWEEN.contains(&c) || c == '"')
        .filter(|word| word.contains('@'));
    for address in addresses {
        let address = address
            .trim_start_matches(['\'', '`', '*', '{'])
            .trim_end_matches(|c: char| c.is_ascii_punctuation() && c != '@');
        // Nor is a sign alone, such as the `@` of "Quill @ Zorblat", an address.
        if !long_enough(address) {
            continue;
        }
        into.push(address.into());
        if let Some((local, domain)) = address.rsplit_once('@')
            && !local.is_empty()
            && domain.contains('.')
            && long_enough(domain)
            && !FREE_MAIL.contains(&domain.to_lowercase().as_str())
        {
            into.push(domain.into());
        }
    }
}

/// Whether `line` is nothing but words a company name ends in.
pub(crate) fn legal_alone(line: &str) -> bool {
    line.split_whitespace().all(|word| {
        let bare: String = word.chars().filter(char::is_ascii_alphanumeric).collect();
        LEGAL.contains(&bare.to_ascii_lowercase().as_str())
    })
}

/// Every entry `records` give.
pub(crate) fn entries(records: &[Record]) -> Vec<String> {
    let mut entries = Vec::new();
    for record in records {
        entries.push(record.name.clone());
        let short = short(&record.name);
        if short != record.name.trim() {
            entries.push(short.into());
        }
        entries.extend(record.domains.iter().cloned());
        for written in &record.contacts {
            for line in written.split(BREAKS) {
                contact(line, &mut entries);
            }
        }
        entries.extend(record.projects.iter().cloned());
    }
    entries
}

/// Two entries are the same name when these are equal: the parts of the entry with case,
/// composition and compatibility form folded, and accents kept.
pub(crate) fn key(entry: &str) -> Vec<String> {
    parts(&unbulleted(&fold_compatible_keeping_accents(entry)))
        .into_iter()
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str) -> Record {
        Record {
            name: name.into(),
            domains: Vec::new(),
            contacts: Vec::new(),
            projects: Vec::new(),
        }
    }

    #[test]
    fn a_record_gives_its_entries() {
        let r = Record {
            domains: vec!["zorblat.example".into()],
            contacts: vec![
                "Quill Vantor <quill@vantor.example>".into(),
                "mo@gmail.com".into(),
                "Ysolde".into(),
                "021 555 0100".into(),
                "Level 4".into(),
            ],
            projects: vec!["Bluefin".into()],
            ..record("Zorblat Widgets Ltd")
        };
        assert_eq!(
            entries(&[r]),
            [
                "Zorblat Widgets Ltd",
                "Zorblat Widgets",
                "zorblat.example",
                "Quill Vantor",
                "quill@vantor.example",
                "vantor.example",
                "mo@gmail.com",
                "Ysolde",
                "Bluefin",
            ]
        );
    }

    #[test]
    fn every_trailing_legal_word_is_left_off() {
        for (name, short) in [
            ("Zorblat Widgets Pty Ltd", "Zorblat Widgets"),
            ("Zorblat Widgets, Inc.", "Zorblat Widgets"),
            ("Zorblat & Co", "Zorblat"),
            ("Zorblat L.L.C.", "Zorblat"),
            ("Zorblat,GmbH", "Zorblat"),
            ("Qx Pty Ltd", "Qx Pty"),
        ] {
            assert_eq!(entries(&[record(name)]), [name, short], "{name}");
        }
    }

    #[test]
    fn a_legal_word_that_is_not_quite_last_is_left_off() {
        for name in [
            "Zorblat Ltd (NZ)",
            "Zorblat Ltd;",
            "Zorblat/Ltd",
            "Zorblat and Company",
        ] {
            assert_eq!(entries(&[record(name)]), [name, "Zorblat"], "{name}");
        }
        for name in ["Zorblat (NZ)", "Zorblat and Ysolde", "Zorblat;"] {
            assert_eq!(entries(&[record(name)]), [name], "{name}");
        }
    }

    #[test]
    fn a_contact_gives_every_address_and_name_in_it() {
        let given = |written: &str| {
            let r = Record {
                contacts: vec![written.into()],
                ..record("Zorblat")
            };
            entries(&[r]).split_off(1)
        };
        for written in [
            "Quill Vantor <quill@vantor.example> (work)",
            "Quill Vantor <quill@vantor.example>, 021 555 0100",
            "quill@vantor.example (Quill Vantor)",
            "Quill Vantor quill@vantor.example",
            "mailto:quill@vantor.example. Quill Vantor 021 555 0100",
        ] {
            let found = given(written);
            for want in ["Quill Vantor", "quill@vantor.example", "vantor.example"] {
                assert!(found.iter().any(|e| e == want), "{written}: {found:?}");
            }
            assert_eq!(found.len(), 3, "{written}: {found:?}");
        }
        assert_eq!(
            given("quill@vantor.example; mo@ysolde.example"),
            [
                "quill@vantor.example",
                "vantor.example",
                "mo@ysolde.example",
                "ysolde.example",
            ]
        );
        assert_eq!(
            given("Email: quill@vantor.example, mobile"),
            ["quill@vantor.example", "vantor.example"]
        );
        assert_eq!(given("@quillv"), ["@quillv"], "a handle names no domain");
        assert_eq!(given("quill@"), ["quill@"]);
        let addressed = ["quill@vantor.example", "vantor.example"];
        let unspaced = "\u{5c71}\u{7530}";
        for (written, name) in [
            ("Quill quill@vantor.example", "Quill"),
            ("quill@vantor.example (\u{5c71}\u{7530})", unspaced),
            ("Quill Vantor 021 <quill@vantor.example>", "Quill Vantor"),
        ] {
            let want = [&[name][..], &addressed].concat();
            assert_eq!(given(written), want, "{written}");
        }
        assert_eq!(
            given("mo@ysolde.example, Quill Vantor <quill@vantor.example>"),
            [
                "Quill Vantor",
                "mo@ysolde.example",
                "ysolde.example",
                "quill@vantor.example",
                "vantor.example",
            ]
        );
    }

    #[test]
    fn a_contact_with_signs_around_it_gives_its_addresses_and_names() {
        let given = |written: &str| {
            let r = Record {
                contacts: vec![written.into()],
                ..record("Zorblat")
            };
            entries(&[r]).split_off(1)
        };
        for written in [
            "[quill@vantor.example]",
            "Quill Vantor [mailto:quill@vantor.example]",
            "quill@vantor.example!",
            "'quill@vantor.example'",
            "MAILTO:quill@vantor.example",
        ] {
            let found = given(written);
            for want in ["quill@vantor.example", "vantor.example"] {
                assert!(found.iter().any(|e| e == want), "{written}: {found:?}");
            }
        }
        assert_eq!(given("MAILTO:mo@gmail.com"), ["mo@gmail.com"]);
        for written in [
            "Quill Vantor; Mo Ysolde",
            "Quill Vantor (CEO)",
            "Quill Vantor, Director",
            "Quill Vantor - CEO",
            "Quill Vantor: quill@vantor.example",
            "Accounts contact: Quill Vantor <quill@vantor.example>",
        ] {
            let found = given(written);
            assert!(
                found.iter().any(|e| e == "Quill Vantor"),
                "{written}: {found:?}"
            );
        }
        assert!(
            given("Quill Vantor; Mo Ysolde")
                .iter()
                .any(|e| e == "Mo Ysolde")
        );
        for written in [
            "Work email: quill@vantor.example",
            "Email: quill@vantor.example",
        ] {
            assert_eq!(given(written), ["quill@vantor.example", "vantor.example"]);
        }
    }

    /// A sign or a label listed as a name would refuse every text that holds it.
    #[test]
    fn a_contact_gives_no_bare_sign_or_label() {
        let given = |written: &str| {
            let r = Record {
                contacts: vec![written.into()],
                ..record("Zorblat")
            };
            entries(&[r]).split_off(1)
        };
        assert!(!given("Quill @ Zorblat").iter().any(|e| e == "@"));
        assert_eq!(given("mailto:@."), Vec::<String>::new());
        assert_eq!(given("Contact:"), Vec::<String>::new());
        assert_eq!(
            given("Email: <quill@vantor.example>"),
            ["quill@vantor.example", "vantor.example"]
        );
    }

    /// An entry of one or two signs would be found in most texts.
    #[test]
    fn a_contact_gives_no_entry_of_one_or_two_signs() {
        let given = |written: &str| {
            let r = Record {
                contacts: vec![written.into()],
                ..record("Zorblat")
            };
            entries(&[r]).split_off(1)
        };
        for written in ["J", "Jo", "N/A", "J.", "Jo;", "A <", "x@", "@b", "a@b"] {
            assert_eq!(given(written), Vec::<String>::new(), "{written}");
        }
        assert_eq!(given("J (work)"), ["J (work)"]);
        // A record's value is listed a line at a time, so each line must hold up on its own.
        assert_eq!(given("Quill\nJ\u{2028}Jo"), ["Quill"]);
        assert_eq!(
            given("A <quill@vantor.example>"),
            ["quill@vantor.example", "vantor.example"]
        );
        // A domain has a dot, or it is an ordinary word.
        assert_eq!(given("quill@home"), ["quill@home"]);
        assert_eq!(
            given("x@vantor.example"),
            ["x@vantor.example", "vantor.example"]
        );
        // Two signs are a whole name where a script writes one so.
        assert_eq!(given("\u{5c71}\u{7530}"), ["\u{5c71}\u{7530}"]);
        assert_eq!(given("\u{738b}"), Vec::<String>::new());
    }

    #[test]
    fn a_short_remainder_is_not_a_name() {
        assert_eq!(entries(&[record("Qx Ltd")]), ["Qx Ltd"]);
        assert_eq!(entries(&[record("Ltd")]), ["Ltd"]);
    }

    #[test]
    fn a_free_mail_domain_is_no_entry_in_any_case() {
        let r = Record {
            contacts: vec!["Mo@GMail.com".into(), "<jo@xtra.co.nz>".into()],
            ..record("Zorblat")
        };
        assert_eq!(entries(&[r]), ["Zorblat", "Mo@GMail.com", "jo@xtra.co.nz"]);
    }

    #[test]
    fn one_name_is_equal_in_any_case_and_form_and_not_without_its_accent() {
        assert_eq!(key("Zorb Holdings"), key("zorb-HOLDINGS"));
        // A list's point is no part of a name, so an allow line names a bulleted entry.
        assert_eq!(key("* Zorb"), key("Zorb"));
        assert_eq!(key("- X"), key("X"));
        assert_eq!(key("Zo\u{eb}"), key("zoe\u{308}"));
        assert_eq!(key("\u{ff3a}orb"), key("zorb"));
        assert_ne!(key("Zo\u{eb}"), key("Zoe"));
        assert_ne!(key("S\u{f8}ren"), key("Soren"));
        assert_ne!(key("Stra\u{df}e"), key("Strasse"));
        assert_ne!(key("Zorb"), key("Zorb Holdings"));
    }
}
