//! The login item calls against a stub of the system's tool that answers as each test needs.

/// Windows has no login item yet: nothing is written or called, and a restart finds nothing.
#[cfg(windows)]
#[test]
fn windows_has_no_login_item_yet() {
    use std::io::ErrorKind;
    use std::path::Path;

    use brain_platform::service::{HOW_TO_START, Item, Service};

    let home = tempfile::tempdir().unwrap();
    let items = Service {
        program: home.path().join("no-tool"),
        home: home.path().to_path_buf(),
        brain_home: None,
    };
    for item in [Item::Daemon, Item::Tray] {
        let started = items.start(item, Path::new("brain"), Path::new("log"));
        for refused in [started, items.stop(item)] {
            assert_eq!(refused.unwrap_err().kind(), ErrorKind::Unsupported);
        }
        assert!(!items.restart_if_loaded(item).unwrap());
    }
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    assert_eq!(HOW_TO_START, "run brain daemon in a terminal");
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::path::{Path, PathBuf};

    use brain_platform::service::{Item, Service};

    /// A shell script that adds each call's arguments as a line to `calls`, then runs `body`,
    /// which finds its own files in the folder it runs from.
    struct Stub {
        dir: tempfile::TempDir,
    }

    impl Stub {
        fn new(body: &str) -> Stub {
            let stub = Stub {
                dir: tempfile::tempdir().unwrap(),
            };
            stub.answers(body);
            stub
        }

        fn answers(&self, body: &str) {
            use std::os::unix::fs::PermissionsExt;
            let script = self.program();
            let text = format!("#!/bin/sh\ncd \"${{0%/*}}\"\necho \"$*\" >> calls\n{body}\n");
            fs::write(&script, text).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn program(&self) -> PathBuf {
            self.dir.path().join("stub")
        }

        /// The person's own login items, kept in the stub's folder.
        fn items(&self) -> Service {
            Service {
                program: self.program(),
                home: self.dir.path().join("home"),
                brain_home: None,
            }
        }

        /// The calls since the last time this was asked.
        fn calls(&self) -> Vec<String> {
            let file = self.dir.path().join("calls");
            let calls = fs::read_to_string(&file).unwrap_or_default();
            let _ = fs::remove_file(&file);
            calls.lines().map(|l| l.trim_end().to_string()).collect()
        }

        fn start(&self, item: Item) -> std::io::Result<()> {
            fs::create_dir_all(self.dir.path().join("home")).unwrap();
            self.items()
                .start(item, Path::new("brain"), Path::new("log"))
        }
    }

    /// launchd keeps an agent loaded once it has ended, so loaded is not running.
    #[cfg(target_os = "macos")]
    #[test]
    fn launchd_starts_no_tray_the_person_quit() {
        for (state, item, restarts) in [
            ("running", Item::Tray, true),
            ("not running", Item::Tray, false),
            // Between a crash and its next start, a daemon is restarted at once.
            ("spawn scheduled", Item::Daemon, true),
        ] {
            let stub = Stub::new("exit 0");
            stub.start(item).unwrap();
            stub.answers(&format!(
                "[ \"$1\" != print ] || printf 'gui/501/x = {{\\n\\tstate = {state}\\n}}\\n'"
            ));
            stub.calls();
            let restarted = stub.items().restart_if_loaded(item).unwrap();
            assert_eq!(restarted, restarts, "{item:?} {state}");
            let calls = stub.calls();
            let started = calls.iter().any(|c| c.starts_with("kickstart"));
            assert_eq!(started, restarts, "{calls:?}");
        }
    }

    /// Output that does not say the tray's state is not taken for a tray the person quit.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_tray_whose_state_launchd_does_not_say_is_an_error() {
        for printed in [
            "",
            "x = {\\n\\tgroup = {\\n\\t\\tstate = active\\n\\t}\\n}\\n",
        ] {
            let stub = Stub::new("exit 0");
            stub.start(Item::Tray).unwrap();
            stub.answers(&format!("[ \"$1\" != print ] || printf '{printed}'"));
            stub.calls();
            let failed = stub.items().restart_if_loaded(Item::Tray);
            let said = failed.unwrap_err().to_string();
            assert!(said.contains("gave no state"), "{said}");
            let calls = stub.calls();
            assert!(calls.iter().all(|c| c.starts_with("print ")), "{calls:?}");
        }
    }

    /// `is-active` exits 3 for a unit that is not active and 4 for one that is not there. Any
    /// other failure is not an answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_unit_that_cannot_be_asked_after_is_said() {
        let stub = Stub::new("exit 0");
        stub.start(Item::Daemon).unwrap();
        stub.calls();
        for code in [3, 4] {
            stub.answers(&format!("[ \"$2\" != is-active ] || exit {code}"));
            assert!(!stub.items().restart_if_loaded(Item::Daemon).unwrap());
            assert_eq!(stub.calls().len(), 1, "{code}");
        }
        stub.answers("echo 'Failed to connect to bus' >&2\nexit 1");
        let failed = stub.items().restart_if_loaded(Item::Daemon);
        let said = failed.unwrap_err().to_string();
        assert!(said.contains("Failed to connect to bus"), "{said}");
    }

    /// What systemd 255 answers: `is-active` exits 3 and prints `activating` for a daemon that
    /// waits to be started again after a crash, and `failed` for one it gave up on. Both are
    /// wanted. One the person stopped is `inactive`, and a tray that is not active stays so.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_daemon_that_crashed_is_restarted() {
        for (state, item, restarts) in [
            ("activating", Item::Daemon, true),
            ("failed", Item::Daemon, true),
            ("inactive", Item::Daemon, false),
            ("activating", Item::Tray, false),
            ("failed", Item::Tray, false),
        ] {
            let stub = Stub::new("exit 0");
            stub.start(item).unwrap();
            stub.answers(&format!(
                "[ \"$2\" = is-active ] || exit 0\ncase \"$*\" in *--quiet*) ;; *) echo {state} ;; esac\nexit 3"
            ));
            stub.calls();
            let restarted = stub.items().restart_if_loaded(item).unwrap();
            assert_eq!(restarted, restarts, "{state} {item:?}");
            let calls = stub.calls();
            let again = calls.iter().any(|c| c.starts_with("--user restart"));
            assert_eq!(again, restarts, "{calls:?}");
        }
    }

    /// No command starts the tray, so what is said of one names none.
    #[test]
    fn what_is_said_of_the_tray_names_no_command() {
        let fails = "case \"$*\" in kickstart* | *restart*) exit 5 ;; print*) printf '\\tstate = running\\n' ;; esac";
        for (item, command) in [(Item::Daemon, true), (Item::Tray, false)] {
            let stub = Stub::new("exit 0");
            stub.start(item).unwrap();
            stub.calls();
            let scratch = Service {
                brain_home: Some(stub.dir.path().join("scratch")),
                ..stub.items()
            };
            let said = scratch.stop(item).unwrap_err().to_string();
            assert!(said.contains("belongs to another brain"), "{said}");
            assert_eq!(said.contains("`brain daemon`"), command, "{said}");
            assert_eq!(said.contains('`'), command, "{said}");
            assert!(stub.calls().is_empty());

            stub.answers(fails);
            let failed = stub.items().restart_if_loaded(item).unwrap_err();
            let said = failed.to_string();
            assert_eq!(said.contains("`brain start`"), command, "{said}");
            assert_eq!(said.contains("next login"), !command, "{said}");

            #[cfg(target_os = "macos")]
            {
                stub.answers("[ \"$1\" != bootstrap ] || exit 5");
                let said = stub.start(item).unwrap_err().to_string();
                assert!(said.contains("outside your desktop login"), "{said}");
                assert_eq!(said.contains("`brain start`"), command, "{said}");
            }
        }
    }
}
