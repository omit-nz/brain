//! The key rule: the fixed shapes of a credential, and what a name given a value looks like.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::redact::SecretKind::{self, AddressPassword, PrivateKey, Token};

/// The credential shapes brain knows: learning-loop's, bounded and widened. Not every secret; a
/// key written in prose with no name before it passes. The group named `value` is what a name was
/// given, which may only stand in for a secret.
pub(crate) static SECRETS: LazyLock<Vec<(Option<SecretKind>, Regex)>> = LazyLock::new(|| {
    [
        (Some(Token), r"(?:AKIA|ASIA)[0-9A-Z]{16,}"),
        (Some(Token), r"gh[posur]_[A-Za-z0-9]{36,}"),
        (Some(Token), r"github_pat_[A-Za-z0-9_]{22,}"),
        (Some(Token), r"glpat-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"AIza[0-9A-Za-z_-]{35,}"),
        (Some(Token), r"sk-ant-api[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{20,}"),
        // At a word's start: `task-` and `risk-` end in the same three letters.
        (Some(Token), r"\bsk-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"whsec_[A-Za-z0-9+/=]{20,}"),
        (Some(Token), r"npm_[A-Za-z0-9]{36,}"),
        (Some(Token), r"hf_[A-Za-z0-9]{30,}"),
        (Some(Token), r"cfpat-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"Bearer\s+[A-Za-z0-9._~\-/+=]{20,}"),
        (Some(Token), r"xox[abprs]-[A-Za-z0-9-]{10,}"),
        // An encrypted token has five parts, the second empty when both ends already hold the key.
        // Any further parts too: one typed against this one is taken with it.
        (Some(Token), r"eyJ[A-Za-z0-9_-]{10,}\.(?:[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]*)\.[A-Za-z0-9_-]{10,}(?:\.{1,2}[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{1,9}\.[A-Za-z0-9_-]{10,})*"),
        // A webhook address that carries its key: whoever holds it can post. A host named alone,
        // or with a slot where the key goes, is none.
        (Some(Token), r"(?i)hooks\.slack\.com/(?:services|workflows|triggers)/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]{16,}"),
        (Some(Token), r"(?i)discord(?:app)?\.com/api/(?:v\d+/)?webhooks/\d+/[A-Za-z0-9_-]{16,}"),
        (Some(Token), r"(?i)hooks\.zapier\.com/hooks/catch/\d+/[A-Za-z0-9]{5,}"),
        (Some(Token), r"(?i)(?:webhook\.office|outlook\.office(?:365)?)\.com/webhook(?:b2)?/[A-Za-z0-9-]{16,}(?:(?:@|%40|/)[A-Za-z0-9_~-]+)*"),
        (Some(Token), r"(?i)api\.telegram\.org/(?:file/)?bot\d+:[A-Za-z0-9_-]{30,}"),
        // A key with no END line runs to the end of the text.
        (Some(PrivateKey), r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z))"),
        (Some(AddressPassword), r#"(?i)[a-z][a-z0-9+.-]*://(?:[^\s/:@\[\]"'`]|\[[\w-]+\])*:(?P<secret>[^\s/]+)@"#),
        // A name given a value: `DB_PASSWORD=v`, `**API key:** v`, `'token' => v`. No word
        // boundary before the name, so `accessToken` counts. The value is capped so that looking
        // again behind a placeholder stays linear.
        (None, r#"(?i)(?P<name>password|passwd|passphrase|pwd|secret[_ -]?access[_ -]?key|secret[_ -]?key|secret|token|api[_ -]?key|access[_ -]?key|private[_ -]?key|client[_ -]?secret)["'*_`]*[^\S\n]*(?:=>|[:=])[*_`]*[^\S\n]*(?:\n[^\S\n]*)?(?P<value>["']?[^\s"']{6,256})"#),
        (Some(Token), r"(?i)Authorization:\s*Basic\s+[A-Za-z0-9+/=]{8,}"),
        // gitleaks v8.28.0: SendGrid, Shopify, PyPI, DigitalOcean, Linear and Postman.
        (Some(Token), r"SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43,}"),
        (Some(Token), r"shpat_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shpca_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shppa_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shpss_[a-fA-F0-9]{32,}"),
        (Some(Token), r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,}"),
        (Some(Token), r"dop_v1_[a-f0-9]{64,}"),
        (Some(Token), r"lin_api_[A-Za-z0-9]{40,}"),
        (Some(Token), r"PMAK-[A-Fa-f0-9]{24}-[A-Fa-f0-9]{34,}"),
        // Google's OAuth client secret, which gitleaks has no rule for.
        (Some(Token), r"GOCSPX-[A-Za-z0-9_-]{20,}"),
    ]
    .into_iter()
    .map(|(kind, p)| (kind, Regex::new(p).expect("secret pattern compiles")))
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

/// Whether one of the rules finds a secret in `text` as it is written.
pub(crate) fn as_written(text: &str) -> bool {
    let text = text.replace("\r\n", "\n");
    SECRETS.iter().any(|(_, re)| find_secret(re, &text))
}
