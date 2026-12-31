//! The entries that client records give, and when two entries are the same name. The reader of
//! the records is the caller's, since this crate sits below the one that keeps them.

use std::net::IpAddr;
use std::sync::LazyLock;

use brain_platform::screen::split_web_url;
use regex::{Captures, Regex};

use crate::fold::{UNSEEN, fold_compatible_keeping_accents, fold_keeping_accents};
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
    "ymail.com",
    "yahoo.co.nz",
    "yahoo.co.uk",
    "yahoo.com.au",
    "hotmail.co.nz",
    "hotmail.co.uk",
    "outlook.co.nz",
    "live.co.nz",
    "live.com.au",
];

/// Whether anyone may hold mail at `domain`, or at the host it stands under.
fn free_mail(domain: &str) -> bool {
    let domain = domain.to_lowercase();
    FREE_MAIL.iter().any(|free| {
        domain
            .strip_suffix(free)
            .is_some_and(|under| under.is_empty() || under.ends_with('.'))
    })
}

/// `name` without what may follow its last word: signs, and a part in brackets such as a country.
fn untailed(name: &str) -> &str {
    let signs = |c: char| c.is_whitespace() || ",&;:/+-".contains(c);
    let mut kept = name.trim_end_matches(signs);
    while let Some((before, _)) = kept.strip_suffix(')').and_then(|k| k.rsplit_once('(')) {
        kept = before.trim_end_matches(signs);
    }
    kept
}

/// Trade mark, service mark, registered and copyright signs, some of which fold into letters and
/// would join the word before them, with the letter or digit that follows one inside a word.
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\x{a9}\x{ae}\x{2117}\x{2120}\x{2122}]([\p{L}\p{N}])?").expect("a fixed pattern")
});

/// Words that alone name nobody, so no name is cut down to one of them.
const ORDINARY: &[&str] = &["the", "our", "new", "one", "all", "and", "for"];

/// `name` without its trailing legal words, while three letters or digits are left and they are
/// more than an ordinary word.
fn short(name: &str) -> &str {
    let between = |c: char| c == ',' || c == '/' || c.is_whitespace();
    let mut kept = name.trim();
    loop {
        // A full stop after a bracketed part, or one that stands alone, is no part of the last word.
        let unpointed = kept.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
        let alone = kept[unpointed.len()..].starts_with(char::is_whitespace);
        let bare = untailed(if alone || unpointed.ends_with(')') {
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
        let ordinary = ORDINARY.iter().any(|word| rest.eq_ignore_ascii_case(word));
        if !LEGAL.contains(&word.as_str()) || !enough || ordinary {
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
            if long_enough(domain) && !free_mail(domain) {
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
/// legal word or after it. Of the signs that do not show only a zero width space stands between
/// two words; the others, and a trade mark with a letter after it, stand inside one.
fn shortened(name: &str, into: &mut Vec<String>) {
    let written = short(name);
    if written != name.trim() {
        add(into, written);
    }
    let unbroken = UNSEEN.replace_all(name, |found: &Captures| {
        if &found[0] == "\u{200b}" {
            "\u{200b}"
        } else {
            ""
        }
    });
    let spaced = MARKS.replace_all(&unbroken, |found: &Captures| {
        let inside = found.get(1).is_some();
        if inside {
            found[0].to_string()
        } else {
            " ".into()
        }
    });
    for reading in readings(&spaced) {
        let folded = fold_keeping_accents(&reading);
        let read = short(&folded);
        if long_enough(read) && !into.iter().any(|held| key(held) == key(read)) {
            into.push(read.into());
        }
    }
}

/// The host of a stored domain, without the scheme, user, `www.` and port it may be written
/// with, and whether more than the host is stored: a path, query or fragment.
fn host_of(stored: &str) -> Option<(String, bool)> {
    let folded = fold_compatible_keeping_accents(stored.trim());
    let written = folded.trim_matches(['<', '>']);
    let written = written.strip_prefix("mailto:").unwrap_or(written);
    let after = SCHEME
        .find(written)
        .map_or(written, |scheme| &written[scheme.end()..]);
    let end = after.find(['/', '\\', '?', '#']).unwrap_or(after.len());
    let url = format!("https://{}", &after[..end]);
    let (host, _) = split_web_url(&url)?;
    let more = !after[end..].trim_matches(['/', '\\', '?', '#']).is_empty();
    Some((host.strip_prefix("www.").unwrap_or(&host).into(), more))
}

static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9+.\-]*://").expect("a fixed pattern"));

/// Whether `host` is written as a host is: names with a dot between, and nothing else.
fn well_formed(host: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    host.contains('.') && host.chars().all(part)
}

/// Whether a host can name a client: not an address of numbers, and not one anyone may hold mail
/// at.
fn may_name(host: &str) -> bool {
    well_formed(host) && host.parse::<IpAddr>().is_err() && long_enough(host) && !free_mail(host)
}

/// The bare host a stored domain also gives, one outside ASCII both in letters, as a text writes
/// it, and in the `xn--` form a browser has. None where more than the host is stored: the host
/// may then be one many share, and the client only what stands under it.
fn bare_hosts(stored: &str) -> impl Iterator<Item = String> {
    let host = host_of(stored).and_then(|(host, more)| (!more && may_name(&host)).then_some(host));
    let written = stored.to_lowercase();
    host.into_iter()
        .flat_map(|host| {
            let letters = idna::domain_to_unicode(&host).0;
            let ascii = (letters != host).then_some(host);
            [Some(letters), ascii]
        })
        .flatten()
        .filter(move |host| *host != written)
}

/// How many domains of `records` are guarded only as written: no host is read from them, or more
/// stands after it and no record gives that host alone.
pub(crate) fn pathed(records: &[Record]) -> usize {
    let domains = || records.iter().flat_map(|record| &record.domains);
    let alone: Vec<String> = domains()
        .filter_map(|stored| host_of(stored))
        .filter_map(|(host, more)| (!more).then_some(host))
        .collect();
    domains()
        .filter(|stored| match host_of(stored) {
            Some((host, _)) if host.parse::<IpAddr>().is_ok() => false,
            Some((host, more)) if well_formed(&host) => {
                more && may_name(&host) && !alone.contains(&host)
            }
            _ => true,
        })
        .count()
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
            given.extend(bare_hosts(stored));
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
            "http://www.zorblat.example:8080/",
            "<https://zorblat.example>",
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
            "https://portal.example/#/clients/zorblat",
            "https://portal.example/?client=zorblat",
            "http://127.0.0.1:3000",
            "http://192.168.1.10/",
            "http://[::1]:8080/",
            "http://localhost:3000",
            "https://x.y/",
            "https://www.gmail.com/",
        ] {
            assert_eq!(of_domain(written), [written], "{written}");
        }
    }

    #[test]
    fn a_host_outside_ascii_is_listed_in_letters_and_as_a_browser_has_it() {
        for written in ["https://www.bücher.example/", "www.bücher.example"] {
            let given = of_domain(written);
            for host in ["bücher.example", "xn--bcher-kva.example"] {
                assert!(given.iter().any(|e| e == host), "{written}: {given:?}");
            }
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
    fn an_address_in_a_query_is_not_the_domain() {
        let written = "www.zorblat.example/?u=https://vantor.example";
        assert_eq!(of_domain(written), [written]);
    }

    /// A list line keeps a sign that is part of a name, and so does a record.
    #[test]
    fn a_sign_that_is_part_of_a_name_is_kept() {
        for (name, bare) in [
            ("\u{2116} 500 Ltd", "500"),
            ("360\u{b0} Ltd", "360"),
            ("360\u{b0}", "360"),
        ] {
            assert!(!gives(&record(name), bare), "{name:?}");
        }
        assert!(!gives(&record("Go \u{25ba} To"), "Go To"));
    }

    #[test]
    fn a_sign_that_is_no_space_does_not_split_a_word() {
        for sign in [
            "\u{ae}", "\u{2122}", "\u{2060}", "\u{200c}", "\u{200d}", "\u{feff}", "\u{200e}",
            "\u{fe0f}", "\u{34f}",
        ] {
            let name = format!("Sun{sign}trust");
            assert!(!gives(&record(&name), "Sun"), "{name:?}");
        }
    }

    #[test]
    fn a_full_stop_after_a_trade_mark_does_not_hide_the_short_name() {
        for written in [
            "Zorblat Widgets Ltd\u{ae}.",
            "Zorblat Widgets Ltd\u{2122}.",
            "Zorblat Widgets Ltd .",
        ] {
            assert!(gives(&record(written), "Zorblat Widgets"), "{written:?}");
        }
    }

    #[test]
    fn two_letters_left_by_a_trade_mark_are_not_listed() {
        assert_eq!(entries(&[record("AB\u{ae}")]), ["AB\u{ae}"]);
    }

    /// Nothing says which part of a path is the client, so the record is mended by hand.
    #[test]
    fn a_domain_guarded_only_as_written_is_counted() {
        let r = Record {
            domains: vec![
                "https://www.zorblat.example/en".into(),
                "github.com/zorblat".into(),
                "https://portal.example/?client=zorblat".into(),
                "https://ysolde.example/".into(),
                "vantor.example".into(),
                "https://gmail.com/zorblat".into(),
            ],
            ..record("Quill")
        };
        assert_eq!(pathed(&[r]), 3);
    }

    /// A text keeps the numero sign as a sign, so an entry that spells it "no" is found in
    /// ordinary text and never where the client is written.
    #[test]
    fn a_short_name_is_folded_as_the_text_it_is_looked_for_in() {
        for name in [
            "\u{2116} 8 Ltd",
            "\u{2116} 500 Ltd\u{ae}",
            "\u{2116} 500 Ltd\u{200b}",
        ] {
            let given = entries(&[record(name)]);
            assert!(given.iter().all(|e| !e.starts_with("no ")), "{given:?}");
        }
        assert!(gives(&record("\u{2116} 500 Ltd\u{ae}"), "\u{2116} 500"));
    }

    #[test]
    fn a_name_is_not_cut_to_an_ordinary_word() {
        for (name, short) in [
            ("The Trust Company Ltd", "The Trust"),
            ("The Trust Company", "The Trust"),
            ("Our Trust Ltd", "Our Trust"),
            ("New Company Ltd", "New Company"),
        ] {
            let given = entries(&[record(name)]);
            assert!(given.iter().any(|e| e == short), "{name}: {given:?}");
            let cut = short.split(' ').next().unwrap();
            assert!(!gives(&record(name), cut), "{name}: {given:?}");
        }
        for name in ["The Trust", "The Company", "The Co."] {
            assert_eq!(entries(&[record(name)]), [name], "{name}");
        }
    }

    #[test]
    fn a_zero_width_space_stands_between_two_words_of_a_name() {
        assert!(gives(&record("Zorblat\u{200b}Ltd"), "Zorblat"));
    }

    #[test]
    fn a_domain_also_stored_as_a_bare_host_is_no_gap() {
        for bare in ["zorblat.example", "https://zorblat.example/"] {
            let r = Record {
                domains: vec!["https://zorblat.example/en".into(), bare.into()],
                ..record("Quill")
            };
            assert_eq!(pathed(&[r]), 0, "{bare}");
        }
    }

    /// Nothing says what of these is a host, so the person is told of each.
    #[test]
    fn a_domain_that_gives_no_host_is_counted() {
        for written in [
            "https://zorblat.example,",
            "(https://zorblat.example)",
            "https:/zorblat.example",
            "http:zorblat.example",
            "https://www.zorblat.example (main site)",
            "www.zorblat.example, www.vantor.example",
            "*.zorblat.example",
        ] {
            let r = Record {
                domains: vec![written.into()],
                ..record("Quill")
            };
            assert_eq!(pathed(std::slice::from_ref(&r)), 1, "{written}");
            assert_eq!(entries(&[r]).split_off(1), [written], "{written}");
        }
    }

    #[test]
    fn an_empty_query_or_fragment_is_nothing_after_the_host() {
        for written in ["https://zorblat.example/#", "https://zorblat.example/?"] {
            assert_eq!(of_domain(written), [written, "zorblat.example"]);
        }
    }

    #[test]
    fn a_free_mail_host_in_any_region_or_under_one_is_no_entry() {
        for written in [
            "https://mail.yahoo.com/",
            "@hotmail.co.nz",
            "www.yahoo.co.nz",
            "@ymail.com",
        ] {
            assert_eq!(of_domain(written), [written], "{written}");
        }
        for written in ["jo@hotmail.co.nz", "jo@mail.yahoo.com"] {
            assert_eq!(given(written), [written], "{written}");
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
