//! The port's scrub of a window's title and address, kept before either is written. Part 1 reads no
//! window text, so there is no scrub of it here.

mod codes;
mod command;
mod url;

use std::cmp::Reverse;
use std::ops::Range;

use codes::codes;
use command::commands;
pub use url::scrub_url;
use url::{blanked, find_urls};

const SECRET: &str = "[SECRET]";
const CARD: &str = "[CARD]";
const CODE: &str = "[CODE]";

/// The most of a title or address that is read. The time a scan takes grows with the square of
/// the length, and a longer one is hidden whole: a cut could leave half a secret too short to
/// read as one.
const LIMIT: usize = 8 * 1024;

type Span = (Range<usize>, &'static str);

/// What an address in a title is blanked with before the scan: neither a space nor a word, so a
/// value that was an address ends where it did, and the scan reads across it where it reads
/// across a space.
const BLANK: char = '\u{1}';

const PREFIXES: &[(&str, usize)] = &[
    ("sk-", 16),
    ("sk_live_", 4),
    ("sk_test_", 4),
    ("rk_live_", 4),
    ("ghp_", 16),
    ("gho_", 16),
    ("github_pat_", 16),
    ("xoxa-", 8),
    ("xoxb-", 8),
    ("xoxp-", 8),
    ("xoxo-", 8),
    ("xoxs-", 8),
    ("xoxr-", 8),
    ("AKIA", 16),
    ("ASIA", 16),
    ("glpat-", 16),
    ("AIza", 30),
];

const ASSIGNED_NAMES: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "credential",
    "apikey",
    // `api_key` and `api-key` are held by these two.
    "_key",
    "-key",
];

/// Names that end a variable, as `DB_PASS`; anywhere else in a name they are part of a word.
const ASSIGNED_ENDS: &[&str] = &["_pass", "-pass"];

/// What may join a card's groups besides a space: a `-` or a `.`.
const CARD_MARKS: &[char] = &['-', '.'];

const QUOTES: &[(char, char)] = &[('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')];

/// Whether `scrub_title` hides this title whole because an address in it is glued to text before
/// it. It keeps no count: a caller that counts such titles calls this, and keeps only the number.
pub fn glued_address(s: &str) -> bool {
    s.len() <= LIMIT && find_urls(s).is_none()
}

/// A window title with what reads as a secret, a card number or a one-time code replaced by a
/// label, and each address in it cut as `scrub_url` cuts one. The title is read whole, its
/// addresses blanked, so a word before an address still names a code after it. A title with an
/// address glued to text before it, or longer than `LIMIT`, is hidden whole.
pub fn scrub_title(s: &str) -> String {
    if s.len() > LIMIT {
        return SECRET.to_string();
    }
    let Some(urls) = find_urls(s) else {
        return SECRET.to_string();
    };
    // The title is scanned as it is too: a key's armour holds a space, so no address holds it,
    // and a token glued to an address is split by the blanking.
    let mut found = scan(s);
    scan_text(&blanked(s, &urls), &mut found);
    let mut spans: Vec<(Range<usize>, String)> = found
        .iter()
        .map(|(r, label)| (r.clone(), label.to_string()))
        .collect();
    spans.extend(urls.into_iter().map(|u| {
        let kept = scrub_url(&s[u.clone()]);
        // A finding that runs past the address, or that what the address keeps would print, as a
        // code after its word, takes the whole address. What a query holds is never kept.
        let query = u.start + s[u.clone()].find(['?', '#']).unwrap_or(u.len());
        // What the address reads as on its own counts only right after its host, as in
        // `https://otp.example.com/482913`: deeper, a host named `code` would take every
        // pull request's number.
        let own: Vec<usize> = scan(&s[u.clone()])
            .into_iter()
            .map(|(r, _)| u.start + r.start)
            .collect();
        let after_words =
            |at: usize| !own.contains(&at) || s[u.start..at].matches('/').count() == 3;
        let shows = found.iter().any(|(r, _)| {
            let held = r.start.max(u.start)..r.end.min(query);
            (u.contains(&r.start) && r.end > u.end)
                || (held.start < held.end && after_words(r.start) && kept.contains(&s[held]))
        });
        (u, if shows { SECRET.into() } else { kept })
    }));
    // The sort is stable: of two equal spans the scan's label, pushed first, stands over the address.
    spans.sort_by_key(|(r, _)| (r.start, Reverse(r.end)));
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for (range, label) in spans {
        if range.start >= at {
            out.push_str(&s[at..range.start]);
            out.push_str(&label);
        }
        at = at.max(range.end);
    }
    out.push_str(&s[at..]);
    out
}

fn scan(s: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    private_keys(s, &mut spans);
    scan_text(s, &mut spans);
    spans
}

/// Every scan but the key scan.
fn scan_text(s: &str, spans: &mut Vec<Span>) {
    cards(s, spans);
    jwts(s, spans);
    prefixed(s, spans);
    hex_runs(s, spans);
    dense_runs(s, spans);
    assignments(s, spans);
    bearers(s, spans);
    codes(s, spans);
    commands(s, spans);
}

fn private_keys(s: &str, spans: &mut Vec<Span>) {
    const BEGIN: &str = "-----BEGIN ";
    let mut at = 0;
    while let Some(i) = s[at..].find(BEGIN) {
        let start = at + i;
        let name = start + BEGIN.len();
        at = name;
        let Some(close) = s[name..].find("-----") else {
            continue;
        };
        if !s[name..name + close].contains("PRIVATE KEY") {
            continue;
        }
        let body = name + close + 5;
        let end = s[body..]
            .find("-----END ")
            .and_then(|e| {
                let footer = body + e + 9;
                s[footer..].find("-----").map(|f| footer + f + 5)
            })
            .unwrap_or(s.len());
        spans.push((start..end, SECRET));
        at = end;
    }
}

/// Each longest run of the bytes `keep` takes.
fn byte_runs(b: &[u8], keep: impl Fn(u8) -> bool) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let end = run_end(b, i, &keep);
        if end > i {
            runs.push(i..end);
        }
        i = end.max(i + 1);
    }
    runs
}

fn luhn(b: &[u8], runs: &[Range<usize>]) -> bool {
    let digits: Vec<u32> = runs
        .iter()
        .flat_map(|r| b[r.clone()].iter().map(|d| u32::from(d - b'0')))
        .collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                [0, 2, 4, 6, 8, 1, 3, 5, 7, 9][d as usize]
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

fn cards(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let runs = byte_runs(b, |c| c.is_ascii_digit());
    let mut i = 0;
    while i < runs.len() {
        let mut digits = 0;
        let mut found = None;
        for j in i..runs.len() {
            let glued = j == i || {
                let gap = &s[runs[j - 1].end..runs[j].start];
                (1..=2).contains(&gap.chars().count())
                    && gap
                        .chars()
                        .all(|c| inline_space(c) || CARD_MARKS.contains(&c))
            };
            digits += runs[j].len();
            if !glued || digits > 19 {
                break;
            }
            if digits >= 13 && luhn(b, &runs[i..=j]) {
                found = Some(j);
            }
        }
        // Every start is tried, so a number glued before a card cannot take its first groups and
        // leave the rest: the spans overlap and the merge hides them all.
        if let Some(j) = found {
            spans.push((runs[i].start..runs[j].end, CARD));
        }
        i += 1;
    }
}

fn is_b64url(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

fn run_end(b: &[u8], from: usize, keep: impl Fn(u8) -> bool) -> usize {
    from + b[from..].iter().take_while(|&&c| keep(c)).count()
}

fn starts_word(b: &[u8], i: usize) -> bool {
    i == 0 || !b[i - 1].is_ascii_alphanumeric()
}

fn jwts(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    for (start, _) in s.match_indices("eyJ") {
        if !starts_word(b, start) {
            continue;
        }
        let first = run_end(b, start, is_b64url);
        if b.get(first) != Some(&b'.') {
            continue;
        }
        let second = run_end(b, first + 1, is_b64url);
        if second == first + 1 || b.get(second) != Some(&b'.') {
            continue;
        }
        spans.push((start..run_end(b, second + 1, is_b64url), SECRET));
    }
}

fn prefixed(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    for &(prefix, min_body) in PREFIXES {
        for (start, _) in s.match_indices(prefix) {
            if !starts_word(b, start) {
                continue;
            }
            let body = start + prefix.len();
            let end = run_end(b, body, is_b64url);
            if end - body >= min_body {
                spans.push((start..end, SECRET));
            }
        }
    }
}

fn hex_runs(s: &str, spans: &mut Vec<Span>) {
    let hex = byte_runs(s.as_bytes(), |c| c.is_ascii_hexdigit());
    spans.extend(
        hex.into_iter()
            .filter(|r| r.len() >= 32)
            .map(|r| (r, SECRET)),
    );
}

fn entropy(b: &[u8]) -> f64 {
    let mut counts = [0usize; 256];
    for &c in b {
        counts[usize::from(c)] += 1;
    }
    let n = b.len() as f64;
    counts
        .iter()
        .filter(|&&k| k > 0)
        .map(|&k| {
            let p = k as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// A path, a branch or a dated file name: separated parts, each a word of one case after its
/// first letter or in capitalised words (`QuietHarbor`), a number, or a word then a number. A
/// random token is not, though one made only of capitalised words with vowels reads as a name.
fn is_named(core: &[u8]) -> bool {
    let sep = |c: &u8| matches!(c, b'-' | b'_' | b'/');
    // `Xk92-Qp47-Lm83` is a token in groups: most of its parts mix letters and digits. Empty
    // parts, from doubled separators, are no parts.
    let mixed =
        |p: &&[u8]| p.iter().any(u8::is_ascii_digit) && p.iter().any(u8::is_ascii_alphabetic);
    let parts = core.split(sep).filter(|p| !p.is_empty()).count();
    // Each capital opens a word, two lower case letters or more with a vowel among the three or a
    // `y`, but for a run of them that ends the part, `s` or not, as in `OpenAI`, `GraphQL`, `iOS`
    // and `CPUs`. `KqzVbn` does neither. Before the first capital stands nothing, `i`, `e` or a
    // word, as `mac`.
    let vowel = |c: &u8| b"aeiouy".contains(&c.to_ascii_lowercase());
    let camel = |word: &[u8]| {
        let capitals: Vec<u8> = word
            .iter()
            .copied()
            .filter(u8::is_ascii_uppercase)
            .collect();
        let mut tails: Vec<&[u8]> = word.split(u8::is_ascii_uppercase).collect();
        let head = tails.remove(0);
        if let [.., b"", b"s"] = tails[..] {
            tails.pop();
        }
        let run = tails.iter().rev().take_while(|t| t.is_empty()).count();
        let words = if run >= 2 {
            &tails[..tails.len() - run]
        } else {
            &tails[..]
        };
        (matches!(head, b"" | b"i" | b"e") || (head.len() >= 2 && head.iter().any(vowel)))
            && words.iter().zip(&capitals).all(|(low, capital)| {
                *low == b"y" || (low.len() >= 2 && (vowel(capital) || low.iter().any(vowel)))
            })
    };
    core.iter().any(sep)
        && core.split(sep).filter(mixed).count() * 2 <= parts
        && core.split(sep).all(|part| {
            let letters = part.iter().take_while(|c| c.is_ascii_alphabetic()).count();
            let (word, number) = part.split_at(letters);
            number.iter().all(u8::is_ascii_digit)
                && word.get(1..).is_none_or(|tail| {
                    tail.iter().all(u8::is_ascii_lowercase)
                        || word.iter().all(u8::is_ascii_uppercase)
                        || camel(word)
                })
        })
}

fn dense_runs(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let token = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+' | b'/');
    for Range {
        start: run_start,
        end: i,
    } in byte_runs(b, token)
    {
        let mut end = i;
        while end > run_start && !b[end - 1].is_ascii_alphanumeric() {
            end -= 1;
        }
        let start = run_start
            + b[run_start..end]
                .iter()
                .take_while(|c| !c.is_ascii_alphanumeric())
                .count();
        let core = &b[start..end];
        let log = (core.len() as f64).log2();
        let floor = (log - 1.0).min(4.0);
        let dense = core.len() >= 20
            && core.iter().any(u8::is_ascii_digit)
            && core.iter().any(u8::is_ascii_lowercase)
            && core.iter().any(u8::is_ascii_uppercase)
            && entropy(core) >= floor
            && !is_named(core);
        if dense {
            let padding = if end == i {
                (run_end(b, i, |c| c == b'=') - i).min(2)
            } else {
                0
            };
            spans.push((start..end + padding, SECRET));
        }
    }
}

fn assignments(s: &str, spans: &mut Vec<Span>) {
    for (i, _) in s.match_indices(['=', ':']) {
        // Quotes escaped in JSON written into a string, `{\"password\": \"x\"}`, open a value too.
        // The closing `\"` reads as part of it, so the rest of the line goes, an accepted cost.
        let name_end = s[..i]
            .trim_end_matches(|c: char| inline_space(c) || c == BLANK || c == '\\' || is_quote(c))
            .len();
        let name_start = s[..name_end]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .len();
        let name = s[name_start..name_end].to_ascii_lowercase();
        let assigned = ASSIGNED_NAMES.iter().any(|k| name.contains(k))
            || ASSIGNED_ENDS.iter().any(|k| name.ends_with(k));
        if !assigned {
            continue;
        }
        // `==`, `:=` and `=>` are one operator: the value starts after all of it.
        let after = s[i + 1..].trim_start_matches(['=', '>']);
        let value = s.len()
            - after
                .trim_start_matches(|c| inline_space(c) || c == '\\')
                .len();
        let (start, end) = quoted(s, value).unwrap_or_else(|| {
            // An address as the value may be only the start of it, as in `password:
            // https://a.com/login hunter2`, so the next word with a letter or digit goes too.
            let word_end = |from: usize| {
                s[from..]
                    .find(char::is_whitespace)
                    .map_or(s.len(), |k| from + k)
            };
            let mut end = word_end(value);
            if s[value..end].contains(BLANK) {
                loop {
                    let next = s.len() - s[end..].trim_start_matches(inline_space).len();
                    if next == end {
                        break;
                    }
                    end = word_end(next);
                    if s[next..end].chars().any(char::is_alphanumeric) {
                        break;
                    }
                }
            }
            (value, end)
        });
        if end > start {
            spans.push((start..end, SECRET));
        }
    }
}

/// What the quote at `at` holds, to its close or the end of its line.
fn quoted(s: &str, at: usize) -> Option<(usize, usize)> {
    let first = s[at..].chars().next()?;
    let &(_, close) = QUOTES.iter().find(|&&(o, _)| o == first)?;
    let inner = at + first.len_utf8();
    // A quote after a backslash is part of the value.
    let mut escaped = false;
    let end = s[inner..].char_indices().find(|&(_, c)| {
        let ends = c == '\n' || (c == close && !escaped);
        escaped = c == '\\' && !escaped;
        ends
    });
    Some((inner, end.map_or(s.len(), |(k, _)| inner + k)))
}

/// A space within a line: any whitespace but a line break, so a no break or thin space too. Every
/// trim and gap in scrub takes this, not a list of its own.
fn inline_space(c: char) -> bool {
    c.is_whitespace() && c != '\n'
}

fn is_quote(c: char) -> bool {
    QUOTES.iter().any(|&(o, e)| c == o || c == e)
}

fn bearers(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let lower = s.to_ascii_lowercase();
    for scheme in ["bearer", "basic"] {
        for (i, m) in lower.match_indices(scheme) {
            let after = &s[i + m.len()..];
            let gap = after.trim_start_matches(inline_space);
            if gap.len() == after.len() {
                continue;
            }
            // A token runs past any quote to a space or straight quote, less a closing curly one.
            let token = gap.trim_start_matches(|c: char| c == '\\' || is_quote(c));
            let start = s.len() - token.len();
            let stop = token.find(|c: char| c.is_whitespace() || "\"'".contains(c));
            let word = &token[..stop.unwrap_or(token.len())];
            let end = start + word.trim_end_matches(is_quote).len();
            // `basic` needs its header or a token's shape, a digit, `=`, `+`, `/` or a capital
            // after the first letter: `Basic JavaScript` loses its word, an accepted cost.
            let shaped = scheme != "basic"
                || s[start..end].bytes().enumerate().any(|(k, c)| {
                    c.is_ascii_digit() || b"=+/".contains(&c) || (k > 0 && c.is_ascii_uppercase())
                })
                || header(&lower[..i]);
            if shaped && starts_word(b, i) && end - start >= 8 {
                spans.push((start..end, SECRET));
            }
        }
    }
}

/// Whether text ends with the Authorization header's name, however it is spelled, quoted,
/// indexed or joined to its value: its last letters and digits are compared with every mark
/// removed. So `Authorization - Basic Concepts` loses its last word: an accepted cost, as a list
/// of marks kept missing one.
fn header(before: &str) -> bool {
    let mut name: Vec<char> = before
        .chars()
        .rev()
        .filter(|c| c.is_alphanumeric())
        .take(24)
        .collect();
    name.reverse();
    let name: String = name.into_iter().collect();
    [
        "authorization",
        "authorizationheader",
        "authorizationheadervalue",
    ]
    .iter()
    .any(|h| name.ends_with(h))
}
