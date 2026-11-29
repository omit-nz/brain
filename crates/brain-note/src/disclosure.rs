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

const LISTED_CHARS: usize = 300;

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
        // again behind a placeholder stays linear; `find_secret` takes a real one to its end.
        r#"(?i)(?P<name>password|passwd|passphrase|pwd|secret[_ -]?access[_ -]?key|secret[_ -]?key|secret|token|api[_ -]?key|access[_ -]?key|private[_ -]?key|client[_ -]?secret)["'*_`]*[^\S\n]*(?:=>|[:=])[*_`]*[^\S\n]*(?:\n[^\S\n]*)*(?:(?:```|~~~)[^\n`~]*\n(?:[^\S\n]*\n)*[^\S\n]*)?(?P<value>["']?[^\s"']{6,256})"#,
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

/// The line that opens a fenced block, with its language: never what a name was given.
static FENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:```|~~~)[\w+#.{}-]*$").expect("fence pattern"));

/// What markdown starts a new paragraph with after a name and a blank line: a bold label, a
/// heading, a rule, a date, a link, or a sentence of one word.
static NEW_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\*\*[^*]*:?\*{0,2}|#{1,6}|-{3,}|\d{4}-\d{2}-\d{2}|\[.*|[A-Z][a-z]+\.)$")
        .expect("block pattern")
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
    // A quoted phrase is not one value.
    let phrase = raw.starts_with(['"', '\'']) && text[value.end..].starts_with(char::is_whitespace);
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
    // Nothing after it on its line closes it again, so it only opens a block.
    let rest = text[value.end..].split('\n').next().unwrap_or_default();
    let fence = FENCE.is_match(raw) && !rest.contains(['`', '~']);
    // Two line breaks: a blank line lies between, and markdown starts a new block there.
    let new_block = between.matches('\n').count() >= 2 && NEW_BLOCK.is_match(raw);
    fence
        || new_block
        || prose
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

/// The first secret `re` finds in `text` from `from` on. A name whose value only stands in for
/// one is passed over, and the search goes on right after the name, so a pair written against
/// it is still read.
fn find_secret(re: &Regex, text: &str, mut from: usize) -> Option<Range<usize>> {
    loop {
        let found = re.captures_at(text, from)?;
        let all = found.get(0)?.range();
        let (Some(name), Some(value)) = (found.name("name"), found.name("value")) else {
            return Some(all);
        };
        // A value cut off by the cap is no placeholder, whatever its start looks like.
        let cut = runs_on(text, value.end());
        if !cut && stands_in(text, name.range(), value.range()) {
            from = name.end();
            continue;
        }
        let mut end = all.end;
        while runs_on(text, end) {
            end += text[end..].chars().next().map_or(1, char::len_utf8);
        }
        if text[end..].starts_with(['"', '\'']) {
            end += 1;
        }
        return Some(all.start..end);
    }
}

fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Whether `text` holds what looks like a credential: exactly what [`listed_summary`] scrubs.
pub fn holds_secret(text: &str) -> bool {
    let text = unix_lines(text);
    SECRETS.iter().any(|re| find_secret(re, &text, 0).is_some())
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

fn scrub(re: &Regex, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    while let Some(found) = find_secret(re, text, done) {
        out.push_str(&text[done..found.start]);
        out.push_str("[REDACTED]");
        done = found.end;
    }
    out.push_str(&text[done..]);
    out
}

/// The first paragraph of the scrubbed body, then cut: the whole body is scrubbed first, so a
/// secret that a paragraph break or the cut would split is still caught by its full pattern.
pub fn listed_summary(body: &str) -> String {
    let mut text = unix_lines(body);
    for re in SECRETS.iter() {
        text = scrub(re, &text);
    }
    let s = text.trim_start().split("\n\n").next().unwrap_or("").trim();
    if s.chars().count() <= LISTED_CHARS {
        return s.to_string();
    }
    let end = s
        .char_indices()
        .nth(LISTED_CHARS)
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    let cut = &s[..end];
    let cut = cut.rfind(' ').map(|i| &cut[..i]).unwrap_or(cut);
    format!("{cut}...")
}

/// The version of how a note is read: frontmatter, places and disclosure. It goes up with every
/// change to what a note parses to, and an index built under another version rereads every note.
pub const RULES: u32 = 7;
