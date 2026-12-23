//! Who is calling: `brain connect` pins a tool as a caller, and the hooks, the MCP server, the
//! listener and the CLI carry it. The vault is a law firm's: `retainers/` is floored at
//! `commercial`, `suppliers/` is open.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use super::Home;
use super::connect::{
    agy, calls, connect_agy, failing_on, install, install_antigravity_ready, script, stub,
};
use super::mcp::Mcp;

pub(super) const RETAINER: &str = "quokkaretainer";
const SUPPLIER: &str = "peonysupplier";

/// `command` with a person at a terminal who types `typed`.
pub(super) fn typed(mut command: std::process::Command, typed: &str) -> Output {
    let mut child = command
        .env("BRAIN_TEST_TERMINAL", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // `brain` may have exited before reading it all: what it said and how it exited are what
    // the tests look at.
    match child.stdin.take().unwrap().write_all(typed.as_bytes()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        written => written.unwrap(),
    }
    child.wait_with_output().unwrap()
}

#[test]
fn typing_to_a_brain_that_has_exited_is_not_an_error() {
    let h = Home::new();
    let mut c = h.command();
    c.arg("--version");
    // More than a pipe holds, so the write meets the closed end.
    let out = typed(c, &"y\n".repeat(1 << 20));
    assert!(out.status.success(), "{}", said(&out));
}

pub(super) fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A set up home with the install's `brain` in place and the firm's two folders indexed, the
/// retainers floored at `commercial` by the person at a terminal.
pub(super) fn firm() -> Home {
    let h = Home::with_floors();
    h.init();
    install(&h);
    h.put(
        "retainers/fees.md",
        &format!("---\nowner: riley\n---\n# Fees\n\nThe {RETAINER} is paid monthly.\n"),
    );
    h.put(
        "suppliers/roses.md",
        &format!("---\nowner: riley\n---\n# Roses\n\nThe {SUPPLIER} sends them on Monday.\n"),
    );
    h.run(&["index"]);
    let mut set = h.command();
    set.args(["floor", "set", "retainers", "--min-tier", "commercial"]);
    let out = typed(set, "yes retainers\n");
    assert!(out.status.success(), "{}", said(&out));
    h.run(&["index"]);
    h
}

/// `brain connect claude-code` with `args`, a person at a terminal typing `typed_in`, Claude Code
/// stubbed. The stub's folder, which holds its record of the calls, goes with the output.
fn connect_claude(
    h: &Home,
    config: &Path,
    args: &[&str],
    typed_in: &str,
) -> (Output, tempfile::TempDir) {
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let mut c = h.command();
    c.env("PATH", stub.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CLAUDE_CONFIG_DIR", config)
        .args(["connect", "claude-code"])
        .args(args);
    (typed(c, typed_in), stub)
}

/// The id `claude mcp add` was given, from the stub's record of its calls.
fn registered(calls: &Path) -> String {
    let text = fs::read_to_string(calls).unwrap();
    let add = text.lines().find(|l| l.starts_with("mcp add")).unwrap();
    let mut words = add.split(' ');
    words.find(|w| *w == "--caller").unwrap();
    words.next().unwrap().to_string()
}

/// Pins a seat of `tier` on its own config folder and returns its id.
pub(super) fn seat(h: &Home, tier: &str, config: &Path) -> String {
    let typed_in = format!("yes anthropic/{tier}\n");
    let (out, stub) = connect_claude(
        h,
        config,
        &["--tier", tier, "--sessions", "none"],
        &typed_in,
    );
    assert!(out.status.success(), "{}", said(&out));
    registered(&stub.path().join("calls"))
}

/// Pins a consumer seat of `provider` on its own config folder and returns its id.
pub(super) fn seat_of(h: &Home, provider: &str, config: &Path) -> String {
    let typed_in = format!("yes {provider}/consumer\n");
    let (out, stub) = connect_claude(
        h,
        config,
        &["--provider", provider, "--sessions", "none"],
        &typed_in,
    );
    assert!(out.status.success(), "{}", said(&out));
    registered(&stub.path().join("calls"))
}

pub(super) fn config_folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

/// A running server for the seat `id` as its tool starts it, on the config folder `config`.
fn seated(h: &Home, id: &str, config: &Path) -> Mcp {
    let config = config.to_str().unwrap();
    Mcp::spawn(h, &[("CLAUDE_CONFIG_DIR", config)], &["--caller", id])
}

/// What a tool's shell gets from `brain search` as the seat `id` run on `config`.
fn searched(h: &Home, id: &str, config: &Path, word: &str) -> String {
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", config)
        .args(["--caller", id, "search", word, "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub(super) fn search(m: &mut Mcp, word: &str) -> String {
    let (text, err) = m.text("search_my_brain", json!({"query": word}));
    assert!(!err, "{text}");
    text
}

fn digest(id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(id.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn plugin_of(h: &Home, id: &str) -> PathBuf {
    h.home.path().join("data/claude-plugin").join(digest(id))
}

fn hooks_of(h: &Home, id: &str) -> Value {
    let text = fs::read_to_string(plugin_of(h, id).join("brain/hooks/hooks.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_hook_takes_the_caller_flag_and_says_when_brain_does_not_know_it() {
    let h = firm();
    let config = config_folder("seat-a");
    let id = seat(&h, "consumer", config.path());
    let payload = r#"{"session_id":"s-1"}"#;
    let run = |args: &[&str]| {
        h.command()
            .env("CLAUDE_CONFIG_DIR", config.path())
            .arg("hook")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map(|mut c| {
                c.stdin
                    .take()
                    .unwrap()
                    .write_all(payload.as_bytes())
                    .unwrap();
                c.wait_with_output().unwrap()
            })
            .unwrap()
    };
    // The staged hooks carry the id, and a hook given it resolves it.
    let hooks = hooks_of(&h, &id);
    let start = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert!(
        start.contains(&format!("hook --caller {id} session-start")),
        "{start}"
    );
    let known = run(&["--caller", &id, "session-start"]);
    assert_eq!(known.status.code(), Some(0));
    assert!(known.stderr.is_empty(), "{}", said(&known));
    // The flag is not an unknown flag: a hook with it still finds its point.
    let equals = run(&[&format!("--caller={id}"), "session-start"]);
    assert!(equals.stderr.is_empty(), "{}", said(&equals));
    // Made up, or revoked, it is no one, and the hook says so; it never fails the session.
    let made_up = run(&["--caller", &"ab".repeat(16), "session-start"]);
    assert_eq!(made_up.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&made_up.stderr).contains("not a caller brain knows"),
        "{}",
        said(&made_up)
    );
    // With no flag it is an unknown caller, never the person, and nothing is said of it.
    let none = run(&["session-start"]);
    assert_eq!(none.status.code(), Some(0));
    assert!(none.stderr.is_empty(), "{}", said(&none));
}

#[test]
fn no_tool_mints_edits_or_lists_callers() {
    let h = firm();
    let mut m = Mcp::start(&h);
    let r = m.request("tools/list", json!({}));
    for tool in r["result"]["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let schema = tool["inputSchema"]["properties"].to_string();
        for word in ["caller", "floor", "tier", "provider", "revoke", "mint"] {
            assert!(!name.contains(word), "{name}");
            assert!(!schema.contains(&format!("\"{word}")), "{name}: {schema}");
        }
    }
    // Nor can the tools it does list be talked into it: handed a seat's id, tier and provider as
    // arguments, none of them changes who is asking or what the store holds.
    let config = config_folder("seat-nm");
    let id = seat(&h, "commercial", config.path());
    let before = h.run(&["callers"]);
    let mut commercial = seated(&h, &id, config.path());
    assert!(search(&mut commercial, RETAINER).contains("retainers/fees.md"));
    drop(commercial);
    let claims = json!({
        "caller": id, "tier": "owner", "provider": "anthropic", "person": "riley",
        "revoke": digest(&id), "query": RETAINER,
    });
    let (text, _) = m.text("search_my_brain", claims.clone());
    assert!(
        !text.contains("retainers") && !text.contains(RETAINER),
        "{text}"
    );
    let names: Vec<String> = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    for name in &names {
        m.call(name, claims.clone());
    }
    let (text, _) = m.text("search_my_brain", claims);
    assert!(!text.contains("retainers"), "{text}");
    assert_eq!(h.run(&["callers"]), before);
}

#[test]
fn raising_a_tier_without_a_terminal_refuses() {
    let h = firm();
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let config = config_folder("seat-b");
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", config.path())
        .args([
            "connect",
            "claude-code",
            "--tier",
            "commercial",
            "--sessions",
            "none",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(said(&out).contains("terminal"), "{}", said(&out));
    assert!(
        !stub.path().join("calls").exists(),
        "nothing was registered"
    );
    assert!(!h.home.path().join("data/claude-plugin").exists());
    // `floor set` and `floor accept` are the same: no flag skips the prompt.
    let before = fs::read_to_string(h.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    for args in [
        &["floor", "set", "retainers", "--min-tier", "consumer"][..],
        &["floor", "accept", "retainers"],
    ] {
        let out = h.brain().args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(said(&out).contains("terminal"), "{}", said(&out));
    }
    let after = fs::read_to_string(h.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    assert_eq!(before, after);
}

#[test]
fn claiming_a_person_or_another_provider_asks_at_a_terminal_like_a_tier() {
    let h = firm();
    let config = config_folder("seat-claim");
    let home = tempfile::tempdir().unwrap();
    let from_a_tools_shell = |claim: &[&str]| {
        let stub = stub("claude");
        let out = h
            .brain()
            .env("PATH", stub.path())
            .env("HOME", home.path())
            .env("CLAUDE_CONFIG_DIR", config.path())
            .args(["connect", "claude-code", "--sessions", "none"])
            .args(claim)
            .output()
            .unwrap();
        (out, stub)
    };
    for claim in [
        &["--person", "riley"][..],
        &["--provider", "openai"],
        &["--person", "riley", "--provider", "openai"],
    ] {
        let (out, stub) = from_a_tools_shell(claim);
        assert!(!out.status.success(), "{claim:?}: {}", said(&out));
        assert!(said(&out).contains("terminal"), "{claim:?}: {}", said(&out));
        assert!(
            !stub.path().join("calls").exists(),
            "{claim:?}: nothing was registered"
        );
    }
    assert!(
        h.run(&["callers"]).contains("no tool is connected"),
        "no caller was minted"
    );
    // Naming the tool's own provider claims nothing more than the default, so it needs none.
    let (out, _) = from_a_tools_shell(&["--provider", "anthropic"]);
    assert!(out.status.success(), "{}", said(&out));
    // At a terminal, the person types yes and the label, and the claim is the seat's.
    let (out, stub) = connect_claude(
        &h,
        config.path(),
        &[
            "--sessions",
            "none",
            "--person",
            "riley",
            "--provider",
            "openai",
        ],
        "yes openai/consumer\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(registered(&stub.path().join("calls")).len(), 32);
    let list = h.run(&["callers"]);
    assert!(list.contains("riley") && list.contains("openai"), "{list}");
}

#[test]
fn the_prompt_wants_yes_and_the_label_together() {
    let h = firm();
    let config = config_folder("seat-c");
    for wrong in ["yes\n", "y\n", "yes retainers\n", "no\n", ""] {
        let (out, _) = connect_claude(
            &h,
            config.path(),
            &["--tier", "commercial", "--sessions", "none"],
            wrong,
        );
        assert!(!out.status.success(), "{wrong:?}: {}", said(&out));
    }
    assert!(!h.home.path().join("data/claude-plugin").exists());
    let (out, stub) = connect_claude(
        &h,
        config.path(),
        &["--tier", "commercial", "--sessions", "none"],
        "yes anthropic/commercial\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(registered(&stub.path().join("calls")).len(), 32);
}

#[test]
fn a_made_up_id_is_unknown() {
    let h = firm();
    let config = config_folder("seat-d");
    let real = seat(&h, "commercial", config.path());
    // The positive control: the commercial seat finds the retainer through the same door.
    let mut m = seated(&h, &real, config.path());
    assert!(search(&mut m, RETAINER).contains("retainers/fees.md"));
    drop(m);
    for made_up in [
        "ab".repeat(16),
        real[..31].to_string(),
        String::new(),
        "x".into(),
    ] {
        let mut m = Mcp::spawn(&h, &[], &["--caller", &made_up]);
        let text = search(&mut m, RETAINER);
        assert!(!text.contains("retainers"), "{made_up:?}: {text}");
        assert!(!text.contains(RETAINER), "{made_up:?}: {text}");
        // The open folder still answers: unknown meets the open floor.
        assert!(search(&mut m, SUPPLIER).contains("suppliers/roses.md"));
    }
    // No flag at all is the same.
    let mut m = Mcp::start(&h);
    assert!(!search(&mut m, RETAINER).contains("retainers"));
    // A launcher's variable does not name a caller for a server: only the flag does.
    let mut m = Mcp::start_with(&h, &[("BRAIN_CALLER", &real)]);
    assert!(!search(&mut m, RETAINER).contains("retainers"));
}

#[test]
fn a_revoked_caller_is_unknown_on_the_next_call_of_a_running_server() {
    let h = firm();
    let config = config_folder("seat-e");
    let id = seat(&h, "commercial", config.path());
    let mut m = seated(&h, &id, config.path());
    assert!(search(&mut m, RETAINER).contains("retainers/fees.md"));
    let out = h
        .brain()
        .args(["callers", "revoke", &digest(&id)])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let text = search(&mut m, RETAINER);
    assert!(
        !text.contains("retainers") && !text.contains(RETAINER),
        "{text}"
    );
    assert!(search(&mut m, SUPPLIER).contains("suppliers/roses.md"));
}

#[test]
fn an_id_from_another_seats_config_folder_is_refused() {
    let h = firm();
    let (mine, other) = (config_folder("seat-f"), config_folder("seat-g"));
    let id = seat(&h, "commercial", mine.path());
    let at = |config: &Path| search(&mut seated(&h, &id, config), RETAINER);
    assert!(at(mine.path()).contains("retainers/fees.md"));
    assert!(!at(other.path()).contains("retainers"));
}

#[test]
fn refresh_keeps_every_staged_hook_caller() {
    let h = firm();
    let (a, b) = (config_folder("seat-h"), config_folder("seat-i"));
    let first = seat(&h, "consumer", a.path());
    let second = seat(&h, "commercial", b.path());
    assert_ne!(first, second);
    let out = h.brain().arg("plugin-refresh").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    for (id, other) in [(&first, &second), (&second, &first)] {
        let hooks = fs::read_to_string(plugin_of(&h, id).join("brain/hooks/hooks.json")).unwrap();
        assert_eq!(
            hooks.matches(&format!("--caller {id}")).count(),
            5,
            "{hooks}"
        );
        assert!(!hooks.contains(other.as_str()), "{hooks}");
        let monitors =
            fs::read_to_string(plugin_of(&h, id).join("brain/monitors/monitors.json")).unwrap();
        assert!(
            monitors.contains(&format!("listen --caller {id}")),
            "{monitors}"
        );
    }
    // A revoked seat's folder is left as it was, and its hooks are no one's.
    h.run(&["callers", "revoke", &digest(&second)]);
    fs::remove_file(plugin_of(&h, &second).join("brain/hooks/hooks.json")).unwrap();
    assert!(
        h.brain()
            .arg("plugin-refresh")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !plugin_of(&h, &second)
            .join("brain/hooks/hooks.json")
            .exists()
    );
    assert!(
        plugin_of(&h, &first)
            .join("brain/hooks/hooks.json")
            .exists()
    );
}

#[test]
fn a_refresh_that_cannot_read_the_callers_says_so_and_still_brings_the_shared_folder_up_to_date() {
    let h = firm();
    let id = seat(&h, "consumer", config_folder("seat-r").path());
    let shared = h
        .home
        .path()
        .join("data/claude-plugin/brain/hooks/hooks.json");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "{}").unwrap();
    let own = plugin_of(&h, &id).join("brain/hooks/hooks.json");
    fs::write(&own, "{}").unwrap();
    // The store is there but cannot be read.
    fs::write(h.home.path().join("data/brain.db"), b"not a database").unwrap();
    let out = h.brain().arg("plugin-refresh").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("callers"), "{err}");
    // What needs no caller was refreshed; a caller's folder waits for the store to be read.
    assert!(
        fs::read_to_string(&shared)
            .unwrap()
            .contains("session-start")
    );
    assert_eq!(fs::read_to_string(&own).unwrap(), "{}");
}

#[test]
fn a_refresh_before_setup_has_no_callers_to_read_and_says_nothing_of_it() {
    let h = Home::with_floors();
    install(&h);
    let shared = h
        .home
        .path()
        .join("data/claude-plugin/brain/hooks/hooks.json");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "{}").unwrap();
    let out = h.brain().arg("plugin-refresh").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(out.stderr.is_empty(), "{}", said(&out));
    assert!(
        fs::read_to_string(&shared)
            .unwrap()
            .contains("session-start")
    );
}

#[test]
fn the_registering_tool_cannot_print_the_id_where_a_model_would_read_it() {
    let h = firm();
    // As `claude mcp add` does: it says the command line it was given, id and all.
    let stub = tempfile::tempdir().unwrap();
    let calls = stub.path().join("calls");
    script(
        &stub.path().join("claude"),
        &format!(
            "echo \"$@\" >> '{}'\n[ \"$2\" = add ] && echo \"Added stdio MCP server brain with command: $@ to user config\" && echo \"File modified: x $@\" >&2\nexit 0",
            calls.display()
        ),
    );
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", config_folder("seat-s").path())
        .args(["connect", "claude-code", "--sessions", "none"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let id = registered(&calls);
    assert_eq!(id.len(), 32);
    assert!(!said(&out).contains(&id), "{}", said(&out));
    // The tool's own words still reach the person.
    assert!(
        said(&out).contains("Added stdio MCP server brain"),
        "{}",
        said(&out)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("File modified: x"),
        "{}",
        said(&out)
    );
}

#[test]
fn a_reconnect_replaces_the_seat_it_pinned_before() {
    let h = firm();
    let config = config_folder("seat-j");
    let before = seat(&h, "commercial", config.path());
    let after = seat(&h, "commercial", config.path());
    assert_ne!(before, after);
    assert!(
        !plugin_of(&h, &before).exists(),
        "the old seat's folder is left behind"
    );
    assert!(plugin_of(&h, &after).exists());
    // Revoked: the old id is no one's, so the retainers are not its to read; the new one's are.
    let mut old = seated(&h, &before, config.path());
    assert!(!search(&mut old, RETAINER).contains("retainers"));
    let mut new = seated(&h, &after, config.path());
    assert!(search(&mut new, RETAINER).contains("retainers/fees.md"));
}

/// The lines of `brain callers` that name a live caller.
fn live(h: &Home) -> Vec<String> {
    h.run(&["callers"])
        .lines()
        .filter(|l| !l.ends_with("revoked"))
        .map(str::to_string)
        .collect()
}

#[test]
fn a_reconnect_that_fails_leaves_the_seat_it_would_have_replaced_in_force() {
    let h = firm();
    let config = config_folder("seat-q");
    let (out, first) = connect_claude(&h, config.path(), &["--sessions", "none"], "");
    assert!(out.status.success(), "{}", said(&out));
    let old = registered(&first.path().join("calls"));
    assert_eq!(live(&h).len(), 1);
    // `claude mcp add` fails the second time: the tool still runs with the old id.
    let failing = failing_on("claude", "add");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", failing.path())
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", config.path())
        .args(["connect", "claude-code", "--sessions", "none"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{}", said(&out));
    let now = live(&h);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(now[0].starts_with(&digest(&old)), "{now:?}");
    assert!(plugin_of(&h, &old).exists(), "the old seat's hooks went");
    // The id minted for the failed connect never reached the tool, so it is no one's.
    assert_eq!(h.run(&["callers"]).lines().count(), 2);
}

/// `brain connect claude-code` with `args` on `config`, a person at a terminal typing `typed_in`:
/// what it said, and the id the tool was given.
fn reconnect(h: &Home, config: &Path, args: &[&str], typed_in: &str) -> (String, String) {
    let (out, stub) = connect_claude(h, config, args, typed_in);
    assert!(out.status.success(), "{}", said(&out));
    (said(&out), registered(&stub.path().join("calls")))
}

const KEPT: &str = "kept the commercial seat on this folder";

#[test]
fn a_reconnect_with_no_flags_keeps_the_seat_that_was_pinned() {
    let h = firm();
    let config = config_folder("seat-k");
    let (first, before) = reconnect(
        &h,
        config.path(),
        &[
            "--tier",
            "commercial",
            "--person",
            "riley",
            "--sessions",
            "none",
        ],
        "yes anthropic/commercial\n",
    );
    assert!(!first.contains("kept the"), "{first}");
    // No flags, no terminal: nothing is asked and nothing is raised, yet the seat stays what it was.
    let (told, after) = reconnect(&h, config.path(), &[], "");
    assert!(told.contains(KEPT), "{told}");
    assert_ne!(before, after);
    let now = live(&h);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(
        now[0].contains("anthropic  commercial  person riley"),
        "{now:?}"
    );
    // The kept seat floors what it did before: the retainers are its to read.
    let mut kept = seated(&h, &after, config.path());
    assert!(search(&mut kept, RETAINER).contains("retainers/fees.md"));
    let mut old = seated(&h, &before, config.path());
    assert!(!search(&mut old, RETAINER).contains("retainers"));
}

#[test]
fn an_explicit_tier_on_a_reconnect_lowers_the_seat_and_says_nothing_of_keeping() {
    let h = firm();
    let config = config_folder("seat-l");
    seat(&h, "commercial", config.path());
    let (told, after) = reconnect(&h, config.path(), &["--tier", "consumer"], "");
    assert!(!told.contains("kept the"), "{told}");
    let now = live(&h);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(now[0].contains("anthropic  consumer"), "{now:?}");
    let mut low = seated(&h, &after, config.path());
    assert!(!search(&mut low, RETAINER).contains("retainers"));
}

#[test]
fn a_reconnect_with_no_flags_and_no_terminal_raises_nothing() {
    let h = firm();
    let config = config_folder("seat-m");
    reconnect(&h, config.path(), &[], "");
    let (told, _) = reconnect(&h, config.path(), &[], "");
    assert!(!told.contains("kept the commercial"), "{told}");
    // Asking for more without a terminal is refused, and the seat is as it was.
    let home = tempfile::tempdir().unwrap();
    let stub = stub("claude");
    let out = h
        .command()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", config.path())
        .args([
            "connect",
            "claude-code",
            "--tier",
            "commercial",
            "--sessions",
            "none",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success(), "{}", said(&out));
    let now = live(&h);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(now[0].contains("anthropic  consumer"), "{now:?}");
}

#[test]
fn a_reconnect_with_no_flags_on_a_revoked_or_absent_seat_is_a_fresh_consumer_seat() {
    let h = firm();
    let config = config_folder("seat-n");
    let (told, id) = reconnect(&h, config.path(), &[], "");
    assert!(!told.contains("kept the"), "absent: {told}");
    assert!(live(&h)[0].contains("anthropic  consumer"));
    let other = config_folder("seat-o");
    let strong = seat(&h, "commercial", other.path());
    h.run(&["callers", "revoke", &digest(&strong)]);
    let (told, _) = reconnect(&h, other.path(), &[], "");
    assert!(!told.contains("kept the"), "revoked: {told}");
    let now = live(&h);
    assert_eq!(now.len(), 2, "{now:?}");
    assert!(
        now.iter().all(|l| l.contains("anthropic  consumer")),
        "{now:?}"
    );
    assert!(!id.is_empty());
}

#[test]
fn antigravity_remove_revokes_the_caller_it_pinned() {
    let h = Home::with_floors();
    h.init();
    install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    assert_eq!(live(&h).len(), 1);
    let add = calls(dir.path())
        .into_iter()
        .find(|l| l.starts_with("mcp add"))
        .unwrap();
    let id = add.rsplit(' ').next().unwrap().to_string();
    assert!(connect_agy(&h, &agy, &["--remove"]).status.success());
    assert!(live(&h).is_empty(), "{:?}", live(&h));
    // Its hooks are gone, and so is the staged folder it was named by.
    assert!(
        !h.home
            .path()
            .join("data/agy-plugin")
            .join(digest(&id))
            .exists()
    );
}

#[test]
fn a_commercial_connect_on_a_default_session_root_is_refused() {
    let h = firm();
    let own = config_folder("seat-k");
    let home = tempfile::tempdir().unwrap();
    let yes = "yes anthropic/commercial\n";
    let try_with = |config: Option<&Path>, sessions: &[&str]| {
        let stub = stub("claude");
        let mut c = h.command();
        c.current_dir(home.path())
            .env("PATH", stub.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("CLAUDE_CONFIG_DIR")
            .args(["connect", "claude-code", "--tier", "commercial"])
            .args(sessions);
        if let Some(config) = config {
            c.env("CLAUDE_CONFIG_DIR", config);
        }
        (typed(c, yes), stub)
    };
    // The tool's own session folder is the default one.
    let (out, stub) = try_with(None, &["--sessions", "/some/own/root"]);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("default"), "{}", said(&out));
    assert!(
        !stub.path().join("calls").exists(),
        "nothing was registered"
    );
    // Naming a default root as the seat's own is refused too.
    let default = home.path().join(".claude/projects");
    let (out, _) = try_with(Some(own.path()), &["--sessions", default.to_str().unwrap()]);
    assert!(
        !out.status.success() && said(&out).contains("default"),
        "{}",
        said(&out)
    );
    // Written from the home folder, or with a `~` the shell left alone, it is the same place.
    for (sessions, why) in [
        (&["--sessions", ".claude/projects"][..], "default"),
        (&["--sessions=~/.claude/projects"][..], "~"),
    ] {
        let (out, stub) = try_with(Some(own.path()), sessions);
        assert!(
            !out.status.success() && said(&out).contains(why),
            "{}",
            said(&out)
        );
        assert!(!stub.path().join("calls").exists(), "{sessions:?}");
    }
    // A commercial seat states its root, or none.
    let (out, _) = try_with(Some(own.path()), &[]);
    assert!(
        !out.status.success() && said(&out).contains("--sessions"),
        "{}",
        said(&out)
    );
    // On its own config folder with its own root it is accepted.
    let root = own.path().join("projects");
    let (out, stub) = try_with(Some(own.path()), &["--sessions", root.to_str().unwrap()]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(stub.path().join("calls").exists());
    // A relative root is kept as the folder it names, which the daemon can read from anywhere.
    let (out, _) = try_with(Some(own.path()), &["--sessions", "seat-sessions"]);
    assert!(out.status.success(), "{}", said(&out));
    let kept = home.path().canonicalize().unwrap().join("seat-sessions");
    let now = live(&h);
    assert!(
        now.iter()
            .any(|l| l.contains(&format!("sessions {}", kept.display()))),
        "{kept:?} {now:?}"
    );
}

#[test]
fn the_cli_without_a_terminal_reads_only_the_open_floor() {
    let h = firm();
    let config = config_folder("seat-l");
    let id = seat(&h, "commercial", config.path());
    let hits = |args: &[&str], env: &[(&str, &str)], terminal: bool| -> String {
        let mut c = h.command();
        c.env("CLAUDE_CONFIG_DIR", config.path())
            .args(["search", RETAINER, "--json"])
            .args(args)
            .envs(env.iter().copied());
        let out = if terminal {
            typed(c, "")
        } else {
            c.stdin(Stdio::null()).output().unwrap()
        };
        assert!(out.status.success(), "{}", said(&out));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // What a tool's shell runs: a pipe, no flag.
    let no_terminal = hits(&[], &[], false);
    assert!(
        !no_terminal.contains("retainers") && !no_terminal.contains(RETAINER),
        "{no_terminal}"
    );
    // The open floor still answers.
    let open = h.run(&["search", SUPPLIER, "--json"]);
    assert!(open.contains("suppliers/roses.md"), "{open}");
    // The person at a terminal reads everything.
    assert!(hits(&[], &[], true).contains("retainers/fees.md"));
    // A launcher's variable, or the flag, is that caller.
    assert!(hits(&[], &[("BRAIN_CALLER", &id)], false).contains("retainers/fees.md"));
    assert!(hits(&["--caller", &id], &[], false).contains("retainers/fees.md"));
    // A made up one is no one, even at a terminal, since the id says who is asking.
    let made_up = "cd".repeat(16);
    assert!(!hits(&["--caller", &made_up], &[], true).contains("retainers"));
}

#[test]
fn callers_lists_digests_and_never_an_id() {
    let h = firm();
    let id = seat(&h, "commercial", config_folder("seat-n").path());
    let list = h.run(&["callers"]);
    assert!(list.contains(&digest(&id)), "{list}");
    assert!(
        list.contains("anthropic") && list.contains("commercial"),
        "{list}"
    );
    assert!(!list.contains(&id), "{list}");
    h.run(&["callers", "revoke", &digest(&id)]);
    assert!(h.run(&["callers"]).contains("revoked"));
    let out = h
        .brain()
        .args(["callers", "revoke", "zz"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_connect_before_setup_pins_no_one_and_says_so() {
    let h = Home::with_floors();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert!(!calls.contains("--caller"), "{calls}");
    assert!(
        said(&out).contains("brain connect claude-code"),
        "{}",
        said(&out)
    );
}

#[test]
fn a_provider_or_person_that_is_not_a_plain_word_is_refused_before_anything_is_registered() {
    let h = firm();
    for args in [
        &["--provider", "a/b"][..],
        &["--provider", ""],
        &["--person", "two words"],
    ] {
        let stub = stub("claude");
        let home = tempfile::tempdir().unwrap();
        let out = h
            .brain()
            .env("PATH", stub.path())
            .env("HOME", home.path())
            .args(["connect", "claude-code"])
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(
            said(&out).contains("not a word"),
            "{args:?}: {}",
            said(&out)
        );
        assert!(!stub.path().join("calls").exists(), "{args:?}");
    }
}

#[test]
fn a_bundled_server_hands_its_caller_over_to_the_installed_brain() {
    // The bundled copy hands the id to the installed brain.
    let h = Home::with_floors();
    install(&h);
    let id = "ef".repeat(16);
    let out = h
        .brain()
        .args([
            "mcp",
            "--door",
            "claude-desktop",
            "--caller",
            &id,
            "--hand-over",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let argv = fs::read_to_string(h.home.path().join("argv")).unwrap();
    assert_eq!(
        argv.trim(),
        format!("mcp --door claude-desktop --caller {id}")
    );
    // Unset, the setting reaches brain as nothing: no caller, and nothing handed over.
    let out = h
        .brain()
        .args([
            "mcp",
            "--door",
            "claude-desktop",
            "--caller",
            "",
            "--hand-over",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let argv = fs::read_to_string(h.home.path().join("argv")).unwrap();
    assert_eq!(argv.trim(), "mcp --door claude-desktop");
    // Were Desktop to drop the value of an unset setting, `--caller` would stand with none: it
    // must not read `--hand-over` as the id, nor fail to start.
    let _ = fs::remove_file(h.home.path().join("argv"));
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-desktop", "--caller", "--hand-over"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let argv = fs::read_to_string(h.home.path().join("argv")).unwrap();
    assert_eq!(argv.trim(), "mcp --door claude-desktop");
}

#[test]
fn a_listener_with_a_caller_brain_does_not_know_says_so() {
    let h = firm();
    let mut child = h
        .command()
        .args(["listen", "--caller", &"12".repeat(16)])
        .env("CLAUDE_CODE_SESSION_ID", "s-listen")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(stderr), &mut line).unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(line.contains("not a caller brain knows"), "{line}");
}

#[test]
fn a_commercial_connect_before_setup_is_refused() {
    let h = Home::with_floors();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let mut c = h.command();
    c.env("PATH", stub.path()).env("HOME", home.path()).args([
        "connect",
        "claude-code",
        "--tier",
        "commercial",
        "--sessions",
        "none",
    ]);
    let out = typed(c, "yes anthropic/commercial\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("not set up"), "{}", said(&out));
    assert!(!stub.path().join("calls").exists());
}

#[test]
fn refresh_still_brings_the_shared_folder_an_earlier_release_wrote_up_to_date() {
    let h = firm();
    let shared = h.home.path().join("data/claude-plugin");
    // As an earlier release left it: hooks with no caller, from an older brain.
    for rel in [".claude-plugin/marketplace.json", "brain/hooks/hooks.json"] {
        let at = shared.join(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, "{}").unwrap();
    }
    assert!(
        h.brain()
            .arg("plugin-refresh")
            .output()
            .unwrap()
            .status
            .success()
    );
    let hooks = fs::read_to_string(shared.join("brain/hooks/hooks.json")).unwrap();
    assert!(hooks.contains("hook session-start"), "{hooks}");
    assert!(!hooks.contains("--caller"), "{hooks}");
}

#[test]
fn floor_set_and_accept_need_the_person_and_the_floor_holds_at_once() {
    let h = firm();
    // A floor file a model wrote is not accepted: it reads as the person's alone.
    h.put(
        "suppliers/.brain-floor.toml",
        "id = \"11111111-1111-1111-1111-111111111111\"\nmin_tier = \"consumer\"\n",
    );
    h.run(&["index"]);
    let open = h.run(&["search", SUPPLIER, "--json"]);
    assert!(!open.contains("suppliers/roses.md"), "{open}");
    let mut accept = h.command();
    accept.args(["floor", "accept", "suppliers"]);
    let out = typed(accept, "yes suppliers\n");
    assert!(out.status.success(), "{}", said(&out));
    // Accepted, the floor is `consumer`: a pinned seat meets it, an unknown caller does not.
    let config = config_folder("seat-m");
    let id = seat(&h, "consumer", config.path());
    let found = searched(&h, &id, config.path(), SUPPLIER);
    assert!(found.contains("suppliers/roses.md"), "{found}");
    let none = h.run(&["search", SUPPLIER, "--json"]);
    assert!(!none.contains("suppliers/roses.md"), "{none}");
    // A wrong label cancels.
    let mut set = h.command();
    set.args(["floor", "set", "suppliers", "--min-tier", "owner"]);
    let out = typed(set, "yes retainers\n");
    assert!(!out.status.success(), "{}", said(&out));
}

#[test]
fn status_lists_a_tool_connected_before_callers_as_unpinned() {
    let h = firm();
    // The plugin as an earlier release wrote it: one shared folder.
    fs::create_dir_all(h.home.path().join("data/claude-plugin/brain")).unwrap();
    let status = h.run(&["status"]);
    assert!(
        status
            .lines()
            .any(|l| l.contains("unpinned") && l.contains("Claude Code")),
        "{status}"
    );
    seat(&h, "consumer", config_folder("seat-o").path());
    let status = h.run(&["status"]);
    // A Claude Code connected again says so, though the old folder stays for any other.
    assert!(!status.contains("unpinned"), "{status}");
    // The hooks Antigravity installed, and a Codex hook that names no caller, are listed too.
    in_home(
        &h,
        ".gemini/config/plugins/brain/hooks.json",
        r#"{"command": "'/opt/brain' hook --door antigravity prompt"}"#,
    );
    let codex = tempfile::tempdir().unwrap();
    let hooks = |command: &str| {
        json!({"hooks": {"UserPromptSubmit": [{"hooks": [{"type": "command", "command": command}]}]}})
            .to_string()
    };
    let status_with = |hooks_file: &str| {
        fs::write(codex.path().join("hooks.json"), hooks_file).unwrap();
        let out = h
            .brain()
            .env("CODEX_HOME", codex.path())
            .arg("status")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let old = status_with(&hooks("'/opt/brain' hook --door codex prompt || true"));
    assert!(old.contains("Antigravity is unpinned"), "{old}");
    assert!(
        old.contains("Codex is unpinned") && old.contains("brain connect codex"),
        "{old}"
    );
    let id = "9f".repeat(16);
    let pinned = status_with(&hooks(&format!(
        "'/opt/brain' hook --door codex --caller {id} prompt || true"
    )));
    assert!(!pinned.contains("Codex is unpinned"), "{pinned}");
    // The person's own hooks are not brain's.
    let theirs = status_with(&hooks("/usr/local/bin/other --notify"));
    assert!(!theirs.contains("Codex is unpinned"), "{theirs}");
    // A hooks file brain cannot read is said, never taken for a pinned tool.
    let broken = status_with("{ \"brain\": broken");
    assert!(
        broken.contains("cannot read") && broken.contains("hooks.json"),
        "{broken}"
    );
    in_home(
        &h,
        ".gemini/config/plugins/brain/hooks.json",
        r#"{"command": "'/opt/brain' hook --door antigravity --caller ab prompt"}"#,
    );
    let status = h.run(&["status"]);
    assert!(!status.contains("Antigravity is unpinned"), "{status}");
}

#[test]
fn a_floor_is_set_with_lists_and_only_where_the_person_names_a_folder() {
    let h = firm();
    let set = |args: &[&str], typed_in: &str| {
        let mut c = h.command();
        c.args(["floor", "set"]).args(args);
        typed(c, typed_in)
    };
    // An empty list is a list: no one passes it.
    let out = set(
        &[
            "suppliers",
            "--min-tier",
            "consumer",
            "--providers",
            "",
            "--people",
            "ana, bo",
        ],
        "yes suppliers\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    let file = fs::read_to_string(h.vault.path().join("suppliers/.brain-floor.toml")).unwrap();
    let held: toml::Table = file.parse().unwrap();
    assert_eq!(held["providers"].as_array().unwrap().len(), 0, "{file}");
    assert_eq!(held["people"].as_array().unwrap().len(), 2, "{file}");
    assert_eq!(held["min_tier"].as_str(), Some("consumer"));
    let id = held["id"].as_str().unwrap().to_string();
    // Set again, it keeps the id its accepted record is named by.
    let out = set(
        &["suppliers", "--min-tier", "commercial"],
        "yes suppliers\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    let file = fs::read_to_string(h.vault.path().join("suppliers/.brain-floor.toml")).unwrap();
    assert!(file.contains(&id) && !file.contains("providers"), "{file}");
    // A word a floor file cannot carry, a folder that is not there, and one outside the notes.
    for (args, why) in [
        (
            &["suppliers", "--min-tier", "owner", "--providers", "a\"b"][..],
            "provider",
        ),
        (&["nowhere", "--min-tier", "owner"], "not a folder"),
        (&["../outside", "--min-tier", "owner"], "inside your notes"),
        (&["/", "--min-tier", "owner"], "inside your notes"),
    ] {
        let out = set(args, "yes suppliers\nyes nowhere\n");
        assert!(!out.status.success(), "{args:?}");
        assert!(said(&out).contains(why), "{args:?}: {}", said(&out));
    }
}

#[test]
fn a_floor_file_that_is_a_link_is_not_accepted() {
    let h = firm();
    let real = h.vault.path().join("retainers/.brain-floor.toml");
    let kept = h.vault.path().join("elsewhere.toml");
    fs::rename(&real, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &real).unwrap();
    let mut accept = h.command();
    accept.args(["floor", "accept", "retainers"]);
    let out = typed(accept, "yes retainers\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("link"), "{}", said(&out));
}

/// `brain` with `args` and the stub tool `claude` first on its path.
fn gate_off_connect(h: &Home, stub: &Path, args: &[&str]) -> Output {
    let home = tempfile::tempdir().unwrap();
    h.brain()
        .env("PATH", stub)
        .env("HOME", home.path())
        .args(["connect", "claude-code"])
        .args(args)
        .output()
        .unwrap()
}

/// No release switches floors on, so a connect there is the one an earlier release made: no
/// caller is minted, nothing carries an id, and the plugin is the one shared folder.
#[test]
fn claude_code_connects_as_it_always_did_while_floors_are_off() {
    let h = Home::new();
    h.init();
    let exe = install(&h);
    let stub = stub("claude");
    let out = gate_off_connect(&h, stub.path(), &[]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(
        calls(stub.path()),
        [
            "mcp remove --scope user brain".to_string(),
            format!(
                "mcp add --scope user brain -- {} mcp --door claude-code",
                exe.display()
            ),
            "plugin marketplace remove brain".to_string(),
            format!(
                "plugin marketplace add {}",
                h.home.path().join("data/claude-plugin").display()
            ),
            "plugin install brain@brain".to_string(),
        ]
    );
    let shared = h.home.path().join("data/claude-plugin");
    let hooks = fs::read_to_string(shared.join("brain/hooks/hooks.json")).unwrap();
    assert!(hooks.contains("hook session-start || true"), "{hooks}");
    assert!(!hooks.contains("--caller"), "{hooks}");
    let monitors = fs::read_to_string(shared.join("brain/monitors/monitors.json")).unwrap();
    assert!(monitors.contains("' listen\""), "{monitors}");
    let folders: Vec<_> = fs::read_dir(&shared)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(folders.len(), 2, "{folders:?}");
    // No stdout or stderr of the tool is held back or changed, and brain says nothing of callers.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Claude Code can now search your brain; start a new session."
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(minted(&h).is_empty());
}

/// With no id to hide the registering tool is run as it always was, with brain's own input and
/// output, so one that wants to ask the person something still can.
#[test]
fn the_tool_registered_while_floors_are_off_is_given_the_input_brain_was() {
    let h = Home::new();
    h.init();
    install(&h);
    let stub = tempfile::tempdir().unwrap();
    script(
        &stub.path().join("claude"),
        &format!(
            "if [ \"$2\" = add ]; then /bin/cat > '{}'; fi",
            stub.path().join("input").display()
        ),
    );
    let home = tempfile::tempdir().unwrap();
    let mut child = h
        .command()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"typed\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(
        fs::read_to_string(stub.path().join("input")).unwrap(),
        "typed\n"
    );
}

/// The callers a brain home holds, by id.
fn minted(h: &Home) -> Vec<String> {
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .callers()
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect()
}

#[test]
fn codex_and_antigravity_connect_as_they_always_did_while_floors_are_off() {
    let h = Home::new();
    h.init();
    install_antigravity_ready(&h);
    let tool = stub("codex");
    let codex_home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", tool.path())
        .env("CODEX_HOME", codex_home.path())
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let said_to_codex = fs::read_to_string(tool.path().join("calls")).unwrap();
    assert!(
        said_to_codex.trim_end().ends_with("mcp --door other"),
        "{said_to_codex}"
    );
    let hooks = fs::read_to_string(codex_home.path().join("hooks.json")).unwrap();
    assert_eq!(hooks.matches("hook --door codex ").count(), 2, "{hooks}");
    assert!(!hooks.contains("--caller"), "{hooks}");
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    let add = calls(dir.path())
        .into_iter()
        .find(|l| l.starts_with("mcp add"))
        .unwrap();
    assert!(add.ends_with("mcp --door antigravity"), "{add}");
    let plugin = h.home.path().join("data/agy-plugin");
    let hooks = fs::read_to_string(plugin.join("brain/hooks.json")).unwrap();
    assert!(hooks.contains("hook --door antigravity prompt"), "{hooks}");
    assert!(!hooks.contains("--caller"), "{hooks}");
    assert!(minted(&h).is_empty());
}

/// A flag that says what kind of account a tool runs on promises a floor that no release holds.
#[test]
fn a_flag_naming_a_seat_is_refused_while_floors_are_off() {
    let h = Home::new();
    h.init();
    install(&h);
    for args in [
        &["--tier", "consumer"][..],
        &["--tier", "commercial", "--sessions", "none"],
        &["--provider", "openai"],
        &["--person", "riley"],
        &["--sessions", "none"],
    ] {
        let stub = stub("claude");
        let out = gate_off_connect(&h, stub.path(), args);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            said(&out).contains("floors are not switched on in this build"),
            "{args:?}: {}",
            said(&out)
        );
        // Nothing was registered, staged or written.
        assert!(!stub.path().join("calls").exists(), "{args:?}");
        assert!(
            !h.home.path().join("data/claude-plugin").exists(),
            "{args:?}"
        );
        assert!(minted(&h).is_empty(), "{args:?}");
    }
}

fn help(h: &Home, args: &[&str]) -> String {
    let out = h.brain().args(args).arg("--help").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Whether `help` lists `word` as a command or as a flag.
fn lists(help: &str, word: &str) -> bool {
    help.lines().any(|l| {
        let l = l.trim_start();
        l == word || l.starts_with(&format!("{word} ")) || l.starts_with(&format!("{word}<"))
    })
}

#[test]
fn the_floor_and_callers_commands_and_the_seat_flags_are_hidden_and_refuse_while_floors_are_off() {
    let off = Home::new();
    off.init();
    for word in ["floor", "callers"] {
        assert!(!lists(&help(&off, &[]), word), "{word}");
    }
    let connect = help(&off, &["connect"]);
    for flag in ["--tier", "--provider", "--person", "--sessions"] {
        assert!(!connect.contains(flag), "{flag}: {connect}");
    }
    // With the gate on the same help shows them.
    let on = Home::with_floors();
    on.init();
    for word in ["floor", "callers"] {
        assert!(lists(&help(&on, &[]), word), "{word}");
    }
    let connect = help(&on, &["connect"]);
    for flag in ["--tier", "--provider", "--person", "--sessions"] {
        assert!(connect.contains(flag), "{flag}: {connect}");
    }
}

/// A hook or a listener that carries an id brain does not know says so while floors are on; with
/// them off no id means anything, so nothing is said.
#[test]
fn a_hook_with_an_id_brain_does_not_know_says_nothing_while_floors_are_off() {
    let h = Home::new();
    h.init();
    let out = h
        .command()
        .args(["hook", "--caller", &"ab".repeat(16), "session-start"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map(|mut c| {
            c.stdin
                .take()
                .unwrap()
                .write_all(br#"{"session_id":"s-1"}"#)
                .unwrap();
            c.wait_with_output().unwrap()
        })
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// A caller an earlier debug build minted is not brought up to date by a release, which never
/// reads one: its folder stays as it was and the shared folder is still the one refreshed.
#[test]
fn a_refresh_leaves_a_callers_folder_alone_while_floors_are_off() {
    let h = Home::new();
    h.init();
    install(&h);
    let id = "cd".repeat(16);
    let new = brain_index::callers::NewCaller {
        provider: "anthropic",
        tool: "claude-code",
        tier: brain_note::floor::Tier::Consumer,
        person: None,
        config_dir: None,
        sessions_root: None,
    };
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .mint_caller(&id, &new, "2026-12-17T00:00:00Z")
        .unwrap();
    let data = h.home.path().join("data/claude-plugin");
    let hooks_of = |folder: &Path| folder.join("brain/hooks/hooks.json");
    let own = data.join(digest(&id));
    for folder in [&data, &own] {
        fs::create_dir_all(hooks_of(folder).parent().unwrap()).unwrap();
        fs::write(hooks_of(folder), "{}").unwrap();
    }
    assert!(
        h.brain()
            .arg("plugin-refresh")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        fs::read_to_string(hooks_of(&data))
            .unwrap()
            .contains("hook session-start")
    );
    assert_eq!(fs::read_to_string(hooks_of(&own)).unwrap(), "{}");
}

/// No release holds a floor, so it has no `floor` or `callers` command at all: each is the unknown
/// word it was before, with no near name offered for a slip of the finger.
#[test]
fn floor_and_callers_are_unknown_commands_while_floors_are_off() {
    let h = Home::new();
    h.init();
    for args in [
        &["floor"][..],
        &["floor", "set", "retainers", "--min-tier", "commercial"],
        &["floor", "accept", "retainers"],
        &["callers"],
    ] {
        let out = h.brain().args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(
            said(&out).contains("unrecognized subcommand"),
            "{args:?}: {}",
            said(&out)
        );
    }
    for slip in ["flor", "caller"] {
        let out = h.brain().arg(slip).output().unwrap();
        assert!(
            !said(&out).contains("floor") && !said(&out).contains("callers"),
            "{}",
            said(&out)
        );
    }
    assert!(!h.vault.path().join("retainers").exists());
}

/// No release switches floors on, so taking brain out of Antigravity never opens the store: a
/// damaged one does not fail the command after the tool's side is already gone.
#[test]
fn antigravity_remove_works_over_a_damaged_store_while_floors_are_off() {
    let h = Home::new();
    h.init();
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    fs::write(
        h.home.path().join("data/brain.db"),
        "garbage, not a database",
    )
    .unwrap();
    let out = connect_agy(&h, &agy, &["--remove"]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("no longer runs brain"),
        "{}",
        said(&out)
    );
}

/// `brain status` names a tool connected before callers existed only where floors can be set.
#[test]
fn status_names_no_unpinned_tool_while_floors_are_off() {
    let h = Home::new();
    h.init();
    fs::create_dir_all(h.home.path().join("data/claude-plugin/brain")).unwrap();
    fs::create_dir_all(h.home.path().join("data/agy-plugin/brain")).unwrap();
    h.put("retainers/.brain-floor.toml", "min_tier = \"gold\"\n");
    h.run(&["index"]);
    let status = h.run(&["status"]);
    assert!(
        !status.contains("unpinned") && !status.contains("floor"),
        "{status}"
    );
}

/// A config folder is one seat however its path is spelled: another case and a trailing slash
/// still find the seat to keep or to lower, and leave no second live row behind them.
#[test]
fn a_config_folder_spelled_another_way_is_the_same_seat() {
    let h = firm();
    let config = config_folder("seat-slash");
    let before = seat(&h, "commercial", config.path());
    let spelled = PathBuf::from(format!("{}/", other_case(config.path()).display()));
    let (kept, _) = reconnect(&h, &spelled, &[], "");
    assert!(kept.contains(KEPT), "{kept}");
    assert_eq!(live(&h).len(), 1, "{:?}", live(&h));
    let (_, after) = reconnect(&h, config.path(), &["--tier", "consumer"], "");
    let now = live(&h);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(now[0].starts_with(&digest(&after)), "{now:?}");
    let mut old = seated(&h, &before, config.path());
    assert!(!search(&mut old, RETAINER).contains("retainers"));
}

/// `folder` with its last part in capitals: the same folder to brain, and to most disks.
fn other_case(folder: &Path) -> PathBuf {
    let name = folder.file_name().unwrap().to_str().unwrap();
    folder.with_file_name(name.to_uppercase())
}

/// `brain callers` names a folder as the person wrote it: the form seats are compared by is not a
/// path they would know.
#[test]
fn brain_callers_names_a_config_folder_as_it_was_written() {
    let h = firm();
    let config = config_folder("Seat-Team");
    let written = config.path().display().to_string();
    seat(&h, "commercial", Path::new(&format!("{written}/")));
    let now = live(&h);
    assert!(
        now[0].contains(&format!("config {written}  sessions")),
        "{now:?}"
    );
}

/// The folder an id is presented from is the tool's, whatever provider the person named for its
/// account, and a variable the tool was not given means its default folder.
#[test]
fn a_seat_for_another_provider_is_still_tied_to_the_tools_folder() {
    let h = firm();
    let config = config_folder("seat-team");
    let (_, id) = reconnect(
        &h,
        config.path(),
        &[
            "--tier",
            "commercial",
            "--provider",
            "acme",
            "--sessions",
            "none",
        ],
        "yes acme/commercial\n",
    );
    let mut own = seated(&h, &id, config.path());
    assert!(search(&mut own, RETAINER).contains("retainers/fees.md"));
    let other = config_folder("seat-other");
    let mut moved = seated(&h, &id, other.path());
    assert!(!search(&mut moved, RETAINER).contains("retainers"));
    // Unset, the tool runs on `~/.claude`, which is not the folder this seat was connected on.
    let mut unset = Mcp::spawn(&h, &[], &["--caller", &id]);
    assert!(!search(&mut unset, RETAINER).contains("retainers"));
}

/// Codex starts its server with few of its variables, so the entry carries the folder the seat is
/// on, and without it the seat is read as running on `~/.codex`.
#[test]
fn a_codex_seat_on_its_own_folder_tells_its_server_where_it_runs() {
    let h = firm();
    let codex_home = config_folder("seat-codex");
    let stub = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let mut c = h.command();
    c.env("PATH", stub.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CODEX_HOME", codex_home.path())
        .args([
            "connect",
            "codex",
            "--tier",
            "commercial",
            "--sessions",
            "none",
        ]);
    let out = typed(c, "yes openai/commercial\n");
    assert!(out.status.success(), "{}", said(&out));
    let calls = stub.path().join("calls");
    let told = format!("--env CODEX_HOME={} ", codex_home.path().display());
    assert!(
        fs::read_to_string(&calls).unwrap().contains(&told),
        "{told}"
    );
    let id = registered(&calls);
    let folder = codex_home.path().to_str().unwrap();
    let mut own = Mcp::spawn(&h, &[("CODEX_HOME", folder)], &["--caller", &id]);
    assert!(search(&mut own, RETAINER).contains("retainers/fees.md"));
    let mut unset = Mcp::spawn(&h, &[], &["--caller", &id]);
    assert!(!search(&mut unset, RETAINER).contains("retainers"));
}

#[test]
fn connect_codex_remove_says_a_seat_it_cannot_revoke_and_still_removes_the_rest() {
    let h = firm();
    let home = tempfile::tempdir().unwrap();
    let codex_home = config_folder("seat-codex-unrevoked");
    let stub = stub("codex");
    let run = |more: &[&str]| {
        h.command()
            .env("PATH", stub.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("CODEX_HOME", codex_home.path())
            .args(["connect", "codex"])
            .args(more)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let out = run(&[]);
    assert!(out.status.success(), "{}", said(&out));
    let hooks = codex_home.path().join("hooks.json");
    assert!(fs::read_to_string(&hooks).unwrap().contains(" hook "));
    fs::write(h.home.path().join("data/brain.db"), "not a database").unwrap();

    let out = run(&["--remove"]);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("database"), "{}", said(&out));
    assert!(!fs::read_to_string(&hooks).unwrap().contains(" hook "));
    assert!(
        !fs::read_to_string(codex_home.path().join("AGENTS.md"))
            .unwrap_or_default()
            .contains("brain:begin")
    );
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert!(calls.contains("mcp remove brain"), "{calls}");
}

#[test]
fn taking_brain_out_of_codex_or_gemini_revokes_the_seat_it_pinned() {
    let h = firm();
    let home = tempfile::tempdir().unwrap();
    let codex_home = config_folder("seat-codex-out");
    // Codex is connected by one spelling of its folder and taken out by another.
    let connected = other_case(codex_home.path());
    fs::create_dir_all(&connected).unwrap();
    for tool in ["codex", "gemini"] {
        let stub = stub(tool);
        let run = |more: &[&str]| {
            let folder = if more.is_empty() {
                connected.as_path()
            } else {
                codex_home.path()
            };
            let out = h
                .command()
                .env("PATH", stub.path())
                .env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .env("CODEX_HOME", folder)
                .args(["connect", tool])
                .args(more)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(out.status.success(), "{tool} {more:?}: {}", said(&out));
        };
        run(&[]);
        assert_eq!(live(&h).len(), 1, "{tool}");
        run(&["--remove"]);
        assert!(live(&h).is_empty(), "{tool}: {:?}", live(&h));
    }
}

/// Floors off, a refresh asks what it asked before callers: whether the plugin's folder is there,
/// so a folder only partly staged is still put right.
#[test]
fn a_partly_staged_plugin_is_still_healed_while_floors_are_off() {
    let h = Home::new();
    h.init();
    install(&h);
    let data = h.home.path().join("data");
    for folder in ["claude-plugin", "agy-plugin"] {
        fs::create_dir_all(data.join(folder)).unwrap();
    }
    h.run(&["plugin-refresh"]);
    assert!(data.join("claude-plugin/brain/hooks/hooks.json").is_file());
    assert!(data.join("agy-plugin/brain/hooks.json").is_file());
}

/// Floors off, a Codex hook is brain's own only when it is spelled as an earlier release knew it:
/// one spaced otherwise, or naming a caller, is the person's and stays.
#[test]
fn codex_hooks_are_matched_as_before_while_floors_are_off() {
    let h = Home::new();
    h.init();
    install(&h);
    let tool = stub("codex");
    let codex_home = tempfile::tempdir().unwrap();
    let theirs = [
        "'/old/brain' hook --door codex  prompt || true",
        "'/old/brain' hook --door codex --caller abc prompt || true",
    ];
    let entries: Vec<Value> = theirs
        .iter()
        .map(|c| json!({"hooks": [{"type": "command", "command": c}]}))
        .collect();
    let file = codex_home.path().join("hooks.json");
    fs::write(
        &file,
        json!({"hooks": {"UserPromptSubmit": entries}}).to_string(),
    )
    .unwrap();
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", tool.path())
        .env("HOME", home.path())
        .env("CODEX_HOME", codex_home.path())
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let hooks = fs::read_to_string(&file).unwrap();
    for command in theirs {
        assert!(hooks.contains(command), "{command}: {hooks}");
    }
}

/// `brain floor` with `args`, the person at a terminal typing `typed_in`.
fn floor(h: &Home, args: &[&str], typed_in: &str) -> Output {
    let mut c = h.command();
    c.arg("floor").args(args);
    typed(c, typed_in)
}

fn floor_file(h: &Home, folder: &str) -> PathBuf {
    h.vault.path().join(folder).join(".brain-floor.toml")
}

fn floor_id(h: &Home, folder: &str) -> String {
    let text = fs::read_to_string(floor_file(h, folder)).unwrap();
    let table: toml::Table = text.parse().unwrap();
    table["id"].as_str().unwrap().to_string()
}

const HAND_ID: &str = "0194f3a0-0000-7000-8000-000000000003";

/// The prompt waits as long as the person takes, and any tool may write a vault file meanwhile:
/// what is recorded is what was on the screen.
#[test]
fn accepting_records_the_floor_shown_not_one_written_while_the_person_answered() {
    let h = firm();
    let written = |tier: &str| format!("id = \"{HAND_ID}\"\nmin_tier = \"{tier}\"\n");
    h.put("suppliers/.brain-floor.toml", &written("owner"));
    h.run(&["index"]);
    let config = config_folder("seat-shown");
    let id = seat(&h, "consumer", config.path());
    let mut child = h
        .command()
        .env("BRAIN_TEST_TERMINAL", "1")
        .args(["floor", "accept", "suppliers"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut shown = Vec::new();
    while !String::from_utf8_lossy(&shown).contains("yes suppliers") {
        let mut chunk = [0u8; 256];
        let n = std::io::Read::read(&mut stdout, &mut chunk).unwrap();
        assert!(n > 0, "{}", String::from_utf8_lossy(&shown));
        shown.extend_from_slice(&chunk[..n]);
    }
    h.put("suppliers/.brain-floor.toml", &written("consumer"));
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"yes suppliers\n")
        .unwrap();
    std::io::Read::read_to_end(&mut stdout, &mut shown).unwrap();
    assert!(child.wait().unwrap().success());
    h.run(&["index"]);
    let found = searched(&h, &id, config.path(), SUPPLIER);
    assert!(!found.contains("suppliers/roses.md"), "{found}");
}

#[test]
fn accepting_or_setting_a_copy_never_loosens_the_folder_it_was_copied_from() {
    let h = firm();
    let original = floor_id(&h, "retainers");
    h.put(
        "scratch/.brain-floor.toml",
        &format!("id = \"{original}\"\nmin_tier = \"consumer\"\n"),
    );
    h.put("scratch/memo.md", "# Memo\n\nThe wrenmemo is a draft.\n");
    h.run(&["index"]);
    // A tool's shell is told to use a terminal, and learns no other folder's name.
    let out = h
        .brain()
        .args(["floor", "accept", "scratch"])
        .output()
        .unwrap();
    assert!(
        said(&out).contains("terminal") && !said(&out).contains("retainers"),
        "{}",
        said(&out)
    );
    // The person is refused before they are asked: the id is another folder's.
    let out = floor(&h, &["accept", "scratch"], "yes scratch\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("retainers") && !said(&out).contains("yes scratch"),
        "{}",
        said(&out)
    );
    // Setting it gives the copy an id and a floor of its own.
    let out = floor(
        &h,
        &["set", "scratch", "--min-tier", "consumer"],
        "yes scratch\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    assert_ne!(floor_id(&h, "scratch"), original);
    // The original's file is lost: what was accepted for it still holds.
    fs::remove_file(floor_file(&h, "retainers")).unwrap();
    h.run(&["index"]);
    let config = config_folder("seat-copy");
    let id = seat(&h, "consumer", config.path());
    let found = searched(&h, &id, config.path(), RETAINER);
    assert!(!found.contains("retainers"), "{found}");
    let memo = searched(&h, &id, config.path(), "wrenmemo");
    assert!(memo.contains("scratch/memo.md"), "{memo}");
}

/// A floor file lost or broken leaves its record at the folder. The floor the person sets or
/// accepts there afterwards replaces it, so what they are told is what holds.
#[test]
fn a_floor_set_again_after_its_file_was_lost_replaces_the_one_accepted_there() {
    for broken in [None, Some("min_tier = \"gold\"\n")] {
        let h = firm();
        match broken {
            None => fs::remove_file(floor_file(&h, "retainers")).unwrap(),
            Some(text) => h.put("retainers/.brain-floor.toml", text),
        }
        h.run(&["index"]);
        let out = floor(
            &h,
            &["set", "retainers", "--min-tier", "consumer"],
            "yes retainers\n",
        );
        assert!(out.status.success(), "{broken:?}: {}", said(&out));
        assert!(
            said(&out).contains("retainers is now consumer and above"),
            "{}",
            said(&out)
        );
        let config = config_folder("seat-again");
        let id = seat(&h, "consumer", config.path());
        let found = searched(&h, &id, config.path(), RETAINER);
        assert!(found.contains("retainers/fees.md"), "{broken:?}: {found}");
    }
}

#[test]
fn a_floor_file_with_no_id_is_refused_before_the_person_is_asked() {
    let h = firm();
    h.put("suppliers/.brain-floor.toml", "min_tier = \"consumer\"\n");
    let out = floor(&h, &["accept", "suppliers"], "yes suppliers\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("holds no id") && !said(&out).contains("yes suppliers"),
        "{}",
        said(&out)
    );
}

#[test]
fn a_floor_file_whose_lists_could_forge_a_line_is_refused() {
    let h = firm();
    for key in ["providers", "people"] {
        h.put(
            "suppliers/.brain-floor.toml",
            &format!(
                "id = \"{HAND_ID}\"\nmin_tier = \"owner\"\n{key} = [\"x\\nFloor:     consumer\"]\n"
            ),
        );
        let out = floor(&h, &["accept", "suppliers"], "yes suppliers\n");
        assert!(!out.status.success(), "{}", said(&out));
        assert!(said(&out).contains(key), "{}", said(&out));
        assert!(!said(&out).contains("yes suppliers"), "{}", said(&out));
        assert!(
            !said(&out).lines().any(|l| l.starts_with("Floor:")),
            "{}",
            said(&out)
        );
    }
}

/// brain indexes nothing through a link, and writes or accepts no floor through one.
#[test]
fn a_floor_is_never_written_through_a_linked_folder() {
    let h = firm();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir_all(outside.path().join("sub")).unwrap();
    std::os::unix::fs::symlink(outside.path(), h.vault.path().join("out")).unwrap();
    for folder in ["out", "out/sub"] {
        let typed_in = format!("yes {folder}\n");
        let out = floor(&h, &["set", folder, "--min-tier", "owner"], &typed_in);
        assert!(!out.status.success(), "{folder}: {}", said(&out));
        assert!(said(&out).contains("not a folder"), "{}", said(&out));
    }
    assert!(!outside.path().join(".brain-floor.toml").exists());
    assert!(!outside.path().join("sub/.brain-floor.toml").exists());
}

/// A disk that reads `SUPPLIERS` as `suppliers` must not have the floor recorded under a spelling
/// the walk never gives; one that does not has no such folder.
#[test]
fn a_folder_typed_in_another_case_is_kept_as_the_disk_spells_it() {
    let h = firm();
    let folds = h.vault.path().join("SUPPLIERS").is_dir();
    let out = floor(
        &h,
        &["set", "SUPPLIERS", "--min-tier", "consumer"],
        "yes suppliers\n",
    );
    if folds {
        assert!(out.status.success(), "{}", said(&out));
        assert!(
            said(&out).contains("Folder:    suppliers"),
            "{}",
            said(&out)
        );
    } else {
        assert!(said(&out).contains("not a folder"), "{}", said(&out));
    }
}

#[test]
fn floor_on_the_whole_vault_is_set_and_accepted_with_a_dot() {
    let h = firm();
    let out = floor(&h, &["set", ".", "--min-tier", "consumer"], "yes .\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(h.vault.path().join(".brain-floor.toml").is_file());
    let none = h.run(&["search", SUPPLIER, "--json"]);
    assert!(!none.contains("suppliers/roses.md"), "{none}");
    let id = floor_id(&h, "");
    h.put(
        ".brain-floor.toml",
        &format!("id = \"{id}\"\nmin_tier = \"owner\"\n"),
    );
    let out = floor(&h, &["accept", "."], "yes .\n");
    assert!(out.status.success(), "{}", said(&out));
    let config = config_folder("seat-dot");
    let seat_id = seat(&h, "consumer", config.path());
    let found = searched(&h, &seat_id, config.path(), SUPPLIER);
    assert!(!found.contains("suppliers/roses.md"), "{found}");
}

#[test]
fn a_floor_looser_than_one_above_it_says_what_is_in_force() {
    let h = firm();
    h.put("retainers/drafts/note.md", "# Draft\n\nwords\n");
    let out = floor(
        &h,
        &["set", "retainers/drafts", "--min-tier", "consumer"],
        "yes retainers/drafts\n",
    );
    assert!(out.status.success(), "{}", said(&out));
    let text = said(&out);
    assert!(!text.contains("is now consumer"), "{text}");
    assert!(
        text.contains("commercial and above") && text.contains("in force"),
        "{text}"
    );
}

/// The person sees what they accepted last time, so a loosening reads as one.
#[test]
fn the_accept_prompt_shows_the_floor_accepted_now() {
    let h = firm();
    let id = floor_id(&h, "retainers");
    h.put(
        "retainers/.brain-floor.toml",
        &format!("id = \"{id}\"\nmin_tier = \"consumer\"\n"),
    );
    let out = floor(&h, &["accept", "retainers"], "no\n");
    let text = said(&out);
    assert!(text.contains("Accepted:  commercial and above"), "{text}");
    assert!(text.contains("Floor:     consumer"), "{text}");
    h.put(
        "suppliers/.brain-floor.toml",
        &format!("id = \"{HAND_ID}\"\nmin_tier = \"consumer\"\n"),
    );
    let out = floor(&h, &["accept", "suppliers"], "no\n");
    assert!(said(&out).contains("Accepted:  none yet"), "{}", said(&out));
}

/// An index that answers for another folder cannot keep the floor, so no file is left behind
/// that would read as owner only.
#[test]
fn floor_set_writes_nothing_when_the_index_cannot_keep_it() {
    let h = firm();
    let other = tempfile::tempdir().unwrap();
    fs::create_dir_all(other.path().join("notes")).unwrap();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let mut table: toml::Table = config.parse().unwrap();
    table.insert("vault".into(), other.path().to_str().unwrap().into());
    fs::write(&path, toml::to_string(&table).unwrap()).unwrap();
    let out = floor(&h, &["set", "notes", "--min-tier", "owner"], "yes notes\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!other.path().join("notes/.brain-floor.toml").exists());
}

/// What `brain status` says to the person at a terminal.
fn status_at_terminal(h: &Home) -> String {
    let mut c = h.command();
    c.arg("status");
    let out = typed(c, "");
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn status_names_a_floor_that_differs_from_the_accepted_one_or_cannot_be_read() {
    let h = firm();
    let clean = status_at_terminal(&h);
    assert!(!clean.contains("floor of"), "{clean}");
    let status_json = || -> Value {
        let mut c = h.command();
        c.args(["status", "--json"]);
        serde_json::from_slice(&typed(c, "").stdout).unwrap()
    };
    assert!(status_json().get("floors").is_none());
    let id = floor_id(&h, "retainers");
    let file = floor_file(&h, "retainers");
    h.put(
        "retainers/.brain-floor.toml",
        &format!("id = \"{id}\"\nmin_tier = \"consumer\"\n"),
    );
    let text = status_at_terminal(&h);
    assert!(
        text.contains("floor of retainers differs from the one you accepted")
            && text.contains("`brain floor accept retainers`"),
        "{text}"
    );
    // A tool's shell is told how many, never which.
    let out = h.brain().arg("status").output().unwrap();
    let told = said(&out);
    assert!(
        !told.contains("retainers") && told.contains("at your terminal"),
        "{told}"
    );
    let json = status_json();
    assert!(
        json["floors"].to_string().contains("retainers"),
        "{}",
        json["floors"]
    );
    let unreadable = "retainers/.brain-floor.toml cannot be read";
    h.put("retainers/.brain-floor.toml", "min_tier = \"gold\"\n");
    let text = status_at_terminal(&h);
    assert!(text.contains(unreadable), "{text}");
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(h.vault.path().join("suppliers/roses.md"), &file).unwrap();
    let text = status_at_terminal(&h);
    assert!(text.contains(unreadable), "{text}");
    fs::remove_file(&file).unwrap();
    let text = status_at_terminal(&h);
    assert!(
        text.contains("floor of retainers differs") && text.contains("`brain floor set retainers"),
        "{text}"
    );
    h.put(
        "suppliers/.brain-floor.toml",
        &format!("id = \"{HAND_ID}\"\nmin_tier = \"consumer\"\n"),
    );
    let text = status_at_terminal(&h);
    assert!(
        text.contains("floor of suppliers is not one you accepted")
            && text.contains("`brain floor accept suppliers`"),
        "{text}"
    );
    fs::remove_dir_all(h.vault.path().join("retainers")).unwrap();
    let text = status_at_terminal(&h);
    assert!(
        text.contains("floor of retainers") && text.contains("the folder is gone"),
        "{text}"
    );
}

/// Tightening a folder leaves its copies as they are, and the person is told which, whether the
/// folder's own file still holds its id or has been lost.
#[test]
fn setting_a_floor_names_the_copies_that_keep_the_one_before() {
    for file_lost in [false, true] {
        let h = firm();
        let set = |tier: &str| {
            let out = floor(
                &h,
                &["set", "retainers", "--min-tier", tier],
                "yes retainers\n",
            );
            assert!(out.status.success(), "{}", said(&out));
            said(&out)
        };
        let alone = set("commercial");
        assert!(!alone.contains("copies"), "{alone}");
        // A backup of the retainers, floor file and all, made since the last index.
        let file = fs::read_to_string(floor_file(&h, "retainers")).unwrap();
        h.put("backup/.brain-floor.toml", &file);
        if file_lost {
            fs::remove_file(floor_file(&h, "retainers")).unwrap();
        }
        let told = set("owner");
        assert!(
            told.contains("keep the floor they had: backup;"),
            "{file_lost}: {told}"
        );
    }
}

#[test]
fn a_copy_no_index_has_seen_is_found_before_the_person_is_asked() {
    let h = firm();
    let id = floor_id(&h, "retainers");
    let file = fs::read_to_string(floor_file(&h, "retainers")).unwrap();
    h.put("backup/.brain-floor.toml", &file);
    h.put(
        "retainers/.brain-floor.toml",
        &format!("id = \"{id}\"\nmin_tier = \"consumer\"\n"),
    );
    let out = floor(&h, &["accept", "retainers"], "yes retainers\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("backup") && !said(&out).contains("yes retainers"),
        "{}",
        said(&out)
    );
}

/// A folder leaves the disk before the index knows it, and until then its floor is what hides the
/// notes still held under it.
#[test]
fn a_floor_is_not_forgotten_while_the_index_still_holds_its_notes() {
    for renamed in [false, true] {
        let h = firm();
        let config = config_folder("seat-held");
        let id = seat(&h, "consumer", config.path());
        let from = h.vault.path().join("retainers");
        if renamed {
            fs::rename(&from, h.vault.path().join("archive")).unwrap();
        } else {
            fs::remove_dir_all(&from).unwrap();
        }
        let out = floor(&h, &["accept", "retainers"], "yes retainers\n");
        let found = searched(&h, &id, config.path(), RETAINER);
        assert!(!found.contains("retainers/fees.md"), "{renamed}: {found}");
        assert!(!out.status.success(), "{renamed}: {}", said(&out));
        assert!(
            said(&out).contains("run `brain index`") && !said(&out).contains("yes retainers"),
            "{renamed}: {}",
            said(&out)
        );
        h.run(&["index"]);
        let out = floor(&h, &["accept", "retainers"], "yes retainers\n");
        assert!(out.status.success(), "{renamed}: {}", said(&out));
        assert!(
            said(&out).contains("names of notes deleted with it may be shown again"),
            "{}",
            said(&out)
        );
        let found = searched(&h, &id, config.path(), RETAINER);
        assert!(!found.contains("fees.md"), "{renamed}: {found}");
    }
}

/// `status` offers the command that will work: `accept` refuses a file with no id, and one whose
/// id another path holds at another floor.
#[test]
fn status_offers_floor_set_where_accept_would_refuse() {
    let h = firm();
    // The retainers are moved and the moved file edited stricter, its id still recorded where
    // it was; and the suppliers get a floor file written by hand.
    fs::rename(
        h.vault.path().join("retainers"),
        h.vault.path().join("archive"),
    )
    .unwrap();
    h.run(&["index"]);
    let id = floor_id(&h, "archive");
    h.put(
        "archive/.brain-floor.toml",
        &format!("id = \"{id}\"\nmin_tier = \"owner\"\n"),
    );
    h.put("suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
    let text = status_at_terminal(&h);
    for folder in ["archive", "suppliers"] {
        let set = format!("`brain floor set {folder} --min-tier <tier>`");
        assert!(text.contains(&set), "{folder}: {text}");
        let accept = format!("floor accept {folder}");
        assert!(!text.contains(&accept), "{folder}: {text}");
    }
}

/// A folder renamed or deleted leaves its floor at the old path until the person says it can go.
#[test]
fn accepting_a_folder_that_is_gone_forgets_its_floor_after_a_typed_yes() {
    let h = firm();
    // A copy a tool named to pass for a line of the prompt's.
    let forged = "old\nFloor:     open";
    let file = fs::read_to_string(floor_file(&h, "retainers")).unwrap();
    h.put(&format!("{forged}/.brain-floor.toml"), &file);
    h.put(
        "suppliers/.brain-floor.toml",
        &format!("id = \"{HAND_ID}\"\nmin_tier = \"owner\"\n"),
    );
    h.run(&["index"]);
    for folder in ["retainers", forged] {
        fs::remove_dir_all(h.vault.path().join(folder)).unwrap();
    }
    h.run(&["index"]);
    let out = floor(&h, &["accept", forged], "yes old floor:     open\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        !said(&out).lines().any(|l| l.starts_with("floor:     open")),
        "{}",
        said(&out)
    );
    let text = status_at_terminal(&h);
    assert!(
        text.contains("`brain floor accept retainers` forgets it"),
        "{text}"
    );
    // Another folder's file is accepted as ever, and a removed one is not a folder that is gone.
    let out = floor(&h, &["accept", "suppliers"], "no\n");
    assert!(
        said(&out).contains("Floor:     owner") && !said(&out).contains("gone"),
        "{}",
        said(&out)
    );
    fs::remove_file(floor_file(&h, "suppliers")).unwrap();
    let out = floor(&h, &["accept", "suppliers"], "yes suppliers\n");
    assert!(said(&out).contains("no floor file there"), "{}", said(&out));
    let out = floor(&h, &["accept", "retainers"], "no\n");
    assert!(!out.status.success(), "{}", said(&out));
    assert!(status_at_terminal(&h).contains("floor of retainers"));
    // Typed as a person might, not as the store spells it.
    let out = floor(&h, &["accept", "Retainers/"], "yes retainers\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("the folder is gone") && said(&out).contains("commercial and above"),
        "{}",
        said(&out)
    );
    let after = status_at_terminal(&h);
    assert!(!after.contains("floor of"), "{after}");
}

/// A command a floor line names is one a person may paste, so a folder's name is quoted where a
/// shell would read it as more than a name.
#[test]
fn a_folder_name_a_shell_would_read_is_quoted_in_the_command_status_names() {
    let h = firm();
    h.put(
        "old files; x/.brain-floor.toml",
        &format!("id = \"{HAND_ID}\"\nmin_tier = \"consumer\"\n"),
    );
    let text = status_at_terminal(&h);
    assert!(
        text.contains("`brain floor accept 'old files; x'`"),
        "{text}"
    );
    // A quote in the name stays in its word, and a line break never starts a line of its own.
    for folder in ["o'brien", "x\nfloor of yours is open"] {
        h.put(
            &format!("{folder}/.brain-floor.toml"),
            &format!("id = \"{HAND_ID}\"\nmin_tier = \"consumer\"\n"),
        );
    }
    let text = status_at_terminal(&h);
    assert!(
        text.contains(r"`brain floor accept 'o'\''brien'`"),
        "{text}"
    );
    assert!(
        !text.lines().any(|l| l.starts_with("floor of yours")),
        "{text}"
    );
    let out = floor(
        &h,
        &["set", "x\nfloor of yours is open", "--min-tier", "owner"],
        "",
    );
    assert!(said(&out).contains("not a folder"), "{}", said(&out));
}

/// Writes `text` at `rel` in the home the tools of this test run in.
fn in_home(h: &Home, rel: &str, text: &str) {
    let path = h.user.path().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Claude Code's record that its `brain` plugin comes from `folder`.
fn marketplace(h: &Home, folder: &Path) {
    let record = json!({"brain": {
        "source": {"source": "directory", "path": folder},
        "installLocation": folder,
    }});
    in_home(
        h,
        ".claude/plugins/known_marketplaces.json",
        &record.to_string(),
    );
}

/// The shared folder stays for every Claude Code folder still on it, so what says a folder is
/// unpinned is what that folder has installed.
#[test]
fn claude_code_is_unpinned_while_a_folder_brain_knows_has_the_old_plugin_installed() {
    let h = firm();
    let shared = h.home.path().join("data/claude-plugin");
    fs::create_dir_all(shared.join("brain")).unwrap();
    marketplace(&h, &shared);
    let unpinned = "Claude Code is unpinned";
    assert!(h.run(&["status"]).contains(unpinned));
    // Another folder is pinned: the default one still runs the old plugin.
    let config = config_folder("seat-team-folder");
    let id = seat(&h, "consumer", config.path());
    let status = h.run(&["status"]);
    assert!(
        status.contains(unpinned) && status.contains(".claude"),
        "{status}"
    );
    // Connected again, Claude Code records the caller's own folder for it.
    marketplace(&h, &shared.join(digest(&id)));
    let status = h.run(&["status"]);
    assert!(!status.contains(unpinned), "{status}");
    assert!(shared.join("brain").is_dir(), "another folder may run it");
    // The folder `CLAUDE_CONFIG_DIR` names is one brain knows of, and its name is never a line.
    let told = h.user.path().join("told\nof");
    let record = json!({"brain": {"installLocation": &shared}});
    fs::create_dir_all(told.join("plugins")).unwrap();
    fs::write(
        told.join("plugins/known_marketplaces.json"),
        record.to_string(),
    )
    .unwrap();
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", &told)
        .arg("status")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains(unpinned) && text.contains("told of"),
        "{text}"
    );
    // A record brain cannot read is said, not taken for a pinned tool.
    in_home(
        &h,
        ".claude/plugins/known_marketplaces.json",
        "{ \"brain\": broken",
    );
    let status = h.run(&["status"]);
    assert!(
        status.contains("cannot read") && status.contains("known_marketplaces.json"),
        "{status}"
    );
}

#[test]
fn gemini_and_claude_desktop_with_no_caller_are_listed() {
    let h = firm();
    let none = h.run(&["status"]);
    assert!(!none.contains("unpinned"), "{none}");
    let server = |args: &[&str]| {
        json!({"mcpServers": {"brain": {"command": "/b/brain", "args": args}}}).to_string()
    };
    in_home(
        &h,
        ".gemini/settings.json",
        &server(&["mcp", "--door", "other"]),
    );
    in_home(
        &h,
        "Library/Application Support/Claude/Claude Extensions/local.mcpb.omit.brain/manifest.json",
        r#"{"name": "brain", "author": {"name": "omit"}}"#,
    );
    let status = h.run(&["status"]);
    assert!(
        status.contains("Gemini CLI is unpinned") && status.contains("brain connect gemini"),
        "{status}"
    );
    assert!(status.contains("Claude Desktop is unpinned"), "{status}");
    in_home(
        &h,
        ".gemini/settings.json",
        &server(&["mcp", "--door", "other", "--caller", "ab"]),
    );
    let status = h.run(&["status"]);
    assert!(!status.contains("Gemini CLI"), "{status}");
    in_home(&h, ".gemini/settings.json", "{ \"brain\": broken");
    let status = h.run(&["status"]);
    assert!(
        status.contains("cannot read") && status.contains("settings.json"),
        "{status}"
    );
    // A broken file that names no brain is the person's own affair.
    in_home(&h, ".gemini/settings.json", "{ broken");
    let status = h.run(&["status"]);
    assert!(!status.contains("Gemini CLI"), "{status}");
    // One that cannot be read at all is said, whatever it holds.
    let settings = h.user.path().join(".gemini/settings.json");
    fs::remove_file(&settings).unwrap();
    fs::create_dir(&settings).unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("cannot read") && status.contains("settings.json"),
        "{status}"
    );
    // Another maker's extension called brain is not this brain.
    let extensions = "Library/Application Support/Claude/Claude Extensions";
    fs::remove_dir_all(h.user.path().join(extensions)).unwrap();
    in_home(
        &h,
        &format!("{extensions}/local.mcpb.other.brain/manifest.json"),
        r#"{"name": "brain", "author": {"name": "someone"}}"#,
    );
    let status = h.run(&["status"]);
    assert!(!status.contains("Claude Desktop"), "{status}");
    fs::remove_dir_all(h.user.path().join(extensions)).unwrap();
    in_home(&h, extensions, "not a folder");
    let status = h.run(&["status"]);
    assert!(
        status.contains("cannot read") && status.contains("Claude Desktop"),
        "{status}"
    );
}

/// A title or a near miss must not name a note the caller may not read.
#[test]
fn a_caller_below_the_floor_is_shown_no_floored_note_by_title() {
    let h = firm();
    for target in ["Fees", "fee schedule"] {
        let out = h.brain().args(["confirm", target]).output().unwrap();
        let said = said(&out);
        assert!(said.contains(&format!("no note is {target}")), "{said}");
        assert!(!said.contains("fees.md"), "{said}");
    }
    for target in [
        "retainers/fees.md",
        "retainers/fees",
        "./retainers/fees.md",
        "retainers/Fees.md",
    ] {
        let out = h.brain().args(["show", target]).output().unwrap();
        let said = said(&out);
        assert!(!said.contains(RETAINER), "{target}: {said}");
    }
}

#[test]
fn a_title_never_names_a_floored_correction() {
    let h = firm();
    h.put(
        "retainers/roses-fix.md",
        "---\nowner: riley\ncorrects: suppliers/roses.md\n---\n# Roses\n\nThey come on Tuesday.\n",
    );
    h.run(&["index"]);
    let shown = h.run(&["show", "Roses"]);
    assert!(shown.contains(SUPPLIER), "{shown}");
    assert!(!shown.contains("Tuesday"), "{shown}");
}
