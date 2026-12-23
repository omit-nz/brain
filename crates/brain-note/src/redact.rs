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

/// A slot to fill where an address's password goes.
static SLOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\$\{[A-Za-z_][\w.-]*\}|<[A-Za-z_][\w.-]*>|\{\{[^{}]*\}\})$")
        .expect("slot pattern")
});

/// The host that ends an address's password, where a query follows it.
static HOST_AND_QUERY: LazyLock<Regex> = LazyLock::new(|| {
    let host = r"(?:localhost|[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)(?::[0-9]{1,5})?";
    Regex::new(&format!(r"@{host}\?[\w-]+=")).expect("host and query pattern")
});

/// The quote that opened the string whose address has its scheme at `at`, past what else stands
/// before the scheme, as `jdbc:` does.
fn opening_quote(text: &str, at: usize) -> Option<char> {
    text[..at]
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+.-:".contains(c))
        .chars()
        .next_back()
        .filter(|c| matches!(c, '"' | '\'' | '`'))
}

/// The password within `span`, which the address shape took from the address at `at`, if there is
/// one. The shape runs on to the last `@` before a space or a `/`, which can be past the end of
/// the address: the quote that opened it closes it, and a query ends its password.
fn password(text: &str, at: usize, span: Range<usize>) -> Option<Range<usize>> {
    let run = &text[span.clone()];
    let mut end = run.len();
    let closed = opening_quote(text, at).and_then(|quote| {
        run.match_indices(quote).map(|(i, _)| i).find(|&i| {
            !run[..i].ends_with('\\') && run[i + 1..].starts_with(|c| ",;:+)}]".contains(c))
        })
    });
    if let Some(close) = closed {
        let head = &run[..close];
        match head.rfind('@') {
            Some(host) => end = host,
            // A host and its port, and no password at all. A quote that stands first closes
            // nothing: the password starts with it.
            None if (1..=5).contains(&head.len()) && head.bytes().all(|b| b.is_ascii_digit()) => {
                return None;
            }
            None => {}
        }
    }
    // A query ends a password only where one stands before it.
    if let Some(found) = HOST_AND_QUERY
        .find(&run[..end])
        .filter(|found| found.start() > 0)
    {
        end = found.start();
    }
    (end > 0 && !SLOT.is_match(&run[..end])).then(|| span.start..span.start + end)
}

/// An END line, or a long run of base64.
static KEY_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----END [A-Z ]*PRIVATE KEY|[A-Za-z0-9+/]{32,}").expect("key text pattern")
});

/// Whether key text stands in what a private key's header begins: an END line, or a run that holds
/// a capital and is no path from a root. A commit hash and a path written small hold no capital,
/// and the first line of a key that is not encrypted holds one and never starts with `/`.
fn holds_key_text(shape: &str) -> bool {
    KEY_TEXT.find_iter(shape).any(|found| {
        let (run, before) = (found.as_str(), &shape[..found.start()]);
        // `//` that opens a line, past a quotation's or a diff's marks, comments a key out, and
        // JSON may write `/` as `\/`, which is inside a key: neither starts a path.
        let opens_line = before
            .trim_end_matches([' ', '\t', '>', '-'])
            .ends_with('\n');
        let commented = run.starts_with("//") && opens_line;
        let from_root = run.starts_with('/') && !commented && !before.ends_with('\\');
        !from_root && run.bytes().any(|b| b.is_ascii_uppercase())
    })
}

/// How far back into a key the next one of its shape is looked for. A greedy shape runs on into
/// the key typed against it, up to the first character it cannot take: a few letters of a key's
/// start, or the header of a token in three parts. An address's password stops at the next
/// `//` and a private key at its END line, and reading either again would cost its length.
const OVERLAP: usize = 256;

/// The key rule's fixed shapes. A shape with a group named `secret` gives up only that. A look
/// alike that storage leaves out is not said to a person.
fn shapes(text: &str, hits: &mut Vec<Hit>) {
    for (kind, re) in SECRETS.iter() {
        let Some(kind) = *kind else { continue };
        let back = if kind == SecretKind::Token {
            OVERLAP
        } else {
            0
        };
        let mut from = 0;
        while let Some(found) = re.captures_at(text, from) {
            let whole = found.get_match();
            from = whole.end().saturating_sub(back).max(whole.start() + 1);
            let span = found.name("secret").unwrap_or_else(|| found.get_match());
            let secret = match kind {
                SecretKind::AddressPassword => {
                    password(text, found.get_match().start(), span.range())
                }
                SecretKind::PrivateKey => holds_key_text(span.as_str()).then(|| span.range()),
                _ => Some(span.range()),
            };
            if let Some(secret) = secret {
                hits.push(hit(secret, kind));
            }
        }
    }
}

/// How much of a marked secret has to follow its marker: prose that names a marker passes.
const PAYLOAD: usize = 16;

/// Where a hard wrap breaks a marker or an invite, past the marks of a quotation on the line it
/// goes on to.
const WRAP: &str = r"[ \t]*\r?\n[\s>]{0,64}";

/// The pattern of `word`, hard wrapped anywhere.
fn wrappable(word: &str) -> String {
    let letters: Vec<String> = word.chars().map(String::from).collect();
    letters.join(&format!("(?:{WRAP})?"))
}

/// One of brain's markers, wrapped anywhere as what follows it may be.
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    let [head, tail] = ["brain-", "1:"].map(wrappable);
    let kinds = ["kit", "invite", "ticket"].map(wrappable).join("|");
    let gap = format!("(?:{WRAP})?");
    Regex::new(&format!("(?i){head}{gap}({kinds}){gap}{tail}")).expect("marker pattern")
});

/// Where a marker's secret may start in `after`, what follows the marker: at its first letter or
/// digit, whatever stands before that. A ticket may itself start with `-` or `_`, so each of those
/// before it is a start too: the last ones, as many as a ticket has characters before its dot,
/// which keeps a long rule of them linear.
fn starts(after: &str) -> impl Iterator<Item = usize> {
    let first = after.find(char::is_alphanumeric).unwrap_or(after.len());
    let own = after[..first].rmatch_indices(['-', '_']).map(|(i, _)| i);
    own.take(TICKET.0).chain([first])
}

/// Where the marked ticket starting at `at` ends. A whole one is counted out however it wraps,
/// and a longer one is read on.
fn marked_ticket(text: &str, at: usize) -> usize {
    let run = token_run(text, at);
    ticket_end(text, at).map_or(run, |whole| whole.max(run))
}

fn marked(text: &str, hits: &mut Vec<Hit>) {
    for found in MARKER.captures_iter(text) {
        let after = found.get_match().end();
        // The kinds differ in their first letter, which no wrap can come before.
        let (kind, end_from): (_, fn(&str, usize) -> usize) =
            match found[1].as_bytes()[0].to_ascii_lowercase() {
                b'k' => (SecretKind::RecoveryKit, marked_kit),
                b'i' => (SecretKind::Invite, invite_end),
                _ => (SecretKind::Ticket, marked_ticket),
            };
        let end = starts(&text[after..])
            .map(|start| end_from(text, after + start))
            .fold(after, usize::max);
        if alphanumerics(&text[after..end]) >= PAYLOAD {
            hits.push(Hit {
                span: found.get_match().start()..end,
                kind,
                marked: true,
            });
        }
    }
}

fn alphanumerics(text: &str) -> usize {
    text.bytes().filter(u8::is_ascii_alphanumeric).count()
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

/// Whether only blanks stand between `at` and the end of its line.
fn ends_line(text: &str, at: usize) -> bool {
    let end = at + blanks(text, at);
    end == text.len() || wrapped(text, end).is_some()
}

/// Whether what follows `at` lets a group that began a line carry a kit on: a dash, a line break
/// or the end, and not the next word of a sentence.
fn carries_on(text: &str, at: usize) -> bool {
    ends_line(text, at) || text[at..].starts_with('-')
}

/// Where the marked kit starting at `at` ends, read as runs joined by dashes and as groups parted
/// by spaces.
fn marked_kit(text: &str, at: usize) -> usize {
    dashed_kit(text, at).max(spaced_kit(text, at))
}

/// Where its runs joined by dashes and line breaks end. The first may be of any length, as one
/// typed without dashes is.
fn dashed_kit(text: &str, at: usize) -> usize {
    let group = |at: usize| span_of(text, at, |b| b.is_ascii_alphanumeric());
    let mut end = at + group(at);
    // The letters and digits taken so far.
    let mut taken = end - at;
    let mut dashed = false;
    while end > at {
        let Some((start, broken)) = next_group(text, end) else {
            break;
        };
        let len = group(start);
        dashed |= text[end..start].contains('-');
        // Only a kit typed without dashes wraps into long runs.
        let word = dashed && len > 4 && text[end..start].contains('\n');
        // Where the marker's line left too little to be a secret, a long run under it is the
        // rest, whatever follows.
        let rest = len >= PAYLOAD && taken < PAYLOAD;
        if len == 0 || word || (broken && !rest && !carries_on(text, start + len)) {
            break;
        }
        end = start + len;
        taken += len;
    }
    end
}

/// The fewest groups that make a kit typed with spaces: fewer are a sentence's short words.
const SPACED: usize = 8;

/// Where the groups of four from `at` end, when spaces part some and there are [`SPACED`] or
/// more; else `at`. A later line that no dash leads to is never taken by a kit typed with dashes
/// alone, and once there are [`SPACED`] groups only when it holds nothing but groups.
fn spaced_kit(text: &str, at: usize) -> usize {
    let typed = |b: u8| b.is_ascii_alphanumeric();
    let Some(mut end) = four(text, at, typed) else {
        return at;
    };
    let (mut groups, mut spaced, mut dashed) = (1, false, false);
    loop {
        let (start, broken) =
            next_group(text, end).unwrap_or_else(|| (end + blanks(text, end), false));
        if broken && ((dashed && !spaced) || (groups >= SPACED && !only_groups(text, start))) {
            break;
        }
        let Some(next) = four(text, start, typed) else {
            // The kit's text may end in a short group.
            let tail = span_of(text, start, typed);
            if (1..4).contains(&tail) && ends_line(text, start + tail) {
                end = start + tail;
            }
            break;
        };
        let dash = text[end..start].contains('-');
        dashed |= dash;
        spaced |= !dash;
        groups += 1;
        end = next;
    }
    if spaced && groups >= SPACED { end } else { at }
}

/// Whether nothing but groups of a kit stands between `at` and the end of its line.
fn only_groups(text: &str, at: usize) -> bool {
    let line = text[at..].lines().next().unwrap_or_default();
    line.split([' ', '\t', '-'])
        .all(|word| word.len() <= 4 && word.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn kit_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || (b'1'..=b'7').contains(&b)
}

/// Where the group of four at `at` ends, when each of its bytes is `wanted`: whole, or split in
/// two by a wrap.
fn four(text: &str, at: usize, wanted: impl Fn(u8) -> bool) -> Option<usize> {
    let part = |from: usize| {
        let len = span_of(text, from, |b| b.is_ascii_alphanumeric());
        let all = text.as_bytes()[from..from + len].iter().all(|&b| wanted(b));
        all.then_some(len)
    };
    match part(at)? {
        4 => Some(at + 4),
        len @ 1..=3 => {
            let next = wrapped(text, at + len)?;
            (part(next)? == 4 - len).then(|| next + 4 - len)
        }
        _ => None,
    }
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
        let first = four(text, at, kit_byte)
            .filter(|&end| !next_group(text, end).is_some_and(|(_, broken)| broken));
        let Some(mut end) = first else {
            at += run;
            continue;
        };
        let (mut groups, mut dashes) = (1, 0);
        while let Some((start, broken)) = next_group(text, end) {
            let Some(next) = four(text, start, kit_byte) else {
                break;
            };
            if broken && !carries_on(text, next) {
                break;
            }
            dashes += usize::from(text[end..start].contains('-'));
            groups += 1;
            end = next;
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
    let short = alphanumerics(&text[at..end]) < PAYLOAD;
    while end > at {
        let Some(start) = wrapped(text, end + blanks(text, end)) else {
            break;
        };
        let len = span_of(text, start, token_byte);
        // As for a kit: a long run under a first line too short to be a secret is its rest.
        let rest = short && len >= PAYLOAD;
        let alone = len >= 8 && ends_line(text, start + len);
        let coded = text[start..start + len]
            .bytes()
            .any(|b| b.is_ascii_digit() || b"_.-".contains(&b));
        if !(coded && (alone || rest)) {
            break;
        }
        end = start + len;
    }
    end
}

/// What an invite starts with, wrapped anywhere as the rest of it may be.
static INVITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("(?i){}", wrappable("brain1-"))).expect("invite pattern"));

/// An invite's relay, organisation, inviter and genesis hash in hex, wrapped anywhere, then the
/// first character of its ticket.
static INVITE_PARTS: LazyLock<Regex> = LazyLock::new(|| {
    let part = format!(r"(?:[0-9a-fA-F]|{WRAP})+-(?:{WRAP})?");
    Regex::new(&format!(r"^(?:{part}){{4}}[A-Za-z0-9_-]")).expect("invite parts")
});

/// The fewest hex digits of a part: a relay, an id or a hash has more, and a made up word such
/// as `add-bad-cab-fed` has fewer.
const PART: usize = 8;

/// The invite whose parts start at `at`, when one stands there: where its ticket ends, if that
/// is whole. A whole ticket says it is one whatever its parts hold. Without one, they have to hold
/// as many hex digits between them as four of [`PART`], so that one short part hides nothing.
fn invite_at(text: &str, at: usize) -> Option<Option<usize>> {
    let found = INVITE_PARTS.find(&text[at..])?;
    let ticket = ticket_end(text, at + found.end() - 1);
    let hex = found
        .as_str()
        .split('-')
        .take(4)
        .flat_map(str::bytes)
        .filter(u8::is_ascii_hexdigit)
        .count();
    (ticket.is_some() || hex >= 4 * PART).then_some(ticket)
}

/// Where the invite whose parts start at `at` ends. A whole ticket is counted out, so that what
/// stands after it on its last line does not keep that line in.
fn invite_end(text: &str, at: usize) -> usize {
    invite_at(text, at)
        .flatten()
        .unwrap_or_else(|| token_run(text, at))
}

fn invites(text: &str, hits: &mut Vec<Hit>) {
    // Where the last run read ends. A start inside it ends there too, and reading it again from
    // each such start would take the square of the paste's length.
    let mut run = 0;
    for found in INVITE.find_iter(text) {
        let at = found.end();
        let Some(ticket) = invite_at(text, at) else {
            continue;
        };
        let end = ticket.unwrap_or_else(|| {
            if at >= run {
                run = token_run(text, at);
            }
            run
        });
        hits.push(hit(found.start()..end, SecretKind::Invite));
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

/// Whether the text read going away from one side of a span leaves that side clear: no letter,
/// digit or `_` against it, and no `.` with one of those beyond it.
fn clear(mut beyond: impl Iterator<Item = char>) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    match beyond.next() {
        Some('.') => !beyond.next().is_some_and(word),
        next => !next.is_some_and(word),
    }
}

/// Whether both sides of `span` are clear, with no `-` against either.
fn stands_alone(text: &str, span: Range<usize>) -> bool {
    let (before, after) = (&text[..span.start], &text[span.end..]);
    !before.ends_with('-')
        && !after.starts_with('-')
        && clear(before.chars().rev())
        && clear(after.chars())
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
        let fours =
            |groups: &[Range<usize>]| groups.iter().filter(|group| group.len() == 4).count();
        // The groups of each card of the run. Any group may start one, so that a number typed
        // before a card cannot take its match, and those that share a group are one.
        let mut found: Vec<Range<usize>> = Vec::new();
        // Two or more four digit numbers that are in no card make the run a list; one alone may
        // be an order number, a year or a last four. Only cards that do not overlap are counted,
        // leftmost first: a second reading of the same numbers does not make a list less of one.
        let mut loose = fours(&groups);
        let mut counted = 0;
        for first in 0..groups.len() {
            let Some(last) = card_end(text, run.start(), &groups[first..]) else {
                continue;
            };
            let end = first + last + 1;
            if first >= counted {
                loose -= fours(&groups[first..end]);
                counted = end;
            }
            match found.last_mut() {
                Some(card) if first < card.end => card.end = card.end.max(end),
                _ => found.push(first..end),
            }
        }
        for card in found {
            let card = &groups[card];
            // A list of four digit numbers has no longer group.
            if !(loose >= 2 && card.iter().all(|group| group.len() <= 4)) {
                let span = card[0].start..card[card.len() - 1].end;
                hits.push(hit(span, SecretKind::Card));
            }
        }
    }
}

/// The last of the leading `groups` that together are a card: the longest that is one, so that a
/// code or a date typed after it is left. Every group but the last holds four digits or more.
/// `run` is where their run of digits starts.
fn card_end(text: &str, run: usize, groups: &[Range<usize>]) -> Option<usize> {
    // Only what touches the card counts, not what touches the far end of its run. A dash may lead
    // into it from a number of the run, and lead from it to anything.
    let start = groups.first()?.start;
    let before = &text[..start];
    if (start == run && before.ends_with('-')) || !clear(before.chars().rev()) {
        return None;
    }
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
        let is_card = CARD.contains(&len)
            && issued(number)
            && luhn(number)
            && clear(text[groups[last].end..].chars());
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
