//! Where the secrets are in a text, and the text without them. Only what can be named for certain:
//! the key rule's fixed shapes, brain's own, and card numbers.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::secrets::SECRETS;

const REMOVED: &str = "[secret removed]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    RecoveryKit,
    Invite,
    Ticket,
    Token,
    PrivateKey,
    AddressPassword,
    Card,
}

impl SecretKind {
    pub fn name(self) -> &'static str {
        match self {
            SecretKind::RecoveryKit => "recovery kit",
            SecretKind::Invite => "invite",
            SecretKind::Ticket => "ticket",
            SecretKind::Token => "API key or token",
            SecretKind::PrivateKey => "private key",
            SecretKind::AddressPassword => "password",
            SecretKind::Card => "card number",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    /// The text with each secret replaced, and nothing else changed.
    pub clean: String,
    /// Each kind found, once, in the order first found.
    pub kinds: Vec<SecretKind>,
    /// False when a secret carries one of brain's markers: it is never sent.
    pub may_send: bool,
}

struct Hit {
    span: Range<usize>,
    kind: SecretKind,
    marked: bool,
}

/// The secrets in `text` taken out, or `None` when it holds none.
pub fn redact(text: &str) -> Option<Redacted> {
    let mut hits = Vec::new();
    shapes(text, &mut hits);
    marked(text, &mut hits);
    kits(text, &mut hits);
    invites(text, &mut hits);
    tickets(text, &mut hits);
    cards(text, &mut hits);
    if hits.is_empty() {
        return None;
    }
    hits.sort_by_key(|hit| hit.span.start);
    let mut kinds = Vec::new();
    let mut spans: Vec<Range<usize>> = Vec::new();
    for hit in &hits {
        if !kinds.contains(&hit.kind) {
            kinds.push(hit.kind);
        }
        match spans.last_mut() {
            Some(last) if hit.span.start <= last.end => last.end = last.end.max(hit.span.end),
            _ => spans.push(hit.span.clone()),
        }
    }
    let mut clean = String::with_capacity(text.len());
    let mut from = 0;
    for span in spans {
        clean.push_str(&text[from..span.start]);
        clean.push_str(REMOVED);
        from = span.end;
    }
    clean.push_str(&text[from..]);
    Some(Redacted {
        clean,
        kinds,
        may_send: !hits.iter().any(|hit| hit.marked),
    })
}

fn hit(span: Range<usize>, kind: SecretKind) -> Hit {
    Hit {
        span,
        kind,
        marked: false,
    }
}

/// The key rule's fixed shapes. A shape with a group named `secret` gives up only that.
fn shapes(text: &str, hits: &mut Vec<Hit>) {
    for (kind, re) in SECRETS.iter() {
        let Some(kind) = *kind else { continue };
        for found in re.captures_iter(text) {
            let span = found.name("secret").unwrap_or_else(|| found.get_match());
            hits.push(hit(span.range(), kind));
        }
    }
}

/// How much of a marked secret has to follow its marker: prose that names a marker passes.
const PAYLOAD: usize = 16;

static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)brain-(kit|invite|ticket)1:[ \t]*(?:\r?\n[\s>]{0,64})?")
        .expect("marker pattern")
});

fn marked(text: &str, hits: &mut Vec<Hit>) {
    for found in MARKER.captures_iter(text) {
        let at = found.get_match().end();
        let (kind, end) = match found[1].to_ascii_lowercase().as_str() {
            "kit" => (SecretKind::RecoveryKit, marked_kit(text, at)),
            "invite" => (SecretKind::Invite, invite_end(text, at)),
            _ => (SecretKind::Ticket, token_run(text, at)),
        };
        if text[at..end]
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .count()
            >= PAYLOAD
        {
            hits.push(Hit {
                span: found.get_match().start()..end,
                kind,
                marked: true,
            });
        }
    }
}

/// How many bytes from `at` are of `wanted`.
fn span_of(text: &str, at: usize, wanted: impl Fn(u8) -> bool) -> usize {
    text.as_bytes()[at..]
        .iter()
        .take_while(|&&b| wanted(b))
        .count()
}

fn blanks(text: &str, at: usize) -> usize {
    span_of(text, at, |b| b == b' ' || b == b'\t')
}

/// The longest gap a wrapped secret is followed over, which keeps the search linear.
const GAP: usize = 64;

/// The next byte that can be part of a secret, from `at` going on or back: past white space and
/// the `>` of a quotation when they hold a line break, or `at` itself when there is neither.
fn gap(bytes: &[u8], at: usize, on: bool) -> Option<usize> {
    let byte = |at: usize| match on {
        true => bytes.get(at),
        false => at.checked_sub(1).map(|i| &bytes[i]),
    };
    let (mut next, mut broke, mut len) = (at, false, 0);
    while let Some(&b) = byte(next).filter(|&&b| b.is_ascii_whitespace() || b == b'>') {
        broke |= b == b'\n';
        len += 1;
        if len > GAP {
            return None;
        }
        next = if on { next + 1 } else { next - 1 };
    }
    (len == 0 || broke).then_some(next)
}

/// Where the text goes on after the line break or blank lines at `at`, when there is one.
fn wrapped(text: &str, at: usize) -> Option<usize> {
    gap(text.as_bytes(), at, true).filter(|&next| next > at)
}

/// Where the group after the one ending at `at` starts, and whether only a line break parts
/// them: a dash, a line break or both part two groups, never a space on one line.
fn next_group(text: &str, at: usize) -> Option<(usize, bool)> {
    let dash = usize::from(text[at..].starts_with('-'));
    match wrapped(text, at + dash + blanks(text, at + dash)) {
        Some(start) => {
            let led = usize::from(text[start..].starts_with('-'));
            Some((start + led, dash + led == 0))
        }
        None => (dash == 1).then_some((at + 1, false)),
    }
}

/// Whether what follows `at` lets a group that began a line carry a kit on: a dash, a line break
/// or the end, and not the next word of a sentence.
fn carries_on(text: &str, at: usize) -> bool {
    let end = at + blanks(text, at);
    end == text.len() || wrapped(text, end).is_some() || text[at..].starts_with('-')
}

/// Where the marked kit starting at `at` ends. Its first run may be of any length, as one typed
/// without dashes is.
fn marked_kit(text: &str, at: usize) -> usize {
    let group = |at: usize| span_of(text, at, |b| b.is_ascii_alphanumeric());
    let mut end = at + group(at);
    while end > at {
        let Some((start, broken)) = next_group(text, end) else {
            break;
        };
        let len = group(start);
        let new_line = text[end..start].contains('\n');
        if len == 0 || (new_line && len > 4) || (broken && !carries_on(text, start + len)) {
            break;
        }
        end = start + len;
    }
    end
}

fn kit_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || (b'1'..=b'7').contains(&b)
}

/// The length of the group of an unmarked kit at `at`, or none.
fn kit_group(text: &str, at: usize) -> usize {
    let len = span_of(text, at, |b| b.is_ascii_alphanumeric());
    let all = text.as_bytes()[at..at + len].iter().all(|&b| kit_byte(b));
    if len == 4 && all { 4 } else { 0 }
}

/// Kits with no marker: 12 or more groups of four joined by at least 8 dashes.
fn kits(text: &str, hits: &mut Vec<Hit>) {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_alphanumeric() {
            at += 1;
            continue;
        }
        let run = span_of(text, at, |b| b.is_ascii_alphanumeric());
        // A word alone on its line, with no dash, is not where a kit starts.
        let alone = next_group(text, at + run).is_some_and(|(_, broken)| broken);
        if kit_group(text, at) == 0 || alone {
            at += run;
            continue;
        }
        let (mut end, mut groups, mut dashes) = (at + 4, 1, 0);
        while let Some((start, broken)) = next_group(text, end) {
            if kit_group(text, start) == 0 || (broken && !carries_on(text, start + 4)) {
                break;
            }
            dashes += usize::from(text[end..start].contains('-'));
            groups += 1;
            end = start + 4;
        }
        if groups >= 12 && dashes >= 8 {
            // The kit's text may end in a short group.
            if let Some((start, false)) = next_group(text, end) {
                let tail = span_of(text, start, |b| b.is_ascii_alphanumeric());
                if (1..4).contains(&tail) && bytes[start..start + tail].iter().all(|&b| kit_byte(b))
                {
                    end = start + tail;
                }
            }
            hits.push(hit(at..end, SecretKind::RecoveryKit));
        }
        // No kit starts inside a run of groups that is itself too short for one.
        at = end;
    }
}

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_.-".contains(&b)
}

/// Where the invite or ticket starting at `at` ends. It goes on over a line break only into a
/// line that is one token of 8 or more characters that no word is.
fn token_run(text: &str, at: usize) -> usize {
    let mut end = at + span_of(text, at, token_byte);
    while end > at {
        let Some(start) = wrapped(text, end + blanks(text, end)) else {
            break;
        };
        let len = span_of(text, start, token_byte);
        let after = start + len + blanks(text, start + len);
        let alone = after == text.len() || wrapped(text, after).is_some();
        let coded = text[start..start + len]
            .bytes()
            .any(|b| b.is_ascii_digit() || b"_.-".contains(&b));
        if !(alone && len >= 8 && coded) {
            break;
        }
        end = start + len;
    }
    end
}

static INVITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)brain1-").expect("invite pattern"));

/// An invite's relay, organisation, inviter and genesis hash in hex, wrapped anywhere, then the
/// first character of its ticket.
static INVITE_PARTS: LazyLock<Regex> = LazyLock::new(|| {
    let wrap = r"[ \t]*\r?\n[\s>]{0,64}";
    let part = format!(r"(?:[0-9a-fA-F]|{wrap})+-(?:{wrap})?");
    Regex::new(&format!(r"^(?:{part}){{4}}[A-Za-z0-9_-]")).expect("invite parts")
});

/// Where the invite whose parts start at `at` ends. A whole ticket is counted out, so that what
/// stands after it on its last line does not keep that line in.
fn invite_end(text: &str, at: usize) -> usize {
    INVITE_PARTS
        .find(&text[at..])
        .and_then(|parts| ticket_end(text, at + parts.end() - 1))
        .unwrap_or_else(|| token_run(text, at))
}

fn invites(text: &str, hits: &mut Vec<Hit>) {
    for found in INVITE.find_iter(text) {
        if INVITE_PARTS.is_match(&text[found.end()..]) {
            let span = found.start()..invite_end(text, found.end());
            hits.push(hit(span, SecretKind::Invite));
        }
    }
}

/// The characters of a ticket each side of its dot.
const TICKET: (usize, usize) = (32, 86);

fn ticket_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Where the whole ticket starting at `at` ends.
fn ticket_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let dot = gap(bytes, walk(bytes, at, TICKET.0, true)?, true)?;
    (bytes.get(dot) == Some(&b'.'))
        .then(|| walk(bytes, dot + 1, TICKET.1, true))
        .flatten()
}

/// A ticket with no marker, with line breaks anywhere inside it.
fn tickets(text: &str, hits: &mut Vec<Hit>) {
    for (dot, _) in text.match_indices('.') {
        let Some(start) = walk(text.as_bytes(), dot, TICKET.0, false) else {
            continue;
        };
        let Some(end) = walk(text.as_bytes(), dot + 1, TICKET.1, true) else {
            continue;
        };
        if stands_alone(text, start..end) {
            hits.push(hit(start..end, SecretKind::Ticket));
        }
    }
}

/// Where `count` ticket characters from `at` end, going on or back, over wraps.
fn walk(bytes: &[u8], at: usize, count: usize, on: bool) -> Option<usize> {
    let (mut at, mut left) = (at, count);
    while left > 0 {
        let next = gap(bytes, at, on)?;
        let byte = if on {
            bytes.get(next)
        } else {
            next.checked_sub(1).map(|i| &bytes[i])
        };
        if !byte.is_some_and(|&b| ticket_byte(b)) {
            return None;
        }
        at = if on { next + 1 } else { next - 1 };
        left -= 1;
    }
    Some(at)
}

/// Whether `span` touches no letter, digit, `_` or `-`, and no `.` with one of those beyond it.
fn stands_alone(text: &str, span: Range<usize>) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let free = |mut beyond: &mut dyn Iterator<Item = char>| match (&mut beyond).next() {
        Some('.') => !beyond.next().is_some_and(word),
        Some(c) => !word(c) && c != '-',
        None => true,
    };
    free(&mut text[..span.start].chars().rev()) && free(&mut text[span.end..].chars())
}

/// The digits of a card number.
const CARD: std::ops::RangeInclusive<usize> = 13..=19;

/// Digits in groups parted by single spaces or dashes.
static DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]+(?:[ -][0-9]+)*").expect("digit pattern"));

static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").expect("group pattern"));

fn cards(text: &str, hits: &mut Vec<Hit>) {
    for run in DIGITS.find_iter(text) {
        let groups: Vec<Range<usize>> = GROUP
            .find_iter(run.as_str())
            .map(|g| run.start() + g.start()..run.start() + g.end())
            .collect();
        let mut first = 0;
        while first < groups.len() {
            match card_end(text, run.range(), &groups[first..]) {
                Some(last) => {
                    let span = groups[first].start..groups[first + last].end;
                    hits.push(hit(span, SecretKind::Card));
                    first += last + 1;
                }
                None => first += 1,
            }
        }
    }
}

/// The last of the leading `groups` that together are a card: the longest that is one, so that a
/// code or a date typed after it is left. Every group but the last holds four digits or more.
fn card_end(text: &str, run: Range<usize>, groups: &[Range<usize>]) -> Option<usize> {
    let mut digits = String::new();
    let mut ends = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        if digits.len() + group.len() > *CARD.end() {
            break;
        }
        digits.push_str(&text[group.clone()]);
        ends.push((i, digits.len()));
        if group.len() < 4 {
            break;
        }
    }
    ends.into_iter().rev().find_map(|(last, len)| {
        let number = &digits[..len];
        // A separator to the run's other groups is not touching: the run's own edges are.
        let is_card = CARD.contains(&len)
            && issued(number)
            && luhn(number)
            && stands_alone(text, run.clone());
        is_card.then_some(last)
    })
}

/// Whether `number` starts as Visa, Mastercard, American Express, Discover, Diners, JCB or
/// UnionPay numbers do.
fn issued(number: &str) -> bool {
    let starts = |digits: usize| number[..digits].parse::<u32>().unwrap_or(0);
    starts(1) == 4
        || matches!(starts(2), 34 | 36..=39 | 51..=55 | 62 | 65)
        || matches!(starts(3), 300..=305 | 644..=649)
        || matches!(starts(4), 2221..=2720 | 3528..=3589 | 6011)
}

fn luhn(number: &str) -> bool {
    let sum: u32 = number
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0') * (1 + i as u32 % 2);
            d / 10 + d % 10
        })
        .sum();
    sum.is_multiple_of(10)
}
