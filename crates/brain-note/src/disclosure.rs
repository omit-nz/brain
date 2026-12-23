//! The one function that decides what a note may disclose. Every doubt withholds: with shared as
//! the default, a path that failed open would publish a note against its author's intent.

use std::sync::LazyLock;

use regex::Regex;

use crate::frontmatter::{Split, Value, text_of};
use crate::redact::redact;
use crate::secrets::as_written;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Not yet kept: a note is shared only once its person keeps it.
    Inbox,
    /// The person's private folder.
    Private,
    Kept,
}

impl Place {
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Inbox => "inbox",
            Place::Private => "private",
            Place::Kept => "kept",
        }
    }

    /// The place `as_str` wrote; anything else reads as private, the place that shares nothing.
    pub fn parse(v: &str) -> Place {
        match v {
            "inbox" => Place::Inbox,
            "kept" => Place::Kept,
            _ => Place::Private,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disclosure {
    Shared,
    /// Findable but not readable: a title and a scrubbed summary.
    Listed,
    Private,
}

impl Disclosure {
    /// The stored spelling; anything unknown reads as private.
    pub fn parse(v: &str) -> Disclosure {
        match v {
            "shared" => Disclosure::Shared,
            "listed" => Disclosure::Listed,
            _ => Disclosure::Private,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Disclosure::Shared => "shared",
            Disclosure::Listed => "listed",
            Disclosure::Private => "private",
        }
    }
}

pub fn disclosure(split: &Split<'_>, place: Place) -> Disclosure {
    if place != Place::Kept {
        return Disclosure::Private;
    }
    let fm = match &split.fm {
        Err(_) => return Disclosure::Private,
        Ok(None) => return Disclosure::Shared,
        Ok(Some(fm)) => fm,
    };
    if fm.misplaced("visibility") {
        return Disclosure::Private;
    }
    match fm.get("visibility") {
        None => Disclosure::Shared,
        Some(Value::Text(v)) => match normalise(&v).as_str() {
            "shared" | "public" => Disclosure::Shared,
            "listed" => Disclosure::Listed,
            _ => Disclosure::Private,
        },
        Some(_) => Disclosure::Private,
    }
}

/// Whether the note is shared only because its frontmatter says nothing about it.
pub(crate) fn silent(split: &Split<'_>, place: Place) -> bool {
    disclosure(split, place) == Disclosure::Shared
        && !matches!(&split.fm, Ok(Some(fm)) if fm.get("visibility").is_some())
}

/// learning-loop's normalising: an unquoted value loses a trailing `# comment`, and only
/// matched quotes are stripped, so a half-quoted value stays unknown. As in YAML, a `#` starts a
/// comment only after a space or tab: `shared#x` is one unknown value, not `shared`.
fn normalise(raw: &str) -> String {
    let mut v = raw.trim();
    if !v.starts_with(['"', '\'']) {
        let comment = v
            .char_indices()
            .find(|&(i, c)| c == '#' && v[..i].ends_with([' ', '\t']))
            .map_or(v.len(), |(i, _)| i);
        v = v[..comment].trim();
    }
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            v = &v[1..v.len() - 1];
            break;
        }
    }
    v.trim().to_ascii_lowercase()
}

/// Whether `text` holds what looks like a credential: as written, with its blank lines out, with
/// its code fences out too (see `unfenced`), with what else Markdown and code put between a name
/// and its value out (see `plain`), or in the next line of content after a name that was given
/// nothing on its own line (`holds_secret_carried`). Each read only adds: what an earlier one
/// holds is never let through, so a new shape never changes an earlier read.
pub fn holds_secret(text: &str) -> bool {
    if redact(text).is_some() {
        return true;
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tight = lines.join("\n");
    let unfenced: Vec<&str> = lines.iter().filter_map(|l| unfenced(l)).collect();
    let unfenced = unfenced.join("\n");
    let plain = plain(&lines);
    // The fence and marker reads stay beside the later-line rule, so that nothing 0.2.17 held is
    // let go, by construction. They can go once `holds_secret_carried` alone shows no loss against
    // them on a differential run over made-up input. New markup goes into `content`, not here.
    as_written(text)
        || as_written(&tight)
        || (unfenced != tight && as_written(&unfenced))
        || (plain != unfenced && as_written(&plain))
        || holds_secret_carried(text)
}

/// `line` without a code fence: nothing of a line that is one, and the rest of a line that ends
/// by opening one, as `password: ```sh` does.
fn unfenced(line: &str) -> Option<&str> {
    if is_fence(line.trim_start()) {
        return None;
    }
    Some(without_fence_opener(line).unwrap_or(line))
}

fn is_fence(line: &str) -> bool {
    line.starts_with("```") || line.starts_with("~~~")
}

/// `line` up to the fence it ends by opening.
fn without_fence_opener(line: &str) -> Option<&str> {
    let language = |c: char| c.is_ascii_alphanumeric() || "+-_#.".contains(c);
    let head = line.trim_end().trim_end_matches(language);
    (head.ends_with("```") || head.ends_with("~~~")).then(|| head.trim_end_matches(['`', '~']))
}

/// `lines` without quotation markers, code fences, those in list items too, the comments a
/// fenced block opens with, and a quote left open after a name's separator.
fn plain(lines: &[&str]) -> String {
    let mut out = Vec::new();
    let mut opening = false;
    for line in lines {
        let line = unquoted(line);
        let code = line.trim_start();
        if code.is_empty() {
            continue;
        }
        if is_fence(unlisted(code)) {
            opening = true;
            continue;
        }
        if opening && is_comment(code) {
            continue;
        }
        let head = without_fence_opener(line);
        opening = head.is_some();
        out.push(head.unwrap_or_else(|| without_lone_quote(line)));
    }
    out.join("\n")
}

/// `line` without the `>` of a quotation.
fn unquoted(mut line: &str) -> &str {
    while let Some(rest) = line.trim_start().strip_prefix('>') {
        line = rest.strip_prefix(' ').unwrap_or(rest);
    }
    line
}

/// `line` without a list item's marker.
fn unlisted(line: &str) -> &str {
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let marker = if number.len() < line.len() {
        number.strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '+'])
    };
    marker
        .filter(|rest| rest.starts_with([' ', '\t']))
        .map_or(line, str::trim_start)
}

/// A `#` or `//` comment: its marker stands apart, so a value that starts with one is not it.
fn is_comment(line: &str) -> bool {
    let after = match line.strip_prefix("//") {
        Some(rest) => rest.trim_start_matches('/'),
        None if line.starts_with('#') => line.trim_start_matches('#'),
        None => return false,
    };
    after.is_empty() || after.starts_with(char::is_whitespace)
}

/// `line` without the quote that opens a value on a later line, as `password: "` does. One that
/// closes a string, as in `case "token:"`, makes an even count of its kind.
fn without_lone_quote(line: &str) -> &str {
    let end = line.trim_end();
    let head = end.trim_end_matches(['"', '\'']);
    let separator = head.trim_end();
    let named = separator.trim_end_matches(['*', '_', '`']);
    let opens = end[head.len()..]
        .chars()
        .next()
        .is_some_and(|quote| end.matches(quote).count() % 2 == 1);
    let after_separator = named.ends_with([':', '=']) || named.ends_with("=>");
    if opens && after_separator {
        separator
    } else {
        line
    }
}

/// A line that ends with a name and its separator, or with the word a header's value follows,
/// then at most what opens a value elsewhere: a quote, a code fence or a YAML block mark. `head`
/// is the line up to the separator.
static EMPTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?P<head>.*?(?:(?:password|passwd|passphrase|pwd|secret[_ -]?access[_ -]?key|secret[_ -]?key|secret|token|api[_ -]?key|access[_ -]?key|private[_ -]?key|client[_ -]?secret|authorization)",
        r#"["'*_`]*[^\S\n]*(?:=>|[:=])[*_`]*|authorization:[^\S\n]*basic|bearer))[^\S\n]*"#,
        r#"(?P<opens>["']+|(?:`{3,}|~{3,})[\w+#.-]*|[|>][+-]?\d?)?[^\S\n]*$"#,
    ))
    .expect("empty value pattern")
});

/// Whether the line of content after a name given nothing holds a value for it. Read from the
/// last line up, so each line is looked at once, and only the start of a value's line is read,
/// so many names before one long line cost no more.
fn holds_secret_carried(text: &str) -> bool {
    let start = |line: &str| line[..line.floor_char_boundary(CARRIED)].to_string();
    // The ways the next line of content reads as a value: stripped, as it stands, and, for a
    // header's scheme, joined to what follows it.
    let mut next: [Option<String>; 3] = Default::default();
    text.lines().rev().any(|line| {
        let holds = next.iter().flatten().any(|value| carries(line, value));
        if let Some(stripped) = content(line) {
            // The scheme stands alone on its line, or with only a fence opened after it.
            let scheme = unfenced(stripped)
                .is_some_and(|word| word.trim_end().eq_ignore_ascii_case("basic"));
            let joined = next[0]
                .as_ref()
                .filter(|_| scheme)
                .map(|value| start(&format!("Basic {value}")));
            let as_it_stands = line.trim_start();
            next = [
                Some(start(stripped)),
                (as_it_stands != stripped).then(|| start(as_it_stands)),
                joined,
            ];
        }
        holds
    })
}

/// As long as the longest value the patterns read at once: 256 characters of up to four bytes.
const CARRIED: usize = 1024;

/// Whether `line` gives a name nothing and `value`, said after it, would be its secret.
fn carries(line: &str, value: &str) -> bool {
    let Some(found) = EMPTY.captures(line) else {
        return false;
    };
    // A quote that closes a string, as in `case "token:"`, makes an even count of its kind.
    let closes = found.name("opens").is_some_and(|opens| {
        let quote = opens.as_str().chars().next();
        quote.is_some_and(|q| matches!(q, '"' | '\'') && line.matches(q).count() % 2 == 0)
    });
    // A fence's backticks, left after the separator, are no part of the name.
    let head = found["head"].trim_end_matches(['`', '~']);
    !closes && as_written(&format!("{head} {value}"))
}

/// What `line` says once the markup it leads with is off, or `None` for a line of markup alone:
/// blank, a fence, a comment or an opening quote.
fn content(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    loop {
        let number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let marked = if number.len() < rest.len() {
            number.strip_prefix(['.', ')'])
        } else {
            rest.strip_prefix(['-', '*', '+'])
        };
        let next = match rest.strip_prefix('>') {
            Some(quoted) => quoted,
            None => match marked.filter(|m| m.starts_with([' ', '\t'])) {
                Some(item) => item,
                None => break,
            },
        };
        rest = next.trim_start();
    }
    let comment = ["#", "//", "--", ";", "<!--", "%", "REM"]
        .iter()
        .any(|leader| {
            rest.strip_prefix(leader).is_some_and(|after| {
                let after = after.trim_start_matches(['#', '/', '-']);
                after.is_empty() || after.starts_with(char::is_whitespace)
            })
        });
    let markup = rest.starts_with("```")
        || rest.starts_with("~~~")
        || rest
            .trim_end()
            .chars()
            .all(|c| matches!(c, '"' | '\'' | '|' | '>'));
    (!comment && !markup).then_some(rest)
}

/// The first of [`holds_secret`]'s reads alone.
pub fn holds_secret_as_written(text: &str) -> bool {
    redact(text).is_some() || as_written(text)
}

/// The frontmatter of a note brain wrote in place of a memory it did not copy.
pub const WITHHELD: (&str, &str) = ("withheld", "credential");

/// Whether `text` stands in for a memory that holds a credential.
pub fn is_withheld(text: &str) -> bool {
    let split = Split::parse(text);
    let fm = split.fm.ok().flatten();
    fm.and_then(|fm| text_of(fm.get(WITHHELD.0)))
        .is_some_and(|value| value == WITHHELD.1)
}

/// The version of how a note is read: frontmatter, places and disclosure. It goes up with every
/// change to what a note parses to, and an index built under another version rereads every note.
pub const RULES: u32 = 17;
