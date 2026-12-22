//! The port's scrub of a window's title and address, kept before either is written. Part 1 reads no
//! window text, so there is no scrub of it here.

mod url;

use std::cmp::Reverse;
use std::ops::Range;

use url::find_urls;
pub use url::scrub_url;

const SECRET: &str = "[SECRET]";
const CARD: &str = "[CARD]";
const CODE: &str = "[CODE]";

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

const CODE_WORDS: &[&str] = &["code", "otp", "passcode", "pin", "2fa", "mfa", "password"];

const CARD_GAP: &[char] = &[' ', '\u{a0}', '-', '.'];

const QUOTES: &[(char, char)] = &[('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')];

/// A window title with what reads as a secret, a card number or a one-time code replaced by a
/// label, and each address in it cut as `scrub_url` cuts one. The title is read whole, its
/// addresses blanked, so a word before an address still names a code after it.
pub fn scrub_title(s: &str) -> String {
    let urls = find_urls(s);
    let mut blanked = s.to_string();
    for url in &urls {
        // Blanked with a byte that is neither a space nor a word, so a value that was an address
        // still ends where the address did.
        blanked.replace_range(url.clone(), &BLANK.to_string().repeat(url.len()));
    }
    // A key's armour holds a space, so no address holds it: the key scan reads the title as it
    // is, and an address blanked before it cannot hide where a key starts.
    let mut found = Vec::new();
    private_keys(s, &mut found);
    scan_text(&blanked, &mut found);
    let mut spans: Vec<(Range<usize>, String)> = found
        .into_iter()
        .map(|(r, label)| (r, label.to_string()))
        .collect();
    spans.extend(urls.into_iter().map(|u| (u.clone(), scrub_url(&s[u]))));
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

fn digit_runs(b: &[u8]) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        runs.push(start..i);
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
    let runs = digit_runs(b);
    let mut i = 0;
    while i < runs.len() {
        let mut digits = 0;
        let mut found = None;
        for j in i..runs.len() {
            let glued = j == i || {
                let gap = &s[runs[j - 1].end..runs[j].start];
                (1..=2).contains(&gap.chars().count()) && gap.chars().all(|c| CARD_GAP.contains(&c))
            };
            digits += runs[j].len();
            if !glued || digits > 19 {
                break;
            }
            if digits >= 13 && luhn(b, &runs[i..=j]) {
                found = Some(j);
            }
        }
        match found {
            Some(j) => {
                spans.push((runs[i].start..runs[j].end, CARD));
                i = j + 1;
            }
            None => i += 1,
        }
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
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let end = run_end(b, i, |c| c.is_ascii_hexdigit());
        if end - i >= 32 {
            spans.push((i..end, SECRET));
        }
        i = end.max(i + 1);
    }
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
/// first letter, a number, or a word then a number. A random token is not.
fn is_named(core: &[u8]) -> bool {
    let sep = |c: &u8| matches!(c, b'-' | b'_' | b'/');
    core.iter().any(sep)
        && core.split(sep).all(|part| {
            let letters = part.iter().take_while(|c| c.is_ascii_alphabetic()).count();
            let (word, number) = part.split_at(letters);
            number.iter().all(u8::is_ascii_digit)
                && word.get(1..).is_none_or(|tail| {
                    tail.iter().all(u8::is_ascii_lowercase)
                        || word.iter().all(u8::is_ascii_uppercase)
                })
        })
}

fn dense_runs(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let run_start = i;
        i = run_end(b, i, |c| {
            c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+' | b'/')
        });
        if i == run_start {
            i += 1;
            continue;
        }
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
        let name_end = s[..i]
            .trim_end_matches(|c: char| matches!(c, ' ' | '\t' | BLANK) || is_quote(c))
            .len();
        let name_start = s[..name_end]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .len();
        let name = s[name_start..name_end].to_ascii_lowercase();
        if !ASSIGNED_NAMES.iter().any(|k| name.contains(k)) {
            continue;
        }
        // `==`, `:=` and `=>` are one operator: the value starts after all of it.
        let after = s[i + 1..].trim_start_matches(['=', '>']);
        let value = s.len() - after.trim_start_matches([' ', '\t']).len();
        let Some(first) = s[value..].chars().next() else {
            continue;
        };
        let (start, end) = match QUOTES.iter().find(|&&(o, _)| o == first) {
            Some(&(_, close)) => {
                let inner = value + first.len_utf8();
                // A quote after a backslash is part of the value.
                let mut escaped = false;
                let end = s[inner..].char_indices().find(|&(_, c)| {
                    let ends = c == '\n' || (c == close && !escaped);
                    escaped = c == '\\' && !escaped;
                    ends
                });
                (inner, end.map_or(s.len(), |(k, _)| inner + k))
            }
            // An address as the value may be only the start of it, as in `password:
            // https://a.com/login hunter2`, so the next word with a letter or digit goes too.
            None => {
                let word_end = |from: usize| {
                    s[from..]
                        .find(char::is_whitespace)
                        .map_or(s.len(), |k| from + k)
                };
                let mut end = word_end(value);
                if s[value..end].contains(BLANK) {
                    loop {
                        let next = s.len() - s[end..].trim_start_matches([' ', '\t']).len();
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
            }
        };
        if end > start {
            spans.push((start..end, SECRET));
        }
    }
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
            let gap = after.trim_start_matches([' ', '\t']);
            if gap.len() == after.len() {
                continue;
            }
            // A quoted token, escaped or not, starts after its quote.
            let token = gap.trim_start_matches(|c: char| c == '\\' || is_quote(c));
            let start = s.len() - token.len();
            // A token holds no quote, so one ends it as a space does.
            let end = token
                .find(|c: char| c.is_whitespace() || "\"'".contains(c))
                .map_or(s.len(), |k| start + k);
            // "Basic settings" is a title: `basic` needs its header or a token's shape.
            let shaped = scheme != "basic"
                || s[start..end]
                    .bytes()
                    .any(|c| c.is_ascii_digit() || c == b'=')
                || header(&lower[..i]);
            if shaped && starts_word(b, i) && end - start >= 8 {
                spans.push((start..end, SECRET));
            }
        }
    }
}

/// Whether text ends with the Authorization header's name, however it is quoted, indexed or
/// joined to its value. Any mark between them is crossed, so `Authorization - Basic Concepts`
/// loses its last word: an accepted cost, as a list of marks kept missing one.
fn header(before: &str) -> bool {
    let name = before.trim_end_matches(|c: char| !c.is_alphanumeric());
    name.ends_with("authorization") || name.ends_with("authorization header")
}

fn mentions_code<'a>(words: impl Iterator<Item = &'a str>) -> bool {
    words
        .filter(|w| !w.is_empty())
        .take(6)
        .any(|w| CODE_WORDS.iter().any(|k| w.eq_ignore_ascii_case(k)))
}

fn standalone(b: &[u8], run: &Range<usize>) -> bool {
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let decimal = |sep: Option<&u8>, digit: Option<&u8>| {
        matches!(sep, Some(b'.' | b',')) && digit.is_some_and(u8::is_ascii_digit)
    };
    let before = run.start.checked_sub(1).map(|i| b[i]);
    let after = b.get(run.end).copied();
    !before.is_some_and(word)
        && !after.is_some_and(word)
        && !decimal(
            before.as_ref(),
            run.start.checked_sub(2).and_then(|i| b.get(i)),
        )
        && !decimal(after.as_ref(), b.get(run.end + 1))
}

fn codes(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let not_word = |c: char| !c.is_alphanumeric();
    let runs = digit_runs(b);
    let mut k = 0;
    while k < runs.len() {
        let mut run = runs[k].clone();
        k += 1;
        // `482 913` and `482-913` are one code in two groups.
        if let Some(next) = runs.get(k).filter(|n| {
            run.len() == 3 && n.len() == 3 && n.start == run.end + 1 && b" -".contains(&b[run.end])
        }) {
            run = run.start..next.end;
            k += 1;
        }
        if !(4..=8).contains(&run.len()) || !standalone(b, &run) {
            continue;
        }
        let line_start = s[..run.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = s[run.end..].find('\n').map_or(s.len(), |i| run.end + i);
        let after =
            s[run.end..line_end].trim_start_matches(|c: char| c.is_whitespace() || c == BLANK);
        let announced = mentions_code(s[line_start..run.start].rsplit(not_word));
        let followed = after
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("is "))
            && mentions_code(after.split(not_word));
        if announced || followed {
            spans.push((run, CODE));
        }
    }
}
