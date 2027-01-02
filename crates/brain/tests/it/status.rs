//! `brain status` says, for each app that is connected, whether a pasted secret is stopped. Every
//! settings file here is invented, under the test's own home folder.

use std::fs;

use brain_index::callers::NewCaller;
use brain_index::store::Store;
use brain_note::floor::Tier;

use super::Home;

const GUARDED: &str = "Claude Code: pasted secrets are stopped before they are sent";
const NOT_GUARDED: &str = "Claude Code: pasted secrets are not guarded";
const CANNOT_TELL: &str = "Claude Code: brain cannot tell whether pasted secrets are guarded";

const ENABLED: &str = r#"{"enabledPlugins":{"brain@brain":true}}"#;
const INSTALLED: &str = r#"{"version":2,"plugins":{"brain@brain":[{"scope":"user"}]}}"#;
const MARKET: &str = r#"{"brain":{"installLocation":"/somewhere/else"}}"#;

fn put(h: &Home, rel: &str, text: &str) {
    let path = h.user.path().join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The lines of `status` about pasted secrets.
fn guarded(h: &Home) -> Vec<String> {
    h.run(&["status"])
        .lines()
        .filter(|line| line.contains("pasted secrets"))
        .map(str::to_string)
        .collect()
}

fn claude(h: &Home, settings: Option<&str>, installed: Option<&str>) {
    put(h, ".claude/plugins/known_marketplaces.json", MARKET);
    if let Some(settings) = settings {
        put(h, ".claude/settings.json", settings);
    }
    if let Some(installed) = installed {
        put(h, ".claude/plugins/installed_plugins.json", installed);
    }
}

#[test]
fn status_names_each_app_and_whether_a_pasted_secret_is_guarded() {
    let h = Home::new();
    h.init();
    assert_eq!(guarded(&h), Vec::<String>::new());

    claude(&h, Some(ENABLED), Some(INSTALLED));
    assert_eq!(guarded(&h), [GUARDED]);

    // A pinned Codex, and each other app that is connected.
    put(
        &h,
        ".codex/hooks.json",
        r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"command":"brain hook --door codex --caller x prompt"}]}]}}"#,
    );
    put(
        &h,
        ".gemini/settings.json",
        r#"{"mcpServers":{"brain":{"args":["mcp"]}}}"#,
    );
    put(&h, ".gemini/config/plugins/brain/hooks.json", "{}");
    assert_eq!(
        guarded(&h),
        [
            GUARDED,
            "Codex: pasted secrets are not guarded",
            "Gemini CLI: pasted secrets are not guarded",
            "Antigravity: pasted secrets are not guarded",
        ]
    );
}

#[test]
fn claude_code_is_guarded_only_when_its_settings_show_the_plugin_on() {
    let project = r#"{"version":2,"plugins":{"brain@brain":[{"scope":"project"}]}}"#;
    for (settings, installed) in [
        (None, None),
        (Some(ENABLED), None),
        (Some(ENABLED), Some(project)),
        (None, Some(INSTALLED)),
        (
            Some(r#"{"enabledPlugins":{"brain@brain":false}}"#),
            Some(INSTALLED),
        ),
        (
            Some(r#"{"enabledPlugins":{"brain@brain":true},"disableAllHooks":true}"#),
            Some(INSTALLED),
        ),
    ] {
        let h = Home::new();
        h.init();
        claude(&h, settings, installed);
        assert_eq!(guarded(&h), [NOT_GUARDED], "{settings:?} {installed:?}");
    }
}

#[test]
fn settings_brain_cannot_read_are_not_taken_for_a_guard_or_its_lack() {
    for (settings, installed) in [
        (Some("{ brain"), Some(INSTALLED)),
        (Some(ENABLED), Some("{ brain")),
    ] {
        let h = Home::new();
        h.init();
        claude(&h, settings, installed);
        assert_eq!(guarded(&h), [CANNOT_TELL], "{settings:?} {installed:?}");
    }
    for (file, app) in [
        (".codex/hooks.json", "Codex"),
        (".gemini/settings.json", "Gemini CLI"),
        (".gemini/config/plugins/brain/hooks.json", "Antigravity"),
    ] {
        let h = Home::new();
        h.init();
        put(&h, file, "{ brain");
        assert_eq!(
            guarded(&h),
            [format!(
                "{app}: brain cannot tell whether pasted secrets are guarded"
            )]
        );
    }
}

#[test]
fn a_caller_with_no_installed_plugin_is_not_said_to_be_guarded() {
    let h = Home::new();
    h.init();
    let store = Store::open(&h.home.path().join("data")).unwrap();
    for (id, tool) in [("a1", "claude-code"), ("b2", "codex")] {
        let new = NewCaller {
            provider: "anthropic",
            tool,
            tier: Tier::Consumer,
            person: None,
            config_dir: None,
            sessions_root: None,
        };
        store.mint_caller(id, &new, "2026-12-01T00:00:00Z").unwrap();
    }
    assert_eq!(
        guarded(&h),
        [NOT_GUARDED, "Codex: pasted secrets are not guarded"]
    );
    store.revoke_caller("a1").unwrap();
    store.revoke_caller("b2").unwrap();
    assert_eq!(guarded(&h), Vec::<String>::new());
}

#[test]
fn each_claude_folder_with_brain_has_its_own_line() {
    let h = Home::new();
    h.init();
    claude(&h, Some(ENABLED), Some(INSTALLED));
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let other = h.user.path().join("other-claude");
    fs::create_dir_all(&other).unwrap();
    let new = NewCaller {
        provider: "anthropic",
        tool: "claude-code",
        tier: Tier::Consumer,
        person: None,
        config_dir: Some(other.to_str().unwrap()),
        sessions_root: None,
    };
    store
        .mint_caller("a1", &new, "2026-12-01T00:00:00Z")
        .unwrap();
    let mine = h.user.path().join(".claude");
    let mut said = guarded(&h);
    said.sort();
    let mut expected = [
        format!("{GUARDED} (its folder: {})", mine.display()),
        format!("{NOT_GUARDED} (its folder: {})", other.display()),
    ];
    expected.sort();
    assert_eq!(said, expected);
}

#[test]
fn a_staged_plugin_alone_is_not_said_to_be_guarded() {
    let h = Home::new();
    h.init();
    fs::create_dir_all(h.home.path().join("data/claude-plugin")).unwrap();
    assert_eq!(guarded(&h), [NOT_GUARDED]);
}

#[test]
fn settings_or_an_install_alone_show_that_a_folder_has_brain() {
    for (file, text) in [
        (".claude/settings.json", ENABLED),
        (".claude/plugins/installed_plugins.json", INSTALLED),
    ] {
        let h = Home::new();
        h.init();
        put(&h, file, text);
        assert_eq!(guarded(&h), [NOT_GUARDED], "{file}");
    }
}

#[test]
fn claude_desktop_with_brain_is_not_guarded() {
    let extensions = "Library/Application Support/Claude/Claude Extensions";
    for (manifest, said) in [
        (
            r#"{"name":"brain","author":{"name":"omit"}}"#,
            "Claude Desktop: pasted secrets are not guarded",
        ),
        (
            "{ brain",
            "Claude Desktop: brain cannot tell whether pasted secrets are guarded",
        ),
    ] {
        let h = Home::new();
        h.init();
        put(&h, &format!("{extensions}/x/manifest.json"), manifest);
        assert_eq!(guarded(&h), [said]);
    }
    // A plain file among the extensions is not one that cannot be read.
    let h = Home::new();
    h.init();
    put(&h, &format!("{extensions}/.DS_Store"), "x");
    assert_eq!(guarded(&h), Vec::<String>::new());
}

/// A second Claude Code caller, on `folder`.
fn called_on(h: &Home, folder: &str) {
    let store = Store::open(&h.home.path().join("data")).unwrap();
    let new = NewCaller {
        provider: "anthropic",
        tool: "claude-code",
        tier: Tier::Consumer,
        person: None,
        config_dir: Some(folder),
        sessions_root: None,
    };
    store
        .mint_caller("a1", &new, "2026-12-01T00:00:00Z")
        .unwrap();
}

#[test]
fn a_folder_with_a_line_break_adds_no_line() {
    let h = Home::new();
    h.init();
    claude(&h, Some(ENABLED), Some(INSTALLED));
    called_on(&h, &format!("{}/a\nforged", h.user.path().display()));
    let status = h.run(&["status"]);
    assert!(!status.lines().any(|l| l.starts_with("forged")), "{status}");
    assert_eq!(guarded(&h).len(), 2);
}

#[cfg(unix)]
#[test]
fn one_folder_under_two_names_is_one_line() {
    let h = Home::new();
    h.init();
    claude(&h, Some(ENABLED), Some(INSTALLED));
    let link = h.user.path().join("linked");
    std::os::unix::fs::symlink(h.user.path().join(".claude"), &link).unwrap();
    called_on(&h, link.to_str().unwrap());
    assert_eq!(guarded(&h), [GUARDED]);
}

#[test]
fn a_marketplace_record_brain_cannot_read_is_not_said_to_lack_a_guard() {
    let market = ".claude/plugins/known_marketplaces.json";
    let h = Home::new();
    h.init();
    put(&h, market, "{ brain");
    assert_eq!(guarded(&h), [CANNOT_TELL]);
    // Either other record that holds brain says the folder has it.
    for (file, text) in [
        (".claude/settings.json", ENABLED),
        (".claude/plugins/installed_plugins.json", INSTALLED),
    ] {
        let h = Home::new();
        h.init();
        put(&h, market, "{ brain");
        put(&h, file, text);
        assert_eq!(guarded(&h), [NOT_GUARDED], "{file}");
    }
    put(&h, ".claude/settings.json", ENABLED);
    put(&h, ".claude/plugins/installed_plugins.json", INSTALLED);
    assert_eq!(guarded(&h), [GUARDED]);
}

#[test]
fn another_extensions_broken_manifest_does_not_hide_brains() {
    let extensions = "Library/Application Support/Claude/Claude Extensions";
    let h = Home::new();
    h.init();
    put(&h, &format!("{extensions}/other/manifest.json"), "{ brain");
    put(
        &h,
        &format!("{extensions}/x/manifest.json"),
        r#"{"name":"brain","author":{"name":"omit"}}"#,
    );
    assert_eq!(
        guarded(&h),
        ["Claude Desktop: pasted secrets are not guarded"]
    );
}

/// `brain connect` leaves the server in place when the hooks or the plugin cannot be added.
#[test]
fn an_app_with_only_brains_server_is_not_guarded() {
    for (app, file, server, broken, none) in [
        (
            "Codex",
            ".codex/config.toml",
            "[mcp_servers.brain]\ncommand = \"brain\"\n",
            "[mcp_servers.brain\n",
            "model = \"brain\"\n[mcp_servers.other]\ncommand = \"x\"\n",
        ),
        (
            "Antigravity",
            ".gemini/config/mcp_config.json",
            r#"{"mcpServers":{"brain":{"command":"brain"}}}"#,
            "{ brain",
            r#"{"mcpServers":{"other":{"command":"brain"}}}"#,
        ),
    ] {
        let h = Home::new();
        h.init();
        for (text, said) in [
            (server, Some("pasted secrets are not guarded")),
            (
                broken,
                Some("brain cannot tell whether pasted secrets are guarded"),
            ),
            (none, None),
        ] {
            put(&h, file, text);
            let expected: Vec<String> = said.iter().map(|s| format!("{app}: {s}")).collect();
            assert_eq!(guarded(&h), expected, "{app} {text}");
        }
    }
}

/// Claude Code keeps the server a connect registers in `.claude.json`, beside `~/.claude` or in the
/// folder `CLAUDE_CONFIG_DIR` names, and a connect can fail after that.
#[test]
fn a_claude_code_with_only_brains_server_is_not_guarded() {
    let server = r#"{"mcpServers":{"brain":{"command":"brain"}}}"#;
    for file in [".claude.json", ".claude/.claude.json"] {
        let h = Home::new();
        h.init();
        for (text, said) in [
            (server, Some(NOT_GUARDED)),
            ("{ brain", Some(CANNOT_TELL)),
            (
                r#"{"mcpServers":{"other":{"command":"brain"}},"projects":{"/brain":{}}}"#,
                None,
            ),
        ] {
            put(&h, file, text);
            let expected: Vec<&str> = said.into_iter().collect();
            assert_eq!(guarded(&h), expected, "{file} {text}");
        }
    }
    // The folder `CLAUDE_CONFIG_DIR` names keeps its own record inside it.
    let h = Home::new();
    h.init();
    let other = h.user.path().join("other-claude");
    put(&h, "other-claude/.claude.json", server);
    let out = h
        .brain()
        .env("CLAUDE_CONFIG_DIR", &other)
        .arg("status")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.lines().any(|line| line == NOT_GUARDED), "{said}");
}

/// A server that is registered beside a plugin that is on takes nothing from the guard.
#[test]
fn a_registered_server_leaves_a_guarded_claude_code_guarded() {
    let h = Home::new();
    h.init();
    claude(&h, Some(ENABLED), Some(INSTALLED));
    put(
        &h,
        ".claude.json",
        r#"{"mcpServers":{"brain":{"command":"brain"}}}"#,
    );
    assert_eq!(guarded(&h), [GUARDED]);
}

/// A record that cannot be read hides nothing that another one says.
#[test]
fn an_unread_record_beside_one_that_holds_brain_is_not_guarded() {
    let market = ".claude/plugins/known_marketplaces.json";
    let server = r#"{"mcpServers":{"brain":{"command":"brain"}}}"#;
    for (marketplace, record, said) in [
        (MARKET, "{ brain", NOT_GUARDED),
        ("{ brain", server, NOT_GUARDED),
        ("{ brain", "{}", CANNOT_TELL),
    ] {
        let h = Home::new();
        h.init();
        put(&h, market, marketplace);
        put(&h, ".claude.json", record);
        assert_eq!(guarded(&h), [said], "{marketplace} {record}");
    }
}

/// Settings that switch the hook off say so, whatever else cannot be read.
#[test]
fn a_hook_switched_off_is_not_guarded_whatever_else_cannot_be_read() {
    for settings in [
        r#"{"enabledPlugins":{"brain@brain":false}}"#,
        r#"{"enabledPlugins":{"brain@brain":true},"disableAllHooks":true}"#,
        r#"{"disableAllHooks":true}"#,
    ] {
        let h = Home::new();
        h.init();
        claude(&h, Some(settings), Some("{ brain"));
        assert_eq!(guarded(&h), [NOT_GUARDED], "{settings}");
    }
}

#[test]
fn hooks_switched_off_where_brain_may_not_be_is_not_said_to_be_unguarded() {
    let h = Home::new();
    h.init();
    claude(&h, Some(r#"{"disableAllHooks":true}"#), Some("{}"));
    put(&h, ".claude/plugins/known_marketplaces.json", "{ brain");
    assert_eq!(guarded(&h), [CANNOT_TELL]);
}

#[test]
fn a_gemini_server_with_no_arguments_is_not_guarded() {
    let h = Home::new();
    h.init();
    put(
        &h,
        ".gemini/settings.json",
        r#"{"mcpServers":{"brain":{"command":"brain"}}}"#,
    );
    assert_eq!(guarded(&h), ["Gemini CLI: pasted secrets are not guarded"]);
}

/// TOML writes numbers JSON has none for.
#[test]
fn a_codex_config_with_a_number_json_cannot_hold_is_read() {
    let h = Home::new();
    h.init();
    put(
        &h,
        ".codex/config.toml",
        "# brain\na = nan\nb = -inf\nc = 1979-05-27\n[mcp_servers.other]\ncommand = \"x\"\n",
    );
    assert_eq!(guarded(&h), Vec::<String>::new());
}
