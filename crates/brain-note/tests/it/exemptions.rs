//! Every exemption from the key rule has an ordinary example it lets through and a look-alike key
//! that is still caught. The shapes and branches are read out of the rule's own source, so a new
//! one with no row here fails. A row cannot show its look-alike is the hardest one: review does.

use brain_note::holds_secret;
use regex::Regex;

const RULE: &str = include_str!("../../src/disclosure.rs");

/// `(shape as the source writes it, a value it passes over, a look-alike that is still held)`.
/// `{k}` is a made-up key.
const STARTS: &[(&str, &str, &str)] = &[
    (r"\$?\{\{", "{{apiKey}}", "{{k}"),
    (r"\$\(", "$(pwd)", "$%{k}"),
    (
        r"op://(?:[^/]+/|\.\.\.)",
        "op://vault/item/field",
        "op://{k}",
    ),
    (r"/\{[a-z]+\(", "/{sub(/x/,y)}", "/{{k}"),
    (r"~/", "~/.ssh/id_ed25519", "~{k}"),
    (r"\./", "./config/local", ".{k}"),
    (r"https?://", "https://example.com/keys", "https:/{k}"),
    (r"\[\[", "[[the-key-note]]", "[{k}"),
    (r"\[[\w.-]*\]\(", "[dashboard](/keys)", "[{k}]{k}"),
    (r":(?:<|[A-Za-z_]+(?:$|[^A-Za-z0-9_]))", ":<Sha256>", ":{k}"),
    (r"[A-Za-z_]\w*!\(", "include_str!(file)", "{k}!{k}"),
    (r"[A-Za-z_]\w*\(\{?$", "create_token(", "{k}({k}"),
    (r"\(await$", "(await", "(await{k}"),
    (
        r"[A-Za-z_]\w*(?:(?:\.|::|\?\.)[A-Za-z_]\w*)+\(",
        "cookies.get(name",
        "{k}.{k}",
    ),
];

/// As `STARTS`, for the shapes that must be all there is.
const WHOLES: &[(&str, &str, &str)] = &[
    (
        r"\$(?:[A-Za-z_]+|[A-Z_][A-Z0-9_]*|[a-z_][a-z0-9_]*)",
        "$dbPass",
        "$aB3{k}",
    ),
    (r"\$env:\w+", "$env:GITHUB_TOKEN", "$env:{k}-{k}"),
    (
        r"\$\{[A-Za-z_][\w.]*(?::?[-?=+])?\}",
        "${config.password}",
        "${PASS:-{k}}",
    ),
    (
        r"(?:[A-Z_][A-Z0-9_]*=)?<[^<>]*>>?",
        "<your-api-key>",
        "<{k}",
    ),
    (r"\{[A-Za-z_][\w.-]*\}(?:&.*)?", "{client_secret}", "{{k}"),
    (
        r"\[(?:[A-Z0-9_-]+|[a-z]+(?:[-_][a-z]+)*)\]",
        "[redacted]",
        "[{k}]",
    ),
    (r"(?i:string)", "string", "string{k}"),
    (r"1Password", "1Password", "1Password{k}"),
    (r"\.env(?:\.\w+)*", ".env.local", ".env{k}"),
    (r"[A-Z]+(?:_[A-Z]+)+", "KILN_TOKEN_VARS", "SUMMER_2020"),
    (
        r"[A-Za-z_]+(?:::[A-Za-z_]+)+",
        "Token::Comma",
        "Wifi::Guest2020",
    ),
    (r"[A-Za-z_]\w*\(.*\)", "getToken()", "{k}({k}"),
    (
        r"[A-Za-z_][\w:]*<[\w:<>,&?\[\]]*>\??",
        "Option<String>",
        "{k}<{k}",
    ),
    (
        r"(?:process\.env|import\.meta\.env)\.[A-Za-z_]\w*",
        "process.env.KILN",
        "process.env.{k}-{k}",
    ),
    (r"env\.[A-Z_][A-Z0-9_]*", "env.API_KEY", "env.{k}"),
];

/// `(term of `stands_in` as the source writes it, a text it passes over, texts still held)`.
const BRANCHES: &[(&str, &str, &[&str])] = &[
    (
        "prose",
        "the token: stored in the keychain",
        &["the token: {k} in the keychain"],
    ),
    (
        "phrase",
        r#"token = "refresh the page""#,
        &[r#"token = "{k}" in the vault"#],
    ),
    (
        "rule",
        "'password' => 'required|min:8',",
        &["'password' => '{k}',"],
    ),
    ("sentence", "Access key: rotated.", &["Access key: {k}"]),
    (
        "OPEN_CALL.is_match(raw)",
        "secret = derive(salt, rounds)",
        &["secret = {k}, then more"],
    ),
    (
        r#"(text[name].eq_ignore_ascii_case("token") && bare.chars().all(|c| c.is_ascii_digit()))"#,
        "max_token: 200000",
        &["max_token: {k}", "password: 20000000"],
    ),
];

/// The string literals of `let <list> = [` in the rule.
fn shapes(list: &str) -> Vec<&'static str> {
    let from = RULE.find(&format!("let {list} = [")).expect("the list");
    RULE[from..]
        .lines()
        .skip(1)
        .map(str::trim)
        .take_while(|l| *l != "];")
        .filter(|l| !l.starts_with("//"))
        .map(|l| {
            l.strip_prefix("r\"")
                .and_then(|l| l.strip_suffix("\","))
                .unwrap_or_else(|| panic!("a shape this test cannot read: {l}"))
        })
        .collect()
}

/// The terms of the `||` chain `stands_in` ends with, but the shapes, which have their own rows.
fn terms() -> Vec<&'static str> {
    let from = RULE.find("fn stands_in(").expect("stands_in");
    let body = &RULE[from..from + RULE[from..].find("\n}").expect("its end")];
    let chain = &body[body.find("\n    prose").expect("the chain")..];
    chain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .map(|l| l.trim_start_matches("|| "))
        .filter(|l| *l != "PLACEHOLDER.is_match(bare)")
        .collect()
}

fn key() -> String {
    "q7".repeat(6)
}

/// Where a value can sit after its name.
fn layouts(value: &str) -> Vec<String> {
    let f = "`".repeat(3);
    vec![
        format!("password: {value}"),
        format!("password:\n{value}"),
        format!("password:\n\n{value}"),
        format!("**password:** {value}"),
        format!("password: **{value}**"),
        format!("password:\n{f}env\n{value}\n{f}"),
        format!("password: `{value}`"),
        format!("password: {value}\nand then more words"),
    ]
}

#[test]
fn every_exemption_has_a_row() {
    let named = |rows: &[(&'static str, &str, &str)]| rows.iter().map(|r| r.0).collect::<Vec<_>>();
    assert_eq!(shapes("start"), named(STARTS));
    assert_eq!(shapes("whole"), named(WHOLES));
    let branches: Vec<&str> = BRANCHES.iter().map(|r| r.0).collect();
    assert_eq!(terms(), branches);
}

#[test]
fn each_shape_passes_its_example_and_holds_its_look_alike() {
    let rows = STARTS.iter().map(|r| (r, format!("^(?:{})", r.0))).chain(
        WHOLES
            .iter()
            .map(|r| (r, format!(r"^(?:{})[`)\]:]*$", r.0))),
    );
    for (&(_, passes, held), shape) in rows {
        let shape = Regex::new(&shape).unwrap();
        let held = held.replace("{k}", &key());
        assert!(shape.is_match(passes), "{passes} is not of {shape}");
        assert!(!shape.is_match(&held), "{held} is of {shape}");
        assert!(!holds_secret(&format!("password={passes}")), "{passes}");
        for text in layouts(&held) {
            assert!(holds_secret(&text), "let through: {text:?}");
        }
    }
}

#[test]
fn each_branch_passes_its_example_and_holds_its_look_alikes() {
    for &(term, passes, held) in BRANCHES {
        assert!(!holds_secret(passes), "{term}: {passes}");
        for text in held {
            let text = text.replace("{k}", &key());
            assert!(holds_secret(&text), "{term}: let through {text:?}");
        }
    }
}
