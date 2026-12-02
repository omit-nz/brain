use std::cmp::Reverse;
use std::ops::Range;

const SECRET: &str = "[SECRET]";
const CARD: &str = "[CARD]";
const CODE: &str = "[CODE]";

type Span = (Range<usize>, &'static str);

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
    "api_key",
    "api-key",
    "_key",
    "-key",
];

const CODE_WORDS: &[&str] = &["code", "otp", "passcode", "pin", "2fa", "mfa", "password"];

const URL_KEYWORDS: &[&str] = &[
    "reset", "magic", "verify", "invite", "callback", "oauth", "confirm", "token", "login",
];

const CARD_GAP: &[char] = &[' ', '\u{a0}', '-', '.'];

const QUOTES: &[(char, char)] = &[('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')];

pub fn scrub_text(s: &str, strict: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for url in find_urls(s) {
        out.push_str(&redact(&s[at..url.start], strict));
        out.push_str(&scrub_url(&s[url.clone()]));
        at = url.end;
    }
    out.push_str(&redact(&s[at..], strict));
    out
}

pub fn scrub_title(s: &str) -> String {
    scrub_text(s, false)
}

pub fn scrub_url(url: &str) -> String {
    let (scheme, rest) = url.find("://").map_or(("", url), |i| url.split_at(i + 3));
    let userinfo = userinfo_at(rest);
    let after = userinfo.map_or(rest, |at| &rest[at + 1..]);
    let (authority, tail) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    let host = authority.rsplit('@').next().unwrap_or("");
    let checked = !scheme.is_empty() && (userinfo.is_some() || !authority.is_empty());
    if checked && !clean_host(host) {
        return SECRET.to_string();
    }
    let routed_by_query = userinfo.is_some_and(|at| rest[..at].contains(['?', '#']));
    let path = if routed_by_query {
        ""
    } else {
        tail.split(['?', '#']).next().unwrap_or("")
    };
    let segments: Vec<&str> = path
        .split('/')
        .map(|s| s.split(';').next().unwrap_or(""))
        .collect();
    let keep = segments
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, seg)| cut_keeping(seg).map(|o| i + o))
        .min()
        .unwrap_or(segments.len());
    format!("{scheme}{host}{}", segments[..keep].join("/"))
}

/// The `@` ending userinfo: the first `@` before any whitespace, when the run before it holds a
/// `:`. An `@` opening a path segment after a clean host (`localhost:5173/@vite/client`) is not one.
fn userinfo_at(rest: &str) -> Option<usize> {
    let run = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
    run.find('@').filter(|&at| {
        let before = &run[..at];
        let first_slash = before.find('/').unwrap_or(before.len());
        let path_at = before.ends_with('/')
            && clean_host(&before[..first_slash])
            && !before[first_slash..].contains(['"', '\'', '<', '>']);
        before.contains(':') && !path_at
    })
}

fn clean_host(host: &str) -> bool {
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    if host.starts_with('[') {
        return host.ends_with(']') || host.rsplit_once("]:").is_some_and(|(_, p)| digits(p));
    }
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "0"));
    !name.is_empty()
        && !port.is_empty()
        && digits(port)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// How many segments survive when this one is the cut point: 1 keeps it, 0 drops it.
fn cut_keeping(segment: &str) -> Option<usize> {
    let keyword = segment
        .split(['-', '_'])
        .any(|w| URL_KEYWORDS.iter().any(|k| w.eq_ignore_ascii_case(k)));
    if keyword {
        Some(1)
    } else {
        (!scan(segment, false).is_empty()).then_some(0)
    }
}

fn url_stop(s: &str, from: usize) -> usize {
    s[from..]
        .find(|c: char| c.is_whitespace() || "\"'<>".contains(c))
        .map_or(s.len(), |k| from + k)
}

fn find_urls(s: &str) -> Vec<Range<usize>> {
    let mut urls = Vec::new();
    let mut at = 0;
    while let Some(i) = s[at..].find("://") {
        let sep = at + i;
        let start = s[..sep]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+-.".contains(c))
            .len();
        let host = sep + 3 + userinfo_at(&s[sep + 3..]).map_or(0, |k| k + 1);
        let stop = url_stop(s, host);
        at = stop;
        let end = start
            + s[start..stop]
                .trim_end_matches(|c| ".,;:!?)]}".contains(c))
                .len();
        if start < sep && end > sep + 3 {
            urls.push(start..end);
        }
    }
    urls
}

fn redact(s: &str, strict: bool) -> String {
    let mut spans = scan(s, strict);
    spans.sort_by_key(|(r, _)| (r.start, Reverse(r.end)));
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for (range, label) in spans {
        if range.start >= at {
            out.push_str(&s[at..range.start]);
            out.push_str(label);
        }
        at = at.max(range.end);
    }
    out.push_str(&s[at..]);
    out
}

fn scan(s: &str, strict: bool) -> Vec<Span> {
    let mut spans = Vec::new();
    private_keys(s, &mut spans);
    cards(s, &mut spans);
    jwts(s, &mut spans);
    prefixed(s, &mut spans);
    hex_runs(s, &mut spans);
    dense_runs(s, strict, &mut spans);
    assignments(s, &mut spans);
    bearers(s, &mut spans);
    codes(s, &mut spans);
    spans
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

fn dense_runs(s: &str, strict: bool, spans: &mut Vec<Span>) {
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
        let floor = if strict {
            (log - 1.5).min(3.5)
        } else {
            (log - 1.0).min(4.0)
        };
        let dense = core.len() >= 20
            && core.iter().any(u8::is_ascii_digit)
            && core.iter().any(u8::is_ascii_lowercase)
            && core.iter().any(u8::is_ascii_uppercase)
            && entropy(core) >= floor;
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
    let is_quote = |c: char| QUOTES.iter().any(|&(o, e)| c == o || c == e);
    for (i, _) in s.match_indices(['=', ':']) {
        let name_end = s[..i]
            .trim_end_matches(|c: char| matches!(c, ' ' | '\t') || is_quote(c))
            .len();
        let name_start = s[..name_end]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .len();
        let name = s[name_start..name_end].to_ascii_lowercase();
        if !ASSIGNED_NAMES.iter().any(|k| name.contains(k)) {
            continue;
        }
        let value = i + 1 + s[i + 1..].len() - s[i + 1..].trim_start_matches([' ', '\t']).len();
        let Some(first) = s[value..].chars().next() else {
            continue;
        };
        let (start, end) = match QUOTES.iter().find(|&&(o, _)| o == first) {
            Some(&(_, close)) => {
                let inner = value + first.len_utf8();
                (
                    inner,
                    s[inner..]
                        .find([close, '\n'])
                        .map_or(s.len(), |k| inner + k),
                )
            }
            None => (
                value,
                s[value..]
                    .find(char::is_whitespace)
                    .map_or(s.len(), |k| value + k),
            ),
        };
        if end > start {
            spans.push((start..end, SECRET));
        }
    }
}

fn bearers(s: &str, spans: &mut Vec<Span>) {
    let b = s.as_bytes();
    let lower = s.to_ascii_lowercase();
    for scheme in ["bearer ", "basic "] {
        for (i, m) in lower.match_indices(scheme) {
            let start = i + m.len();
            let end = s[start..]
                .find(char::is_whitespace)
                .map_or(s.len(), |k| start + k);
            if starts_word(b, i) && end - start >= 8 {
                spans.push((start..end, SECRET));
            }
        }
    }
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
    for run in digit_runs(b) {
        if !(4..=8).contains(&run.len()) || !standalone(b, &run) {
            continue;
        }
        let line_start = s[..run.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = s[run.end..].find('\n').map_or(s.len(), |i| run.end + i);
        let after = s[run.end..line_end].trim_start();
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
