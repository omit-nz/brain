//! The entries that client records give, and when two entries are the same name. The reader of
//! the records is the caller's, since this crate sits below the one that keeps them.

use crate::fold::fold_compatible_keeping_accents;
use crate::list::parts;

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

/// `name` without its trailing legal words, while three letters or digits are left.
fn short(name: &str) -> &str {
    let trailing = |c: char| c == ',' || c == '&' || c.is_whitespace();
    let mut kept = name.trim();
    while let Some(at) = kept.rfind(|c: char| c == ',' || c.is_whitespace()) {
        let word: String = kept[at..]
            .chars()
            .skip(1)
            .filter(|&c| c != '.')
            .flat_map(char::to_lowercase)
            .collect();
        let rest = kept[..at].trim_end_matches(trailing);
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

/// A contact is one untyped string: a mail address, a name, or what is neither, a phone number
/// among them.
fn contact(written: &str, into: &mut Vec<String>) {
    let written = written.trim();
    if !written.contains('@') {
        if written.chars().any(char::is_alphabetic) && !written.chars().any(char::is_numeric) {
            into.push(written.into());
        }
        return;
    }
    let angled = written.strip_suffix('>').and_then(|w| w.rsplit_once('<'));
    let address = match angled {
        Some((name, address)) => {
            let name = name.trim().trim_matches('"');
            if !name.is_empty() {
                into.push(name.into());
            }
            address.trim()
        }
        None => written,
    };
    into.push(address.into());
    if let Some((_, domain)) = address.rsplit_once('@')
        && !FREE_MAIL.contains(&domain.to_lowercase().as_str())
    {
        into.push(domain.into());
    }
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
            contact(written, &mut entries);
        }
        entries.extend(record.projects.iter().cloned());
    }
    entries
}

/// Two entries are the same name when these are equal: the parts of the entry with case,
/// composition and compatibility form folded, and accents kept.
pub(crate) fn key(entry: &str) -> Vec<String> {
    parts(&fold_compatible_keeping_accents(entry))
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
        assert_eq!(key("Zo\u{eb}"), key("zoe\u{308}"));
        assert_eq!(key("\u{ff3a}orb"), key("zorb"));
        assert_ne!(key("Zo\u{eb}"), key("Zoe"));
        assert_ne!(key("Zorb"), key("Zorb Holdings"));
    }
}
