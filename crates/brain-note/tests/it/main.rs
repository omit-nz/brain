mod dates;
mod exemptions;
mod gate;
mod guard;
mod prose;
mod vault;

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use brain_note::{
    Disclosure, Kind, Note, Place, Split, disclosure, ensure_id, holds_secret,
    holds_secret_as_written, rel_key, wikilinks,
};

fn disc(raw: &str, place: Place) -> Disclosure {
    disclosure(&Split::parse(raw), place)
}

fn with_visibility(v: &str) -> String {
    format!("---\ntitle: t\nvisibility: {v}\n---\nbody\n")
}

#[test]
fn absent_visibility_is_shared() {
    assert_eq!(
        disc("---\ntitle: t\n---\nbody\n", Place::Kept),
        Disclosure::Shared
    );
    assert_eq!(
        disc("no frontmatter at all\n", Place::Kept),
        Disclosure::Shared
    );
}

#[test]
fn explicit_shared_and_public_are_shared() {
    assert_eq!(
        disc(&with_visibility("shared"), Place::Kept),
        Disclosure::Shared
    );
    assert_eq!(
        disc(&with_visibility("public"), Place::Kept),
        Disclosure::Shared
    );
}

#[test]
fn listed_is_its_own_disclosure() {
    assert_eq!(
        disc(&with_visibility("listed"), Place::Kept),
        Disclosure::Listed
    );
}

#[test]
fn explicit_private_is_private() {
    assert_eq!(
        disc(&with_visibility("private"), Place::Kept),
        Disclosure::Private
    );
}

#[test]
fn private_folder_wins_over_frontmatter() {
    assert_eq!(
        disc(&with_visibility("shared"), Place::Private),
        Disclosure::Private
    );
}

#[test]
fn an_inbox_note_is_never_shared() {
    assert_eq!(
        disc(&with_visibility("shared"), Place::Inbox),
        Disclosure::Private
    );
    assert_eq!(disc("plain\n", Place::Inbox), Disclosure::Private);
}

#[test]
fn an_unparseable_value_withholds_rather_than_falling_through() {
    for v in [
        "pubic",
        "",
        "yes",
        "true",
        "[private]",
        "[shared]",
        "publi c",
        "\"public",
        "\"private#1\"",
    ] {
        assert_eq!(
            disc(&with_visibility(v), Place::Kept),
            Disclosure::Private,
            "value {v:?}"
        );
    }
}

#[test]
fn quotes_and_trailing_comments_are_normalised() {
    for v in ["'shared'", "\"shared\"", "shared  # ok", "SHARED"] {
        assert_eq!(
            disc(&with_visibility(v), Place::Kept),
            Disclosure::Shared,
            "value {v:?}"
        );
    }
}

#[test]
fn an_indented_visibility_line_withholds() {
    let nested = "---\nmeta:\n  visibility: private\n---\nbody\n";
    let tabbed = "---\ntitle: t\n\tvisibility: private\n---\nbody\n";
    assert_eq!(disc(nested, Place::Kept), Disclosure::Private);
    assert_eq!(disc(tabbed, Place::Kept), Disclosure::Private);
}

#[test]
fn a_duplicate_visibility_key_withholds() {
    let raw = "---\nvisibility: shared\nvisibility: shared\n---\nbody\n";
    assert_eq!(disc(raw, Place::Kept), Disclosure::Private);
}

#[test]
fn broken_frontmatter_withholds() {
    let raw = "---\nvisibility: shared\ntitle: never closed\nbody text\n";
    let split = Split::parse(raw);
    assert!(split.fm.is_err());
    assert_eq!(split.body, raw);
    assert_eq!(disclosure(&split, Place::Kept), Disclosure::Private);
}

#[test]
fn crlf_and_bom_round_trip_byte_for_byte() {
    for raw in [
        "\u{feff}---\r\ntitle: x\r\n# a comment\r\ntags: [a, b]\r\n---\r\nbody\r\n",
        "---\ntitle: x\n---\n",
        "just a body\n",
    ] {
        assert_eq!(Split::parse(raw).render(), raw);
    }
}

#[test]
fn set_changes_only_that_key() {
    let raw = "---\n# keep me\ntitle: x\ntags:\n  - a\nid: old\n---\nbody\n";
    let mut split = Split::parse(raw);
    split
        .fm
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .set("id", "new")
        .unwrap();
    assert_eq!(
        split.render(),
        "---\n# keep me\ntitle: x\ntags:\n  - a\nid: new\n---\nbody\n"
    );
    split
        .fm
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .set("owner", "robin")
        .unwrap();
    assert_eq!(
        split.render(),
        "---\n# keep me\ntitle: x\ntags:\n  - a\nid: new\nowner: robin\n---\nbody\n"
    );
}

#[test]
fn a_value_with_a_newline_cannot_inject_a_key() {
    let mut split = Split::parse("---\ntitle: x\n---\n");
    let fm = split.fm.as_mut().unwrap().as_mut().unwrap();
    assert!(fm.set("title", "x\nowner: eve").is_err());
    assert!(fm.set("title", "x\rowner: eve").is_err());
    assert_eq!(split.render(), "---\ntitle: x\n---\n");
}

#[test]
fn metadata_type_is_read_by_path() {
    let raw = "---\nname: n\nmetadata:\n  node_type: memory\n  type: feedback\n---\nbody\n";
    let split = Split::parse(raw);
    let fm = split.fm.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(
        fm.get_path(&["metadata", "type"]),
        Some(brain_note::Value::Text("feedback".into()))
    );
}

#[test]
fn ensure_id_writes_a_v7_only_when_missing() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    fs::write(root.path().join(rel), "---\ntitle: x\n---\nbody\n").unwrap();
    let raw = fs::read_to_string(root.path().join(rel)).unwrap();
    let (id, wrote) = ensure_id(root.path(), rel, &raw).unwrap();
    assert!(wrote);
    assert_eq!(id.get_version_num(), 7);
    let after = fs::read_to_string(root.path().join(rel)).unwrap();
    assert_eq!(after, format!("---\ntitle: x\nid: {id}\n---\nbody\n"));
    let (again, wrote) = ensure_id(root.path(), rel, &after).unwrap();
    assert_eq!((again, wrote), (id, false));
    assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), after);
}

/// YAML joins an indented next line onto a plain value (`shared private`), and a column-zero
/// `- ` there is a syntax error; either way the value is in doubt.
#[test]
fn a_value_continued_on_the_next_line_withholds() {
    for raw in [
        "---\nvisibility: shared\n  private\n---\nbody\n",
        "---\nvisibility: shared\n  - private\n---\nbody\n",
        "---\nvisibility: shared\n- private\n---\nbody\n",
    ] {
        assert_eq!(disc(raw, Place::Kept), Disclosure::Private, "{raw:?}");
    }
    assert_eq!(
        disc(
            "---\nvisibility: shared\ntitle: x\n---\nbody\n",
            Place::Kept
        ),
        Disclosure::Shared
    );
}

#[test]
fn ensure_id_never_overwrites_an_edit_made_since_the_read() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    let read = "---\ntitle: x\n---\nbody\n";
    let saved = "---\ntitle: x\n---\nbody\nan edit saved while brain was working\n";
    fs::write(root.path().join(rel), saved).unwrap();
    assert!(ensure_id(root.path(), rel, read).is_err());
    assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), saved);
}

#[test]
fn an_id_is_never_written_into_broken_frontmatter() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("broken.md");
    let raw = "---\nvisibility: private\nnever closed\n";
    fs::write(root.path().join(rel), raw).unwrap();
    let err = ensure_id(root.path(), rel, raw).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), raw);
    assert_eq!(disc(raw, Place::Kept), Disclosure::Private);
}

#[test]
fn rel_keys_use_forward_slashes() {
    assert_eq!(rel_key(&Path::new("a").join("b").join("c.md")), "a/b/c.md");
}

#[test]
fn wikilinks_follow_learning_loop() {
    assert_eq!(
        wikilinks("see [[A|b]] and [[a#x]] and [[ C ]] and [[]]"),
        vec!["a", "c"]
    );
}

#[test]
fn title_falls_back_to_heading_then_file_stem() {
    let rel = Path::new("dir/my-note.md");
    assert_eq!(
        Note::parse(rel, "---\ntitle: \"Given\"\n---\n# Heading\n", Place::Kept).title,
        "Given"
    );
    assert_eq!(
        Note::parse(rel, "intro\n# Heading\nmore\n", Place::Kept).title,
        "Heading"
    );
    assert_eq!(
        Note::parse(rel, "no heading\n", Place::Kept).title,
        "my-note"
    );
}

#[test]
fn a_note_reads_its_fields() {
    let raw = "---\nid: 0195f2e0-0000-7000-8000-000000000000\ntags: [a, b]\nkind: rule\nowner: robin\nreview: 2027-02-22\n---\nbody [[x]]\n";
    let n = Note::parse(Path::new("w/r.md"), raw, Place::Kept);
    assert_eq!(
        n.id.unwrap().to_string(),
        "0195f2e0-0000-7000-8000-000000000000"
    );
    assert_eq!(n.tags, vec!["a", "b"]);
    assert_eq!(n.kind, Kind::Rule);
    assert_eq!(n.owner.as_deref(), Some("robin"));
    assert_eq!(n.review, Some(jiff::civil::date(2027, 2, 22)));
    assert_eq!(n.key, "w/r.md");
    assert_eq!(n.links, vec!["x"]);
}

fn fm_of<'s>(split: &'s mut Split<'_>) -> &'s mut brain_note::Frontmatter {
    split.fm.as_mut().unwrap().as_mut().unwrap()
}

#[test]
fn a_visibility_key_spelled_any_other_way_withholds() {
    for line in [
        "\"visibility\": shared",
        "'visibility': shared",
        "visibility : shared",
        "visibility\t: shared",
        "Visibility: shared",
        "{visibility: private}",
        "{title: t, visibility: private}",
        "? visibility\n: private",
    ] {
        let raw = format!("---\ntitle: t\n{line}\n---\nbody\n");
        assert_eq!(disc(&raw, Place::Kept), Disclosure::Private, "{line:?}");
    }
    let mention = "---\ntitle: About visibility in teams\n---\nbody\n";
    assert_eq!(disc(mention, Place::Kept), Disclosure::Shared);
}

#[test]
fn a_fence_with_trailing_space_is_still_frontmatter() {
    for raw in [
        "--- \nvisibility: private\n---\nbody\n",
        "---\t\r\nvisibility: private\r\n--- \r\nbody\r\n",
    ] {
        let split = Split::parse(raw);
        assert!(matches!(split.fm, Ok(Some(_))), "{raw:?}");
        assert_eq!(disclosure(&split, Place::Kept), Disclosure::Private);
        assert_eq!(split.render(), raw);
    }
}

#[test]
fn a_hash_without_a_space_is_part_of_the_value() {
    for v in ["shared#x", "public#"] {
        assert_eq!(
            disc(&with_visibility(v), Place::Kept),
            Disclosure::Private,
            "{v:?}"
        );
    }
    assert_eq!(
        disc(&with_visibility("shared\t# ok"), Place::Kept),
        Disclosure::Shared
    );
}

#[test]
fn block_scalars_and_mappings_read_as_other() {
    let raw =
        "---\ntitle: |\n  Multi\nvisibility:\n  level: shared\nkind: >\n  rule\n---\n# Heading\n";
    let split = Split::parse(raw);
    let fm = split.fm.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(fm.get("title"), Some(brain_note::Value::Other));
    assert_eq!(fm.get("visibility"), Some(brain_note::Value::Other));
    assert_eq!(disclosure(&split, Place::Kept), Disclosure::Private);
    let n = Note::parse(Path::new("n.md"), raw, Place::Kept);
    assert_eq!(n.title, "Heading");
    assert_eq!(n.kind, Kind::Knowledge);
}

/// A PEM armour line, built at run time so the repo's leak scan does not read the fixture as a key.
fn armour(edge: &str, label: &str) -> String {
    format!("-----{edge} {label} KEY-----")
}

#[test]
fn a_pem_block_split_by_a_blank_line_is_a_secret() {
    let (begin, end) = (armour("BEGIN", "PRIVATE"), armour("END", "PRIVATE"));
    let body = format!("{begin}\nMIIEvQIBADANBgkqhkiG\n\nw0BAQEFAASCBKcwggSj\n{end}\n");
    assert!(holds_secret(&body));
}

#[test]
fn an_unterminated_pem_block_is_a_secret() {
    let begin = armour("BEGIN", "RSA PRIVATE");
    assert!(holds_secret(&format!(
        "Key below\n{begin}\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nmore"
    )));
}

#[test]
fn ensure_id_refuses_a_conflicted_id_and_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("two.md");
    let raw = "---\nid: a\nid: b\n---\nx\n";
    fs::write(root.path().join(rel), raw).unwrap();
    assert_eq!(
        ensure_id(root.path(), rel, raw).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        brain_note::reassign_id(root.path(), rel, raw)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(fs::read_to_string(root.path().join(rel)).unwrap(), raw);
}

#[test]
fn set_refuses_a_key_that_could_write_another() {
    let mut split = Split::parse("---\ntitle: x\n---\n");
    let fm = fm_of(&mut split);
    for key in ["a\nowner", "a: b", "a#", " a", "", "a b"] {
        assert_eq!(
            fm.set(key, "x"),
            Err(brain_note::FmError::Unsafe),
            "{key:?}"
        );
    }
    assert_eq!(split.render(), "---\ntitle: x\n---\n");
}

#[test]
fn set_replaces_a_key_with_its_continuation_lines() {
    let mut split = Split::parse("---\ntags:\n  - a\n  - b\ntitle: x\n---\n");
    fm_of(&mut split).set("tags", "c").unwrap();
    assert_eq!(split.render(), "---\ntags: c\ntitle: x\n---\n");
}

#[test]
fn a_set_value_reads_back_as_written() {
    for v in [
        "a:", "?x", ",x", "a\tb", "true", "null", "~", "123", "1.5", "no", "x #y", "-x",
    ] {
        let mut split = Split::parse("---\n---\n");
        fm_of(&mut split).set("title", v).unwrap();
        let rendered = split.render();
        let n = Note::parse(Path::new("n.md"), &rendered, Place::Kept);
        assert_eq!(n.title, v, "{v:?} written as {rendered:?}");
        assert!(
            rendered.contains(&format!("title: \"{v}\"")),
            "{v:?} written bare: {rendered:?}"
        );
    }
}

#[test]
fn set_keeps_crlf_line_ends() {
    let mut split = Split::parse("---\r\ntitle: x\r\n---\r\nbody\r\n");
    fm_of(&mut split).set("owner", "robin").unwrap();
    assert_eq!(
        split.render(),
        "---\r\ntitle: x\r\nowner: robin\r\n---\r\nbody\r\n"
    );
}

#[test]
fn a_new_block_takes_the_note_line_ends_and_keeps_its_bom() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    for (raw, eol) in [("a\r\nb\r\n", "\r\n"), ("\u{feff}a\nb\n", "\n")] {
        fs::write(root.path().join(rel), raw).unwrap();
        let (id, _) = ensure_id(root.path(), rel, raw).unwrap();
        let bom = if raw.starts_with('\u{feff}') {
            "\u{feff}"
        } else {
            ""
        };
        let body = raw.trim_start_matches('\u{feff}');
        assert_eq!(
            fs::read_to_string(root.path().join(rel)).unwrap(),
            format!("{bom}---{eol}id: {id}{eol}---{eol}{body}")
        );
    }
}

#[test]
fn reassign_id_changes_only_the_id() {
    let root = tempfile::tempdir().unwrap();
    let rel = Path::new("n.md");
    let raw = "---\nid: 0195f2e0-0000-7000-8000-000000000000\ntitle: x\n---\nbody\n";
    fs::write(root.path().join(rel), raw).unwrap();
    let id = brain_note::reassign_id(root.path(), rel, raw).unwrap();
    assert_eq!(id.get_version_num(), 7);
    assert_ne!(id.to_string(), "0195f2e0-0000-7000-8000-000000000000");
    assert_eq!(
        fs::read_to_string(root.path().join(rel)).unwrap(),
        format!("---\nid: {id}\ntitle: x\n---\nbody\n")
    );
}

#[test]
fn tags_read_from_block_and_inline_lists() {
    for raw in [
        "---\ntags: [a, \"b\"]\n---\n",
        "---\ntags:\n  - a\n  - 'b'\n---\n",
        "---\ntags:\n- a\n- b\n---\n",
    ] {
        assert_eq!(
            Note::parse(Path::new("n.md"), raw, Place::Kept).tags,
            vec!["a", "b"],
            "{raw:?}"
        );
    }
}

#[test]
fn a_file_ending_at_the_closing_fence_round_trips() {
    for raw in ["---\nid: x\n---", "---\r\nid: x\r\n---"] {
        let split = Split::parse(raw);
        assert!(matches!(split.fm, Ok(Some(_))));
        assert_eq!(split.render(), raw);
    }
}

/// One of each credential form brain knows, built here so no scanner reads a key in this file.
fn credentials() -> Vec<String> {
    let v = "q7".repeat(6);
    let run = |n: usize| "aB3".repeat(n).chars().take(n).collect::<String>();
    let caps = |n: usize| "A7".repeat(n).chars().take(n).collect::<String>();
    let mut all: Vec<String> = [
        "DB_PASSWORD=",
        "PGPASSWORD=",
        "GITHUB_TOKEN: ",
        "AWS_SECRET_ACCESS_KEY=",
        "dbPassword: ",
        "accessToken=",
        "**Password:** ",
        "passphrase: ",
    ]
    .iter()
    .map(|name| format!("{name}{v}"))
    .collect();
    all.push(format!("SECRET_KEY = '{v}'"));
    for name in ["password", "SecretAccessKey"] {
        all.push(format!("\"{name}\": \"{v}\""));
    }
    for (prefix, n) in [
        ("ghp_", 36),
        ("gho_", 36),
        ("ghs_", 36),
        ("ghu_", 36),
        ("ghr_", 36),
        ("github_pat_", 30),
        ("glpat-", 20),
        ("rk_live_", 24),
        ("whsec_", 24),
        ("npm_", 36),
        ("hf_", 30),
        ("AIza", 35),
    ] {
        all.push(format!("the key {prefix}{}", run(n)));
    }
    for prefix in ["AKIA", "ASIA"] {
        all.push(format!("the key {prefix}{}", caps(16)));
    }
    all.push(format!("use sk-{}", run(24)));
    all.push(format!("sk-{}", run(24)));
    all.push(format!(
        "{}\nMIIEvQ",
        armour("BEGIN", "PGP PRIVATE").replace("KEY-", "KEY BLOCK-")
    ));
    // Values that only look like a slot, a variable or a call, and pairs hidden behind one.
    let digits = "41".repeat(4);
    all.extend([
        format!("password: {digits}"),
        format!("PASSWORD=aB3<{v}"),
        format!("password: aB3(4{v}"),
        format!("PASSWORD=$aB3{v}"),
        format!("POSTGRES_PASSWORD: ${{POSTGRES_PASSWORD:-{v}}}"),
        format!("api_key=<KEY>&secret={v}"),
        format!("token=$T;password={v}"),
        format!("token=$(printenv);password={v}"),
        format!("token: [{v}]"),
    ]);
    // The ways Markdown and config write a name before its value.
    all.extend([
        format!("**Password**: {v}"),
        format!("__Password__: {v}"),
        format!("`DB_PASSWORD`: {v}"),
        format!("'password' => '{v}'"),
        format!("API key: {v}"),
        format!("**API key:** `{v}`"),
        format!("Secret key: {v}"),
        format!("Access key: {v}"),
        format!("Password:\n{v}"),
        format!("password: {v} is the one for the router"),
        format!("password = {v} # the staging box"),
        format!(":password => \"{v}\""),
        format!("password => '{v}',"),
    ]);
    // A space that is not a plain one, as French typography and some editors put it.
    for space in ['\u{a0}', '\u{202f}', '\u{3000}'] {
        all.push(format!("password:{space}{v}"));
        all.push(format!("password{space}: {v}"));
    }
    // Values close to a variable, a path, a reference or a sentence, and not one.
    let year = "20".repeat(2);
    all.extend([
        format!("password: SUMMER_{year}"),
        format!("PASSWORD=ADMIN_PASS_{year}"),
        format!("password: K7QF_9XMZ_{year}"),
        format!("password: env.{v}"),
        format!("password: Wifi::Guest{year}"),
        format!("password::{v}"),
        format!("api_key=op://{v}"),
        format!("secret: /{{{v}"),
        "Password: Hunter-Valley for the guest network".to_string(),
        // Longer than the pattern reads at once, so its start says nothing.
        format!("password=AB{}", "_AB".repeat(100)),
    ]);
    // A web address that is itself the secret, given to a name.
    let run = "q7".repeat(10);
    let id = ["0b1c2d3e", "4f5a", "6b7c", "8d9e", "0a1b2c3d4e5f"].join("-");
    all.extend([
        format!("secret: https://example.com/hooks/{run}"),
        format!("webhook_secret: http://example.com/in/{id}"),
        format!("token: https://example.com/callback?k={run}"),
        format!("API key: https://example.com/d/{run}/edit"),
        format!("secret: <https://example.com/{run}>"),
        format!("secret: [hook](https://example.com/{run})"),
        format!("'secret' => 'HTTPS://example.com/{run}',"),
    ]);
    // A webhook address of a known host needs no name before it.
    let long = "Zq8".repeat(23);
    let digits = "12".repeat(9);
    all.extend([
        format!("post it to https://hooks.slack.com/services/T0AB12CD/B0EF34GH/{run}"),
        format!("hooks.slack.com/workflows/T0AB12CD/A0EF34GH/{digits}/{run}"),
        format!("see https://discord.com/api/webhooks/{digits}/{long}"),
        format!("https://discordapp.com/api/v10/webhooks/{digits}/{long}"),
        "https://hooks.zapier.com/hooks/catch/1234567/ab12cd3/".to_string(),
        format!("https://acme.webhook.office.com/webhookb2/{id}@{id}/IncomingWebhook/{run}/{id}"),
        format!("https://outlook.office.com/webhook/{id}@{id}/IncomingWebhook/{run}/{id}"),
        format!("https://api.telegram.org/bot{digits}:{run}{run}/sendMessage"),
    ]);
    all
}

const ORDINARY: &[&str] = &[
    "[[task-completion-notification-handling-notes]]",
    "risk-assessment-and-mitigation-plan-2026",
    "the token is refreshed hourly",
    "passwords are kept in the manager",
    "max_token: 200000",
    "next_token: Option<String>,",
    "csrf_token = request.cookies.get('x')",
    "refresh_token: string;",
    "OLD_PWD=$(pwd)",
    "GITHUB_TOKEN=$GITHUB_TOKEN",
    "\"token\": \"string\"",
    "API_KEY=<your-api-key>",
    "",
    "**Token:** stored in the keychain",
    "the secret: batching the writes",
    "## Access token:\n\nRotate it monthly from the console",
    "API key: stored in the office safe",
    "**Password**: managed by the front desk",
    "Token:\nRotate it monthly",
    "secret = fall-back address wins when both are set",
    "error: 1Password: failed to fill whole buffer",
    "- Token: 1Password item \"font registry\"",
    "open it with the order number as password: decrypt in the worker",
    "`API_KEY: env.API_KEY ?? ''`",
    "KEY_TOKEN=process.env.KEY_TOKEN",
    "UPLOAD_TOKEN=op://vault-name/item-name/field`,",
    "Token::Comma => {}",
    "Token: [[the-registry-token-note]].",
    "pass `?token=<id>`) on the link",
    "the token: `KILN_ID=<id>` goes in the env file",
    "token = `b64url(JSON{a,b}).b64url(hmac(KEY, KILN))`",
    "SECRET=/{sub(/^X=/,\"\")}",
    "**Env token**: `KILN_TOKEN_VARS` is pinned",
    "fn is_blank(token: Option<&str>) -> bool",
    "let token: kiln_shed::InitToken = start();",
    "<input name=\"password\" value=<value>>",
    "token = \"refresh the page\"",
    "PASSWORD=$dbPass",
    "password: $newPassword",
    "$token = $env:GITHUB_TOKEN",
    "-H \"x-api-key: $apiKey\"",
    "password: ${config.password}",
    "token: {{apiKey}}",
    "api_key: \"{{API_KEY}}\"",
    "client_secret={client_secret}&code=x",
    "password: [redacted]",
    "token: [your-token]",
    "Password: [[Front desk router]]",
    "API key: [dashboard](https://example.com/keys)",
    "token: format!(\"Bearer {}\", jwt)",
    "token: include_str!(\"t.txt\")",
    "token = create_token(",
    "token = sign({ id })",
    "token = (await getToken())",
    "password = input(\"Enter: \")",
    "TOKEN=\"${TOKEN:-}\"",
    "API_TOKEN=${API_TOKEN:?}",
    "'password' => 'hashed',",
    "'password' => 'required|min:8',",
    "'password' => $dbPassword,",
    "Private key: ~/.ssh/id_ed25519",
    "Secret key: `.env.local`",
    "API key: https://example.com/keys",
    "API key: 1Password",
    "Access key: rotated.",
    "TOKEN=op://...>",
    "assert_eq!(lex.next(), Some(Ok(Token::Text)));",
    "use stop_token::prelude::*;",
    "hash_password::<Sha256>(\"my_password\", \"abcd\", &mut buf);",
    "- Rename `ToPrivateKey` => `EncodeKey`/`DecodeKey`",
    "secret: https://example.com",
    "token: https://docs.example.com/guides/how-to-rotate-api-keys-in-2026",
    "Secret key: https://example.com/orgs/123456789012345678/keys",
    "token: https://example.com/AuthenticationAndAuthorisation",
    "secret: https://q7q7q7q7q7q7q7q7q7q7.example.com/keys",
    "secret: ./config/q7q7q7q7q7q7q7q7q7q7",
    "Incoming webhooks post to https://hooks.slack.com/services/...",
    "set it to https://hooks.slack.com/services/YOUR/WEBHOOK/URL",
    "https://discord.com/api/webhooks/<id>/<token>",
    "https://api.telegram.org/bot<token>/sendMessage",
    "the build is at https://example.com/runs/q7q7q7q7q7q7q7q7q7q7",
];

#[test]
fn a_value_longer_than_the_match_is_a_secret() {
    let long = "aB3".repeat(200);
    for text in [format!("password={long}"), format!("\"token\": \"{long}\"")] {
        assert!(holds_secret(&text), "{}", &text[..20]);
    }
}

#[test]
fn each_listed_credential_form_is_a_secret() {
    for text in credentials() {
        assert!(holds_secret(&format!("a note\n\n{text}\n")), "{text}");
    }
}

/// A name, any number of blank lines, then its value; and nothing the one-read check holds is
/// ever let through by reading it again.
#[test]
fn a_value_after_blank_lines_is_a_secret() {
    let v = "q7".repeat(6);
    let f = "`".repeat(3);
    for text in [
        format!("password:\n\n{v}"),
        format!("**API key:**\n \n\t\n{v}\n"),
        format!("GITHUB_TOKEN=\r\n\r\n{v}"),
        format!("password:\n\n**{v}**"),
        format!("password:\n\n[{v}"),
        "password:\n\nSunshine.".into(),
        "password:\n\n1987-04-12".into(),
        format!("token:\n{f}json\n{{ \"value\": \"{v}\" }}\n{f}"),
        format!("The secret:\n{f}env\n# prod\n{v}\n{f}"),
        format!("password = {f}{v}{f}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    // The blank line is what the one-read check cannot cross.
    assert!(!holds_secret_as_written(&format!("password:\n\n{v}")));
    assert!(holds_secret_as_written(&format!("password:\n{v}")));
}

/// A code fence between a name and its value, with or without a language.
#[test]
fn a_value_in_a_code_fence_after_a_name_is_a_secret() {
    let v = "q7".repeat(6);
    let f = "`".repeat(3);
    for text in [
        format!("password:\n{f}\n{v}\n{f}"),
        format!("password:\n\n{f}\n\n{v}\n{f}"),
        format!("password:\r\n{f}\r\n{v}\r\n{f}"),
        format!("**API key:**\n{f}sh\n{v}\n{f}"),
        format!("token:\n  {f}\n  {v}\n  {f}"),
        format!("secret:\n~~~\n{v}\n~~~"),
        format!("password:\n{f}`\n{v}\n{f}`"),
        format!("password: {f}\n{v}\n{f}"),
        format!("password: {f}sh\n{v}\n{f}"),
        format!("**API key:** ~~~\n{v}\n~~~"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    for text in [
        format!("API key:\n{f}\n{f}"),
        format!("Token:\n{f}sh\nexport KILN_DIR=out\n{f}"),
        format!("password:\n{f}\n<your-password>\n{f}"),
        format!("the build token is rotated\n{f}\n{v}\n{f}"),
    ] {
        assert!(!holds_secret(&text), "{text:?}");
    }
}

/// A quoted phrase closes on its own line; a quote that does not is one value's.
#[test]
fn a_value_behind_an_unclosed_quote_is_a_secret() {
    let v = "q7".repeat(6);
    for text in [
        format!("password: \"{v}\nnoted"),
        format!("password: '{v}\nnoted"),
        format!("password: \"{v} \nnoted"),
        format!("password: \"{v}\r\nnoted"),
        format!("password: \"{v}\n\nit said \"noted\""),
        format!("token = \"{v} and no end"),
        format!("password: '{v} isn't set"),
        format!("password: \"{v} for the \"admin\" user"),
        format!("{{\"password\": \"{v}, \"user\": \"kiln\"}}"),
        format!("password:\n\"{v}\n\nnoted"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    for text in [
        "token = \"refresh the page\"",
        "password: 'ask at the desk', then wait",
        "token = \"refresh the page\"\nnoted",
    ] {
        assert!(!holds_secret(text), "{text:?}");
    }
}

/// Comment lines and YAML block marks between a name and its value are read past.
#[test]
fn a_value_after_comments_or_a_block_mark_is_a_secret() {
    let v = "q7".repeat(6);
    for text in [
        format!("password:\n# prod\n{v}"),
        format!("password: |\n  {v}"),
        format!("password: >-\n  {v}"),
        format!("password:\n- {v}"),
        format!("password:\n<!-- prod -->\n{v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// What an earlier release held and the first form of the one rule let through: a value that
/// starts like markup, a longer fence, and a header's value on a later line.
#[test]
fn a_value_that_starts_like_markup_or_follows_a_header_is_a_secret() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        "password:\n\n>abc12".to_string(),
        format!("password:\n{f}\n>abc12"),
        format!("password: {f}`\n{v}"),
        format!("password:~~~~\n{v}"),
        format!("Authorization: Basic\n>{v}"),
        format!("Authorization: {f}\nBasic {v}"),
        format!("Authorization:{f}`sh\nBasic {v}"),
        format!("Authorization:{f}\nBasic {v}"),
        format!("Authorization: Basic{f}\n{v}"),
        format!("Bearer\n{f}\n{v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A header split over three lines, a header's word inside a longer one, and a run of quotes.
#[test]
fn a_split_header_and_a_joined_word_are_still_secrets() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        format!("Authorization:\n{f}\nBasic\n{v}"),
        format!("Authorization:\nBasic\n{f}\n{v}"),
        format!("> Authorization:\n> Basic\n> {v}"),
        format!("OAuthBearer\n{f}\n{v}"),
        format!("X_Bearer\n{f}\n{v}"),
        format!("password: \"\"\"\"\"\n{v}"),
        // A value that is itself the scheme's word stays a value of the name before it.
        format!("password: {f}\n>Basic\nab"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    for text in [
        "Who holds a token:\n\n| Client | Lifetime |\n|---|---|",
        "  secret:\n    | StripeConfig\n    | null;",
        "a torchbearer\nCarries it",
    ] {
        assert!(!holds_secret(text), "{text:?}");
    }
}

/// A fence a line ends by opening is no part of what the line gives a name, so it cannot make a
/// short value after an arrow long enough to pass as a stand-in.
#[test]
fn a_fence_opened_at_the_end_of_a_line_is_read_past() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        format!("password=>Basic{f}\n{v}"),
        format!("token =>admin{f}sh\n{v}"),
        format!("> secret=>Basic~~~\n> {v}"),
        format!("- api_key => note\n\npwd=>basic{f}\n{f}\n{v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// The read with fences cut off leaves out a line that is only a fence, so cutting the fence a
/// name's line ends by opening does not hand the name the next one, and marks after a fence are
/// still a name's value.
#[test]
fn the_read_with_fences_cut_off_leaves_out_fence_lines() {
    let f = "`".repeat(3);
    for text in [
        format!("token: {f}\n{f}env"),
        format!("The field is labelled password: ~~~\n{f}text"),
    ] {
        assert!(!holds_secret(&text), "{text:?}");
    }
    for text in [
        format!("passphrase:\n{f}\n>>>>>>"),
        format!("token=\n{f}\n>>>>>>"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A backtick or a tilde after the scheme's word is no fence, so what follows stays prose.
#[test]
fn a_scheme_word_in_a_sentence_is_not_a_header() {
    for text in [
        "Authorization:\nBasic `user:password` pairs are refused.\nCertificates are required.",
        "Supported authorization:\n- Basic `user:pass`\n- Delegated access",
        "Authorization:\nBasic~\nmetadata goes here",
    ] {
        assert!(!holds_secret(text), "{text:?}");
    }
}

/// A comment between a name and its value, which only the later-line rule reads past, so each
/// input here rests on one part of it: the joined header, the scheme that opens a fence, a long run
/// of quotes, the line as it stands, and the header's word inside a longer one.
#[test]
fn each_part_of_the_later_line_rule_holds_what_the_other_reads_do_not() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        format!("Authorization:\n-- c\nBasic\n{v}"),
        format!("Authorization:\nBasic {f}\n-- c\n{v}"),
        format!("password: \"\"\"\"\"\n-- c\n{v}"),
        "password:\n-- c\n>abc12".to_string(),
        format!("OAuthBearer\n-- c\n{v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A fence written with both of its marks is still a fence, before the value or on the line that
/// names it.
#[test]
fn a_fence_of_mixed_marks_is_still_a_fence() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        format!("password: `~~~\n# prod\n{v}"),
        format!("Authorization:Basic`~~~\n>{v}"),
        format!("Authorization:\n>Basic{f}\n`~~~\n{v}"),
        format!("secret= `~~~\n> {v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A fence opened on the scheme's own line splits a header as a fence on a line of its own does.
#[test]
fn a_scheme_that_opens_a_fence_is_still_a_header() {
    let v = "q7".repeat(12);
    let f = "`".repeat(3);
    for text in [
        format!("Authorization:\nBasic {f}\n{v}"),
        format!("Authorization:\nBasic{f}\n{v}"),
        format!("Authorization:\nBasic {f}sh\n{v}"),
        format!("Authorization:\nBasic ~~~\n{v}"),
        format!("Authorization:\n> Basic {f}\n> {v}"),
        format!("Authorization: {f}\nBasic {f}\n{v}"),
        // The line as the value of the name before it is read too.
        format!("password:\n> Basic{f}sh"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A carried line is read as far as the longest value the patterns take, counted in characters
/// of any width, so a key late in a value is seen and a quoted phrase is seen to close.
#[test]
fn a_carried_line_is_read_to_the_longest_value() {
    let f = "`".repeat(3);
    let key = "aB3".repeat(6);
    for text in [
        format!(
            "token:\n{f}\nhttps://example.test/{}/{key}",
            "あ".repeat(100)
        ),
        format!("password =>\n{f}\n{}1", "é".repeat(170)),
        format!("Authorization:\n{f}\nBasic{}{key}", " ".repeat(320)),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    let phrase = format!("password:\n  \"Passwords {}long\",", "must be ".repeat(41));
    assert!(!holds_secret(&phrase), "{phrase:?}");
}

/// A name and its fence inside a list or a quotation, a comment opening the block, and a quote
/// left alone on the name's line.
#[test]
fn a_value_behind_a_marker_a_comment_or_a_lone_quote_is_a_secret() {
    let v = "q7".repeat(6);
    let f = "`".repeat(3);
    for text in [
        format!("- password:\n- {f}\n  {v}\n  {f}"),
        format!("password:\n* {f}sh\n  {v}\n  {f}"),
        format!("1. password:\n2. {f}\n   {v}\n   {f}"),
        format!("> password:\n> {f}\n> {v}\n> {f}"),
        format!(">> password:\r\n>> {f}\r\n>> {v}"),
        format!("password:\n{f}\n# prod\n{v}\n{f}"),
        format!("password:\n{f}\n// prod\n# second\n{v}\n{f}"),
        format!("password: {f}\n# prod\n{v}\n{f}"),
        format!("password: \"\n{v}\nnoted"),
        format!("password:'\n{v}"),
        format!("password = \"\"\"\n{v}\n\"\"\""),
        format!("'password' => \"\n{v}\n\""),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
    for text in [
        "- Token:\n- Rotate it monthly".to_string(),
        "> API key:\n> stored in the office safe".to_string(),
        format!("Token:\n{f}sh\n# refresh it\nexport KILN_DIR=out\n{f}"),
        "password:\n# Rotation of credentials".to_string(),
        "the password is \"\nkept elsewhere".to_string(),
        "token = \"\"".to_string(),
    ] {
        assert!(!holds_secret(&text), "{text:?}");
    }
}

/// What the fence read holds stays held, whatever the marker read takes out.
#[test]
fn a_value_that_looks_like_a_marker_or_a_comment_is_still_a_secret() {
    let v = "q7".repeat(6);
    let f = "`".repeat(3);
    for text in [
        format!("password:\n{f}\n#{v}\n{f}"),
        format!("password:\n~~~\n//{v}\n~~~"),
        format!("{f}sh\nls\n{f}\n## password:\n{f}\n{v}\n{f}"),
        format!("password:\n{f}\n>{v}\n{f}"),
        format!("> password:\n>\n> {v}"),
        format!("> password:\n>\n> {f}\n> {v}\n> {f}"),
        format!("password: \"\n#{v}\n\""),
        format!("> password:\n> {f}\n> #{v}\n> {f}"),
        format!("password:\n-   {f}\n    {v}"),
        format!("password:\n1.  {f}\n    {v}"),
        format!("password:\n-\t{f}\n{v}"),
        format!("**password:** \"\n{v}"),
    ] {
        assert!(holds_secret(&text), "{text:?}");
    }
}

/// A quote that closes a string opens no value.
#[test]
fn a_closing_quote_joins_nothing() {
    for text in [
        "case \"token:\"\ncontinue".to_string(),
        "printf \"API token: \"\nstty_restore".to_string(),
        "labelled \"password:\"\nContinue".to_string(),
    ] {
        assert!(!holds_secret(&text), "{text:?}");
    }
}

#[test]
fn ordinary_text_holds_no_secret() {
    for &text in ORDINARY {
        assert!(!holds_secret(text), "{text}");
    }
}
