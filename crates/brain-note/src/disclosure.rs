//! The one function that decides what a note may disclose. Every doubt withholds: with shared as
//! the default, a path that failed open would publish a note against its author's intent.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::frontmatter::{Split, Value, text_of};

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

// The prompt guard keeps its own list in `secrets.rs`, wider on makers' shapes and without this
// list's name with its value. A maker's shape added here is added there too.
/// The credential shapes brain knows: learning-loop's, bounded and widened. Not every secret; a
/// key written in prose with no name before it passes. The group named `value` is what a name was
/// given, which may only stand in for a secret.
static SECRETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?:AKIA|ASIA)[0-9A-Z]{16}",
        r"gh[posur]_[A-Za-z0-9]{36,}",
        r"github_pat_[A-Za-z0-9_]{22,}",
        r"glpat-[A-Za-z0-9_-]{20,}",
        r"AIza[0-9A-Za-z_-]{35}",
        r"sk-ant-api[A-Za-z0-9_-]{20,}",
        r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{20,}",
        // At a word's start: `task-` and `risk-` end in the same three letters.
        r"\bsk-[A-Za-z0-9_-]{20,}",
        r"whsec_[A-Za-z0-9]{20,}",
        r"npm_[A-Za-z0-9]{36}",
        r"hf_[A-Za-z0-9]{30,}",
        r"cfpat-[A-Za-z0-9_-]{20,}",
        r"Bearer\s+[A-Za-z0-9._\-/+=]{20,}",
        r"xox[abprs]-[A-Za-z0-9-]{10,}",
        r"eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
        // A webhook address that carries its key: whoever holds it can post. A host named alone,
        // or with a slot where the key goes, is none.
        r"(?i)hooks\.slack\.com/(?:services|workflows|triggers)/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]{16,}",
        r"(?i)discord(?:app)?\.com/api/(?:v\d+/)?webhooks/\d+/[A-Za-z0-9_-]{16,}",
        r"(?i)hooks\.zapier\.com/hooks/catch/\d+/[A-Za-z0-9]{5,}",
        r"(?i)(?:webhook\.office|outlook\.office(?:365)?)\.com/webhook(?:b2)?/[A-Za-z0-9-]{16,}",
        r"(?i)api\.telegram\.org/(?:file/)?bot\d+:[A-Za-z0-9_-]{30,}",
        // A key with no END line runs to the end of the text.
        r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z))",
        r"(?i)([a-z][a-z0-9+.-]*://)[^\s/:@]+:[^\s/@]+@",
        // A name given a value: `DB_PASSWORD=v`, `**API key:** v`, `'token' => v`. No word
        // boundary before the name, so `accessToken` counts. The value is capped so that looking
        // again behind a placeholder stays linear.
        r#"(?i)(?P<name>password|passwd|passphrase|pwd|secret[_ -]?access[_ -]?key|secret[_ -]?key|secret|token|api[_ -]?key|access[_ -]?key|private[_ -]?key|client[_ -]?secret)["'*_`]*[^\S\n]*(?:=>|[:=])[*_`]*[^\S\n]*(?:\n[^\S\n]*)?(?P<value>["']?[^\s"']{6,256})"#,
        r"(?i)\bAuthorization:\s*Basic\s+[A-Za-z0-9+/=]{8,}",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("secret pattern compiles"))
    .collect()
});

/// What code and documents write where a secret would go, as a whole value: a variable, a slot to
/// fill, a call, a type, or where a password manager keeps it.
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    // Shapes that say so by how they start, whatever follows.
    let start = [
        // A template slot, a command, a reference into a password manager, a sed block.
        r"\$?\{\{",
        r"\$\(",
        r"op://(?:[^/]+/|\.\.\.)",
        r"/\{[a-z]+\(",
        // Where it is kept: a path or a page. A page that is itself the key is no placeholder
        // (`keyed_address`).
        r"~/",
        r"\./",
        r"https?://",
        // A wikilink or a Markdown link.
        r"\[\[",
        r"\[[\w.-]*\]\(",
        // Code: what follows `::`, a macro, a call that opens, a call on something.
        r":(?:<|[A-Za-z_]+(?:$|[^A-Za-z0-9_]))",
        r"[A-Za-z_]\w*!\(",
        r"[A-Za-z_]\w*\(\{?$",
        r"\(await$",
        r"[A-Za-z_]\w*(?:(?:\.|::|\?\.)[A-Za-z_]\w*)+\(",
    ];
    // Shapes that must be all there is, but for the punctuation code closes them with.
    let whole = [
        // A variable: letters, or one case with digits. `$aB3x9` is a password.
        r"\$(?:[A-Za-z_]+|[A-Z_][A-Z0-9_]*|[a-z_][a-z0-9_]*)",
        r"\$env:\w+",
        r"\$\{[A-Za-z_][\w.]*(?::?[-?=+])?\}",
        r"(?:[A-Z_][A-Z0-9_]*=)?<[^<>]*>>?",
        r"\{[A-Za-z_][\w.-]*\}(?:&.*)?",
        r"\[(?:[A-Z0-9_-]+|[a-z]+(?:[-_][a-z]+)*)\]",
        r"(?i:string)",
        r"1Password",
        r"\.env(?:\.\w+)*",
        // The name of a variable or a path. One with digits may be a password.
        r"[A-Z]+(?:_[A-Z]+)+",
        r"[A-Za-z_]+(?:::[A-Za-z_]+)+",
        r"[A-Za-z_]\w*\(.*\)",
        r"[A-Za-z_][\w:]*<[\w:<>,&?\[\]]*>\??",
        r"(?:process\.env|import\.meta\.env)\.[A-Za-z_]\w*",
        r"env\.[A-Z_][A-Z0-9_]*",
    ];
    let shapes = format!(r"^(?:{}|(?:{})[`)\]:]*$)", start.join("|"), whole.join("|"));
    Regex::new(&shapes).expect("placeholder pattern")
});

/// A call whose arguments go on past a space.
static OPEN_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[`]?[A-Za-z_]\w*\(.*,$").expect("call pattern"));

/// A word a sentence could go on from. A hyphenated one with a capital reads as a passphrase.
static PLAIN_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z]+|[a-z]+(?:-[a-z]+)+|1Password)[,;.]?$").expect("word pattern")
});

/// More words on the same line.
static GOES_ON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^[^\S\n]+["`(\[]?[A-Za-z]"#).expect("sentence pattern"));

/// What a web address holds past its host.
static PAST_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)https?://[^/?#\s]*([/?#].*)").expect("address pattern"));

static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}").expect("uuid pattern")
});

/// A web address that is itself the secret: its path or query holds a UUID, or a long run of
/// letters and digits mixed, which a page's words and numbers do not.
fn keyed_address(value: &str) -> bool {
    PAST_HOST.captures(value).is_some_and(|found| {
        let tail = &found[1];
        let mixed = |run: &str| {
            run.len() >= 16
                && run.bytes().any(|b| b.is_ascii_digit())
                && run.bytes().any(|b| b.is_ascii_alphabetic())
        };
        UUID.is_match(tail) || tail.split(|c: char| !c.is_ascii_alphanumeric()).any(mixed)
    })
}

/// Whether what a name was given stands where a secret would, and is none: a placeholder, or the
/// next word of a sentence such as `token: stored in the keychain`.
fn stands_in(text: &str, name: Range<usize>, value: Range<usize>) -> bool {
    let raw = &text[value.clone()];
    let bare = raw
        .trim_start_matches(['"', '\'', '`', '*'])
        .trim_end_matches(['"', '\'', '`', '*', ',', ';', '.']);
    // A quoted phrase is not one value: it goes on past a space and closes on its own line.
    // The next such quote decides, and one with a word against it opens or sits inside one.
    let phrase = raw.starts_with(['"', '\'']) && {
        let (rest, quote) = (&text[value.end..], raw.as_bytes()[0]);
        let end = rest.bytes().position(|b| b == quote || b == b'\n');
        rest.starts_with(char::is_whitespace)
            && end.is_some_and(|at| {
                let rest = &rest.as_bytes()[at..];
                rest[0] == quote && !rest.get(1).is_some_and(u8::is_ascii_alphanumeric)
            })
    };
    let between = &text[name.end..value.start];
    let prose = between.ends_with(char::is_whitespace)
        && (between.contains(':') || between.contains(" ="))
        && PLAIN_WORD.is_match(raw)
        && GOES_ON.is_match(&text[value.end..]);
    // `'password' => 'hashed'`: after an arrow, a cast, a rule list or another name.
    let rule =
        between.contains("=>") && (bare.contains('|') || !bare.chars().any(|c| c.is_ascii_digit()));
    // A name of two words, as in `Access key: rotated.`, is a sentence's.
    let sentence = text[name.clone()].contains(' ') && PLAIN_WORD.is_match(raw);
    if keyed_address(bare) {
        return false;
    }
    prose
        || phrase
        || rule
        || sentence
        || PLACEHOLDER.is_match(bare)
        || OPEN_CALL.is_match(raw)
        // A count, as in `max_token: 200000`.
        || (text[name].eq_ignore_ascii_case("token") && bare.chars().all(|c| c.is_ascii_digit()))
}

/// Whether the run of characters a value is part of goes on at `at`.
fn runs_on(text: &str, at: usize) -> bool {
    text[at..]
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && c != '"' && c != '\'')
}

/// Whether `re` finds a secret in `text`. A name whose value only stands in for one is passed
/// over, and the search goes on right after the name, so a pair written against it is still read.
fn find_secret(re: &Regex, text: &str) -> bool {
    let mut from = 0;
    while let Some(found) = re.captures_at(text, from) {
        let (Some(name), Some(value)) = (found.name("name"), found.name("value")) else {
            return true;
        };
        // A value cut off by the cap is no placeholder, whatever its start looks like.
        if runs_on(text, value.end()) || !stands_in(text, name.range(), value.range()) {
            return true;
        }
        from = name.end();
    }
    false
}

fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Whether `text` holds what looks like a credential: as written, with its blank lines out, with
/// its code fences out too (see `unfenced`), with what else Markdown and code put between a name
/// and its value out (see `plain`), or in the next line of content after a name that was given
/// nothing on its own line (`holds_secret_carried`). Each read only adds: what an earlier one
/// holds is never let through, so a new shape never changes an earlier read.
pub fn holds_secret(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tight = lines.join("\n");
    let unfenced: Vec<&str> = lines.iter().filter_map(|l| unfenced(l)).collect();
    let unfenced = unfenced.join("\n");
    let plain = plain(&lines);
    // The fence and marker reads stay beside the later-line rule, so that nothing 0.2.17 held is
    // let go, by construction. They can go once `holds_secret_carried` alone shows no loss against
    // them on a differential run over made-up input. New markup goes into `content`, not here.
    holds_secret_as_written(text)
        || holds_secret_as_written(&tight)
        || (unfenced != tight && holds_secret_as_written(&unfenced))
        || (plain != unfenced && holds_secret_as_written(&plain))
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
    !closes && holds_secret_as_written(&format!("{head} {value}"))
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
    let text = unix_lines(text);
    SECRETS.iter().any(|re| find_secret(re, &text))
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
