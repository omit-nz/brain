//! Finding the default browser for `http`, with a planted data folder and `xdg-settings`, and
//! opening a launch file through a stand-in browser.

// The stand-in browser is read in a debug build only, and what a release build has left is Linux's.
#![cfg(all(unix, any(debug_assertions, target_os = "linux")))]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn script(path: &Path, body: &str) -> PathBuf {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

/// A release build reads no `BRAIN_BROWSER`, so these would ask the real browser.
#[cfg(debug_assertions)]
mod stand_in {
    use std::ffi::OsStr;
    use std::path::Path;
    use std::process::Command;

    use super::script;

    /// When run by `open_in_a_child`, opens the file this variable names and says how it went.
    const CHILD_FILE: &str = "BRAIN_TEST_OPEN_FILE";

    #[test]
    fn open_as_a_child() {
        let Some(file) = std::env::var_os(CHILD_FILE) else {
            return;
        };
        match brain_platform::browser::open(Path::new(&file)) {
            Ok(()) => println!("open: ok"),
            Err(e) => println!("open: {e}"),
        }
    }

    /// Runs `open` in a copy of this test binary with `browser` as its `BRAIN_BROWSER`, capturing its
    /// output as an agent's shell would: this returns once every holder of its streams has closed
    /// them. Gives what `open` said.
    fn open_in_a_child(browser: &Path, file: &Path) -> String {
        open_with(&[("BRAIN_BROWSER", browser.as_os_str())], file)
    }

    fn open_with(env: &[(&str, &OsStr)], file: &Path) -> String {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "browser::stand_in::open_as_a_child",
                "--exact",
                "--nocapture",
            ])
            .env_remove("BRAIN_BROWSER")
            .envs(env.iter().copied())
            .env(CHILD_FILE, file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("open: ").map(str::to_string))
            .unwrap_or_else(|| panic!("open said nothing: {out:?}"))
    }

    #[test]
    fn the_browser_holds_none_of_the_callers_streams() {
        let root = tempfile::tempdir().unwrap();
        let pipe = root.path().join("closed");
        let made = Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        // A browser that starts and stays until the test closes it: the opener returns while its
        // process lives on. One that held a stream of the caller's would hold the caller too.
        let stays = format!("(read closed < '{}') &", pipe.display());
        let browser = script(&root.path().join("browser"), &stays);
        let said = open_in_a_child(&browser, &root.path().join("open-x.html"));
        assert_eq!(said, "ok");
        // Opened only while the browser reads it, so it is still there.
        std::fs::write(&pipe, "closed\n").unwrap();
    }

    #[test]
    fn open_gives_the_browser_the_launch_file_alone() {
        let root = tempfile::tempdir().unwrap();
        let args = root.path().join("args");
        let browser = script(
            &root.path().join("browser"),
            &format!("printf '%s\\n' \"$@\" > '{}'", args.display()),
        );
        let file = root.path().join("open-x.html");
        let said = open_in_a_child(&browser, &file);
        assert_eq!(said, "ok");
        assert_eq!(
            std::fs::read_to_string(&args).unwrap(),
            format!("{}\n", file.display())
        );
    }

    #[test]
    fn a_browser_that_fails_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let browser = script(&root.path().join("browser"), "exit 1");
        let said = open_in_a_child(&browser, &root.path().join("open-x.html"));
        let expected = format!("could not open your browser: {} failed", browser.display());
        assert!(said.starts_with(&expected), "{said}");
        // A browser that is not there names itself.
        let missing = root.path().join("no-browser");
        let said = open_in_a_child(&missing, &root.path().join("open-x.html"));
        let expected = format!("could not open your browser: {}: ", missing.display());
        assert!(said.starts_with(&expected), "{said}");
    }

    /// An `XDG_DATA_HOME` that is not a full path counts as not set, so the person's own
    /// `.local/share` is still looked in. Nothing but the stubs is on the path.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_data_home_that_is_not_a_full_path_is_not_set() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        script(&bin.join("xdg-settings"), "echo example.desktop");
        let args = root.path().join("args");
        script(
            &bin.join("gio"),
            &format!("printf '%s\\n' \"$@\" > '{}'", args.display()),
        );
        let apps = root.path().join(".local/share/applications");
        std::fs::create_dir_all(&apps).unwrap();
        let desktop = apps.join("example.desktop");
        std::fs::write(&desktop, "[Desktop Entry]\n").unwrap();
        let file = root.path().join("open-x.html");
        for data_home in ["share", ""] {
            let env = [
                ("PATH", bin.as_os_str()),
                ("HOME", root.path().as_os_str()),
                ("XDG_DATA_HOME", OsStr::new(data_home)),
                ("XDG_DATA_DIRS", bin.as_os_str()),
            ];
            let said = open_with(&env, &file);
            assert_eq!(said, "ok", "{data_home:?}");
            let want = format!("launch\n{}\n{}\n", desktop.display(), file.display());
            assert_eq!(std::fs::read_to_string(&args).unwrap(), want);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};

    use brain_platform::browser::default_for_http_in;

    use super::script;

    fn stub_xdg_settings(dir: &Path, body: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        script(
            &dir.join("xdg-settings"),
            &format!("[ \"$1 $2\" = \"get default-web-browser\" ] || exit 2\n{body}"),
        )
    }

    fn plant(dir: &Path, id: &str) -> PathBuf {
        let apps = dir.join("applications");
        std::fs::create_dir_all(&apps).unwrap();
        let file = apps.join(id);
        std::fs::write(&file, "[Desktop Entry]\nType=Application\nExec=true %u\n").unwrap();
        file
    }

    fn launched(file: &Path) -> Vec<std::ffi::OsString> {
        vec!["launch".into(), file.into()]
    }

    fn refused(xdg: &Path, home: &Path, dirs: &[PathBuf]) -> String {
        default_for_http_in(xdg, home, dirs)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn the_default_browser_for_http_is_found() {
        let root = tempfile::tempdir().unwrap();
        let id = "example-browser.desktop";
        let xdg = stub_xdg_settings(&root.path().join("good"), &format!("echo {id}"));
        let home = root.path().join("home");
        let (first, second) = (root.path().join("first"), root.path().join("second"));
        std::fs::create_dir_all(&first).unwrap();
        let dirs = [first.clone(), second.clone()];

        // In a data folder after one that lacks it, by its full path.
        let shared = plant(&second, id);
        let found = default_for_http_in(&xdg, &home, &dirs).unwrap();
        assert_eq!(found.program, Path::new("gio"));
        assert_eq!(found.args, launched(&shared));

        // A data folder that is not a full path is skipped, though it holds the file: it would be
        // read from wherever brain runs.
        let here = tempfile::tempdir_in(".").unwrap();
        let relative = Path::new(here.path().file_name().unwrap());
        plant(here.path(), id);
        assert!(relative.join("applications").join(id).is_file());
        let found = default_for_http_in(&xdg, relative, &dirs).unwrap();
        assert_eq!(found.args, launched(&shared));

        // The person's own data folder comes first.
        let own = plant(&home, id);
        assert_eq!(
            default_for_http_in(&xdg, &home, &dirs).unwrap().args,
            launched(&own)
        );

        // A named file that is nowhere.
        let missing = stub_xdg_settings(&root.path().join("missing"), "echo other.desktop");
        assert_eq!(
            refused(&missing, &home, &dirs),
            "could not open your browser: other.desktop was not found"
        );
        // No answer, a name that climbs out of `applications/` to a file that is there, and a
        // good name given with a failure: none is a default browser.
        for (name, body) in [
            ("empty", "echo".to_string()),
            ("climbs", format!("echo ../applications/{id}")),
            ("failed", format!("echo {id}; exit 1")),
        ] {
            let stub = stub_xdg_settings(&root.path().join(name), &body);
            assert_eq!(
                refused(&stub, &home, &dirs),
                "could not open your browser: no default browser is set",
                "{name}"
            );
        }
        // No xdg-settings at all names it.
        let absent = root.path().join("no-xdg-settings");
        let said = refused(&absent, &home, &dirs);
        let expected = format!("could not open your browser: {}: ", absent.display());
        assert!(said.starts_with(&expected), "{said}");
    }
}
