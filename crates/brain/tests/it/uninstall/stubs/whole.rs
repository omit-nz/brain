//! An install by brain.pkg's own script and every `brain connect`, then an uninstall: no file of
//! brain's is left but its records, and every other file is as it was. And each thing a later
//! release than 0.14.1 leaves, on its own.

use std::collections::BTreeMap;
use std::process::Command;

use super::*;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Every file and link under `root` but what is under `except`: a file's bytes, a link's target.
pub(super) fn tree(root: &Path, except: &[PathBuf]) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let kind = path.symlink_metadata().unwrap();
            if except.contains(&path) {
                continue;
            } else if kind.is_dir() {
                folders.push(path);
            } else if kind.is_symlink() {
                let to = fs::read_link(&path).unwrap();
                found.insert(path, to.into_os_string().into_encoded_bytes());
            } else {
                let bytes = fs::read(&path).unwrap();
                found.insert(path, bytes);
            }
        }
    }
    found
}

pub(super) fn script(path: &Path, body: &str) {
    put(path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A person's home with no `BRAIN_HOME`, where brain.pkg puts brain, and stubs of the AI tools
/// that keep what they are told, each as the real one does.
pub(super) struct Person {
    pub(super) h: Home,
    pub(super) tools: tempfile::TempDir,
    launchctl: Stub,
}

impl Person {
    pub(super) fn new() -> Person {
        Person::in_home(Home::new())
    }

    pub(super) fn in_home(h: Home) -> Person {
        let p = Person {
            h,
            tools: tempfile::tempdir().unwrap(),
            launchctl: Stub::new(),
        };
        let kept = p.tools.path().join("kept");
        fs::create_dir_all(&kept).unwrap();
        let (kept, home) = (kept.display(), p.user().display().to_string());
        // The word after `--` is the program a server runs.
        let program = "while [ $# -gt 0 ] && [ \"$1\" != -- ]; do shift; done; echo \"$2\"";
        for name in ["claude", "codex"] {
            let server = format!("{kept}/{name}.server");
            script(
                &p.tools.path().join(name),
                &format!(
                    "case \"$1 $2 $3\" in\n\
                     'mcp add '*) ({program}) > '{server}' ;;\n\
                     'mcp remove '*) /bin/rm -f '{server}' ;;\n\
                     'mcp get '*) [ -e '{server}' ] || {{ echo 'No MCP server named brain' >&2; exit 1; }}\n\
                     echo \"  Command: $(/bin/cat '{server}')\" ;;\n\
                     'plugin marketplace add') echo \"$4\" > '{kept}/market' ;;\n\
                     'plugin marketplace remove') /bin/rm -f '{kept}/market' ;;\n\
                     'plugin marketplace list') [ ! -e '{kept}/market' ] || \
                     printf '  \u{276f} brain\\n    Source: Directory (\u{201c}%s\u{201d})\\n' \"$(/bin/cat '{kept}/market')\" ;;\n\
                     esac"
                ),
            );
        }
        // Both keep their servers in a JSON file beside the person's own.
        let servers = |file: &str| {
            format!(
                "add) /bin/cp '{file}' '{kept}/before'\n\
                 printf '{{\"mcpServers\":{{\"mine\":{{\"command\":\"/mine\"}},\"brain\":{{\"command\":\"%s\"}}}}}}' \"$exe\" > '{file}' ;;\n\
                 remove) [ ! -e '{kept}/before' ] || /bin/mv '{kept}/before' '{file}' ;;"
            )
        };
        let settings = servers(&format!("{home}/.gemini/settings.json"));
        script(
            &p.tools.path().join("gemini"),
            &format!(
                "for exe; do [ \"$last\" != brain ] || break; last=$exe; done\ncase \"$2\" in\n{settings}\nesac"
            ),
        );
        let config = servers(&format!("{home}/.gemini/config/mcp_config.json"))
            .replace("before", "agy.before");
        let plugins = format!("{home}/.gemini/config/plugins");
        script(
            &p.tools.path().join("agy"),
            &format!(
                "exe=$({program})\ncase \"$1 $2\" in\n\
                 'plugin install') /bin/mkdir -p '{plugins}'; /bin/cp -R \"$3\" '{plugins}/brain' ;;\n\
                 'plugin uninstall') /bin/rm -r '{plugins}/brain' ;;\n\
                 mcp*) case \"$2\" in\n{config}\nesac ;;\nesac"
            ),
        );
        p
    }

    pub(super) fn user(&self) -> &Path {
        self.h.user.path()
    }

    /// Where brain keeps its data, and its config, for a person with no `BRAIN_HOME`.
    pub(super) fn folders(&self) -> (PathBuf, PathBuf) {
        if cfg!(target_os = "macos") {
            let all = self
                .user()
                .join("Library/Application Support/nz.omit.brain");
            (all.clone(), all)
        } else {
            (
                self.user().join(".local/share/brain"),
                self.user().join(".config/brain"),
            )
        }
    }

    pub(super) fn brain(&self, args: &[&str]) -> assert_cmd::Command {
        let mut c = self.h.brain();
        c.env_remove("BRAIN_HOME")
            .env("PATH", self.tools.path())
            .env("BRAIN_AGY", self.tools.path().join("agy"))
            .env("BRAIN_LAUNCHCTL", self.launchctl.path())
            .env("BRAIN_TEST_TERMINAL", "1")
            .env("BRAIN_TEST_UNINSTALL", "1")
            .env("BRAIN_TEST_SECRETS", "1")
            .args(args);
        c
    }

    pub(super) fn runs(&self, args: &[&str]) {
        let out = self.brain(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", said(&out));
    }

    /// What brain.pkg leaves: the program, and what its script does after.
    pub(super) fn install(&self) {
        let exe = self.folders().0.join("bin/brain-current/brain");
        // It answers Antigravity's hook as brain does, which connecting asks of it.
        script(&exe, "echo '{}'");
        let pkg = format!("{REPO}/pkg/scripts/postinstall");
        let out = Command::new("/bin/sh")
            .arg(pkg)
            .env("HOME", self.user())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        // The script links to where a Mac has brain.
        let link = self.user().join(".local/bin/brain");
        fs::remove_file(&link).unwrap();
        symlink(&exe, link).unwrap();
    }

    fn login_item(&self) {
        let exe = self.folders().0.join("bin/brain-current/brain");
        let file = self.user().join("Library/LaunchAgents/nz.omit.brain.plist");
        put(
            &file,
            &brain_platform::service::plist(&exe, Path::new("/log"), None),
        );
        self.launchctl.loads(&file, &exe);
    }
}

/// The rule: install then uninstall leaves no brain file and every other file.
#[test]
fn an_uninstall_leaves_no_file_of_brains_and_every_other() {
    let p = Person::new();
    let (data, config) = p.folders();
    let hooks = "{\n  \"hooks\": {\n    \"SessionStart\": [\n      {\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \"command\": \"/mine hook\"\n          }\n        ]\n      }\n    ]\n  }\n}\n";
    let servers = "{\"mcpServers\":{\"mine\":{\"command\":\"/mine\"}}}";
    for (rel, text) in [
        (".zprofile", "a=1\n"),
        (".zshrc", "b=2\n"),
        ("Documents/brain/return.txt", "mine"),
        (".codex/AGENTS.md", "Reply in French.\n"),
        (".codex/hooks.json", hooks),
        (".codex/config.toml", "model = \"x\"\n"),
        (".gemini/settings.json", servers),
        (".gemini/config/mcp_config.json", servers),
        (".gemini/config/plugins/mine/plugin.json", "{}"),
        ("Library/LaunchAgents/mine.plist", "mine"),
    ] {
        put(&p.user().join(rel), text);
    }
    let before = tree(p.user(), &[]);

    p.install();
    let vault = p.h.vault.path().to_str().unwrap();
    p.runs(&["init", "--me", "riley", "--vault", vault]);
    put(&p.h.vault.path().join("note.md"), "mine");
    for tool in ["claude-code", "codex", "gemini", "antigravity"] {
        p.runs(&["connect", tool]);
    }
    p.login_item();
    // What later use leaves: a key of each kind, the recorder with its notes, and settings a
    // release before this one does not know.
    for (rel, text) in [
        ("test-secrets/Feed/zernio-key", "made-up"),
        ("test-secrets/Team/keys", "made-up"),
        ("test-secrets/Team/ticket", "made-up"),
        ("plugins/meet/brain-meet", "program"),
        ("plugins/meet/notes/call.md", "held"),
    ] {
        put(&data.join(rel), text);
    }
    let file = config.join("config.toml");
    let text = fs::read_to_string(&file).unwrap();
    put(
        &file,
        &format!("{text}\n[feed.zernio]\naccounts = [\"one\"]\n\n[a-later-release]\nkey = 1\n"),
    );
    let installed = [
        "bin",
        "claude-plugin",
        "agy-plugin",
        "plugins/meet/brain-meet",
        "test-secrets",
    ]
    .map(|rel| data.join(rel));
    for ours in &installed {
        assert!(ours.exists(), "{} was never there", ours.display());
    }
    let agents = fs::read_to_string(p.user().join(".codex/AGENTS.md")).unwrap();
    assert!(agents.contains("brain:begin"));
    let notes = tree(p.h.vault.path(), &[]);
    let records = tree(&data, &installed);
    let settings = tree(&config, &installed);

    let out = p.brain(&["uninstall"]).write_stdin("y\n").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let after = tree(p.user(), &[data.clone(), config.clone()]);
    assert_eq!(after, before, "{}", said(&out));
    assert_eq!(tree(&data, &[]), records, "{}", said(&out));
    assert_eq!(tree(&config, &[]), settings, "{}", said(&out));
    assert_eq!(tree(p.h.vault.path(), &[]), notes);
}

/// Nothing of the person's was there: what brain made alone goes whole.
#[test]
fn files_brain_made_go_whole() {
    let p = Person::new();
    let (data, config) = p.folders();
    p.install();
    for tool in ["claude-code", "codex"] {
        p.runs(&["connect", tool]);
    }
    for made in [".zprofile", ".codex/AGENTS.md", ".codex/hooks.json"] {
        assert!(p.user().join(made).exists(), "{made}");
    }
    let out = p.brain(&["uninstall"]).write_stdin("y\n").output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let left = tree(p.user(), &[data.clone(), config]);
    assert!(left.is_empty(), "{left:?}\n{}", said(&out));
    for ours in ["bin", "claude-plugin"] {
        assert!(!data.join(ours).exists(), "{ours}: {}", said(&out));
    }
}

/// The whole of what a tool that keeps its servers in `file` says of brain's.
fn servers(command: &Path) -> String {
    format!(
        "{{\"mcpServers\":{{\"brain\":{{\"command\":\"{}\"}}}}}}",
        command.display()
    )
}

/// A `gemini` and an `agy` that note each call and take the server out of `file`.
fn taking(s: &Installed, program: &str, file: &Path) {
    let calls = s.tools.path().join(format!("{program}.calls"));
    script(
        &s.tools.path().join(program),
        &format!(
            "echo \"$*\" >> '{}'\nif [ \"$1\" = mcp ]; then echo '{{}}' > '{}'; fi",
            calls.display(),
            file.display()
        ),
    );
}

#[test]
fn a_server_of_another_brain_in_gemini_or_antigravity_is_left() {
    for (program, name, file) in [
        ("gemini", "Gemini CLI", ".gemini/settings.json"),
        ("agy", "Antigravity", ".gemini/config/mcp_config.json"),
    ] {
        let s = Installed::new();
        let file = s.h.user.path().join(file);
        taking(&s, program, &file);
        for (command, left) in [(Path::new("/another/brain"), true), (&s.exe(), false)] {
            put(&file, &servers(command));
            let agy = s.tools.path().join("agy");
            let out = s
                .command("empty")
                .env("BRAIN_AGY", agy)
                .write_stdin("y\n")
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", said(&out));
            let line = format!("Left {name}'s brain server");
            assert_eq!(said(&out).contains(&line), left, "{}", said(&out));
            assert_eq!(s.calls(program).contains("remove"), !left);
            put(&s.exe(), "binary");
        }
    }
}

/// With no command to take it out, or a file that cannot be read, brain stays to be run again.
#[test]
fn a_gemini_brain_cannot_deal_with_is_not_done() {
    let s = Installed::new();
    let file = s.h.user.path().join(".gemini/settings.json");
    for (text, says) in [
        (
            servers(&s.exe()),
            "run `gemini mcp remove --scope user brain`, or, if you have removed Gemini CLI",
        ),
        ("{ brain".to_string(), "look at its `brain` server"),
    ] {
        put(&file, &text);
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains(says), "{}", said(&out));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert!(s.exe().exists());
    }
    put(&file, "{ not ours");
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
}

/// Gemini CLI takes comments in its settings, and a file with one and any word of brain's in it
/// stopped every uninstall.
#[test]
fn a_settings_file_with_comments_is_read() {
    let s = Installed::new();
    let file = s.h.user.path().join(".gemini/settings.json");
    taking(&s, "gemini", &file);
    let before = "// mine: \"brain\"\n{ /* a \" b */ \"site\": \"https://brain.example/*\",\n";
    for (servers, ours) in [
        ("\"trusted\": \"/dev/brain\" }".to_string(), false),
        (servers(&s.exe())[1..].to_string(), true),
    ] {
        let text = format!("{before}{servers} // the end");
        put(&file, &text);
        put(&s.exe(), "binary");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(s.calls("gemini").contains("mcp remove"), ours);
        assert_eq!(fs::read_to_string(&file).unwrap() == text, !ours);
        assert!(!s.exe().exists());
    }
}

/// A file that is no JSON even so says where, and what to do about it.
#[test]
fn a_settings_file_that_is_not_json_says_how_to_go_on() {
    let s = Installed::new();
    let file = s.h.user.path().join(".gemini/settings.json");
    put(&file, "// one\n{ \"at\": \"/dev/brain\", oops }");
    let out = s.uninstall("y\n");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    for part in [
        "put it right where this says, then run this again",
        "line 2",
    ] {
        assert!(said(&out).contains(part), "{part}: {}", said(&out));
    }
}

/// An Antigravity plugin that runs another program, under the same name.
#[test]
fn another_brains_antigravity_plugin_is_left() {
    let s = Installed::new();
    let hooks =
        s.h.user
            .path()
            .join(".gemini/config/plugins/brain/hooks.json");
    put(&hooks, "{\"command\":\"'/another/brain' hook stop\"}");
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("Left Antigravity's brain plugin"));
    assert!(hooks.exists());
}

/// One that runs this install through the link in `~/.local/bin` is this brain's.
#[test]
fn an_antigravity_plugin_that_runs_brain_through_its_link_goes() {
    let s = Installed::new();
    let plugins = s.h.user.path().join(".gemini/config/plugins");
    let hooks = plugins.join("brain/hooks.json");
    put(
        &hooks,
        &format!(
            "{{\"command\":\"'{}' hook --door antigravity stop\"}}",
            s.link().display()
        ),
    );
    let agy = s.tools.path().join("agy");
    script(
        &agy,
        &format!(
            "[ \"$*\" != 'plugin uninstall brain' ] || /bin/rm -r '{}/brain'",
            plugins.display()
        ),
    );
    let out = s
        .command("empty")
        .env("BRAIN_AGY", agy)
        .write_stdin("y\n")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    let line = "Removed brain's plugin from Antigravity.";
    assert!(said(&out).contains(line), "{}", said(&out));
    assert!(!hooks.exists());
}

/// Two brains' hooks in one file: only those that run this install go.
#[test]
fn another_brains_codex_hooks_are_left() {
    let s = Installed::new();
    let file = s.h.user.path().join(".codex/hooks.json");
    let hook = |exe: &Path| {
        format!(
            "{{\"hooks\":[{{\"type\":\"command\",\"command\":\"'{}' hook --door codex prompt || true\"}}]}}",
            exe.display()
        )
    };
    let theirs = Path::new("/another/brain");
    put(
        &file,
        &format!(
            "{{\"hooks\":{{\"UserPromptSubmit\":[{},{}]}}}}",
            hook(theirs),
            hook(&s.exe())
        ),
    );
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    let left = fs::read_to_string(&file).unwrap();
    assert!(left.contains("/another/brain"), "{left}");
    assert!(!left.contains(&*s.exe().to_string_lossy()), "{left}");
}

/// A hook of this brain's that a person edited: double quotes round the path, or none.
#[test]
fn a_codex_hook_quoted_another_way_is_this_brains() {
    for quote in ["\"", ""] {
        let s = Installed::new();
        let file = s.h.user.path().join(".codex/hooks.json");
        let command = codex_hook(&s.exe()).replace('\'', quote);
        put(&file, &hooks(&[&command]));
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!file.exists(), "{command}: {}", said(&out));
        assert!(
            !said(&out).contains("Left the brain hooks"),
            "{}",
            said(&out)
        );
    }
}

/// With no `brain` server in Codex, the hooks are all that says another brain is there. A hook of
/// the person's own beside them is no brain's, and stays.
#[test]
fn another_brains_codex_hooks_are_said_with_no_server_there() {
    let theirs = Path::new("/another/brain");
    for ours in [false, true] {
        let s = Installed::new();
        put(&s.tools.path().join("codex.gone"), "");
        let file = s.h.user.path().join(".codex/hooks.json");
        let exe = if ours { s.exe() } else { theirs.to_path_buf() };
        let mine = "/mine hook";
        let text = hooks(&[mine, &codex_hook(&exe)]);
        put(&file, &text);
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        let line = format!("Left the brain hooks in {}", file.display());
        assert_eq!(said(&out).contains(&line), !ours, "{}", said(&out));
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        let left = fs::read_to_string(&file).unwrap();
        let kept = if ours { hooks(&[mine]) } else { text };
        assert_eq!(read(&left), read(&kept));
    }
}

/// A person's own quoted word before the program does not hide whose the hook is.
#[test]
fn a_codex_hook_with_a_quoted_word_before_the_program_goes() {
    let s = Installed::new();
    let file = s.h.user.path().join(".codex/hooks.json");
    put(
        &file,
        &format!(
            "{{\"hooks\":{{\"UserPromptSubmit\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":\"MINE='a b' '{}' hook --door codex prompt || true\"}}]}}]}}}}",
            s.exe().display()
        ),
    );
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(!file.exists(), "{}", said(&out));
}

/// A `hooks.json` brain may not write through or cannot read keeps brain, and is left as it is.
#[test]
fn a_codex_hooks_file_brain_cannot_deal_with_is_not_done() {
    for linked in [true, false] {
        let s = Installed::new();
        let file = s.h.user.path().join(".codex/hooks.json");
        let real = s.h.user.path().join("dotfiles/hooks.json");
        let text = if linked {
            let hook = format!("'{}' hook --door codex prompt || true", s.exe().display());
            format!(
                "{{\"hooks\":{{\"UserPromptSubmit\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":\"{hook}\"}}]}}]}}}}"
            )
        } else {
            "{ brain".to_string()
        };
        if linked {
            put(&real, &text);
            symlink(&real, &file).unwrap();
        } else {
            put(&file, &text);
        }
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        for part in [
            "Not done: Codex; look at hooks.json",
            if linked { "is a link" } else { "cannot read" },
        ] {
            assert!(said(&out).contains(part), "{part}: {}", said(&out));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert!(s.exe().exists());
        // What is left of Codex waits for the hooks.
        assert!(!s.calls("codex").contains("mcp remove"), "{}", said(&out));
        let agents = fs::read_to_string(s.agents()).unwrap();
        assert!(agents.contains("brain:begin"), "{}", said(&out));
    }
}

/// Brain's own hooks wait for a word on the server.
#[test]
fn a_codex_that_cannot_say_what_its_server_runs_keeps_its_hooks() {
    let s = Installed::new();
    s.tool("codex", &s.exe(), "'mcp get') exit 2 ;;");
    let file = s.h.user.path().join(".codex/hooks.json");
    let text = hooks(&[&codex_hook(&s.exe())]);
    put(&file, &text);
    let out = s.uninstall("y\n");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("mcp get brain failed"),
        "{}",
        said(&out)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

/// A command a person is told to run works as it is typed, with a space in the program's path.
#[test]
fn a_program_with_a_space_in_its_path_is_quoted_in_what_to_run() {
    let s = Installed::new();
    let apps = s.h.user.path().join("my apps");
    let codex = apps.join("ChatGPT.app/Contents/Resources/codex-cli/bin/codex");
    s.tool("codex", &s.exe(), "'mcp remove') exit 3 ;;");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::rename(s.tools.path().join("codex"), &codex).unwrap();
    let agy = apps.join("agy");
    script(&agy, "exit 3");
    let user = s.h.user.path();
    let server = user.join(".gemini/config/mcp_config.json");
    let plugin = user.join(".gemini/config/plugins/brain/hooks.json");
    put(&plugin, &format!("[\"'{}' hook stop\"]", s.exe().display()));
    for (file, way) in [
        (
            Some(&server),
            format!("run `'{}' mcp remove brain`", agy.display()),
        ),
        (
            None,
            format!("run `'{}' plugin uninstall brain`", agy.display()),
        ),
    ] {
        match file {
            Some(file) => put(file, &servers(&s.exe())),
            None => fs::remove_file(&server).unwrap(),
        }
        let out = s
            .command("empty")
            .env("BRAIN_APPLICATIONS", &apps)
            .env("BRAIN_AGY", &agy)
            .write_stdin("y\n")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains(&way), "{way}: {}", said(&out));
        let way = format!("run `'{}' mcp remove brain`", codex.display());
        assert!(said(&out).contains(&way), "{way}: {}", said(&out));
    }
}

/// Each way Antigravity, or Gemini CLI, can fail to give brain up. `program` is what the tool
/// does, or none where it is not there.
#[test]
fn a_tool_that_does_not_give_brain_up_is_not_done() {
    let gemini = ".gemini/settings.json";
    let server = ".gemini/config/mcp_config.json";
    let plugin = ".gemini/config/plugins/brain/hooks.json";
    for (program, file, says) in [
        (
            None,
            server,
            "mcp remove brain`, or, if you have removed Antigravity",
        ),
        (
            None,
            plugin,
            "plugin uninstall brain`, or, if you have removed Antigravity",
        ),
        (Some("exit 3"), server, "mcp remove brain failed"),
        (Some("exit 3"), plugin, "plugin uninstall brain failed"),
        (Some("exit 0"), server, "still has brain's server"),
        (Some("exit 0"), plugin, "still has brain's plugin"),
        (Some("exit 0"), gemini, "still has brain's server"),
    ] {
        let s = Installed::new();
        let file = s.h.user.path().join(file);
        let text = if file.ends_with("hooks.json") {
            format!("{{\"command\":\"'{}' hook stop\"}}", s.exe().display())
        } else {
            servers(&s.exe())
        };
        put(&file, &text);
        let agy = s.tools.path().join("agy");
        if let Some(does) = program {
            script(&agy, does);
            script(&s.tools.path().join("gemini"), does);
        }
        let out = s
            .command("empty")
            .env("BRAIN_AGY", agy)
            .write_stdin("y\n")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{says}: {}", said(&out));
        assert!(said(&out).contains(says), "{says}: {}", said(&out));
        assert!(!said(&out).contains("from Antigravity."), "{}", said(&out));
        assert!(!said(&out).contains("from Gemini CLI."), "{}", said(&out));
        assert!(file.exists() && s.exe().exists());
    }
}

#[test]
fn antigravity_hooks_that_cannot_be_read_are_not_done() {
    let s = Installed::new();
    let hooks =
        s.h.user
            .path()
            .join(".gemini/config/plugins/brain/hooks.json");
    put(&hooks, "{ brain");
    let out = s.uninstall("y\n");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let part = "Not done: Antigravity; look at its `brain` plugin";
    assert!(said(&out).contains(part), "{}", said(&out));
    assert!(hooks.exists() && s.exe().exists());
}

/// The ChatGPT app's own `codex` connects Codex where none is on PATH, so it disconnects it too.
#[test]
fn the_chatgpt_apps_codex_is_asked_when_none_is_on_path() {
    let s = Installed::new();
    let app =
        s.h.user
            .path()
            .join("apps/ChatGPT.app/Contents/Resources/codex-cli/bin/codex");
    fs::create_dir_all(app.parent().unwrap()).unwrap();
    fs::rename(s.tools.path().join("codex"), &app).unwrap();
    let out = s
        .command("empty")
        .env("BRAIN_APPLICATIONS", s.h.user.path().join("apps"))
        .write_stdin("y\n")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(s.calls("codex").contains("mcp remove brain\n"));
    assert_eq!(fs::read_to_string(s.agents()).unwrap(), "mine\n");
}

#[test]
fn team_syncs_keys_go_and_a_store_that_refuses_counts_only_with_a_team() {
    let s = Installed::new();
    let keys = s.data("test-secrets/Team");
    for item in ["keys", "ticket"] {
        put(&keys.join(item), "made-up");
    }
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("Removed team sync's keys"));
    assert!(!keys.join("keys").exists() && !keys.join("ticket").exists());

    for joined in [false, true] {
        let s = Installed::new();
        fs::create_dir_all(s.data("test-secrets")).unwrap();
        symlink("/nowhere", s.data("test-secrets/Team")).unwrap();
        if joined {
            put(&s.data("sync.db"), "kept");
        }
        let out = s.uninstall("y\n");
        assert_eq!(out.status.success(), !joined, "{}", said(&out));
        let item = said(&out).contains(" item with account ")
            && said(&out).contains("/ticket in Keychain");
        assert_eq!(item, joined, "{}", said(&out));
        assert_eq!(s.exe().exists(), joined);
    }
}

/// A keychain that will not give up the Zernio key keeps the program alone: all else goes, and
/// each other failure is said too.
#[test]
fn a_key_that_cannot_go_stops_only_the_program() {
    for recorder_stuck in [false, true] {
        let s = Installed::new();
        let config = s.h.home.path().join("config/config.toml");
        let text = fs::read_to_string(&config).unwrap();
        put(
            &config,
            &format!("{text}\n[feed.zernio]\naccounts = [\"one\"]\n"),
        );
        let (feed, team) = (s.data("test-secrets/Feed"), s.data("test-secrets/Team"));
        put(&team.join("keys"), "made-up");
        symlink("/nowhere", &feed).unwrap();
        let recorder = s.data("plugins/meet/brain-meet");
        put(&recorder, "program");
        let folder = recorder.parent().unwrap();
        let mode = |m| fs::set_permissions(folder, fs::Permissions::from_mode(m)).unwrap();
        if recorder_stuck {
            mode(0o500);
        }
        let out = s.uninstall("y\n");
        mode(0o755);
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("Not done: the Zernio key"),
            "{}",
            said(&out)
        );
        assert!(!team.join("keys").exists(), "{}", said(&out));
        let stuck = format!("Not done: delete {} yourself", recorder.display());
        assert_eq!(
            said(&out).contains(&stuck),
            recorder_stuck,
            "{}",
            said(&out)
        );
        assert_eq!(recorder.exists(), recorder_stuck);
        assert!(s.link().symlink_metadata().is_err(), "{}", said(&out));
        assert_eq!(fs::read_to_string(s.profile()).unwrap(), "a=1\nb=2");
        assert!(s.exe().exists(), "{}", said(&out));
        assert!(said(&out).contains("uninstall` again"), "{}", said(&out));

        fs::remove_file(&feed).unwrap();
        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!s.exe().exists() && !recorder.exists());
    }
}

/// While brain's own link is stuck in `~/.local/bin`, nothing calls it another program.
#[test]
fn a_link_that_cannot_go_leaves_the_path_line_for_the_next_run() {
    let s = Installed::new();
    let folder = s.link().parent().unwrap().to_path_buf();
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let out = s.uninstall("y\n");
    mode(0o755);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let way = format!("Not done: delete {} yourself", s.link().display());
    assert!(said(&out).contains(&way), "{}", said(&out));
    assert!(!said(&out).contains("other programs"), "{}", said(&out));
    assert!(fs::read_to_string(s.profile()).unwrap().contains(PATH_LINE));
    assert!(s.exe().exists(), "{}", said(&out));
    let again = s.uninstall("y\n");
    assert!(again.status.success(), "{}", said(&again));
    assert_eq!(fs::read_to_string(s.profile()).unwrap(), "a=1\nb=2");
}

/// A `brain remote on` that serves this brain is stopped; its key is none, so nothing else goes.
#[test]
fn a_running_remote_is_stopped() {
    let s = Installed::new();
    let mut serving =
        s.h.command()
            .args([
                "remote",
                "on",
                "--url",
                "https://brain.example",
                "--port",
                "0",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
    let held = || brain_platform::fs::Lock::is_held(&s.data("remote.lock"));
    let started = std::time::Instant::now();
    while !held() {
        assert!(serving.try_wait().unwrap().is_none(), "it never served");
        assert!(started.elapsed().as_secs() < 60, "it never served");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = s.uninstall("y\n");
    if held() {
        serving.kill().unwrap();
    }
    let ended = serving.wait().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("no longer reachable remotely"));
    assert!(ended.success());
}

/// The line up to 0.14.1 and the one since, in one profile: an update adds no second, but a
/// person may have put the folder's line back from a copy.
#[test]
fn both_path_lines_go() {
    let s = Installed::new();
    let now = include_str!("../../../../../../pkg/scripts/postinstall")
        .lines()
        .find_map(|line| line.strip_prefix("path_line='")?.strip_suffix('\''))
        .unwrap();
    let like = "export PATH=\"$HOME/.local/bin:$PATH\" # added by me";
    put(
        &s.profile(),
        &format!("a=1\n{PATH_LINE}\n{now}\n{like}\nb=2\n"),
    );
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(
        fs::read_to_string(s.profile()).unwrap(),
        format!("a=1\n{like}\nb=2\n")
    );
}

/// launchd has one brain a person. From a home that is not the account's own, only the job of
/// this very file is unloaded.
#[test]
fn a_brain_in_another_home_leaves_the_accounts_login_item_loaded() {
    let account = tempfile::tempdir().unwrap();
    let gone = account.path().join("Library/LaunchAgents/gone.plist");
    for (loaded, ours) in [(Some(gone), false), (None, false), (Some("".into()), true)] {
        let s = Installed::new();
        let loaded = loaded.map(|file: PathBuf| if ours { s.plist() } else { file });
        match &loaded {
            Some(file) => s.has_loaded(file),
            None => {
                let calls = s.launchctl.path().with_file_name("calls");
                let notes = format!("echo \"$*\" >> '{}'", calls.display());
                script(&s.launchctl.path(), &notes);
            }
        }
        let out = s
            .command("empty")
            .env("BRAIN_TEST_ACCOUNT_HOME", account.path())
            .write_stdin("y\n")
            .output()
            .unwrap();
        let calls = s.launchctl.calls();
        assert!(calls.iter().any(|c| c.starts_with("print ")), "{calls:?}");
        let booted = calls.iter().any(|c| c.starts_with("bootout"));
        assert_eq!(booted, ours, "{loaded:?}: {}", said(&out));
        // With no word of which file is loaded, this one is kept.
        assert_eq!(s.plist().exists(), loaded.is_none(), "{}", said(&out));
        assert_eq!(out.status.success(), loaded.is_some(), "{}", said(&out));
    }
}

/// A login item laid out again, as `plutil` does, still names the brain it is.
#[test]
fn a_login_item_laid_out_again_is_known() {
    for theirs in [true, false] {
        let s = Installed::new();
        let home = if theirs {
            Path::new("/another")
        } else {
            s.h.home.path()
        };
        let text = brain_platform::service::plist(&s.exe(), Path::new("/log"), Some(home));
        let (key, tab) = ("<key>BRAIN_HOME</key>", "\t\t\n");
        assert!(text.contains(key));
        put(&s.plist(), &text.replace(key, &format!("{key}{tab}")));
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(s.plist().exists(), theirs, "{}", said(&out));
    }
}

/// A daemon `brain take-over` started by itself, which no login item and no other command stops.
#[cfg(target_os = "macos")]
#[test]
fn a_daemon_no_login_item_runs_is_ended() {
    let s = Installed::new();
    fs::remove_file(s.plist()).unwrap();
    let mut daemon =
        s.h.command()
            .env("PATH", s.tools.path())
            .env("BRAIN_TEST_SECRETS", "1")
            .arg("daemon")
            .spawn()
            .unwrap();
    let held = || brain_platform::fs::Lock::is_held(&s.data(brain_index::files::DAEMON_LOCK));
    let started = std::time::Instant::now();
    while !held() {
        let ended = daemon.try_wait().unwrap();
        assert!(ended.is_none(), "it ended before it served: {ended:?}");
        if started.elapsed().as_secs() >= 60 {
            daemon.kill().unwrap();
            panic!("it never started");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let out = s.uninstall("y\n");
    // Looked at before this test ends the daemon itself.
    let ran_on = held();
    let _ = daemon.kill();
    daemon.wait().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(!ran_on && !s.exe().exists(), "{}", said(&out));
}
