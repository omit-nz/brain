//! The doors: `brain connect claude-code` and `brain connect codex` register the installed brain
//! through each tool's own `mcp` command, and the Claude Desktop extension's copy hands over to
//! the installed brain. Each test runs with PATH holding only a stub of the tool, so the real one
//! is never found.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::Home;
use super::mcp::Mcp;

/// What every "not installed" message tells a person to do: the package on macOS, the script
/// elsewhere.
const HOW_TO_INSTALL: &str = if cfg!(target_os = "macos") {
    "install brain from brain.pkg"
} else {
    "install brain with scripts/install.sh"
};

/// An executable shell script at `path`.
pub(super) fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The install's `brain`, which here only writes its arguments to `argv` beside it.
pub(super) fn install(h: &Home) -> PathBuf {
    let exe = h.home.path().join("data/bin/brain-current/brain");
    let argv = h.home.path().join("argv");
    script(&exe, &format!("echo \"$@\" > '{}'", argv.display()));
    exe
}

/// A folder holding a stub of `program` that appends each call's arguments to `calls` beside it.
pub(super) fn stub(program: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let calls = dir.path().join("calls");
    script(
        &dir.path().join(program),
        &format!("echo \"$@\" >> '{}'", calls.display()),
    );
    dir
}

fn connect_to(
    h: &Home,
    path: &Path,
    home: &Path,
    tool: &str,
    more: &[&str],
) -> std::process::Output {
    h.brain()
        .env("PATH", path)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .args(["connect", tool])
        .args(more)
        .output()
        .unwrap()
}

fn connect(h: &Home, path: &Path, home: &Path) -> std::process::Output {
    connect_to(h, path, home, "claude-code", &[])
}

#[test]
fn connect_registers_the_installed_brain_for_claude_code() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            "mcp remove --scope user brain".to_string(),
            format!(
                "mcp add --scope user brain -- {} mcp --door claude-code",
                exe.display()
            ),
            "plugin marketplace remove brain".to_string(),
            format!("plugin marketplace add {}", plugin(&h).display()),
            "plugin install brain@brain".to_string(),
        ]
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Claude Code can now search your brain; start a new session."
    );
}

#[test]
fn installed_names_the_bundle_binary() {
    let h = Home::new();
    install(&h);
    let inside = h
        .home
        .path()
        .join("data/bin/brain-current/Brain.app/Contents/MacOS/brain");
    script(&inside, "exit 0");
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    connect(&h, stub.path(), home.path());
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    let added = format!(
        "mcp add --scope user brain -- {} mcp --door claude-code",
        inside.display()
    );
    assert!(calls.lines().any(|line| line == added), "{calls}");
}

/// The plugin `connect` staged: the shared folder of a brain not yet set up, else the one folder
/// of the caller it pinned.
fn plugin(h: &Home) -> PathBuf {
    let root = h.home.path().join("data/claude-plugin");
    if root.join(".claude-plugin").is_dir() {
        return root;
    }
    let mut own: Vec<PathBuf> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(own.len() <= 1, "{own:?}");
    own.pop().unwrap_or(root)
}

fn json(path: PathBuf) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap()
}

fn command(h: &Home, event: &str) -> String {
    json(plugin(h).join("brain/hooks/hooks.json"))["hooks"][event][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn connect_installs_the_plugin_beside_the_mcp_server() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    // A second connect rewrites the same folder.
    assert!(connect(&h, stub.path(), home.path()).status.success());
    assert!(connect(&h, stub.path(), home.path()).status.success());
    let version = env!("CARGO_PKG_VERSION");
    let market = json(plugin(&h).join(".claude-plugin/marketplace.json"));
    assert_eq!(market["name"], "brain");
    assert_eq!(market["plugins"][0]["name"], "brain");
    assert_eq!(market["plugins"][0]["source"], "./brain");
    let manifest = json(plugin(&h).join("brain/.claude-plugin/plugin.json"));
    assert_eq!(manifest["name"], "brain");
    assert_eq!(manifest["version"], version);
    for (event, point) in [
        ("SessionStart", "session-start"),
        ("UserPromptSubmit", "prompt"),
        ("Stop", "stop"),
        ("SessionEnd", "session-end"),
        ("PostToolUse", "post-write"),
    ] {
        let expected = format!("'{}' hook {point} || true", exe.display());
        assert_eq!(command(&h, event), expected);
    }
    let hooks = json(plugin(&h).join("brain/hooks/hooks.json"));
    assert_eq!(hooks["hooks"]["PostToolUse"][0]["matcher"], "Write|Edit");
    let skill = fs::read_to_string(plugin(&h).join("brain/skills/brain/SKILL.md")).unwrap();
    assert!(skill.starts_with("---\nname: brain\n"), "{skill}");
    assert!(
        skill.contains("The brain MCP server's instructions say how to search"),
        "{skill}"
    );
    assert!(!skill.contains("\n- "), "{skill}");
    let setup = fs::read_to_string(plugin(&h).join("brain/commands/setup.md")).unwrap();
    let runs = format!("'{}' setup --auto", exe.display());
    assert!(
        setup.contains(&runs) && !setup.contains("{{brain}}"),
        "{setup}"
    );
}

#[test]
fn a_failed_plugin_install_says_the_hooks_are_not_connected() {
    let h = Home::new();
    install(&h);
    let stub = tempfile::tempdir().unwrap();
    script(
        &stub.path().join("claude"),
        "case \"$1 $2\" in 'plugin install') exit 3;; esac",
    );
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("can search your brain, but the hooks are not connected"),
        "{said}"
    );
}

/// The macOS data folder is under `Application Support`.
#[test]
fn the_hook_command_runs_from_a_path_with_a_space() {
    let h = Home {
        home: tempfile::Builder::new()
            .prefix("brain home ")
            .tempdir()
            .unwrap(),
        vault: tempfile::tempdir().unwrap(),
        user: tempfile::tempdir().unwrap(),
        floors: false,
    };
    let exe = install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    let ran = std::process::Command::new("/bin/sh")
        .args(["-c", &command(&h, "UserPromptSubmit")])
        .status()
        .unwrap();
    assert!(ran.success());
    let argv = fs::read_to_string(h.home.path().join("argv")).unwrap();
    assert_eq!(argv.trim(), "hook prompt");
    assert!(exe.exists());
}

#[test]
fn connect_refuses_a_path_the_shell_would_break_on() {
    let h = Home {
        home: tempfile::Builder::new()
            .prefix("o'brien ")
            .tempdir()
            .unwrap(),
        vault: tempfile::tempdir().unwrap(),
        user: tempfile::tempdir().unwrap(),
        floors: false,
    };
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("single quote"));
    assert!(!plugin(&h).exists());
}

#[test]
fn connect_waits_for_the_config_lock() {
    let h = Home::new();
    install(&h);
    h.init();
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    h.run(&["memory", "unfollow"]);
    let config = h.home.path().join("config");
    let held = brain_platform::fs::Lock::acquire(&config.join("config.lock")).unwrap();
    let mut child = h
        .command()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--index"])
        .arg(folder.path())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_none(), "it did not wait");
    drop(held);
    assert!(child.wait().unwrap().success());
    let saved = fs::read_to_string(config.join("config.toml")).unwrap();
    assert!(saved.contains("off = true"), "{saved}");
}

#[test]
fn connect_refuses_without_an_install() {
    let h = Home::new();
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(HOW_TO_INSTALL),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!stub.path().join("calls").exists(), "claude was never run");
}

#[test]
fn connect_writes_no_file() {
    let h = Home::new();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn a_copy_outside_the_install_hands_over_to_the_installed_brain() {
    let h = Home::new();
    install(&h);
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-desktop", "--hand-over"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read_to_string(h.home.path().join("argv"))
            .unwrap()
            .trim(),
        "mcp --door claude-desktop"
    );
}

#[test]
fn a_hand_over_passes_over_a_bundle_that_does_not_run() {
    let h = Home::new();
    let root = install(&h);
    let current = root.parent().unwrap();
    script(&current.join("Brain.app/Contents/MacOS/brain"), "exit 1");
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-desktop", "--hand-over"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read_to_string(h.home.path().join("argv"))
            .unwrap()
            .trim(),
        "mcp --door claude-desktop"
    );
}

#[test]
fn hand_over_without_an_install_says_how_to_install() {
    let h = Home::new();
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-desktop", "--hand-over"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!("brain is not installed on this computer; {HOW_TO_INSTALL}, then run brain setup")
    );
}

#[test]
fn the_mcpb_manifest_names_the_hand_over() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mcpb/manifest.json");
    let m: serde_json::Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(m["server"]["type"], "binary");
    assert_eq!(m["server"]["entry_point"], "server/brain");
    let args = m["server"]["mcp_config"]["args"].as_array().unwrap();
    assert_eq!(args.last().unwrap(), "--hand-over");
    assert_eq!(
        m["compatibility"]["platforms"],
        serde_json::json!(["darwin"])
    );
}

/// A stub of `program` that writes each argument on its own line to `calls`, and exits 1 when
/// its second argument is `fail` (`add` or `remove`).
pub(super) fn failing_on(program: &str, fail: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let calls = dir.path().join("calls");
    script(
        &dir.path().join(program),
        &format!(
            "for a in \"$@\"; do echo \"$a\"; done >> '{}'\n[ \"$2\" = '{fail}' ] && exit 1\nexit 0",
            calls.display()
        ),
    );
    dir
}

#[test]
fn connect_fails_when_claude_add_fails() {
    let h = Home::new();
    install(&h);
    let stub = failing_on("claude", "add");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("can now search"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("run brain connect claude-code again"), "{err}");
}

#[test]
fn connect_carries_on_when_nothing_was_connected_before() {
    let h = Home::new();
    install(&h);
    let stub = failing_on("claude", "remove");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn connect_names_claude_when_it_is_missing() {
    let h = Home::new();
    install(&h);
    let empty = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, empty.path(), home.path());
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is Claude Code installed"), "{err}");
}

#[test]
fn an_install_path_with_spaces_is_one_argument() {
    let h = Home::new();
    let spaced = h.home.path().join("my brain home");
    let exe = spaced.join("data/bin/brain-current/brain");
    script(&exe, "exit 0");
    let stub = failing_on("claude", "none");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("BRAIN_HOME", &spaced)
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert!(calls.lines().any(|l| l == exe.to_str().unwrap()), "{calls}");
}

#[test]
fn a_hand_over_to_an_install_that_cannot_run_fails() {
    let h = Home::new();
    let exe = h.home.path().join("data/bin/brain-current/brain");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "not a program").unwrap();
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-desktop", "--hand-over"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("starting"), "{err}");
}

#[test]
fn connect_as_registers_the_name() {
    let h = Home::new();
    let exe = install(&h);
    let stub = failing_on("claude", "none");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--as", "office manager"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    let add: Vec<&str> = calls
        .lines()
        .skip_while(|l| *l != "add")
        .take_while(|l| *l != "plugin")
        .collect();
    assert_eq!(
        add,
        [
            "add",
            "--scope",
            "user",
            "brain",
            "--",
            exe.to_str().unwrap(),
            "mcp",
            "--door",
            "claude-code",
            "--as=office manager",
        ]
    );
}

#[test]
fn connect_refuses_a_bad_name_before_running_claude() {
    let h = Home::new();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--as", "two\nlines"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("a name is"));
    assert!(!stub.path().join("calls").exists(), "claude was never run");
}

#[test]
fn a_hand_over_keeps_the_name() {
    let h = Home::new();
    install(&h);
    let out = h
        .brain()
        .args([
            "mcp",
            "--door",
            "claude-desktop",
            "--hand-over",
            "--as",
            "manager",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        fs::read_to_string(h.home.path().join("argv"))
            .unwrap()
            .trim(),
        "mcp --door claude-desktop --as=manager"
    );
}

#[test]
fn connect_as_a_name_starting_with_a_dash_registers_one_word() {
    let h = Home::new();
    install(&h);
    let stub = failing_on("claude", "none");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--as=-manager"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    let before_the_plugin = calls.lines().take_while(|l| *l != "plugin").last();
    assert_eq!(before_the_plugin, Some("--as=-manager"));
}

/// An installed brain from before `hook` exits 2 on it, which Claude Code reads as "block".
#[test]
fn connect_refuses_to_plug_in_a_brain_that_knows_no_hook() {
    let h = Home::new();
    let exe = install(&h);
    script(&exe, "[ \"$1\" = hook ] && exit 2");
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let out = connect(&h, stub.path(), home.path());
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("hooks are not connected"), "{said}");
    assert!(said.contains("brain update"), "{said}");
    assert!(!plugin(&h).exists());
}

/// The binary behind a written plugin can still be replaced by an older one.
#[test]
fn the_hook_command_exits_0_with_a_binary_that_knows_no_hook() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    script(&exe, "exit 2");
    let ran = std::process::Command::new("/bin/sh")
        .args(["-c", &command(&h, "UserPromptSubmit")])
        .status()
        .unwrap();
    assert!(ran.success());
}

#[test]
fn connect_saves_the_indexes_a_session_starts_with() {
    let h = Home::new();
    h.init();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    let memory = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--index"])
        .arg(memory.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let config = || fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    let saved = memory.path().canonicalize().unwrap();
    assert!(
        config().contains(&saved.display().to_string()),
        "{}",
        config()
    );
    // Connecting again without the flag keeps what was named.
    assert!(connect(&h, stub.path(), home.path()).status.success());
    assert!(
        config().contains(&saved.display().to_string()),
        "{}",
        config()
    );
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .args(["connect", "claude-code", "--index", "/no/such/folder"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("/no/such/folder"));
}

/// A command file as `connect` wrote it.
fn written_command(h: &Home, name: &str) -> String {
    fs::read_to_string(plugin(h).join(format!("brain/commands/{name}.md"))).unwrap()
}

fn connected() -> Home {
    let h = Home::new();
    h.init();
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    h
}

#[test]
fn every_tutorial_alias_starts_the_same_tutorial() {
    let h = connected();
    let tutorial = written_command(&h, "tutorial");
    assert!(tutorial.contains("`tutorial` tool"), "{tutorial}");
    // Without a step the tool goes on from where the person was; a model left to choose asks 1.
    assert!(tutorial.contains("with no step"), "{tutorial}");
    for alias in ["walkthrough", "guide"] {
        assert_eq!(written_command(&h, alias), tutorial, "{alias}");
    }
    assert!(written_command(&h, "help").contains("one next step"));
}

#[test]
fn setup_ends_by_starting_the_tutorial() {
    let setup = written_command(&connected(), "setup");
    assert!(setup.contains("`tutorial` tool with step 1"), "{setup}");
    // "That last one" is the sessions question, so nothing is asked between them.
    assert!(
        setup.contains(
            "reads their past Claude Code, Codex and Antigravity sessions. Say with that last one"
        ),
        "{setup}"
    );
}

/// The check of a written note runs from the plugin, which only `connect` writes.
#[test]
fn status_says_when_the_hooks_were_never_connected() {
    let h = Home::new();
    h.init();
    let said = "Claude Code hooks are not connected, so notes written by Claude Code are not \
                checked; run `brain connect claude-code`";
    let before = h.run(&["status"]);
    assert!(before.lines().any(|l| l == said), "{before}");
    install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    let after = h.run(&["status"]);
    assert!(!after.contains("hooks are not connected"), "{after}");
}

#[test]
fn the_plugin_starts_a_listener_in_every_session() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("claude");
    let home = tempfile::tempdir().unwrap();
    assert!(connect(&h, stub.path(), home.path()).status.success());
    let monitors = json(plugin(&h).join("brain/monitors/monitors.json"));
    let all = monitors.as_array().unwrap();
    assert_eq!(all.len(), 1);
    let m = all[0].as_object().unwrap();
    assert_eq!(m["name"], "brain");
    assert_eq!(
        m["description"],
        "brain: posts in rooms this session follows"
    );
    assert_eq!(m["command"], format!("'{}' listen", exe.display()));
    // Unset, a monitor starts with every session.
    assert!(!m.contains_key("when"));
}

const CODEX_CAN: &str = "Codex can now search your brain; start a new session.";

/// A connect to Codex with `path` as `PATH` and a home of its own.
fn connect_codex(h: &Home, path: &Path, more: &[&str]) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    connect_to(h, path, home.path(), "codex", more)
}

/// The ChatGPT desktop app's own `codex` under `home`, as a stub that records each call.
fn app_codex(home: &Path) -> PathBuf {
    let bin = home.join("Applications/ChatGPT.app/Contents/Resources/codex-cli/bin");
    let calls = home.join("app-calls");
    script(
        &bin.join("codex"),
        &format!("echo \"$@\" >> '{}'", calls.display()),
    );
    calls
}

#[test]
fn connect_codex_uses_the_chatgpt_apps_codex_when_none_is_on_path() {
    let h = Home::new();
    install(&h);
    let home = tempfile::tempdir().unwrap();
    let calls = app_codex(home.path());
    let empty = tempfile::tempdir().unwrap();

    let out = connect_to(&h, empty.path(), home.path(), "codex", &[]);

    assert!(out.status.success(), "{}", stderr(&out));
    let added = fs::read_to_string(&calls).unwrap();
    assert!(added.contains("mcp add brain"), "{added}");
    let out = connect_to(&h, empty.path(), home.path(), "codex", &["--remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let removed = fs::read_to_string(&calls).unwrap();
    assert!(removed.ends_with("mcp remove brain\n"), "{removed}");
}

#[test]
fn connect_codex_prefers_the_codex_on_path_to_the_apps() {
    let h = Home::new();
    install(&h);
    let home = tempfile::tempdir().unwrap();
    let app = app_codex(home.path());
    let stub = stub("codex");

    let out = connect_to(&h, stub.path(), home.path(), "codex", &[]);

    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert!(calls.contains("mcp add brain"), "{calls}");
    assert!(!app.exists());
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn hook_command(h: &Home, exe: &Path, point: &str) -> String {
    let (exe, home) = (exe.display(), h.home.path().display());
    if std::env::consts::FAMILY == "windows" {
        format!("& '{exe}' hook --door codex {point} --home '{home}'")
    } else {
        format!("'{exe}' hook --door codex {point} --home '{home}' || true")
    }
}

/// `connect codex` with `codex_home` as `CODEX_HOME`, and what it left in `hooks.json` there.
fn connect_codex_hooks(h: &Home, codex_home: &Path) -> (std::process::Output, Option<String>) {
    let stub = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CODEX_HOME", codex_home)
        .args(["connect", "codex"])
        .output()
        .unwrap();
    (out, fs::read_to_string(codex_home.join("hooks.json")).ok())
}

fn entries(file: &str, event: &str) -> Vec<Value> {
    let root: Value = serde_json::from_str(file).unwrap();
    root["hooks"][event].as_array().cloned().unwrap_or_default()
}

#[test]
fn connect_codex_writes_both_hooks_once_however_often_it_runs() {
    let h = Home::new();
    let exe = install(&h);
    let codex = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let (out, file) = connect_codex_hooks(&h, codex.path());
        assert!(out.status.success(), "{}", stderr(&out));
        let file = file.unwrap();
        let start = entries(&file, "SessionStart");
        assert_eq!(start.len(), 1, "{file}");
        assert_eq!(start[0]["matcher"], "startup|resume");
        assert_eq!(
            start[0]["hooks"][0],
            json!({"type": "command", "command": hook_command(&h, &exe, "session-start"), "timeout": 5})
        );
        let prompt = entries(&file, "UserPromptSubmit");
        assert_eq!(prompt.len(), 1, "{file}");
        assert_eq!(
            prompt[0]["hooks"][0]["command"],
            hook_command(&h, &exe, "prompt")
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("Open /hooks in Codex once"));
    }
}

#[test]
fn connect_codex_keeps_the_persons_hooks_and_replaces_an_older_brain() {
    let h = Home::new();
    let exe = install(&h);
    let codex = tempfile::tempdir().unwrap();
    let theirs = json!({"type": "command", "command": "echo mine", "timeout": 9});
    let old = json!({"type": "command", "command": "'/old/place/brain' hook --door codex session-start || true"});
    let before = json!({"hooks": {
        "SessionStart": [
            {"matcher": "startup|resume", "hooks": [theirs, old]},
            {"hooks": [{"type": "command", "command": "'/other/brain.exe' hook --door codex session-start"}]}
        ],
        "Stop": [{"hooks": [theirs]}],
        "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "'/old/brain' hook --door codex prompt"}]}]
    }, "other": [1, 2]});
    fs::write(codex.path().join("hooks.json"), before.to_string()).unwrap();
    let (out, file) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    let start = entries(&file, "SessionStart");
    assert_eq!(start.len(), 2, "{file}");
    assert_eq!(start[0]["hooks"], json!([theirs]));
    assert_eq!(
        start[1]["hooks"][0]["command"],
        hook_command(&h, &exe, "session-start")
    );
    assert_eq!(entries(&file, "Stop"), vec![json!({"hooks": [theirs]})]);
    let prompt = entries(&file, "UserPromptSubmit");
    assert_eq!(prompt.len(), 1, "{file}");
    assert_eq!(
        prompt[0]["hooks"][0]["command"],
        hook_command(&h, &exe, "prompt")
    );
    let root: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(root["other"], json!([1, 2]));
}

#[test]
fn connect_codex_leaves_a_hooks_file_it_cannot_read_and_still_registers_the_server() {
    let h = Home::new();
    install(&h);
    for bad in [
        "not json",
        "[1]",
        "{\"hooks\": []}",
        "{\"hooks\": {\"SessionStart\": 3}}",
    ] {
        let codex = tempfile::tempdir().unwrap();
        fs::write(codex.path().join("hooks.json"), bad).unwrap();
        let (out, file) = connect_codex_hooks(&h, codex.path());
        assert!(out.status.success(), "{bad}: {}", stderr(&out));
        assert_eq!(file.as_deref(), Some(bad));
        assert!(stderr(&out).contains("left it alone"), "{}", stderr(&out));
        assert!(String::from_utf8_lossy(&out.stdout).contains(CODEX_CAN));
    }
}

#[test]
fn connect_codex_keeps_the_order_of_the_persons_keys() {
    let h = Home::new();
    install(&h);
    let codex = tempfile::tempdir().unwrap();
    let before = r#"{"zeta": 1, "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "z", "timeout": 3, "async": true}]}]}, "alpha": 2}"#;
    fs::write(codex.path().join("hooks.json"), before).unwrap();
    let (out, file) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    let kept: Value = serde_json::from_str(&file).unwrap();
    let keys: Vec<&String> = kept.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["zeta", "hooks", "alpha"], "{file}");
    let stop: Vec<&String> = kept["hooks"]["Stop"][0]["hooks"][0]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(stop, ["type", "command", "timeout", "async"], "{file}");
}

#[test]
fn connect_codex_keeps_a_command_that_is_not_brains_and_replaces_one_that_is() {
    let h = Home::new();
    let exe = install(&h);
    let codex = tempfile::tempdir().unwrap();
    let mine = [
        "'/x/mybrain' hook --door codex prompt",
        "'/x/brain-v2' hook --door codex prompt",
        "'/x/brain' hook --door codex prompt --extra",
        "'/x/brain' hook prompt",
        "echo hook --door codex prompt",
        "'/x/brain' hook --door codex session-start",
    ];
    let theirs: Vec<Value> = mine
        .iter()
        .map(|c| json!({"type": "command", "command": c, "timeout": 9}))
        .collect();
    let brains = [
        "'/x/a b/brain' hook --door codex prompt || true",
        "\"C:\\Apps\\brain.exe\" hook --door codex prompt",
        "/usr/bin/brain hook --door codex prompt",
        "~/bin/brain hook --door codex prompt",
        "C:\\Apps\\brain.exe hook --door codex prompt",
        "& 'C:\\Apps\\brain.exe' hook --door codex prompt",
        "/home/\u{e9}mile/.local/bin/brain hook --door codex prompt",
        "BRAIN_HOME=/work/x '/opt/x/brain' hook --door codex prompt",
        "nice /opt/x/brain hook --door codex prompt",
        "nice brain hook --door codex prompt",
        "'brain' hook --door codex prompt || true",
        "& 'brain.exe' hook --door codex prompt",
        "\"brain\" hook --door codex prompt",
        "BRAIN_HOME=/work/x brain hook --door codex prompt",
    ];
    let mut list: Vec<Value> = theirs.iter().map(|t| json!({"hooks": [t]})).collect();
    list.extend(
        brains
            .iter()
            .map(|c| json!({"hooks": [{"type": "command", "command": c}]})),
    );
    list.insert(1, json!({"hooks": []}));
    let before = json!({"hooks": {"UserPromptSubmit": list, "SessionStart": [{"hooks": []}]}});
    fs::write(codex.path().join("hooks.json"), before.to_string()).unwrap();
    let (out, file) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    let after = entries(&file, "UserPromptSubmit");
    // The person's own empty entry stays where it was.
    assert_eq!(after[1], json!({"hooks": []}), "{file}");
    let commands: Vec<&str> = after
        .iter()
        .filter(|e| e["hooks"].as_array().is_some_and(|h| !h.is_empty()))
        .map(|e| e["hooks"][0]["command"].as_str().unwrap())
        .collect();
    let mut want: Vec<String> = mine.iter().map(|c| c.to_string()).collect();
    want.push(hook_command(&h, &exe, "prompt"));
    assert_eq!(commands, want, "{file}");
    assert_eq!(
        entries(&file, "SessionStart")[0],
        json!({"hooks": []}),
        "{file}"
    );
}

#[test]
fn connect_codex_reads_a_hooks_file_that_opens_with_a_byte_order_mark() {
    let h = Home::new();
    let exe = install(&h);
    let codex = tempfile::tempdir().unwrap();
    fs::write(
        codex.path().join("hooks.json"),
        "\u{feff}{\"hooks\": {\"Stop\": [{\"hooks\": []}]}}",
    )
    .unwrap();
    let (out, file) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    assert_eq!(
        entries(&file, "UserPromptSubmit")[0]["hooks"][0]["command"],
        hook_command(&h, &exe, "prompt")
    );
}

/// What cannot be read or written as Codex's hooks leaves the server connected and exits 0.
#[test]
fn connect_codex_leaves_hooks_alone_it_cannot_open_and_says_the_server_is_connected() {
    let h = Home::new();
    install(&h);
    let codex = tempfile::tempdir().unwrap();
    fs::write(codex.path().join("hooks.json"), [0xff, 0xfe, 0x00]).unwrap();
    let (out, _) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains(CODEX_CAN));
    assert_eq!(
        fs::read(codex.path().join("hooks.json")).unwrap(),
        [0xff, 0xfe, 0x00]
    );

    let codex = tempfile::tempdir().unwrap();
    fs::create_dir(codex.path().join("hooks.json")).unwrap();
    let (out, _) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains(CODEX_CAN));
}

#[cfg(unix)]
#[test]
fn connect_codex_leaves_a_codex_home_that_is_a_link_alone() {
    let h = Home::new();
    install(&h);
    let real = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let link = parent.path().join("codex");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    let (out, _) = connect_codex_hooks(&h, &link);
    // The instructions are not written into a linked folder either, so the connect says so.
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("instructions are not added"),
        "{}",
        stderr(&out)
    );
    assert_eq!(fs::read_dir(real.path()).unwrap().count(), 0);
    assert!(stderr(&out).contains(&format!("{} is a link", link.display())));
}

#[test]
fn connect_codex_uses_dot_codex_in_the_home_when_codex_home_is_unset() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let out = connect_to(&h, stub.path(), home.path(), "codex", &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let file = fs::read_to_string(home.path().join(".codex/hooks.json")).unwrap();
    assert_eq!(
        entries(&file, "UserPromptSubmit")[0]["hooks"][0]["command"],
        hook_command(&h, &exe, "prompt")
    );
}

#[test]
fn connect_codex_takes_an_empty_codex_home_as_unset() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CODEX_HOME", "")
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let file = fs::read_to_string(home.path().join(".codex/hooks.json")).unwrap();
    assert_eq!(
        entries(&file, "SessionStart")[0]["hooks"][0]["command"],
        hook_command(&h, &exe, "session-start")
    );
}

#[test]
fn connect_codex_fills_a_blank_hooks_file_and_adds_hooks_beside_a_key_of_the_persons() {
    let h = Home::new();
    let exe = install(&h);
    let blank = tempfile::tempdir().unwrap();
    fs::write(blank.path().join("hooks.json"), "  \n\n").unwrap();
    let (out, file) = connect_codex_hooks(&h, blank.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    assert_eq!(entries(&file, "SessionStart").len(), 1, "{file}");
    assert_eq!(
        entries(&file, "UserPromptSubmit")[0]["hooks"][0]["command"],
        hook_command(&h, &exe, "prompt")
    );

    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("hooks.json"), r#"{"other": 1}"#).unwrap();
    let (out, file) = connect_codex_hooks(&h, other.path());
    assert!(out.status.success(), "{}", stderr(&out));
    let file = file.unwrap();
    let root: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(root["other"], 1, "{file}");
    assert_eq!(entries(&file, "SessionStart").len(), 1, "{file}");
}

#[cfg(unix)]
#[test]
fn connect_codex_leaves_a_linked_hooks_file_alone() {
    let h = Home::new();
    install(&h);
    let codex = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("real.json");
    fs::write(&target, "{}").unwrap();
    std::os::unix::fs::symlink(&target, codex.path().join("hooks.json")).unwrap();
    let (out, _) = connect_codex_hooks(&h, codex.path());
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
    let link = codex.path().join("hooks.json");
    assert!(stderr(&out).contains(&format!("{} is a link", link.display())));
}

#[test]
fn connect_codex_stops_before_hooks_when_the_installed_brain_has_none() {
    let h = Home::new();
    let exe = h.home.path().join("data/bin/brain-current/brain");
    script(&exe, "exit 2");
    let codex = tempfile::tempdir().unwrap();
    let (out, file) = connect_codex_hooks(&h, codex.path());
    assert!(!out.status.success());
    let said = stderr(&out);
    assert!(said.contains("hooks are not connected"), "{said}");
    assert!(said.contains("cause that follows"), "{said}");
    assert!(said.contains("brain update first"), "{said}");
    assert!(file.is_none());
    // The instructions need no hooks of the installed brain, so they are there all the same.
    let block = fs::read_to_string(codex.path().join("AGENTS.md")).unwrap();
    assert!(block.starts_with("<!-- brain:begin -->\n"), "{block}");
}

#[test]
fn connect_registers_the_installed_brain_for_codex() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("codex");
    let out = connect_codex(&h, stub.path(), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            "mcp remove brain".to_string(),
            format!(
                "mcp add brain --env BRAIN_HOME={} -- {} mcp --door other --home {}",
                h.home.path().display(),
                exe.display(),
                h.home.path().display()
            ),
        ]
    );
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .ends_with(CODEX_CAN)
    );
}

#[test]
fn connect_codex_writes_every_folder_variable_codex_would_drop() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("codex");
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("XDG_DATA_HOME", "/data home")
        .env("XDG_CONFIG_HOME", "/config")
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().last().unwrap(),
        format!(
            "mcp add brain --env BRAIN_HOME={} --env XDG_DATA_HOME=/data home --env XDG_CONFIG_HOME=/config -- {} mcp --door other --home {}",
            h.home.path().display(),
            exe.display(),
            h.home.path().display()
        )
    );
}

/// The ChatGPT side of OpenAI's desktop app starts a server without its entry's variables, so the
/// command has to say where the brain is by itself. A path that is not absolute shows it is read.
#[test]
fn mcp_takes_the_brain_folder_from_its_command() {
    let h = Home::new();
    for words in [
        &["mcp", "--home", "not/absolute"][..],
        &["mcp", "--home=not/absolute"],
    ] {
        let out = h
            .brain()
            .env_remove("BRAIN_HOME")
            .args(words)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{words:?}");
        let said = stderr(&out);
        assert!(
            said.contains("BRAIN_HOME must be an absolute path"),
            "{said}"
        );
    }
}

/// The command `connect codex` writes serves the folder it names, and a `--home` that `main` did
/// not apply is refused rather than dropped.
#[test]
fn mcp_takes_an_absolute_brain_folder_and_never_drops_one() {
    let h = Home::new();
    let run = |first: &[&str]| {
        h.brain()
            .env_remove("BRAIN_HOME")
            .args(first)
            .args(["mcp", "--door", "other", "--home"])
            .arg(h.home.path())
            .write_stdin("")
            .output()
            .unwrap()
    };
    // With no client to talk to, a server that got as far as serving says the connection closed.
    let out = run(&[]);
    let said = stderr(&out);
    assert!(said.contains("connection closed"), "{said}");
    let out = run(&["--caller", "nobody"]);
    assert!(!out.status.success());
    let said = stderr(&out);
    assert!(said.contains("--home goes after"), "{said}");
}

/// A folder that cannot be resolved has no callers to check, so a hook that reads the folder from
/// its command says nothing about an unknown one.
#[test]
fn a_hook_takes_the_brain_folder_from_its_command() {
    let h = Home::new();
    let said = |more: &[&str]| {
        let out = h
            .brain()
            .env("BRAIN_FLOORS_ON", "1")
            .args(["hook", "--door", "codex", "--caller", "nobody", "prompt"])
            .args(more)
            .write_stdin("")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
        stderr(&out)
    };
    assert!(said(&[]).contains("not a caller brain knows"));
    let elsewhere = said(&["--home", "not/absolute"]);
    assert!(!elsewhere.contains("not a caller"), "{elsewhere}");
}

#[test]
fn connect_codex_writes_no_env_when_there_is_no_brain_home() {
    let h = Home::new();
    let home = tempfile::tempdir().unwrap();
    let data = if cfg!(target_os = "macos") {
        "Library/Application Support/nz.omit.brain"
    } else {
        ".local/share/brain"
    };
    let exe = home.path().join(data).join("bin/brain-current/brain");
    script(&exe, "");
    let stub = stub("codex");
    let out = h
        .brain()
        .env_remove("BRAIN_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env("HOME", home.path())
        .env("PATH", stub.path())
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().last().unwrap(),
        format!("mcp add brain -- {} mcp --door other", exe.display())
    );
}

#[test]
fn connect_codex_as_registers_the_name() {
    let h = Home::new();
    install(&h);
    for (more, word) in [
        (&["--as", "office manager"][..], "--as=office manager"),
        (&["--as=-manager"][..], "--as=-manager"),
    ] {
        let stub = failing_on("codex", "none");
        let out = connect_codex(&h, stub.path(), more);
        assert!(out.status.success(), "{}", stderr(&out));
        let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
        let home = h.home.path().display().to_string();
        assert!(
            calls.ends_with(&format!("{word}\n--home\n{home}\n")),
            "{calls}"
        );
    }
}

#[test]
fn connect_codex_fails_when_codex_add_fails() {
    let h = Home::new();
    install(&h);
    let stub = failing_on("codex", "add");
    let out = connect_codex(&h, stub.path(), &[]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("can now search"));
    let err = stderr(&out);
    assert!(err.contains("brain is not connected to Codex"), "{err}");
}

#[test]
fn connect_codex_carries_on_when_nothing_was_connected_before() {
    let h = Home::new();
    install(&h);
    let stub = failing_on("codex", "remove");
    let out = connect_codex(&h, stub.path(), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn connect_names_codex_when_it_is_missing() {
    let h = Home::new();
    install(&h);
    let empty = tempfile::tempdir().unwrap();
    let out = connect_codex(&h, empty.path(), &[]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("is Codex or the ChatGPT app installed"),
        "{err}"
    );
}

#[test]
fn connect_codex_refuses_without_an_install() {
    let h = Home::new();
    let stub = stub("codex");
    let out = connect_codex(&h, stub.path(), &[]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains(HOW_TO_INSTALL), "{}", stderr(&out));
    assert!(!stub.path().join("calls").exists(), "codex was never run");
}

#[test]
fn connect_codex_refuses_a_bad_name_before_running_codex() {
    let h = Home::new();
    install(&h);
    let stub = stub("codex");
    let out = connect_codex(&h, stub.path(), &["--as", "two\nlines"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("a name is"), "{}", stderr(&out));
    assert!(!stub.path().join("calls").exists(), "codex was never run");
}

/// Codex and Gemini CLI have no session start hook: the folders named are shown with the first
/// call their MCP server answers.
#[test]
fn connect_saves_the_indexes_a_first_call_shows() {
    for tool in ["codex", "gemini"] {
        let h = Home::new();
        h.init();
        install(&h);
        let memory = tempfile::tempdir().unwrap();
        fs::write(memory.path().join("MEMORY.md"), "- the day rate\n").unwrap();
        let stub = stub(tool);
        let home = tempfile::tempdir().unwrap();
        let index = ["--index", memory.path().to_str().unwrap()];
        let out = connect_to(&h, stub.path(), home.path(), tool, &index);
        assert!(out.status.success(), "{}", stderr(&out));
        let config = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
        let saved = memory.path().canonicalize().unwrap();
        assert!(config.contains(&saved.display().to_string()), "{config}");
        let mut m = Mcp::through(&h, "other", &[], &[]);
        let (first, _) = m.text("room_list", serde_json::json!({}));
        assert!(first.contains("- the day rate"), "{tool}: {first}");
        let missing = ["--index", "/no/such/folder"];
        let out = connect_to(&h, stub.path(), home.path(), tool, &missing);
        assert!(!out.status.success());
        assert!(stderr(&out).contains("/no/such/folder"), "{}", stderr(&out));
    }
}

const GEMINI_CAN: &str = "Gemini CLI can now search your brain; start a new session.";

/// A connect to Gemini CLI with `path` as `PATH` and a home of its own.
fn connect_gemini(h: &Home, path: &Path, more: &[&str]) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    connect_to(h, path, home.path(), "gemini", more)
}

/// `gemini mcp add` defaults to the project, takes no `--`, and its `-e` goes before the name.
#[test]
fn connect_registers_the_installed_brain_for_gemini() {
    let h = Home::new();
    let exe = install(&h);
    let stub = stub("gemini");
    let out = connect_gemini(&h, stub.path(), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        [
            "mcp remove --scope user brain".to_string(),
            format!(
                "mcp add --scope user -e BRAIN_HOME={} brain {} mcp --door other",
                h.home.path().display(),
                exe.display()
            ),
        ]
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), GEMINI_CAN);
}

#[test]
fn connect_gemini_writes_every_folder_variable_and_the_name() {
    let h = Home::new();
    let exe = install(&h);
    let stub = failing_on("gemini", "none");
    let out = h
        .brain()
        .env("PATH", stub.path())
        .env("XDG_DATA_HOME", "/data home")
        .env("XDG_CONFIG_HOME", "/config")
        .args(["connect", "gemini", "--as=-office manager"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let calls = fs::read_to_string(stub.path().join("calls")).unwrap();
    let add: Vec<&str> = calls.lines().skip_while(|l| *l != "add").collect();
    let brain_home = format!("BRAIN_HOME={}", h.home.path().display());
    assert_eq!(
        add,
        [
            "add",
            "--scope",
            "user",
            "-e",
            &brain_home,
            "-e",
            "XDG_DATA_HOME=/data home",
            "-e",
            "XDG_CONFIG_HOME=/config",
            "brain",
            exe.to_str().unwrap(),
            "mcp",
            "--door",
            "other",
            "--as=-office manager",
        ]
    );
}

#[test]
fn connect_gemini_says_what_went_wrong() {
    let h = Home::new();
    let refused = stub("gemini");
    let out = connect_gemini(&h, refused.path(), &[]);
    assert!(stderr(&out).contains(HOW_TO_INSTALL), "{}", stderr(&out));
    install(&h);
    let out = connect_gemini(&h, refused.path(), &["--as", "two\nlines"]);
    assert!(stderr(&out).contains("a name is"), "{}", stderr(&out));
    assert!(
        !refused.path().join("calls").exists(),
        "gemini was never run"
    );

    let empty = tempfile::tempdir().unwrap();
    let out = connect_gemini(&h, empty.path(), &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("is Gemini CLI installed"),
        "{}",
        stderr(&out)
    );

    let failing = failing_on("gemini", "add");
    let out = connect_gemini(&h, failing.path(), &[]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("can now search"));
    assert!(
        stderr(&out).contains("brain is not connected to Gemini CLI"),
        "{}",
        stderr(&out)
    );

    // A first connect has nothing to remove.
    let nothing = failing_on("gemini", "remove");
    let out = connect_gemini(&h, nothing.path(), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn connect_codex_writes_only_the_block_and_the_hooks_file() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let out = connect_to(&h, tool.path(), home.path(), "codex", &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let mut names: Vec<_> = fs::read_dir(home.path().join(".codex"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["AGENTS.md", "hooks.json"]);
    let made: Vec<_> = fs::read_dir(home.path()).unwrap().flatten().collect();
    assert_eq!(made.len(), 1, "{made:?}");
    let text = fs::read_to_string(home.path().join(".codex/AGENTS.md")).unwrap();
    assert!(text.starts_with("<!-- brain:begin -->\n"), "{text}");
    assert!(text.contains("search brain first"), "{text}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("AGENTS.md"));
    assert!(!plugin(&h).exists());
}

#[test]
fn connect_codex_keeps_the_persons_instructions_and_a_second_connect_adds_nothing() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("elsewhere/AGENTS.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "Reply in French.\n").unwrap();
    let run = || {
        h.brain()
            .env("PATH", tool.path())
            .env("HOME", home.path())
            .env("CODEX_HOME", file.parent().unwrap())
            .args(["connect", "codex"])
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    let once = fs::read_to_string(&file).unwrap();
    assert!(
        once.starts_with("Reply in French.\n\n<!-- brain:begin -->"),
        "{once}"
    );
    assert!(run().status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), once);
    assert!(!home.path().join(".codex").exists());
}

#[test]
fn connect_codex_remove_takes_out_the_server_the_block_and_brains_hooks() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".codex/AGENTS.md");
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    let calls = tool.path().join("calls");
    let before = fs::read_to_string(&calls).unwrap();
    let hooks = home.path().join(".codex/hooks.json");
    // The person has a hook of their own beside brain's.
    let mut added: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    let mine = serde_json::json!({"hooks": [{"type": "command", "command": "echo mine"}]});
    added["hooks"]["UserPromptSubmit"]
        .as_array_mut()
        .unwrap()
        .push(mine.clone());
    fs::write(&hooks, added.to_string()).unwrap();
    // The person adds a line of their own after brain's block.
    fs::write(
        &file,
        format!("{}\nMine.\n", fs::read_to_string(&file).unwrap()),
    )
    .unwrap();
    let out = run(&["--remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fs::read_to_string(&file).unwrap(), "Mine.\n");
    let left: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    assert_eq!(
        left["hooks"],
        serde_json::json!({"UserPromptSubmit": [mine]})
    );
    assert_eq!(
        fs::read_to_string(&calls).unwrap(),
        format!("{before}mcp remove brain\n")
    );
    // With no `codex` to run, the rest still goes and the server that may be left is said.
    let none = tempfile::tempdir().unwrap();
    fs::write(&file, "").unwrap();
    assert!(run(&[]).status.success());
    let out = connect_to(&h, none.path(), home.path(), "codex", &["--remove"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("codex mcp list"), "{}", stderr(&out));
    assert!(!file.exists());
    assert!(!fs::read_to_string(&hooks).unwrap().contains("--door codex"));
    // A file that held only the block goes with it.
    fs::write(&file, "").unwrap();
    assert!(run(&[]).status.success());
    assert!(run(&["--remove"]).status.success());
    assert!(!file.exists());
    // Nothing to take out is said, not an error.
    let out = run(&["--remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("holds no brain instructions"));
}

#[test]
fn connect_codex_remove_says_an_unreadable_hooks_file() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(".codex/hooks.json");
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    let whole = fs::read_to_string(&hooks).unwrap();
    let person_edit = whole.trim_end().trim_end_matches('}').to_string() + ",}\n";
    let event_not_a_list = r#"{"hooks": {"UserPromptSubmit": "brain hook --door codex prompt"}}"#;
    for broken in [
        person_edit.as_bytes(),
        event_not_a_list.as_bytes(),
        b"\xff\xfe",
        b"[]",
        br#"{"hooks": []}"#,
    ] {
        fs::write(&hooks, broken).unwrap();
        let out = run(&["--remove"]);
        assert!(!out.status.success());
        assert!(stderr(&out).contains("hooks.json"), "{}", stderr(&out));
        assert!(!String::from_utf8_lossy(&out.stdout).contains("no longer runs brain"));
        assert_eq!(fs::read(&hooks).unwrap(), broken);
    }
}

#[test]
fn connect_codex_remove_leaves_a_linked_hooks_file() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    let real = home.path().join("dotfiles");
    fs::rename(home.path().join(".codex"), &real).unwrap();
    std::os::unix::fs::symlink(&real, home.path().join(".codex")).unwrap();
    let before = fs::read_to_string(real.join("hooks.json")).unwrap();
    let out = run(&["--remove"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("is a link"), "{}", stderr(&out));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("no longer runs brain"));
    assert_eq!(fs::read_to_string(real.join("hooks.json")).unwrap(), before);
    // A linked file with none of brain's hooks needs no edit, so nothing is asked of the person.
    for clean in [r#"{"hooks": {}}"#, "{}", ""] {
        fs::write(real.join("hooks.json"), clean).unwrap();
        let out = run(&["--remove"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(!stderr(&out).contains("hooks.json"), "{}", stderr(&out));
    }
}

#[test]
fn connect_codex_remove_names_a_linked_hooks_file_or_folder() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let codex = home.path().join(".codex");
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    let real = home.path().join("kept-hooks.json");
    fs::rename(codex.join("hooks.json"), &real).unwrap();
    std::os::unix::fs::symlink(&real, codex.join("hooks.json")).unwrap();
    let out = run(&["--remove"]);
    assert!(!out.status.success());
    let linked = format!("{} is a link", codex.join("hooks.json").display());
    assert!(stderr(&out).contains(&linked), "{}", stderr(&out));
    // Not the refusal of the write itself, which names the link too.
    assert!(stderr(&out).contains("by hand"), "{}", stderr(&out));
    fs::remove_file(codex.join("hooks.json")).unwrap();
    fs::rename(&real, codex.join("hooks.json")).unwrap();
    let dotfiles = home.path().join("dotfiles");
    fs::rename(&codex, &dotfiles).unwrap();
    std::os::unix::fs::symlink(&dotfiles, &codex).unwrap();
    let out = run(&["--remove"]);
    let linked = format!("{} is a link", codex.display());
    assert!(stderr(&out).contains(&linked), "{}", stderr(&out));
}

#[test]
fn connect_codex_remove_succeeds_with_no_hooks_file() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(".codex/hooks.json");
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    fs::remove_file(&hooks).unwrap();
    let out = run(&["--remove"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("no longer runs brain"));
    assert!(!hooks.exists());
}

#[test]
fn connect_codex_remove_says_every_failure() {
    let h = Home::new();
    install(&h);
    let home = tempfile::tempdir().unwrap();
    let codex = home.path().join(".codex");
    fs::create_dir_all(&codex).unwrap();
    fs::write(codex.join("AGENTS.md"), "<!-- brain:begin -->\n").unwrap();
    fs::write(codex.join("hooks.json"), "{,}").unwrap();
    let tool = tempfile::tempdir().unwrap();
    script(
        &tool.path().join("codex"),
        "echo 'config is broken' >&2\nexit 3",
    );
    let out = connect_to(&h, tool.path(), home.path(), "codex", &["--remove"]);
    assert!(!out.status.success());
    let said = stderr(&out);
    for part in [
        "brain markers",
        "hooks.json",
        "codex mcp list",
        "config is broken",
    ] {
        assert!(said.contains(part), "no {part:?} in {said}");
    }
}

#[test]
fn connect_codex_remove_keeps_the_order_of_the_persons_events() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(".codex/hooks.json");
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    assert!(run(&[]).status.success());
    let mut added: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    for event in ["Stop", "PreToolUse"] {
        added["hooks"][event] =
            serde_json::json!([{"hooks": [{"type": "command", "command": "echo mine"}]}]);
    }
    fs::write(&hooks, added.to_string()).unwrap();
    assert!(run(&["--remove"]).status.success());
    let left: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    let events: Vec<&String> = left["hooks"].as_object().unwrap().keys().collect();
    assert_eq!(events, ["Stop", "PreToolUse"]);
}

#[test]
fn connect_codex_writes_through_a_linked_agents_md() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let real = home.path().join("dotfiles/codex-agents.md");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    fs::write(&real, "Mine.\n").unwrap();
    let link = home.path().join(".codex/AGENTS.md");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let run = |more: &[&str]| connect_to(&h, tool.path(), home.path(), "codex", more);
    let out = run(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(fs::read_to_string(&real).unwrap().contains("brain:begin"));
    assert!(!real.with_file_name("AGENTS.md").exists());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(run(&["--remove"]).status.success());
    assert_eq!(fs::read_to_string(&real).unwrap(), "Mine.\n");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    // A linked file that held only the block is emptied; the link still reaches its target.
    fs::write(&real, "").unwrap();
    assert!(run(&[]).status.success());
    assert!(run(&["--remove"]).status.success());
    assert_eq!(fs::read_to_string(&real).unwrap(), "");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn connect_codex_names_the_file_when_the_block_cannot_be_added_and_remove_refuses_it_too() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".codex/AGENTS.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let broken = "<!-- brain:end -->\nthen\n<!-- brain:begin -->\n";
    fs::write(&file, broken).unwrap();
    let out = connect_to(&h, tool.path(), home.path(), "codex", &[]);
    assert!(!out.status.success());
    // The hooks need nothing from AGENTS.md, so they are added all the same.
    assert!(home.path().join(".codex/hooks.json").is_file());
    assert!(
        stderr(&out).contains("instructions are not added"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("AGENTS.md"), "{}", stderr(&out));
    let calls = fs::read_to_string(tool.path().join("calls")).unwrap();
    assert!(calls.contains("mcp add brain"), "{calls}");
    let out = connect_to(&h, tool.path(), home.path(), "codex", &["--remove"]);
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), broken);
}

#[test]
fn connect_codex_leaves_an_agents_md_with_broken_markers_alone() {
    let h = Home::new();
    install(&h);
    let tool = stub("codex");
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".codex/AGENTS.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "<!-- brain:begin -->\nhalf a block\n").unwrap();
    let out = connect_to(&h, tool.path(), home.path(), "codex", &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("brain left it alone"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "<!-- brain:begin -->\nhalf a block\n"
    );
}

#[cfg(unix)]
#[test]
fn connect_codex_says_both_when_neither_the_block_nor_the_hooks_can_be_added() {
    let h = Home::new();
    // A folder name that would colour the terminal, so the path in the second message is escaped.
    let brain_home = h.home.path().join("\u{1b}[31mred");
    script(&brain_home.join("data/bin/brain-current/brain"), "exit 2");
    let codex = tempfile::tempdir().unwrap();
    fs::write(codex.path().join("AGENTS.md"), "<!-- brain:begin -->\n").unwrap();
    let tool = stub("codex");
    let out = h
        .brain()
        .env("PATH", tool.path())
        .env("BRAIN_HOME", &brain_home)
        .env("CODEX_HOME", codex.path())
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = stderr(&out);
    assert_eq!(
        said.matches("instructions are not added").count(),
        1,
        "{said}"
    );
    assert_eq!(said.matches("hooks are not connected").count(), 1, "{said}");
    assert!(said.contains("brain update first"), "{said}");
    assert!(!said.contains('\u{1b}'), "{said:?}");
}

/// A real `codex mcp remove` says there was no such server on a first connect.
#[test]
fn connect_codex_says_nothing_of_the_remove() {
    let h = Home::new();
    install(&h);
    let stub = tempfile::tempdir().unwrap();
    script(
        &stub.path().join("codex"),
        "[ \"$2\" = remove ] && echo \"No MCP server named 'brain' found.\" | tee /dev/stderr\nexit 0",
    );
    // `tee` is not on the stub's PATH.
    let path = format!("{}:/usr/bin:/bin", stub.path().display());
    let out = connect_codex(&h, Path::new(&path), &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .ends_with(CODEX_CAN)
    );
    assert!(!stderr(&out).contains("No MCP server"), "{}", stderr(&out));
}

/// An installed `brain` that answers Antigravity's session start probe as this release does.
pub(super) fn install_antigravity_ready(h: &Home) -> PathBuf {
    let exe = h.home.path().join("data/bin/brain-current/brain");
    script(&exe, "echo '{}'");
    exe
}

/// An `agy` that logs its arguments to `calls` and lists `listed` as its plugins.
pub(super) fn agy(dir: &Path, listed: &str) -> PathBuf {
    let calls = dir.join("calls");
    let agy = dir.join("agy");
    script(
        &agy,
        &format!(
            "echo \"$@\" >> '{}'\nif [ \"$2\" = list ]; then echo '{listed}'; fi",
            calls.display()
        ),
    );
    agy
}

pub(super) fn calls(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The Antigravity plugin `connect` staged, as `plugin` does for Claude Code's.
fn staged(h: &Home) -> PathBuf {
    let root = h.home.path().join("data/agy-plugin");
    if root.join("brain").is_dir() {
        return root.join("brain");
    }
    let mut own: Vec<PathBuf> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().path())
        .collect();
    assert!(own.len() <= 1, "{own:?}");
    own.pop().unwrap_or(root).join("brain")
}

pub(super) fn connect_agy(h: &Home, agy: &Path, more: &[&str]) -> std::process::Output {
    h.brain()
        .env("BRAIN_AGY", agy)
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("APPDATA")
        .args(["connect", "antigravity"])
        .args(more)
        .output()
        .unwrap()
}

#[test]
fn connect_antigravity_never_runs_an_agy_it_was_not_pointed_at() {
    let h = Home::new();
    install_antigravity_ready(&h);
    let decoy = tempfile::tempdir().unwrap();
    agy(decoy.path(), "[]");
    let out = h
        .brain()
        .env("PATH", decoy.path())
        .args(["connect", "antigravity"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("agy"));
    assert!(calls(decoy.path()).is_empty());
}

#[test]
fn connect_antigravity_refuses_an_installed_brain_that_prints_nothing_for_its_hooks() {
    let h = Home::new();
    install(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    let out = connect_agy(&h, &agy, &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no Antigravity hooks yet"));
    assert!(calls(dir.path()).is_empty());
}

#[test]
fn connect_antigravity_registers_the_server_and_installs_the_plugin() {
    let h = Home::new();
    let exe = install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    let out = connect_agy(&h, &agy, &[]);
    assert!(out.status.success(), "{out:?}");
    let home = format!("BRAIN_HOME={}", h.home.path().display());
    assert_eq!(
        calls(dir.path()),
        [
            "mcp remove brain".to_string(),
            format!(
                "mcp add -e {home} brain -- {} mcp --door antigravity",
                exe.display()
            ),
            format!("plugin install {}", staged(&h).display()),
        ]
    );
    let manifest = json(staged(&h).join("plugin.json"));
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    let hooks = json(staged(&h).join("hooks.json"));
    let command = hooks["brain"]["PreInvocation"][0]["command"]
        .as_str()
        .unwrap();
    assert_eq!(
        command,
        format!("'{}' hook --door antigravity prompt", exe.display())
    );
    assert!(hooks["brain"].get("PreToolUse").is_none());
    let skill = fs::read_to_string(staged(&h).join("skills/brain/SKILL.md")).unwrap();
    assert!(skill.contains("Conversation ID") && skill.contains("session"));
    // The alias, and a name for the rooms.
    let out = h
        .brain()
        .env("BRAIN_AGY", &agy)
        .args(["connect", "agy", "--as", "gemini"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let last = calls(dir.path()).into_iter().rev().nth(1).unwrap();
    assert!(
        last.ends_with("mcp --door antigravity --as=gemini"),
        "{last}"
    );
}

#[test]
fn connect_antigravity_finds_agy_in_its_installers_folder() {
    let h = Home::new();
    install_antigravity_ready(&h);
    let local = h.user.path().join(".local/bin");
    agy(&local, "[]");
    let out = h
        .brain()
        .env_remove("BRAIN_AGY")
        .env("PATH", "/usr/bin:/bin")
        .args(["connect", "antigravity"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(calls(&local).len(), 3);
}

#[test]
fn status_says_when_antigravity_hooks_are_staged_but_not_installed() {
    let h = Home::new();
    h.init();
    install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    let said = "Antigravity hooks are not connected, so notes written by Antigravity are not \
                checked; run `brain connect antigravity`";
    // The stub installed nothing.
    assert!(h.run(&["status"]).lines().any(|l| l == said));
    // An Antigravity only machine has no Claude Code hooks to be told about.
    assert!(
        !h.run(&["status"])
            .contains("Claude Code hooks are not connected")
    );
    let plugin = h.user.path().join(".gemini/config/plugins/brain");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(plugin.join("hooks.json"), "{}").unwrap();
    assert!(!h.run(&["status"]).contains("hooks are not connected"));
}

/// The plugin as `agy plugin install` leaves it, from what brain staged.
fn installed_copy(h: &Home) -> PathBuf {
    let plugin = h.user.path().join(".gemini/config/plugins/brain");
    for rel in ["plugin.json", "hooks.json", "skills/brain/SKILL.md"] {
        fs::create_dir_all(plugin.join(rel).parent().unwrap()).unwrap();
        fs::copy(staged(h).join(rel), plugin.join(rel)).unwrap();
    }
    plugin
}

fn refresh(h: &Home, agy: &Path, timeout_ms: &str) -> std::process::Output {
    h.brain()
        .env("BRAIN_AGY", agy)
        .env("BRAIN_TEST_AGY_TIMEOUT_MS", timeout_ms)
        .arg("plugin-refresh")
        .output()
        .unwrap()
}

#[test]
fn a_refresh_runs_agy_only_for_a_plugin_that_differs_and_is_listed() {
    let h = Home::new();
    install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let first = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &first, &[]).status.success());
    let before = calls(dir.path()).len();
    // A copy that matches what is staged costs no process.
    let copy = installed_copy(&h);
    assert!(refresh(&h, &first, "5000").status.success());
    assert_eq!(calls(dir.path()).len(), before);
    // One that differs is looked up by name, not by what else it mentions.
    fs::write(copy.join("hooks.json"), "{}").unwrap();
    let other = agy(
        dir.path(),
        r#"[{"name":"other","skills":["brain"],"hooks":["brain"]}]"#,
    );
    assert!(refresh(&h, &other, "5000").status.success());
    assert_eq!(calls(dir.path())[before..], ["plugin list --json"]);
    let listed = agy(dir.path(), r#"[{"name":"brain","version":"0.8.0"}]"#);
    assert!(refresh(&h, &listed, "5000").status.success());
    assert_eq!(
        calls(dir.path())[before + 1..],
        [
            "plugin list --json".to_string(),
            format!("plugin install {}", staged(&h).display()),
        ]
    );
}

#[test]
fn a_refresh_does_not_wait_on_an_agy_that_hangs() {
    let h = Home::new();
    install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let first = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &first, &[]).status.success());
    installed_copy(&h);
    fs::write(
        h.user
            .path()
            .join(".gemini/config/plugins/brain/hooks.json"),
        "{}",
    )
    .unwrap();
    let hung = dir.path().join("hung");
    script(&hung, "exec sleep 30");
    let started = std::time::Instant::now();
    assert!(refresh(&h, &hung, "200").status.success());
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn connect_antigravity_remove_takes_brain_out_and_other_tools_refuse_it() {
    let h = Home::new();
    install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    let before = calls(dir.path()).len();
    assert!(connect_agy(&h, &agy, &["--remove"]).status.success());
    assert_eq!(
        calls(dir.path())[before..],
        ["mcp remove brain", "plugin uninstall brain"]
    );
    assert!(!h.home.path().join("data/agy-plugin").exists());
    let out = h
        .brain()
        .args(["connect", "gemini", "--remove"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("supported only for antigravity"));
}

#[test]
fn a_confined_brain_never_sees_the_runners_codex_folder() {
    let user = tempfile::tempdir().unwrap();
    let c = super::confined(Path::new("brain"), user.path());
    assert!(
        c.get_envs()
            .any(|(key, value)| key == "CODEX_HOME" && value.is_none())
    );
}

/// A connect to Codex and one to Antigravity on a set up brain pin a caller each: the registration
/// and every hook carry it.
#[test]
fn codex_and_antigravity_carry_the_caller_they_were_pinned_as() {
    let h = Home::with_floors();
    h.init();
    let exe = install_antigravity_ready(&h);
    // Codex: the registration, and the hooks Codex runs.
    let tool = stub("codex");
    let codex_home = tempfile::tempdir().unwrap();
    let out = h
        .brain()
        .env("PATH", tool.path())
        .env("CODEX_HOME", codex_home.path())
        .args(["connect", "codex"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let said = fs::read_to_string(tool.path().join("calls")).unwrap();
    let id = said
        .split("--caller ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap()
        .to_string();
    assert_eq!(id.len(), 32, "{said}");
    let hooks = fs::read_to_string(codex_home.path().join("hooks.json")).unwrap();
    assert_eq!(
        hooks
            .matches(&format!("hook --door codex --caller {id}"))
            .count(),
        2,
        "{hooks}"
    );
    // A connect again replaces both entries rather than adding a pair.
    assert!(
        h.brain()
            .env("PATH", tool.path())
            .env("CODEX_HOME", codex_home.path())
            .args(["connect", "codex"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let again = fs::read_to_string(codex_home.path().join("hooks.json")).unwrap();
    assert_eq!(again.matches("hook --door codex").count(), 2, "{again}");
    assert!(!again.contains(&id), "{again}");
    // Antigravity.
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    let call = calls(dir.path());
    let add = call.iter().find(|l| l.starts_with("mcp add")).unwrap();
    assert!(add.contains("mcp --door antigravity --caller "), "{add}");
    let id = add.rsplit(' ').next().unwrap();
    let hooks = json(staged(&h).join("hooks.json"));
    let command = hooks["brain"]["PreInvocation"][0]["command"]
        .as_str()
        .unwrap();
    assert_eq!(
        command,
        format!(
            "'{}' hook --door antigravity --caller {id} prompt",
            exe.display()
        )
    );
    // Both are pinned now, so neither is listed as unpinned.
    assert!(!h.run(&["status"]).contains("unpinned"));
}

/// A refresh brings the Antigravity plugin a pinned connect staged up to date as the same caller.
#[test]
fn a_refresh_writes_a_pinned_antigravity_plugin_again_with_its_caller() {
    let h = Home::with_floors();
    h.init();
    let exe = install_antigravity_ready(&h);
    let dir = tempfile::tempdir().unwrap();
    let agy = agy(dir.path(), "[]");
    assert!(connect_agy(&h, &agy, &[]).status.success());
    let hooks = staged(&h).join("hooks.json");
    let before = fs::read_to_string(&hooks).unwrap();
    assert!(before.contains("--caller "), "{before}");
    fs::write(&hooks, "{}").unwrap();
    assert!(refresh(&h, &agy, "5000").status.success());
    assert_eq!(fs::read_to_string(&hooks).unwrap(), before);
    assert!(before.contains(&exe.display().to_string()));
}
