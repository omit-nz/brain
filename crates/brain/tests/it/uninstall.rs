//! `brain uninstall`, against a made-up home and stubs of `launchctl`, `claude` and `codex`.

#[cfg(not(target_os = "macos"))]
#[test]
fn uninstall_points_to_the_written_steps() {
    let h = super::Home::new();
    let out = h.brain().arg("uninstall").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("docs/install.md"));
}

/// A debug build on every Unix runs these, against stubs: a release build reads no stand-in for the
/// terminal or the keychain. Only a Mac has the `lsof` brain asks for its daemons, so what ends one
/// is tested there alone.
#[cfg(all(unix, debug_assertions))]
mod stubs {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Output;

    use sha2::{Digest, Sha256};

    use crate::Home;
    use crate::service::Stub;

    mod edges;
    mod places;
    mod whole;

    /// brain's entry in `claude plugin marketplace list`: the name, then the folder under it.
    /// Claude Code puts curly quotes round a folder with a space in it, as brain's is on every Mac.
    fn source(folder: &Path) -> String {
        let folder = folder.display().to_string();
        match folder.contains(' ') {
            true => entry(&format!("\u{201c}{folder}\u{201d}")),
            false => entry(&folder),
        }
    }

    fn entry(from: &str) -> String {
        format!("  \u{276f} brain\n    Source: Folder ({from})")
    }

    /// What brain.pkg added up to 0.14.1. `whole` has the line it adds now.
    const PATH_LINE: &str = r#"export PATH="$HOME/.local/bin:$PATH" # added by brain.pkg"#;

    struct Installed {
        h: Home,
        tools: tempfile::TempDir,
        launchctl: Stub,
    }

    impl Installed {
        /// Everything an install and both connects leave, with a note and a record beside them.
        fn new() -> Installed {
            Installed::in_home(Home::new())
        }

        fn in_home(h: Home) -> Installed {
            let s = Installed {
                h,
                tools: tempfile::tempdir().unwrap(),
                launchctl: Stub::new(),
            };
            s.h.init();
            put(&s.exe(), "binary");
            put(&s.h.vault.path().join("note.md"), "mine");
            put(&s.data("record"), "kept");
            put(&s.data("plugins/meet/notes/call.md"), "held");
            for written in [".claude-plugin/marketplace.json", "brain/hooks/hooks.json"] {
                put(&s.data("claude-plugin").join(written), "plugin");
            }
            s.login_item(s.h.home.path());
            s.launchctl.loads(&s.plist(), &s.exe());
            fs::create_dir_all(s.link().parent().unwrap()).unwrap();
            symlink(s.exe(), s.link()).unwrap();
            put(&s.profile(), &format!("a=1\n{PATH_LINE}\nb=2"));
            put(
                &s.agents(),
                "mine\n\n<!-- brain:begin -->\nx\n<!-- brain:end -->\n",
            );
            s.tool("claude", &s.exe(), "");
            s.tool("codex", &s.exe(), "");
            s
        }

        fn data(&self, rel: &str) -> PathBuf {
            self.h.home.path().join("data").join(rel)
        }

        fn exe(&self) -> PathBuf {
            self.data("bin/brain-current/brain")
        }

        fn link(&self) -> PathBuf {
            self.h.user.path().join(".local/bin/brain")
        }

        fn profile(&self) -> PathBuf {
            self.h.user.path().join(".zprofile")
        }

        fn agents(&self) -> PathBuf {
            self.h.user.path().join(".codex/AGENTS.md")
        }

        fn plist(&self) -> PathBuf {
            let agents = self.h.user.path().join("Library/LaunchAgents");
            agents.join("nz.omit.brain.plist")
        }

        fn login_item(&self, brain_home: &Path) {
            let plist =
                brain_platform::service::plist(&self.exe(), Path::new("/log"), Some(brain_home));
            put(&self.plist(), &plist);
        }

        /// A stub of `program` whose `brain` server runs `command` until it is removed; `also`
        /// is a `case` arm tried first.
        fn tool(&self, program: &str, command: &Path, also: &str) {
            let dir = self.tools.path().display();
            let path = self.tools.path().join(program);
            put(
                &path,
                &format!(
                    "#!/bin/sh\necho \"$*\" >> '{dir}/{program}.calls'\n\
                     pwd >> '{dir}/{program}.pwd'\n\
                     echo \"${{NO_COLOR-unset}} ${{FORCE_COLOR-unset}} ${{CLICOLOR_FORCE-unset}}\" >> '{dir}/{program}.env'\ncase \"$1 $2\" in\n{also}\n\
                     'mcp get') if [ -e '{dir}/{program}.gone' ]; then echo 'No MCP server named brain' >&2; exit 1; fi\n\
                     echo '  Command: {}' ;;\n\
                     'mcp remove') : > '{dir}/{program}.gone' ;;\n\
                     'plugin marketplace') if [ \"$3\" = remove ]; then : > '{dir}/{program}.unlisted';\n\
                     elif [ ! -e '{dir}/{program}.unlisted' ]; then echo '{}'; fi ;;\n\
                     esac\nexit 0\n",
                    command.display(),
                    source(&self.data("claude-plugin"))
                ),
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// A `launchctl` that has `loaded` as the login item's file.
        fn has_loaded(&self, loaded: &Path) {
            self.has_loaded_running(Some(loaded), None);
        }

        /// A `launchctl` that says each of the file and the program it is given, as the real one
        /// says both.
        fn has_loaded_running(&self, loaded: Option<&Path>, program: Option<&Path>) {
            let calls = self.launchctl.path().with_file_name("calls");
            let says = |key: &str, value: Option<&Path>| {
                value.map_or(String::new(), |v| {
                    format!("echo '\t{key} = {}'\n", v.display())
                })
            };
            let script = format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\n{}{}",
                calls.display(),
                says("path", loaded),
                says("program", program)
            );
            fs::write(self.launchctl.path(), script).unwrap();
        }

        /// A `launchctl` that has this home's login item loaded and will not unload it.
        fn refuses_to_boot_out(&self) {
            let script = format!(
                "#!/bin/sh\n[ \"$1\" != bootout ] || exit 1\necho '\tpath = {}'\n",
                self.plist().display()
            );
            fs::write(self.launchctl.path(), script).unwrap();
        }

        fn calls(&self, program: &str) -> String {
            let calls = self.tools.path().join(format!("{program}.calls"));
            fs::read_to_string(calls).unwrap_or_default()
        }

        fn uninstall(&self, answer: &str) -> Output {
            self.uninstall_with_keychain(answer, "empty")
        }

        /// No run opens the login keychain: `empty` or `locked` stands in for it.
        fn uninstall_with_keychain(&self, answer: &str, keychain: &str) -> Output {
            self.command(keychain).write_stdin(answer).output().unwrap()
        }

        fn command(&self, keychain: &str) -> assert_cmd::Command {
            self.keychain(keychain);
            let mut c = self.h.brain();
            c.env("PATH", self.tools.path())
                .env("BRAIN_LAUNCHCTL", self.launchctl.path())
                .env("BRAIN_TEST_TERMINAL", "1")
                .env("BRAIN_TEST_UNINSTALL", "1")
                // A file in place of the system's store, which no test opens.
                .env("BRAIN_TEST_SECRETS", "1")
                .arg("uninstall");
            c
        }

        /// `held` is a store with a Zernio key, `locked` one that refuses every call.
        fn keychain(&self, keychain: &str) {
            let secrets = self.data("test-secrets");
            match keychain {
                "held" => put(&secrets.join("Feed/zernio-key"), "made-up"),
                "locked" => symlink("/nowhere", secrets).unwrap(),
                _ => {}
            }
        }

        fn records_are_kept(&self) {
            let read = |p: PathBuf| fs::read_to_string(p).unwrap();
            assert_eq!(read(self.h.vault.path().join("note.md")), "mine");
            assert_eq!(read(self.data("record")), "kept");
            assert_eq!(read(self.data("plugins/meet/notes/call.md")), "held");
            assert!(self.h.home.path().join("config/config.toml").exists());
        }
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A hook command of Codex's that runs `exe`, as brain writes it.
    fn codex_hook(exe: &Path) -> String {
        format!("'{}' hook --door codex prompt || true", exe.display())
    }

    /// A `hooks.json` that runs `commands` at a prompt.
    fn hooks(commands: &[&str]) -> String {
        let entry = |command: &&str| serde_json::json!({"hooks": [{"type": "command", "command": command}]});
        let all: Vec<_> = commands.iter().map(entry).collect();
        serde_json::json!({"hooks": {"UserPromptSubmit": all}}).to_string()
    }

    fn said(out: &Output) -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    #[test]
    fn without_a_yes_nothing_is_removed() {
        let s = Installed::new();
        for answer in ["n\n", "\n", ""] {
            let out = s.uninstall(answer);
            assert!(out.status.success(), "{}", said(&out));
            assert!(said(&out).contains("Nothing was removed."));
            let home = s.h.home.path().display();
            for line in [
                "brain uninstall removes:".to_string(),
                "brain no longer stops a secret you paste into Claude Code".to_string(),
                format!("brain's program files in {home}/data/bin and"),
                format!("brain's records and data in {home}/data\n"),
                format!("its settings in {home}/config and"),
                format!("run `BRAIN_HOME='{home}' brain memory trim undo` first"),
            ] {
                assert!(said(&out).contains(&line), "{line}: {}", said(&out));
            }
        }
        let piped =
            s.h.brain()
                .env("PATH", s.tools.path())
                .env("BRAIN_TEST_UNINSTALL", "1")
                .arg("uninstall")
                .write_stdin("y\n")
                .output()
                .unwrap();
        assert!(said(&piped).contains("run it in a terminal"));
        assert!(s.exe().exists() && s.plist().exists() && s.link().exists());
        assert!(s.calls("claude").is_empty() && s.launchctl.calls().is_empty());
    }

    #[test]
    fn a_yes_removes_each_thing_keeps_the_records_and_runs_twice() {
        let s = Installed::new();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.plist().exists());
        assert!(
            s.launchctl
                .calls()
                .iter()
                .any(|c| c.starts_with("bootout "))
        );
        let claude = s.calls("claude");
        assert!(
            claude.contains("mcp remove --scope user brain\n"),
            "{claude}"
        );
        assert!(
            claude.contains("plugin uninstall brain@brain\n"),
            "{claude}"
        );
        assert!(
            claude.contains("plugin marketplace remove brain\n"),
            "{claude}"
        );
        assert!(s.calls("codex").contains("mcp remove brain\n"));
        assert_eq!(fs::read_to_string(s.agents()).unwrap(), "mine\n");
        assert!(s.link().symlink_metadata().is_err());
        assert_eq!(fs::read_to_string(s.profile()).unwrap(), "a=1\nb=2");
        assert!(!s.data("bin").exists() && !s.data("claude-plugin").exists());
        s.records_are_kept();

        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!said(&again).contains("Removed "), "{}", said(&again));
        s.records_are_kept();
    }

    #[test]
    fn a_failed_step_keeps_the_program_so_it_can_run_again() {
        let s = Installed::new();
        let dir = s.tools.path().display();
        for program in ["claude", "codex"] {
            let once = format!(
                "'mcp remove') if [ ! -e '{dir}/{program}.failed' ]; \
                 then : > '{dir}/{program}.failed'; exit 3; fi\n\
                 : > '{dir}/{program}.gone' ;;"
            );
            s.tool(program, &s.exe(), &once);
        }
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        for way in [
            "Not done: Claude Code; run `claude mcp remove --scope user brain`",
            "Not done: Codex; run `codex mcp remove brain`",
        ] {
            assert!(said(&out).contains(way), "{}", said(&out));
        }
        assert!(!said(&out).contains("MCP server from Claude Code"));
        assert!(!s.plist().exists());
        assert!(s.calls("codex").contains("mcp remove brain\n"));
        assert!(s.exe().exists() && s.link().exists());
        assert!(fs::read_to_string(s.profile()).unwrap().contains(PATH_LINE));

        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!s.exe().exists() && s.link().symlink_metadata().is_err());
    }

    #[test]
    fn the_path_line_stays_while_the_folder_holds_another_program() {
        let s = Installed::new();
        put(&s.h.user.path().join(".local/bin/other"), "theirs");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("Kept the PATH line"), "{}", said(&out));
        assert!(fs::read_to_string(s.profile()).unwrap().contains(PATH_LINE));
        assert!(s.link().symlink_metadata().is_err());
    }

    #[test]
    fn claude_missing_with_a_plugin_is_not_done() {
        let s = Installed::new();
        fs::remove_file(s.tools.path().join("claude")).unwrap();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("Not done: Claude Code"));
        assert!(said(&out).contains("if you have removed Claude Code, delete"));
        assert!(!said(&out).contains("mcp remove"), "{}", said(&out));
        assert!(!said(&out).contains("marketplace remove"), "{}", said(&out));
        assert!(s.data("claude-plugin").exists());
    }

    #[test]
    fn codex_missing_with_a_block_fails_every_run() {
        let s = Installed::new();
        fs::remove_file(s.tools.path().join("codex")).unwrap();
        for _ in 0..2 {
            let out = s.uninstall("y\n");
            assert_eq!(out.status.code(), Some(1), "{}", said(&out));
            assert!(said(&out).contains("Not done: Codex"));
            assert!(!said(&out).contains("mcp remove"), "{}", said(&out));
            assert!(
                fs::read_to_string(s.agents())
                    .unwrap()
                    .contains("brain:begin")
            );
        }
    }

    /// Without its block in AGENTS.md, the hooks or the server's own entry say brain is connected.
    /// Nothing goes, since the server cannot.
    #[test]
    fn codex_missing_with_hooks_or_a_server_and_no_block_takes_nothing() {
        for rel in ["hooks.json", "config.toml"] {
            let s = Installed::new();
            fs::remove_file(s.tools.path().join("codex")).unwrap();
            fs::remove_file(s.agents()).unwrap();
            let file = s.h.user.path().join(".codex").join(rel);
            let text = match rel {
                // Through the link, so that only the hook itself says whose it is.
                "hooks.json" => hooks(&[&codex_hook(&s.link())]),
                _ => format!("[mcp_servers.brain]\ncommand = \"{}\"\n", s.exe().display()),
            };
            put(&file, &text);
            for _ in 0..2 {
                let out = s.uninstall("y\n");
                assert_eq!(out.status.code(), Some(1), "{rel}: {}", said(&out));
                let way = "Not done: Codex: codex is not on PATH; put it there";
                assert!(said(&out).contains(way), "{rel}: {}", said(&out));
                assert_eq!(fs::read_to_string(&file).unwrap(), text, "{rel}");
                assert!(s.exe().exists(), "{rel}: {}", said(&out));
            }
        }
    }

    #[test]
    fn neither_tool_and_nothing_connected_succeeds() {
        let s = Installed::new();
        for program in ["claude", "codex"] {
            fs::remove_file(s.tools.path().join(program)).unwrap();
        }
        fs::remove_dir_all(s.data("claude-plugin")).unwrap();
        fs::remove_file(s.agents()).unwrap();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.exe().exists());
        for (name, program) in [("Claude Code", "claude"), ("Codex", "codex")] {
            let line = format!("Could not check {name}: {program} is not on PATH.");
            assert!(said(&out).contains(&line), "{}", said(&out));
        }
        let only = format!("a `brain` server that runs {}", s.exe().display());
        assert!(said(&out).contains(&only), "{}", said(&out));
    }

    #[test]
    fn an_agents_file_that_is_not_all_text_and_holds_no_block_stops_nothing() {
        let s = Installed::new();
        fs::remove_file(s.tools.path().join("codex")).unwrap();
        fs::write(s.agents(), b"mine \xff\n").unwrap();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(fs::read(s.agents()).unwrap(), b"mine \xff\n");
    }

    #[test]
    fn a_mac_with_no_profile_or_no_local_bin_succeeds() {
        for gone in [".zprofile", ".local"] {
            let s = Installed::new();
            let path = s.h.user.path().join(gone);
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
            let out = s.uninstall("y\n");
            assert!(out.status.success(), "{gone}: {}", said(&out));
            assert!(!s.exe().exists());
            let left = fs::read_to_string(s.profile()).unwrap_or_default();
            assert!(!left.contains(PATH_LINE), "{gone}: {left}");
        }
    }

    /// launchd names this home's own file, or one that is gone or none for a job that runs this
    /// brain.
    #[test]
    fn a_login_item_of_this_home_is_unloaded() {
        for file in [
            Some("Library/LaunchAgents/nz.omit.brain.plist"),
            Some("gone.plist"),
            None,
        ] {
            let s = Installed::new();
            let loaded = file.map(|file| s.h.user.path().join(file));
            s.has_loaded_running(loaded.as_deref(), Some(&s.exe()));
            let out = s.uninstall("y\n");
            assert!(out.status.success(), "{}", said(&out));
            assert!(
                said(&out).contains("Removed the login item."),
                "{}",
                said(&out)
            );
            let calls = s.launchctl.calls();
            assert!(calls.iter().any(|c| c.starts_with("bootout ")), "{calls:?}");
        }
    }

    /// The file launchd names is gone, or it names none, so only the program says whose the job is.
    #[test]
    fn a_job_whose_file_is_gone_is_ended_only_where_it_runs_this_brain() {
        let another = Some(Path::new("/another/brain"));
        for (gone, theirs) in [
            (true, another),
            (true, None),
            (false, another),
            (false, None),
        ] {
            let s = Installed::new();
            let file = s.h.user.path().join("gone.plist");
            s.has_loaded_running(gone.then_some(&*file), theirs);
            let out = s.uninstall("y\n");
            let calls = s.launchctl.calls();
            assert!(!calls.iter().any(|c| c.starts_with("bootout")), "{calls:?}");
            let says = match theirs {
                Some(_) => "left running",
                None => "does not say which program",
            };
            assert!(said(&out).contains(says), "{}", said(&out));
            assert_eq!(out.status.success(), theirs.is_some(), "{}", said(&out));
            assert_eq!(s.plist().exists(), theirs.is_none(), "{}", said(&out));
        }
    }

    #[test]
    fn a_claude_server_with_no_command_is_not_sent_to_codex() {
        let s = Installed::new();
        s.tool("claude", &s.exe(), "'mcp get') echo 'brain:' ;;");
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("could not tell whose"),
            "{}",
            said(&out)
        );
        assert!(!said(&out).contains("mcp_servers"), "{}", said(&out));
    }

    #[test]
    fn a_plugin_still_listed_after_removal_is_not_done() {
        let s = Installed::new();
        let also = format!(
            "'plugin marketplace') echo '{}' ;;",
            source(&s.data("claude-plugin"))
        );
        s.tool("claude", &s.exe(), &also);
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("still lists brain's marketplace"),
            "{}",
            said(&out)
        );
        assert!(!said(&out).contains("plugin from Claude Code."));
        assert!(s.data("claude-plugin").exists() && s.exe().exists());
    }

    #[test]
    fn an_mcp_get_that_fails_otherwise_is_not_done() {
        let s = Installed::new();
        s.tool("claude", &s.exe(), "'mcp get') exit 2 ;;");
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("mcp get brain failed"));
        assert!(said(&out).contains("run this again"), "{}", said(&out));
        assert!(said(&out).contains("Removing brain"), "{}", said(&out));
        assert!(!said(&out).contains("mcp remove"), "{}", said(&out));
        assert!(!said(&out).contains("marketplace remove"), "{}", said(&out));
        assert!(!said(&out).contains("from Claude Code."));
        assert!(!s.calls("claude").contains("mcp remove"));
    }

    #[test]
    fn a_server_added_through_the_link_is_ours() {
        let s = Installed::new();
        s.tool("claude", &s.link(), "");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(
            s.calls("claude")
                .contains("mcp remove --scope user brain\n")
        );
    }

    #[test]
    fn a_linked_profile_stays_a_link() {
        let s = Installed::new();
        let real = s.h.user.path().join("dotfiles/zprofile");
        put(&real, &format!("a=1\n{PATH_LINE}\n"));
        fs::remove_file(s.profile()).unwrap();
        symlink(&real, s.profile()).unwrap();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(fs::read_link(s.profile()).unwrap(), real);
        assert_eq!(fs::read_to_string(&real).unwrap(), "a=1\n");
    }

    /// One that is brain's line alone is emptied, where a plain file would go.
    #[test]
    fn a_linked_profile_of_brains_line_alone_is_emptied() {
        let s = Installed::new();
        let real = s.h.user.path().join("dotfiles/zprofile");
        put(&real, &format!("{PATH_LINE}\n"));
        fs::remove_file(s.profile()).unwrap();
        symlink(&real, s.profile()).unwrap();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert_eq!(fs::read_link(s.profile()).unwrap(), real);
        assert_eq!(fs::read_to_string(&real).unwrap(), "");
    }

    #[test]
    fn the_recorder_program_goes_and_its_notes_stay() {
        let s = Installed::new();
        put(&s.data("plugins/meet/brain-meet"), "program");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.data("plugins/meet/brain-meet").exists());
        s.records_are_kept();
    }

    #[test]
    fn a_linked_program_folder_is_not_done() {
        let s = Installed::new();
        let moved = s.h.user.path().join("moved");
        fs::rename(s.data("bin"), &moved).unwrap();
        symlink(&moved, s.data("bin")).unwrap();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("is a link"), "{}", said(&out));
        assert!(
            said(&out).contains("only this brain's programs"),
            "{}",
            said(&out)
        );
        assert!(s.data("bin").symlink_metadata().is_ok() && s.link().exists());
    }

    /// A `bin` that is a file, or that cannot be listed, stops it while all it would go on to take
    /// is still there.
    #[test]
    fn a_program_folder_brain_cannot_look_in_is_said_before_the_rest_goes() {
        for file in [true, false] {
            let s = Installed::new();
            let bin = s.data("bin");
            if file {
                fs::remove_dir_all(&bin).unwrap();
                put(&bin, "mine");
            } else {
                fs::set_permissions(&bin, fs::Permissions::from_mode(0o300)).unwrap();
            }
            let out = s.uninstall_with_keychain("y\n", "held");
            if !file {
                fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
            }
            assert_eq!(out.status.code(), Some(1), "{}", said(&out));
            let way = format!("Not done: look at {}", bin.display());
            assert!(said(&out).contains(&way), "{}", said(&out));
            assert!(
                s.data("test-secrets/Feed/zernio-key").exists(),
                "{}",
                said(&out)
            );
            assert!(s.link().symlink_metadata().is_ok(), "{}", said(&out));
            assert!(fs::read_to_string(s.profile()).unwrap().contains(PATH_LINE));
            assert_eq!(bin.is_file(), file);
        }
    }

    #[test]
    fn a_daemon_still_running_keeps_the_program() {
        let s = Installed::new();
        let lock = s.data(brain_index::files::DAEMON_LOCK);
        drop(brain_platform::fs::Lock::acquire(&lock).unwrap());
        // Open to read only, as no daemon has it: on a Mac the uninstall ends whoever has it open
        // to write and has the word `daemon` on its command line, as `cargo test daemon` does.
        let daemon = fs::File::open(&lock).unwrap();
        daemon.lock().unwrap();
        // `brain stop` would stop the brain this item is for.
        s.login_item(Path::new("/another/brain"));
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("still running"), "{}", said(&out));
        assert!(!said(&out).contains("brain stop"), "{}", said(&out));
        assert!(s.exe().exists());
    }

    /// A login item that stays would only start the daemon again.
    #[test]
    fn a_login_item_that_stays_leaves_its_daemon_running() {
        let s = Installed::new();
        s.refuses_to_boot_out();
        let lock = s.data(brain_index::files::DAEMON_LOCK);
        drop(brain_platform::fs::Lock::acquire(&lock).unwrap());
        // Open to read only, as in `a_daemon_still_running_keeps_the_program`.
        let daemon = fs::File::open(&lock).unwrap();
        daemon.lock().unwrap();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("Not done: the login item"));
        assert!(!said(&out).contains("still running"), "{}", said(&out));
        assert!(s.plist().exists() && s.exe().exists());
    }

    /// Who keeps brain because a tool could not be dealt with keeps its keys.
    #[test]
    fn a_step_that_fails_keeps_the_zernio_key() {
        let s = Installed::new();
        s.tool("claude", &s.exe(), "'mcp get') exit 2 ;;");
        let out = s.uninstall_with_keychain("y\n", "held");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(!said(&out).contains("Zernio key from"), "{}", said(&out));
        assert!(s.data("test-secrets/Feed/zernio-key").exists());
    }

    #[test]
    fn an_update_under_way_keeps_the_program() {
        let s = Installed::new();
        let lock = s.data("bin").join(brain::update::UPDATE_LOCK);
        let held = brain_platform::fs::Lock::acquire(&lock).unwrap();
        let out = s.uninstall_with_keychain("y\n", "held");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("`brain update` is running"));
        assert!(s.exe().exists() && lock.exists() && s.link().exists());
        assert!(s.data("test-secrets/Feed/zernio-key").exists());
        // The update would start the daemon and write the plugin again behind it.
        assert!(said(&out).contains("nothing was removed"), "{}", said(&out));
        assert!(s.plist().exists() && s.launchctl.calls().is_empty());
        assert!(s.calls("claude").is_empty() && s.calls("codex").is_empty());

        drop(held);
        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!s.data("bin").exists(), "{}", said(&again));
    }

    /// The login item is the first thing to go.
    #[test]
    fn no_update_can_start_once_the_first_thing_goes() {
        let s = Installed::new();
        let (asked, go) = (s.tools.path().join("asked"), s.tools.path().join("go"));
        let script = format!(
            "#!/bin/sh\n: > '{}'\n{}\necho '\tpath = {}'\n",
            asked.display(),
            crate::until_there(&go),
            s.plist().display()
        );
        fs::write(s.launchctl.path(), script).unwrap();
        let lock = s.data("bin").join(brain::update::UPDATE_LOCK);
        let (out, held) = std::thread::scope(|scope| {
            let uninstall = scope.spawn(|| s.uninstall("y\n"));
            while !asked.exists() && !uninstall.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let held = brain_platform::fs::Lock::is_held(&lock);
            put(&go, "");
            (uninstall.join().unwrap(), held)
        });
        assert!(asked.exists() && out.status.success(), "{}", said(&out));
        assert!(held, "{}", said(&out));
    }

    /// brain-meet holds the lock in a call's folder until its note is written.
    #[test]
    fn a_call_being_recorded_stops_the_uninstall_before_it_starts() {
        let s = Installed::new();
        let program = s.data("plugins/meet/brain-meet");
        put(&program, "program");
        let call = s.data("plugins/meet/work/a-call/lock");
        let held = brain_platform::fs::Lock::acquire(&call).unwrap();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(said(&out).contains("nothing was removed"), "{}", said(&out));
        assert!(program.exists() && s.exe().exists() && s.plist().exists());
        assert!(s.calls("claude").is_empty() && s.launchctl.calls().is_empty());

        // A call that was never written up is a record, and holds nothing.
        drop(held);
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!program.exists() && call.exists());
    }

    #[test]
    fn an_agent_that_is_not_loaded_is_still_deleted() {
        let s = Installed::new();
        // The stub answers `print` as not loaded after a `bootout`.
        let out = std::process::Command::new(s.launchctl.path())
            .arg("bootout")
            .status()
            .unwrap();
        assert!(out.success());
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.plist().exists());
        let calls = s.launchctl.calls();
        assert!(
            !calls.iter().any(|c| c.starts_with("bootout ")),
            "{calls:?}"
        );
    }

    #[test]
    fn a_login_item_loaded_from_another_home_keeps_running() {
        let s = Installed::new();
        let theirs = s.h.user.path().join("theirs.plist");
        put(&theirs, "theirs");
        s.has_loaded(&theirs);
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("left running"), "{}", said(&out));
        assert!(!s.plist().exists() && theirs.exists());
        let calls = s.launchctl.calls();
        assert!(
            calls.len() == 1 && calls[0].starts_with("print "),
            "{calls:?}"
        );
    }

    #[test]
    fn a_late_failure_keeps_the_program_so_it_can_run_again() {
        let s = Installed::new();
        let mode = |m| fs::set_permissions(s.profile(), fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("Not done: ~/.zprofile"),
            "{}",
            said(&out)
        );
        let again = format!(
            "run `BRAIN_HOME='{}' '{}' uninstall` again",
            s.h.home.path().display(),
            s.exe().display()
        );
        assert!(said(&out).contains(&again), "{}", said(&out));
        let only = "delete it only if nothing else is in ~/.local/bin";
        assert!(said(&out).contains(only), "{}", said(&out));
        assert!(s.exe().exists());

        mode(0o644);
        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!s.exe().exists());
    }

    #[test]
    fn a_server_added_by_name_is_ours() {
        let s = Installed::new();
        symlink(s.exe(), s.tools.path().join("brain")).unwrap();
        s.tool("claude", Path::new("brain"), "");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(
            s.calls("claude")
                .contains("mcp remove --scope user brain\n")
        );
    }

    /// A server set for one folder alone answers ahead of the user's own only from that folder.
    #[test]
    fn the_ai_tools_are_run_from_a_folder_with_no_scope() {
        let s = Installed::new();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        for program in ["claude", "codex"] {
            let pwd = s.tools.path().join(format!("{program}.pwd"));
            let ran_in = fs::read_to_string(pwd).unwrap();
            assert!(ran_in.lines().all(|folder| folder == "/"), "{ran_in}");
        }
    }

    #[test]
    fn a_server_turned_off_is_not_called_anothers() {
        let s = Installed::new();
        s.tool("codex", &s.exe(), "'mcp get') echo 'brain (disabled)' ;;");
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        let exe = s.exe().display().to_string();
        for part in [
            "turned off",
            "[mcp_servers.brain]",
            "config.toml",
            &exe,
            "then turn it off again",
        ] {
            assert!(said(&out).contains(part), "{part}: {}", said(&out));
        }
        assert!(!said(&out).contains("another program"), "{}", said(&out));
        assert!(!said(&out).contains("mcp remove brain"), "{}", said(&out));
        assert!(s.exe().exists());
    }

    #[test]
    fn a_server_with_a_url_is_left() {
        let s = Installed::new();
        s.tool(
            "claude",
            &s.exe(),
            "'mcp get') echo '  URL: https://example.test' ;;",
        );
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(
            said(&out).contains("it runs another program"),
            "{}",
            said(&out)
        );
        assert!(!s.calls("claude").contains("mcp remove"));
    }

    #[test]
    fn a_removal_that_leaves_the_server_is_not_done() {
        for (program, name) in [("claude", "Claude Code"), ("codex", "Codex")] {
            let s = Installed::new();
            s.tool(program, &s.exe(), "'mcp remove') ;;");
            let out = s.uninstall("y\n");
            assert_eq!(out.status.code(), Some(1), "{}", said(&out));
            assert!(said(&out).contains("still has"), "{}", said(&out));
            let removed = format!("Removed brain's MCP server from {name}");
            assert!(!said(&out).contains(&removed), "{}", said(&out));
            assert!(!said(&out).contains("mcp remove"), "{}", said(&out));
            assert!(s.exe().exists());
            if program == "codex" {
                let exe = s.exe().display().to_string();
                for part in ["[mcp_servers.brain]", "config.toml", &exe] {
                    assert!(said(&out).contains(part), "{part}: {}", said(&out));
                }
            }
        }
    }

    #[test]
    fn another_brains_plugin_is_never_in_the_advice() {
        let s = Installed::new();
        s.tool("claude", Path::new("x"), "'plugin marketplace') exit 3 ;;");
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("get `claude plugin marketplace list` working"),
            "{}",
            said(&out)
        );
        for removal in ["mcp remove", "marketplace remove", "plugin uninstall"] {
            assert!(!said(&out).contains(removal), "{}", said(&out));
        }
    }

    #[test]
    fn a_plugin_folder_that_cannot_go_is_named() {
        let s = Installed::new();
        s.tool(
            "claude",
            Path::new("x"),
            "'plugin marketplace') echo 'Directory (/other)' ;;",
        );
        let folder = s.data("claude-plugin");
        let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
        mode(0o500);
        let out = s.uninstall("y\n");
        mode(0o700);
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        let way = format!("delete brain's files in {} yourself", folder.display());
        assert!(said(&out).contains(&way), "{}", said(&out));
        for removal in ["mcp remove", "marketplace remove", "plugin uninstall"] {
            assert!(!said(&out).contains(removal), "{}", said(&out));
        }
    }

    #[test]
    fn a_plugin_that_will_not_go_says_how_to_take_it_out() {
        let s = Installed::new();
        let also = format!(
            "'plugin marketplace') [ \"$3\" = list ] || exit 3; echo '{}' ;;",
            source(&s.data("claude-plugin"))
        );
        s.tool("claude", &s.exe(), &also);
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("`claude plugin marketplace remove brain`"),
            "{}",
            said(&out)
        );
        assert!(!said(&out).contains("mcp remove"), "{}", said(&out));
        assert!(s.data("claude-plugin").exists() && s.exe().exists());
    }

    #[test]
    fn a_block_brain_cannot_take_out_says_which_lines() {
        let s = Installed::new();
        put(&s.agents(), "<!-- brain:begin -->\nx\n");
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("Not done: Codex; look at AGENTS.md"),
            "{}",
            said(&out)
        );
        assert!(s.exe().exists());
    }

    #[test]
    fn a_keychain_that_cannot_be_opened_is_named_and_stops_nothing() {
        let s = Installed::new();
        let out = s.uninstall_with_keychain("y\n", "locked");
        assert!(out.status.success(), "{}", said(&out));
        let data = s.h.home.path().join("data");
        let hash = Sha256::digest(data.to_string_lossy().as_bytes());
        let hex: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
        let item = format!("nz.omit.brain.feed item with account zernio-key.{hex} ");
        assert!(said(&out).contains(&item), "{}", said(&out));
        assert!(!s.exe().exists());
    }

    #[test]
    fn a_leftover_that_cannot_go_keeps_the_program() {
        let s = Installed::new();
        let stuck = s.data("bin/.brain-new.stuck");
        put(&stuck.join("file"), "x");
        let mode = |m| fs::set_permissions(&stuck, fs::Permissions::from_mode(m)).unwrap();
        mode(0o500);
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        // The leftover itself is named, not `bin`, which holds the program too.
        let way = format!("delete {} yourself", stuck.display());
        assert!(said(&out).contains(&way), "{}", said(&out));
        assert!(s.exe().exists());
        mode(0o700);
        let again = s.uninstall("y\n");
        assert!(again.status.success(), "{}", said(&again));
        assert!(!s.exe().exists());
    }

    #[test]
    fn with_no_program_left_it_does_not_say_to_run_it() {
        let s = Installed::new();
        fs::remove_file(s.exe()).unwrap();
        fs::set_permissions(s.profile(), fs::Permissions::from_mode(0o000)).unwrap();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("some of brain is still here"),
            "{}",
            said(&out)
        );
        assert!(!said(&out).contains("uninstall` again"), "{}", said(&out));
    }

    /// The everyday install: no `BRAIN_HOME` here or in the login item.
    #[test]
    fn the_default_brain_removes_its_own_login_item() {
        let s = Installed::new();
        let plist = brain_platform::service::plist(&s.exe(), Path::new("/log"), None);
        put(&s.plist(), &plist);
        let launchctl = brain_platform::service::Launchctl {
            program: s.launchctl.path(),
            home: s.h.user.path().to_path_buf(),
            account_home: Some(s.h.user.path().to_path_buf()),
            brain_home: None,
        };
        let found = launchctl.uninstall().unwrap();
        assert!(matches!(found, brain_platform::service::LoginItem::Removed));
        assert!(!s.plist().exists());
        assert!(!s.launchctl.calls().is_empty());
    }

    /// A brain run with no `BRAIN_HOME`, against an item written for one that has it.
    #[test]
    fn the_default_brain_leaves_another_brains_login_item() {
        let s = Installed::new();
        s.login_item(Path::new("/another/brain"));
        let launchctl = brain_platform::service::Launchctl {
            program: s.launchctl.path(),
            home: s.h.user.path().to_path_buf(),
            account_home: Some(s.h.user.path().to_path_buf()),
            brain_home: None,
        };
        let found = launchctl.uninstall().unwrap();
        assert!(matches!(
            found,
            brain_platform::service::LoginItem::Anothers
        ));
        assert!(s.plist().exists() && s.launchctl.calls().is_empty());
    }

    /// The other way round: a brain with a `BRAIN_HOME`, against the everyday install's item.
    #[test]
    fn a_brain_with_a_home_of_its_own_leaves_the_default_brains_login_item() {
        let s = Installed::new();
        let plist = brain_platform::service::plist(&s.exe(), Path::new("/log"), None);
        put(&s.plist(), &plist);
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("belongs to another brain"));
        assert_eq!(fs::read_to_string(s.plist()).unwrap(), plist);
        assert!(s.launchctl.calls().is_empty(), "{:?}", s.launchctl.calls());
    }

    /// The item is taken away while launchd is asked, and what launchd has loaded is gone too.
    #[test]
    fn two_login_items_that_are_not_there_are_not_one() {
        let s = Installed::new();
        let gone = s.h.user.path().join("gone.plist");
        s.has_loaded(&gone);
        let script = fs::read_to_string(s.launchctl.path()).unwrap();
        let takes = format!("{script}/bin/rm -f '{}'\n", s.plist().display());
        fs::write(s.launchctl.path(), takes).unwrap();
        let out = s.uninstall("y\n");
        let calls = s.launchctl.calls();
        assert!(calls.iter().any(|c| c.starts_with("print ")), "{calls:?}");
        assert!(
            !calls.iter().any(|c| c.starts_with("bootout")),
            "{}",
            said(&out)
        );
        assert!(!s.plist().exists());
    }

    #[test]
    fn a_bootout_that_fails_leaves_the_login_item() {
        let s = Installed::new();
        s.refuses_to_boot_out();
        let out = s.uninstall("y\n");
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        assert!(
            said(&out).contains("Not done: the login item"),
            "{}",
            said(&out)
        );
        let only = format!(
            "delete it only if it runs this brain, {}",
            s.exe().display()
        );
        assert!(said(&out).contains(&only), "{}", said(&out));
        assert!(!said(&out).contains("brain stop"), "{}", said(&out));
        assert!(s.plist().exists() && s.exe().exists());
    }

    /// Every folder that is not brain's, inside its folders, beside them and outside its home.
    #[test]
    fn folders_that_are_not_brains_survive() {
        let s = Installed::new();
        let outside = tempfile::tempdir().unwrap();
        let mine = [
            ("in bin", s.data("bin/tax/return.pdf")),
            ("a file in bin", s.data("bin/notes.txt")),
            ("in claude-plugin", s.data("claude-plugin/notes/mine.md")),
            (
                "in a folder brain writes",
                s.data("claude-plugin/brain/mine.md"),
            ),
            ("beside data", s.h.home.path().join("tax/return.pdf")),
            ("beside bin", s.data("tax/return.pdf")),
            (
                "outside brain's home",
                outside.path().join("tax/return.pdf"),
            ),
            ("in the user's home", s.h.user.path().join("tax/return.pdf")),
        ];
        for (_, path) in &mine {
            put(path, "mine");
        }
        let out = s.uninstall("y\n");
        let deleted: Vec<&str> = mine
            .iter()
            .filter(|(_, path)| !path.exists())
            .map(|(place, _)| *place)
            .collect();
        assert!(deleted.is_empty(), "deleted: {deleted:?}\n{}", said(&out));
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.data("bin/brain-current").exists());
        assert!(
            !s.data("claude-plugin/.claude-plugin").exists()
                && !s.data("claude-plugin/brain/hooks").exists()
        );
        for (folder, left) in [("bin", "notes.txt, tax"), ("claude-plugin", "brain, notes")] {
            let kept = format!(
                "Kept {}: brain's own files are gone from it, and these stay: {left}",
                s.data(folder).display()
            );
            assert!(said(&out).contains(&kept), "{kept}: {}", said(&out));
        }
    }

    /// An older release, and what an update or an install that stopped part way leaves.
    #[test]
    fn every_release_folder_goes_with_the_bin_folder() {
        let s = Installed::new();
        for left in [
            "brain-0.13.2/brain",
            "brain-1.0.0-rc.1/brain",
            ".tmpAb12Cd/brain-1.0.0/brain",
            ".brain-new.x1y2z3/old/brain",
            "update.lock",
        ] {
            put(&s.data("bin").join(left), "release");
        }
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(!s.data("bin").exists(), "{}", said(&out));
    }

    /// Names close to a release folder's, a file with one's name and a link with one's name.
    #[test]
    fn what_only_looks_like_a_release_stays() {
        let s = Installed::new();
        let like = ["brain-notes/a", ".tmpmine/a", ".tmpmy-doc/a", "brain-9.9.9"];
        for name in like {
            put(&s.data("bin").join(name), "mine");
        }
        let elsewhere = s.h.user.path().join("elsewhere");
        put(&elsewhere.join("a"), "mine");
        symlink(&elsewhere, s.data("bin/brain-8.8.8")).unwrap();
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        for name in like {
            assert!(s.data("bin").join(name).exists(), "{name}: {}", said(&out));
        }
        assert!(s.data("bin/brain-8.8.8").symlink_metadata().is_ok());
    }

    /// Colour codes in a list would hide brain's marketplace while its folder is deleted.
    #[test]
    fn the_ai_tools_are_asked_for_no_colour() {
        let s = Installed::new();
        let out = s
            .command("empty")
            .env_remove("NO_COLOR")
            .env("FORCE_COLOR", "1")
            .env("CLICOLOR_FORCE", "1")
            .write_stdin("y\n")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        for program in ["claude", "codex"] {
            let env = s.tools.path().join(format!("{program}.env"));
            let ran_with = fs::read_to_string(env).unwrap();
            assert!(
                ran_with.lines().all(|line| line == "1 unset unset"),
                "{program}: {ran_with}"
            );
        }
    }

    #[test]
    fn what_is_another_brains_is_left() {
        let s = Installed::new();
        s.login_item(Path::new("/another/brain"));
        let other = s.h.user.path().join("other-brain");
        put(&other, "theirs");
        fs::remove_file(s.link()).unwrap();
        symlink(&other, s.link()).unwrap();
        s.tool(
            "claude",
            &other,
            "'plugin marketplace') echo 'Directory (/other)' ;;",
        );
        s.tool("codex", &other, "");
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("belongs to another brain"));
        assert!(said(&out).contains("shows none from"), "{}", said(&out));
        assert!(s.plist().exists());
        assert_eq!(fs::read_link(s.link()).unwrap(), other);
        let left = format!("Left ~/.local/bin/brain: it links to {}", other.display());
        assert!(said(&out).contains(&left), "{}", said(&out));
        assert!(fs::read_to_string(s.profile()).unwrap().contains(PATH_LINE));
        assert!(!s.calls("claude").contains("remove"));
        assert!(!s.calls("codex").contains("remove"));
        assert!(
            fs::read_to_string(s.agents())
                .unwrap()
                .contains("brain:begin")
        );
    }
}
