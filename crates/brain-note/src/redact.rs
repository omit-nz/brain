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
    // Where the last invite ends: a ticket before that is the invite's own.
    let mut invited = 0_usize;
    for hit in &hits {
        if hit.kind == SecretKind::Invite {
            invited = invited.max(hit.span.end);
        }
        let held = hit.kind == SecretKind::Ticket && hit.span.end <= invited;
        if !held && !kinds.contains(&hit.kind) {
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

/// A port that a query with a named value follows, which is no password.
static PORT_AND_QUERY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,5}\?[\w-]+=").expect("port and query pattern"));

/// The quote that opened the string whose address has its scheme at `at`, past what else stands
/// before the scheme, as `jdbc:` does.
fn opening_quote(text: &str, at: usize) -> Option<char> {
    text[..at]
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+.-:".contains(c))
        .chars()
        .next_back()
        .filter(|c| matches!(c, '"' | '\'' | '`'))
}

/// Where `quote` closes a string within `text`: the first one that no backslash escapes and that
/// one of `after` follows.
fn closing_quote(text: &str, quote: char, after: &str) -> Option<usize> {
    // A backslash escapes a quote unless it is itself escaped: an odd number of them does.
    let escaped = |i: usize| text[..i].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
    text.match_indices(quote)
        .map(|(i, _)| i)
        .find(|&i| !escaped(i) && text[i + 1..].starts_with(|c| after.contains(c)))
}

/// Whether every `[` in `user` closes and every `]` was opened.
fn brackets_pair(user: &str) -> bool {
    user.chars().try_fold(0u32, |open, c| match c {
        '[' => Some(open + 1),
        ']' => open.checked_sub(1),
        _ => Some(open),
    }) == Some(0)
}

/// The password within `span`, which the address shape took from the address at `at`, if there is
/// one. The shape runs on to the last `@` before a space or a `/`, which can be past the end of
/// the address: the quote that opened it closes it, and a query ends its password. A user name
/// in which that quote closes, or that holds half a pair of brackets, ran on from a host into
/// markup.
fn password(text: &str, at: usize, span: Range<usize>) -> Option<Range<usize>> {
    let run = &text[span.clone()];
    if PORT_AND_QUERY.is_match(run) {
        return None;
    }
    let mut end = run.len();
    let quote = opening_quote(text, at);
    let user = text[at..span.start]
        .split_once("://")
        .map_or("", |(_, user)| user);
    // No `]` after it here: a quoted key in a user name, as in `{cfg["user"]}`, is followed by one.
    let ran_on = |quote| closing_quote(user, quote, ",;+)}>").is_some();
    if quote.is_some_and(ran_on) || !brackets_pair(user) {
        return None;
    }
    let closed = quote.and_then(|quote| closing_quote(run, quote, ",;:+)}]>"));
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
        // `//` that opens a line, past a quotation's, a diff's, a list's or a comment's marks,
        // comments a key out, and JSON may write `/` as `\/`, which is inside a key: neither
        // starts a path.
        let opens_line = before
            .trim_end_matches([' ', '\t', '>', '-', '+', '*', '#', '|'])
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
        // Unicode folds `k` to the Kelvin sign, so a kit is what is neither of the others.
        let (kind, end_from): (_, fn(&str, usize) -> usize) =
            match found[1].as_bytes()[0].to_ascii_lowercase() {
                b'i' => (SecretKind::Invite, invite_end),
                b't' => (SecretKind::Ticket, marked_ticket),
                _ => (SecretKind::RecoveryKit, marked_kit),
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
    let rest = &text[at + blanks(text, at)..];
    rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n")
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
    // `spaced` is any group no dash leads to; `blank` is one that a space on its line leads to.
    let (mut groups, mut spaced, mut blank, mut dashed) = (1, false, false, false);
    loop {
        let (start, broken) =
            next_group(text, end).unwrap_or_else(|| (end + blanks(text, end), false));
        // Looked for at a line break alone: it reads the rest of the line.
        if broken {
            let alone = groups_alone(text, start);
            // Dashes say where a kit typed with them goes on, unless a dashless break came first
            // and the kit is still too short to be one, or the next line is plainly more of it:
            // groups alone, and more than a sentence ends in.
            let ended = dashed && !blank && !(spaced && (groups < SPACED || alone > 2));
            if ended || (groups >= SPACED && alone == 0) {
                break;
            }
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
        blank |= !dash && !broken;
        groups += 1;
        end = next;
    }
    if spaced && groups >= SPACED { end } else { at }
}

/// How many groups of a kit stand between `at` and the end of its line when nothing else does:
/// each of four, but for the last, which may be shorter. Else none.
fn groups_alone(text: &str, at: usize) -> usize {
    // What closes a quote, a bracket or a sentence after the last group is no part of it. Only a
    // line with no small letter is read past it: "Keep this safe." is words of four too.
    let line = text[at..].lines().next().unwrap_or_default();
    let bare = line.trim_end_matches(['"', '\'', '`', ')', ']', '}', '.', ',']);
    let line = if bare.bytes().any(|b| b.is_ascii_lowercase()) {
        line
    } else {
        bare
    };
    let mut words = line
        .split([' ', '\t', '-'])
        .filter(|word| !word.is_empty())
        .peekable();
    let mut count = 0;
    while let Some(word) = words.next() {
        let group = word.len() == 4 || (word.len() < 4 && words.peek().is_none());
        if !(group && word.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return 0;
        }
        count += 1;
    }
    count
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

/// No hard wrap is wider, so no line's width is looked for further back.
const WIDEST: usize = 512;

/// The width of the line up to `end`, where it is one a wrap could make.
fn width(text: &str, end: usize) -> Option<usize> {
    let from = end.saturating_sub(WIDEST);
    match text.as_bytes()[from..end].iter().rposition(|&b| b == b'\n') {
        Some(at) => Some(end - from - at - 1),
        None => (from == 0).then_some(end),
    }
}

/// The width of the line above the one that holds `at`, where that line holds some of the secret
/// that starts at `since`. A blank line or a bare quote mark between them is no line of it, and
/// blanks at a line's end are no part of its width.
fn width_above(text: &str, since: usize, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let from = at.saturating_sub(WIDEST);
    let line = from + bytes[from..at].iter().rposition(|&b| b == b'\n')?;
    // What parts the two lines is looked back over from there, however long the lower one is.
    let from = line.saturating_sub(WIDEST);
    let last = bytes[from..line]
        .iter()
        .rposition(|&b| !(b.is_ascii_whitespace() || b == b'>'))?;
    let end = from + last + 1;
    (end > since).then(|| width(text, end)).flatten()
}

/// Where the invite or ticket starting at `at` ends.
fn token_run(text: &str, at: usize) -> usize {
    read_on(text, at, at, 0)
}

/// Reads on from `from`, in an invite or ticket that starts at `since` and has `taken` letters and
/// digits before `from`. It goes on over a line break only into a token that no word is, and that
/// has 8 or more characters alone on its line, is the long rest of a first line too short, or is
/// the end of one that a hard wrap shows to go on.
fn read_on(text: &str, since: usize, from: usize, mut taken: usize) -> usize {
    let mut end = from + span_of(text, from, token_byte);
    taken += alphanumerics(&text[from..end]);
    // Looked for only once a line break is found, so that a long line is not read again for it.
    let mut above = None;
    while let Some(start) = wrapped(text, end + blanks(text, end)) {
        let len = span_of(text, start, token_byte);
        let line = &text[start..start + len];
        let held = alphanumerics(line);
        // As for a kit: a long run under lines too short to be a secret is its rest.
        let rest = taken < PAYLOAD && len >= PAYLOAD && held >= PAYLOAD / 2;
        let alone = len >= 8 && held > 0 && ends_line(text, start + len);
        // Two lines of one width, both the secret's, show a hard wrap, and a token under them is
        // its end: alone on its line, or with a remark in brackets after it. Other words make it
        // a sentence's.
        let here = width(text, end);
        let after = start + len + blanks(text, start + len);
        let last = held > 0
            && (ends_line(text, start + len) || text[after..].starts_with('('))
            && here.is_some()
            && here == above.unwrap_or_else(|| width_above(text, since, end));
        let coded = line
            .bytes()
            .any(|b| b.is_ascii_digit() || b"_.-".contains(&b));
        if !(coded && (alone || rest || last)) {
            break;
        }
        above = Some(here);
        taken += held;
        end = start + len;
    }
    end
}

/// What an invite starts with, wrapped anywhere as the rest of it may be.
static INVITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&invite_start()).expect("invite pattern"));

/// The prefix, where it stands first.
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^(?:{})", invite_start())).expect("invite prefix"));

fn invite_start() -> String {
    format!("(?i){}", wrappable("brain1-"))
}

/// A part of an invite in hex and its dash, wrapped anywhere.
fn part() -> String {
    format!(r"(?:[0-9a-fA-F]|{WRAP})+-(?:{WRAP})?")
}

/// An invite's relay, organisation, inviter and genesis hash, then the first character of its
/// ticket.
static INVITE_PARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"^(?:{}){{4}}[A-Za-z0-9_-]", part())).expect("invite parts")
});

/// One part more: a partner's invite names its folder too.
static FIFTH_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{}[A-Za-z0-9_-]", part())).expect("fifth part"));

/// The fewest hex digits of a part: a relay, an id or a hash has more, and a made up word such
/// as `add-bad-cab-fed` has fewer.
const PART: usize = 8;

/// The invite whose parts start at `at`, when one stands there: where its parts end, past the
/// first character of its ticket, and where that ticket ends, if it is whole. A whole ticket says
/// it is one whatever its parts hold. Without one, four of them have to hold as many hex digits
/// between them as four of [`PART`], so that one short part hides nothing.
fn invite_at(text: &str, at: usize) -> Option<(usize, Option<usize>)> {
    let found = INVITE_PARTS.find(&text[at..])?;
    let mut parts = at + found.end();
    let mut ticket = ticket_end(text, parts - 1);
    if ticket.is_none()
        && let Some(fifth) = FIFTH_PART.find(&text[parts - 1..])
    {
        parts += fifth.end() - 1;
        ticket = ticket_end(text, parts - 1);
    }
    let hex = found
        .as_str()
        .split('-')
        .take(4)
        .flat_map(str::bytes)
        .filter(u8::is_ascii_hexdigit)
        .count();
    (ticket.is_some() || hex >= 4 * PART).then_some((parts, ticket))
}

/// Where the invite marked before `at` ends, with or without its own prefix. A whole ticket is
/// counted out, so that what stands after it on its last line does not keep that line in.
fn invite_end(text: &str, at: usize) -> usize {
    let parts = at + PREFIX.find(&text[at..]).map_or(0, |prefix| prefix.end());
    match invite_at(text, parts) {
        Some((_, Some(ticket))) => ticket,
        // Parts that are enough to be an invite are enough to be a secret.
        Some((parts, None)) => read_on(text, at, parts, PAYLOAD),
        None => token_run(text, at),
    }
}

fn invites(text: &str, hits: &mut Vec<Hit>) {
    // Where the last run read ends. Parts that end inside it end there too, and reading it again
    // from each such start would take the square of the paste's length.
    let mut run = 0;
    for found in INVITE.find_iter(text) {
        let Some((parts, ticket)) = invite_at(text, found.end()) else {
            continue;
        };
        let end = ticket.unwrap_or_else(|| {
            if parts >= run {
                run = read_on(text, found.start(), parts, PAYLOAD);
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
    // A dash that opens a line is a diff's mark, not part of a number.
    let joined = before
        .strip_suffix('-')
        .is_some_and(|b| !(b.is_empty() || b.ends_with('\n')));
    if (start == run && joined) || !clear(before.chars().rev()) {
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
