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
        xdg: Vec::new(),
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
                xdg: Vec::new(),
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

    /// Links and unlinks a unit in the `.wants` folder of the target its `[Install]` names, as
    /// systemd's `enable` and `disable` do.
    #[cfg(target_os = "linux")]
    const LINKS: &str = "units=home/.config/systemd/user\ncase \"$2\" in\nenable)\nwants=$units/$(sed -n 's/^WantedBy=//p' \"$units/$3\").wants\nmkdir -p \"$wants\" && ln -sf \"../$3\" \"$wants/$3\" ;;\ndisable) rm -f \"$units\"/*.wants/\"$4\" ;;\nesac";

    /// As in a shell with no user bus, such as cron's.
    #[cfg(target_os = "linux")]
    const NO_BUS: &str = "echo 'Failed to connect to bus' >&2\nexit 1";

    /// `is-active` exits 3 for a unit that is not active and 4 for one that is not there. Any
    /// other failure is not an answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_unit_that_cannot_be_asked_after_is_said() {
        for item in [Item::Daemon, Item::Tray] {
            let stub = Stub::new(LINKS);
            stub.start(item).unwrap();
            stub.calls();
            for code in [3, 4] {
                stub.answers(&format!("[ \"$2\" != is-active ] || exit {code}"));
                assert!(!stub.items().restart_if_loaded(item).unwrap());
                assert_eq!(stub.calls().len(), 1, "{code}");
            }
            stub.answers(NO_BUS);
            let failed = stub.items().restart_if_loaded(item);
            let said = failed.unwrap_err().to_string();
            assert!(said.contains("Failed to connect to bus"), "{said}");
            // Nothing more is tried on a unit that could not be asked after.
            assert_eq!(stub.calls().len(), 1);
        }
    }

    /// `stop` keeps the unit file, so an update can find one it cannot ask after. Disabled, it is
    /// linked nowhere: the person stopped it, and there is nothing to say.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stopped_unit_that_cannot_be_asked_after_is_left_quietly() {
        for item in [Item::Daemon, Item::Tray] {
            let stub = Stub::new(LINKS);
            stub.start(item).unwrap();
            stub.items().stop(item).unwrap();
            stub.answers(NO_BUS);
            stub.calls();
            let asked = stub.items().restart_if_loaded(item);
            assert!(matches!(asked, Ok(false)), "{item:?} {asked:?}");
            assert_eq!(stub.calls().len(), 1);
        }
    }

    /// Where this system keeps `item` under the stub's home.
    fn item_file(stub: &Stub, item: Item) -> PathBuf {
        let tray = item == Item::Tray;
        stub.items().home.join(if cfg!(target_os = "macos") {
            let tray = if tray { ".tray" } else { "" };
            format!("Library/LaunchAgents/nz.omit.brain{tray}.plist")
        } else {
            let tray = if tray { "-tray" } else { "" };
            format!(".config/systemd/user/brain{tray}.service")
        })
    }

    /// The system's tool refusing to run an item. systemd has linked the unit by then, which
    /// `disable` can only undo while the file is there.
    const NO_LOAD: &str = if cfg!(target_os = "macos") {
        "case \"$1\" in bootstrap) exit 5 ;; esac"
    } else {
        "case \"$2\" in\nrestart) exit 5 ;;\ndisable) ls home/.config/systemd/user >> calls ;;\nesac"
    };

    /// Left, a new file would read as an installed item: a scratch brain's would shut every
    /// other one out, and an update would try to restart it.
    #[test]
    fn a_start_that_cannot_load_leaves_no_new_item() {
        for item in [Item::Daemon, Item::Tray] {
            let stub = Stub::new(NO_LOAD);
            let said = stub.start(item).unwrap_err().to_string();
            assert!(!item_file(&stub, item).exists(), "{item:?}");
            assert!(!said.contains("next login"), "{said}");
            let calls = stub.calls();
            #[cfg(target_os = "linux")]
            {
                let file = item_file(&stub, item);
                let name = file.file_name().unwrap().to_str().unwrap();
                let undone = [
                    format!("--user disable --now {name}"),
                    name.to_string(),
                    format!("--user reset-failed {name}"),
                    "--user daemon-reload".to_string(),
                ];
                assert!(calls.ends_with(&undone), "{calls:?}");
            }
            assert!(!stub.items().restart_if_loaded(item).unwrap(), "{calls:?}");
            assert!(stub.calls().is_empty());
        }
    }

    #[test]
    fn a_start_that_cannot_load_puts_back_the_item_that_was_there() {
        let stub = Stub::new("exit 0");
        let start = |exe| {
            fs::create_dir_all(stub.items().home).unwrap();
            stub.items()
                .start(Item::Daemon, Path::new(exe), Path::new("log"))
        };
        start("old-brain").unwrap();
        let before = fs::read_to_string(item_file(&stub, Item::Daemon)).unwrap();
        stub.answers(NO_LOAD);
        stub.calls();
        start("new-brain").unwrap_err();
        let after = fs::read_to_string(item_file(&stub, Item::Daemon)).unwrap();
        assert_eq!(after, before);
        // launchd is asked nothing of systemd's.
        #[cfg(target_os = "macos")]
        {
            let calls = stub.calls();
            assert!(!calls.iter().any(|c| c.starts_with("--user")), "{calls:?}");
        }
        // The manager rereads what was put back, and the item stays enabled.
        #[cfg(target_os = "linux")]
        {
            let calls = stub.calls();
            assert_eq!(calls.last().unwrap(), "--user daemon-reload", "{calls:?}");
            assert!(!calls.iter().any(|c| c.contains("disable")), "{calls:?}");
        }
    }

    /// Stopped, an item is disabled with its file kept. A start that then fails must leave it
    /// that way, or the next login starts what the person stopped.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_start_that_cannot_load_a_stopped_item_leaves_it_off() {
        let stub = Stub::new("exit 0");
        stub.start(Item::Daemon).unwrap();
        stub.answers("case \"$2\" in is-enabled) exit 1 ;; restart) exit 5 ;; esac");
        stub.calls();
        stub.start(Item::Daemon).unwrap_err();
        let calls = stub.calls();
        let undone = [
            "--user disable --now brain.service",
            "--user reset-failed brain.service",
            "--user daemon-reload",
        ];
        assert!(calls.ends_with(&undone.map(String::from)), "{calls:?}");
        assert!(item_file(&stub, Item::Daemon).exists());
    }

    /// The failed load itself can leave the unit `failed`, which an update would take for a
    /// daemon that is still wanted.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_start_that_cannot_load_a_stopped_item_leaves_it_not_failed() {
        let stub = Stub::new("exit 0");
        stub.start(Item::Daemon).unwrap();
        stub.answers(
            "case \"$2\" in\nis-enabled) exit 1 ;;\nrestart) : > failed; exit 5 ;;\nreset-failed) rm -f failed ;;\nis-active) if [ -e failed ]; then echo failed; else echo inactive; fi; exit 3 ;;\nesac",
        );
        stub.start(Item::Daemon).unwrap_err();
        let asked = stub.items().restart_if_loaded(Item::Daemon);
        assert!(matches!(asked, Ok(false)), "{asked:?}");
    }

    /// A stop leaves a unit that had failed as `failed`, which an update takes for a daemon
    /// that is still wanted.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_daemon_stopped_after_it_failed_is_not_restarted() {
        let stub = Stub::new("exit 0");
        stub.start(Item::Daemon).unwrap();
        stub.answers(
            "case \"$2\" in\nreset-failed) : > reset ;;\nis-active) if [ -e reset ]; then echo inactive; else echo failed; fi; exit 3 ;;\nesac",
        );
        stub.items().stop(Item::Daemon).unwrap();
        stub.calls();
        assert!(!stub.items().restart_if_loaded(Item::Daemon).unwrap());
        assert_eq!(stub.calls(), ["--user is-active brain.service"]);
    }

    /// Taken for none, a failed load would disable and remove the item that was there.
    #[test]
    fn a_start_over_an_item_that_cannot_be_read_leaves_it() {
        use std::os::unix::fs::PermissionsExt;
        let stub = Stub::new("exit 0");
        stub.start(Item::Daemon).unwrap();
        let file = item_file(&stub, Item::Daemon);
        let before = fs::read(&file).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        stub.answers(NO_LOAD);
        let failed = stub.start(Item::Daemon).unwrap_err();
        assert!(file.exists(), "{failed}");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(failed.kind(), std::io::ErrorKind::PermissionDenied);
        let said = failed.to_string();
        assert!(said.contains(&file.display().to_string()), "{said}");
        assert_eq!(fs::read(&file).unwrap(), before);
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

    /// No command starts the tray, so a start with no user session names none.
    #[cfg(target_os = "linux")]
    #[test]
    fn with_no_user_bus_only_the_daemon_is_given_a_command() {
        for (item, command) in [(Item::Daemon, true), (Item::Tray, false)] {
            let stub = Stub::new("exit 1");
            let said = stub.start(item).unwrap_err().to_string();
            assert!(said.contains("no systemd user session"), "{said}");
            assert_eq!(said.contains("`brain daemon`"), command, "{said}");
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
