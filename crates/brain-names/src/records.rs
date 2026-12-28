//! The entries that client records give, and when two entries are the same name. The reader of
//! the records is the caller's, since this crate sits below the one that keeps them.

use std::sync::LazyLock;

use brain_platform::screen::split_web_url;
use regex::Regex;

use crate::fold::{UNSEEN, fold_compatible_keeping_accents};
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

/// Signs such as a trade mark, some of which fold into letters and would join the word before
/// them. Math and money signs spell names, so they are not among these.
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{So}").expect("a fixed pattern"));

/// `name` without its trailing legal words, while three letters or digits are left.
fn short(name: &str) -> &str {
    let between = |c: char| c == ',' || c == '/' || c.is_whitespace();
    let mut kept = name.trim();
    loop {
        // A full stop after the bracketed part ends the whole name, not the part.
        let unpointed = kept.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
        let bare = untailed(if unpointed.ends_with(')') {
            unpointed
        } else {
            kept
        });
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

/// A mail address, wherever it stands in a contact, its domain a name or an IP address.
const ADDRESS: &str = concat!(
    r"[\p{L}\p{M}\p{N}._%+'\x{2019}\-]+@",
    // A name comes first, or one that starts with four numbers is cut to an IP address.
    r"(?:",
    // Each part of the domain starts and ends with a letter or digit, its marks with it.
    r"(?:[\p{L}\p{N}](?:[\p{L}\p{M}\p{N}\-]*[\p{L}\p{M}\p{N}])?\.)+",
    // The last is letters, or an encoded one, so a role written after a hyphen is left off.
    r"(?:[xX][nN]--[\p{L}\p{N}\-]*[\p{L}\p{N}]|\p{L}[\p{L}\p{M}]*)",
    r"|(?:[0-9]{1,3}\.){3}[0-9]{1,3})",
);

/// A word of a contact's name.
const WORD: &str = r"['\x{2019}]?\p{L}[\p{L}\p{M}'\x{2019}.\-]*";

static ADDRESSES: LazyLock<Regex> = LazyLock::new(|| Regex::new(ADDRESS).expect("a fixed pattern"));

/// The one form a contact gives a name in: `Name <address>`, the name words alone.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("^({WORD}(?: {WORD})*) <{ADDRESS}>$")).expect("a fixed pattern")
});

/// Whether a value is long enough to list: three letters or digits, or two where one is past the
/// Latin alphabets, since a script may write a whole name so.
fn long_enough(value: &str) -> bool {
    let latin = |c| {
        matches!(c,
            '\0'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' | '\u{2c60}'..='\u{2c7f}'
            | '\u{a720}'..='\u{a7ff}' | '\u{ff00}'..='\u{ff5e}')
    };
    let signs = || value.chars().filter(|c| c.is_alphanumeric());
    let needed = if signs().all(latin) { 3 } else { 2 };
    signs().nth(needed - 1).is_some()
}

/// A contact as it may look: what does not show dropped, or read as a space, since it may stand
/// inside a word or between two. Each run of spaces is one space.
fn readings(written: &str) -> [String; 2] {
    ["", " "].map(|sign| {
        let shown = UNSEEN.replace_all(written, sign);
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

/// The names a contact gives, when it is one line written in the one form that has one.
fn named(written: &str) -> Vec<String> {
    let mut names = Vec::new();
    if written.trim().contains(BREAKS) {
        return names;
    }
    for reading in readings(written) {
        let Some(name) = NAMED.captures(&reading).and_then(|found| found.get(1)) else {
            continue;
        };
        add(&mut names, name.as_str());
    }
    names.retain(|name| long_enough(name));
    names
}

fn add(entries: &mut Vec<String>, entry: &str) {
    if !entries.iter().any(|held| held == entry) {
        entries.push(entry.into());
    }
}

/// A contact is free text. Its mail addresses have a sure form, so each is taken with its domain;
/// a name is taken only from a contact that is `Name <address>` and nothing else. Each is a value
/// of its own, as written there, with the entries it gives: what else the field holds may change.
fn contact(written: &str) -> Vec<(String, Vec<String>)> {
    let mut given: Vec<(String, Vec<String>)> = named(written)
        .into_iter()
        .map(|name| (name.clone(), vec![name]))
        .collect();
    for reading in readings(written) {
        for address in ADDRESSES.find_iter(&reading) {
            let address = address.as_str().trim_start_matches(['\'', '\u{2019}', '.']);
            let Some((local, domain)) = address.rsplit_once('@') else {
                continue;
            };
            if local.is_empty() || given.iter().any(|(value, _)| value == address) {
                continue;
            }
            let mut entries = vec![address.into()];
            if long_enough(domain) && !FREE_MAIL.contains(&domain.to_lowercase().as_str()) {
                entries.push(domain.into());
            }
            given.push((address.into(), entries));
        }
    }
    given
}

/// How many contacts of `records` give no name.
pub(crate) fn unnamed(records: &[Record]) -> usize {
    records
        .iter()
        .flat_map(|record| &record.contacts)
        .filter(|written| !written.trim().is_empty() && named(written).is_empty())
        .count()
}

/// Whether `line` is nothing but words a company name ends in, with the "and" or "&" before
/// them.
pub(crate) fn legal_alone(line: &str) -> bool {
    line.split_whitespace()
        .map(|word| {
            let bare: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
            bare.to_lowercase()
        })
        .all(|bare| bare.is_empty() || bare == "and" || LEGAL.contains(&bare.as_str()))
}

/// Adds the forms of `name` without its legal words: as written, and as the matcher reads it,
/// since a sign that does not show, a wide letter or a trade mark may stand in the name, in the
/// legal word or after it. A soft hyphen only says where a word may break, so it is dropped.
fn shortened(name: &str, into: &mut Vec<String>) {
    let written = short(name);
    if written != name.trim() {
        add(into, written);
    }
    let unbroken = name.replace('\u{ad}', "");
    for reading in readings(&MARKS.replace_all(&unbroken, " ")) {
        let folded = fold_compatible_keeping_accents(&reading);
        let read = short(&folded);
        if long_enough(read) && !into.iter().any(|held| key(held) == key(read)) {
            into.push(read.into());
        }
    }
}

/// The host of a stored domain, without the scheme, user, `www.` and port it may be written
/// with. None where a path follows it: the host may then be one many share, and the client only
/// what stands under it.
fn bare_host(stored: &str) -> Option<String> {
    let folded = fold_compatible_keeping_accents(stored.trim());
    let after = folded.strip_prefix("mailto:").unwrap_or(&folded);
    let after = after.split_once("://").map_or(after, |(_, rest)| rest);
    let url = format!("https://{after}");
    let (host, path) = split_web_url(&url)?;
    if !path.trim_matches('/').is_empty() {
        return None;
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    Some(host.into())
}

/// Each value of `records` with the entries it gives. An ignored contact holds none.
pub(crate) fn by_value(records: &[Record]) -> Vec<(String, Vec<String>)> {
    let mut values = Vec::new();
    for record in records {
        let mut named = vec![record.name.clone()];
        shortened(&record.name, &mut named);
        values.push((record.name.clone(), named));
        let as_written = |value: &String| (value.clone(), vec![value.clone()]);
        for stored in &record.domains {
            let mut given = vec![stored.clone()];
            if let Some(host) = bare_host(stored)
                && host != stored.to_lowercase()
                && host.contains('.')
                && long_enough(&host)
                && !FREE_MAIL.contains(&host.as_str())
            {
                given.push(host);
            }
            values.push((stored.clone(), given));
        }
        values.extend(record.contacts.iter().flat_map(|written| contact(written)));
        values.extend(record.projects.iter().map(as_written));
    }
    values
}

/// Every entry `records` give.
#[cfg(test)]
fn entries(records: &[Record]) -> Vec<String> {
    let mut entries = Vec::new();
    for entry in by_value(records).into_iter().flat_map(|(_, e)| e) {
        add(&mut entries, &entry);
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

    fn gives(record: &Record, name: &str) -> bool {
        entries(std::slice::from_ref(record))
            .iter()
            .any(|entry| key(entry) == key(name))
    }

    #[test]
    fn the_short_name_is_given_however_the_legal_word_is_written() {
        for written in [
            "Zorblat Widgets Ltd\u{200b}",
            "Zorblat Widgets Lt\u{ad}d",
            "Zorblat Widgets \u{ff2c}\u{ff54}\u{ff44}",
            "Zorblat Widgets Ltd\u{ae}",
            "Zorblat Widgets Ltd\u{2122}",
            "Zorblat Widgets Ltd (NZ).",
        ] {
            assert!(gives(&record(written), "Zorblat Widgets"), "{written:?}");
        }
        assert!(gives(
            &record("Zorblat Caf\u{e9} Ltd."),
            "Zorblat Caf\u{e9}"
        ));
    }

    #[test]
    fn a_domain_is_given_bare_as_well() {
        for written in [
            "https://zorblat.example/",
            "http://www.zorblat.example:8080/?x=1",
            "www.zorblat.example",
            "@zorblat.example",
            "mailto:hi@zorblat.example",
            "https://mo:pw@zorblat.example/",
            "\u{ff57}\u{ff57}\u{ff57}.zorblat.example",
        ] {
            let r = Record {
                domains: vec![written.into()],
                ..record("Quill")
            };
            let given = entries(std::slice::from_ref(&r));
            assert!(given.iter().any(|e| e == "zorblat.example"), "{given:?}");
        }
    }

    /// Every entry of a record stored with this domain alone, past its name.
    fn of_domain(written: &str) -> Vec<String> {
        let r = Record {
            domains: vec![written.into()],
            ..record("Quill")
        };
        entries(&[r]).split_off(1)
    }

    /// Under a path the host is not the client's, and a free mail host is anyone's.
    #[test]
    fn a_host_that_names_no_client_is_not_listed_bare() {
        for written in [
            "https://github.com/zorblat",
            "facebook.com/zorblat",
            "https://www.linkedin.com/company/zorblat",
            "https://www.zorblat.example\\about",
            "@gmail.com",
            "mo@gmail.com",
            "https://www.gmail.com/",
        ] {
            assert_eq!(of_domain(written), [written], "{written}");
        }
    }

    #[test]
    fn a_user_and_password_are_no_part_of_a_host() {
        let written = "https://quill.vantor:hunter2@zorblat.example/";
        assert_eq!(of_domain(written), [written, "zorblat.example"]);
    }

    #[test]
    fn a_sign_inside_a_word_does_not_make_it_a_legal_word() {
        for name in ["Famous L&P", "Harbour A&G", "Best C$O", "Bistro Co\u{302}"] {
            assert!(
                !gives(&record(name), name.split(' ').next().unwrap()),
                "{name}"
            );
        }
        assert!(gives(&record("Famous L&P Ltd"), "Famous L&P"));
    }

    #[test]
    fn a_sign_before_the_legal_word_stays_on_the_short_name() {
        for (name, short) in [
            ("Why? Ltd", "Why?"),
            ("100% Ltd", "100%"),
            ("AB (NZ). Ltd", "AB (NZ)."),
        ] {
            assert_eq!(entries(&[record(name)]), [name, short], "{name}");
        }
    }

    #[test]
    fn a_soft_hyphen_does_not_split_a_word() {
        assert!(!gives(&record("Sun\u{ad}trust"), "Sun"));
    }

    #[test]
    fn a_trade_mark_does_not_hide_the_plain_name() {
        for written in ["Zorblat Widgets\u{2122}", "Zorblat\u{2122} Widgets"] {
            assert!(gives(&record(written), "Zorblat Widgets"), "{written:?}");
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

    /// The entries one contact gives, past the record's name.
    fn given(written: &str) -> Vec<String> {
        let r = Record {
            contacts: vec![written.into()],
            ..record("Zorblat")
        };
        entries(&[r]).split_off(1)
    }

    #[test]
    fn a_contact_written_name_and_address_gives_both() {
        for name in [
            "Quill Vantor",
            "Quill",
            "Mo O'Ysolde-Vantor Jr.",
            "\u{5c71}\u{7530}",
        ] {
            assert_eq!(
                given(&format!("{name} <quill@vantor.example>")),
                [name, "quill@vantor.example", "vantor.example"],
                "{name}"
            );
        }
    }

    /// Dropping an unseen sign that stood between two words joins them.
    #[test]
    fn an_unseen_sign_beside_an_address_does_not_lose_it() {
        for sign in ['\u{200b}', '\u{feff}', '\u{ad}', '\u{2060}', '\u{3164}'] {
            for written in [
                format!("quill@vantor.example{sign}mobile 021"),
                format!("Email{sign}quill@vantor.example"),
                format!("mo@ysolde.example{sign}quill@vantor.example"),
            ] {
                let found = given(&written);
                for entry in ["quill@vantor.example", "vantor.example"] {
                    assert!(found.iter().any(|e| e == entry), "{written:?}: {found:?}");
                }
            }
        }
    }

    #[test]
    fn an_unseen_sign_between_the_words_of_a_name_does_not_join_them() {
        for sign in ['\u{200b}', '\u{3164}'] {
            let written = format!("Ysolde{sign}Marr <ym@vantor.example>");
            let found = given(&written);
            assert!(
                found.iter().any(|e| e == "Ysolde Marr"),
                "{written:?}: {found:?}"
            );
        }
    }

    /// Two lines are two things, and one name read across them is neither.
    #[test]
    fn a_contact_of_two_lines_gives_no_name() {
        for end in [
            "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
        ] {
            let written = format!("Quill Vantor{end}Mo Ysolde <mo@ysolde.example>");
            assert_eq!(
                given(&written),
                ["mo@ysolde.example", "ysolde.example"],
                "{written:?}"
            );
            let two = Record {
                contacts: vec![written],
                ..record("Zorblat")
            };
            assert_eq!(unnamed(&[two]), 1);
        }
    }

    #[test]
    fn an_address_at_an_ip_address_is_one() {
        assert_eq!(
            given("Quill Vantor <quill@10.1.2.3>"),
            ["Quill Vantor", "quill@10.1.2.3", "10.1.2.3"]
        );
    }

    /// The IP form stops at four numbers, so a name that starts so must be read as a name.
    #[test]
    fn a_domain_that_starts_with_four_numbers_is_listed_whole() {
        for domain in [
            "10.1.2.3456.example",
            "123.45.67.89abc.example",
            "10.1.2.3.vantor.example",
        ] {
            assert_eq!(
                given(&format!("quill@{domain}")),
                [format!("quill@{domain}"), domain.to_string()]
            );
        }
    }

    /// Each looks like the form to whoever wrote it.
    #[test]
    fn a_space_that_is_doubled_or_unseen_does_not_lose_the_name() {
        for written in [
            "Quill  Vantor <quill@vantor.example>",
            "Quill\u{a0}Vantor\u{a0}<quill@vantor.example>",
            "Quill Van\u{200b}tor <quill@vantor.example>",
            "Quill Vantor \u{200b}<quill@vantor.example>\u{feff}",
        ] {
            let found = given(written);
            // A sign inside a word also lists the word split there, which refuses no more than that.
            for entry in ["Quill Vantor", "quill@vantor.example", "vantor.example"] {
                assert!(found.iter().any(|e| e == entry), "{written:?}: {found:?}");
            }
        }
    }

    /// A name read out of free text was listed wrong, or missed, in ways no list of signs ends.
    #[test]
    fn a_contact_in_any_other_form_gives_its_addresses_alone() {
        let addressed = ["quill@vantor.example", "vantor.example"];
        for written in [
            "quill@vantor.example",
            "<quill@vantor.example>",
            "Email quill@vantor.example",
            "Email: <quill@vantor.example>",
            "Work - quill@vantor.example",
            "Phone (after hours) quill@vantor.example",
            "Quill Vantor quill@vantor.example",
            "Quill Vantor<quill@vantor.example>",
            "\"Quill Vantor\" <quill@vantor.example>",
            "\u{201c}quill@vantor.example\u{201d}",
            "\u{ff08}quill@vantor.example\u{ff09}",
            "Quill Vantor (CEO) <quill@vantor.example>",
            "Quill Vantor / Mo Ysolde <quill@vantor.example>",
            "Quill Vantor - CEO <quill@vantor.example>",
            "Quill Vantor \u{2014} CEO <quill@vantor.example>",
            "Quill Vantor <quill@vantor.example> (work)",
            "Quill Vantor 021 <quill@vantor.example>",
            "mailto:quill@vantor.example?subject=Hello",
            "'quill@vantor.example'.",
        ] {
            assert_eq!(given(written), addressed, "{written}");
        }
        assert_eq!(
            given("Quill Vantor: quill@vantor.example; mo@ysolde.example"),
            [
                "quill@vantor.example",
                "vantor.example",
                "mo@ysolde.example",
                "ysolde.example",
            ]
        );
        for written in [
            "Quill Vantor",
            "Phone (after hours)",
            "021 555 0100",
            "@quillv",
            "quill@",
            "quill@home",
            "Quill @ Zorblat",
            "mailto:@.",
        ] {
            assert_eq!(given(written), Vec::<String>::new(), "{written}");
        }
    }

    /// A hyphen kept on a domain slips it past the free mail list, or lists one no text holds.
    #[test]
    fn an_address_ends_where_its_domain_does() {
        assert_eq!(given("mo@gmail.com-"), ["mo@gmail.com"]);
        let addressed = ["quill@vantor.example", "vantor.example"];
        for written in [
            "quill@vantor.example-CEO",
            "quill@vantor.example-",
            "-quill@vantor.example",
        ] {
            let found = given(written);
            assert!(
                found.iter().any(|e| e == "vantor.example"),
                "{written}: {found:?}"
            );
        }
        assert_eq!(given("quill@vantor.example-CEO"), addressed);
        assert_eq!(
            given("quill@xn--vantr-jua.xn--p1ai"),
            ["quill@xn--vantr-jua.xn--p1ai", "xn--vantr-jua.xn--p1ai"]
        );
        assert_eq!(
            given("quill@van-tor.example"),
            ["quill@van-tor.example", "van-tor.example"]
        );
    }

    /// An entry of one or two signs would be found in most texts, in any Latin spelling.
    #[test]
    fn a_name_of_one_or_two_signs_is_not_listed() {
        let addressed = ["quill@vantor.example", "vantor.example"];
        for name in ["J", "Jo", "H\u{1ed3}", "\u{ff2a}\u{ff4f}", "\u{738b}"] {
            assert_eq!(
                given(&format!("{name} <quill@vantor.example>")),
                addressed,
                "{name}"
            );
        }
    }

    #[test]
    fn a_contact_that_gives_no_name_is_counted() {
        let r = Record {
            contacts: vec![
                "Quill Vantor <quill@vantor.example>".into(),
                "mo@ysolde.example".into(),
                "Jo <jo@vantor.example>".into(),
                "021 555 0100".into(),
                "  ".into(),
            ],
            ..record("Zorblat")
        };
        assert_eq!(unnamed(&[r]), 3);
    }

    /// A letter past ASCII is a letter: without it "\u{c9}co" reads as "co" and is dropped.
    #[test]
    fn a_line_is_a_legal_word_only_with_all_its_letters() {
        for line in ["\u{c9}co", "\u{d6}ag", "\u{5c71}\u{7530}Ltd"] {
            assert!(!legal_alone(line), "{line}");
        }
        for line in ["Ltd", "Pty. Ltd.", "L.L.C.", "& Co", "and Company", "(Ltd)"] {
            assert!(legal_alone(line), "{line}");
        }
    }

    #[test]
    fn a_domain_with_an_empty_part_is_no_entry() {
        for written in ["user@.com", "user@..org", "user@.gmail.com"] {
            assert_eq!(given(written), Vec::<String>::new(), "{written}");
        }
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
