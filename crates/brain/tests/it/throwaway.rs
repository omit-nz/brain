//! A brain a test starts runs inside the temporary folder or not at all. Both folders here are
//! stand-ins, so with the check gone these fail and the runner's own folders are still untouched.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use brain_platform::throwaway::MARK;

struct Run {
    /// Where the person's folders are, beside the temporary folder.
    outside: tempfile::TempDir,
    temp: tempfile::TempDir,
}

impl Run {
    fn new() -> Run {
        Run {
            outside: tempfile::tempdir().unwrap(),
            temp: tempfile::tempdir().unwrap(),
        }
    }

    fn user(&self) -> PathBuf {
        self.temp.path().join("user")
    }

    /// `brain init` in a home folder in `temp`, with `env` over it.
    fn init(&self, env: &[(&str, &Path)]) -> Output {
        let vault = self.user().join("vault");
        fs::create_dir_all(&vault).unwrap();
        crate::confined(&crate::built(), &self.user())
            .env(MARK, self.temp.path())
            .envs(env.iter().map(|(k, v)| (*k, v.as_os_str())))
            .args([OsStr::new("init"), "--me".as_ref(), "riley".as_ref()])
            .args([OsStr::new("--vault"), vault.as_os_str()])
            .output()
            .unwrap()
    }

    /// Refused with `env`, naming `says`, with nothing written on either side.
    fn refuses(&self, env: &[(&str, &Path)], says: &str) {
        refused(&self.init(env), says);
        assert_eq!(fs::read_dir(self.outside.path()).unwrap().count(), 0);
        assert!(!self.user().join("brain-home").exists());
    }
}

fn refused(out: &Output, says: &str) {
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{says}: {err}");
    assert!(
        err.contains("refusing to run in a test") && err.contains(says),
        "{says}: {err}"
    );
}

#[test]
fn a_test_brain_outside_the_temporary_folder_is_refused() {
    let r = Run::new();
    let outside = r.outside.path();
    r.refuses(&[("HOME", outside), ("USERPROFILE", outside)], "set HOME");
    for name in ["BRAIN_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        // The home folder itself, and a folder in it that no list would hold.
        for folder in [outside, &outside.join("somewhere")] {
            r.refuses(&[(name, folder)], &format!("set {name}"));
        }
    }
    // Strictly inside: the temporary folder is nobody's home.
    let temp = r.temp.path();
    r.refuses(&[("HOME", temp), ("USERPROFILE", temp)], "set HOME");
    for name in ["BRAIN_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        r.refuses(&[(name, temp)], &format!("set {name}"));
    }
}

/// On Linux the store follows these when a test takes `BRAIN_HOME` away.
#[cfg(target_os = "linux")]
#[test]
fn a_store_the_xdg_folders_put_outside_is_refused() {
    let r = Run::new();
    for name in ["XDG_DATA_HOME", "XDG_CONFIG_HOME"] {
        let out = crate::confined(&crate::built(), &r.user())
            .env(MARK, r.temp.path())
            .env_remove("BRAIN_HOME")
            .env(name, r.outside.path())
            .arg("--version")
            .output()
            .unwrap();
        refused(&out, "set BRAIN_HOME");
    }
}

/// A hook always exits 0, which would hide the refusal, so it is asked first.
#[test]
fn a_test_hook_outside_the_temporary_folder_is_refused() {
    let r = Run::new();
    let out = crate::confined(&crate::built(), r.outside.path())
        .env(MARK, r.temp.path())
        .args(["hook", "prompt"])
        .output()
        .unwrap();
    refused(&out, "set HOME");
}

/// `--home` names the store as `BRAIN_HOME` does, so the guard looks at it too.
#[test]
fn a_test_brain_given_a_home_outside_the_temporary_folder_is_refused() {
    let r = Run::new();
    for command in [&["mcp"][..], &["hook", "prompt"]] {
        let out = crate::confined(&crate::built(), &r.user())
            .env(MARK, r.temp.path())
            .args(command)
            .arg("--home")
            .arg(r.outside.path())
            .output()
            .unwrap();
        refused(&out, "set BRAIN_HOME");
        assert_eq!(fs::read_dir(r.outside.path()).unwrap().count(), 0);
    }
}

/// A test that starts brain by hand, past `confined`, is found by what nextest sets.
#[test]
fn a_brain_a_test_starts_without_the_harness_is_refused() {
    let user = tempfile::tempdir().unwrap();
    let bare = |nextest: bool, temp: Option<&str>| {
        let mut c = crate::confined(&crate::built(), user.path());
        c.env_remove(MARK).env_remove("NEXTEST").arg("--version");
        if nextest {
            c.env("NEXTEST", "1");
        }
        if let Some(temp) = temp {
            c.env(MARK, temp);
        }
        c.output().unwrap()
    };
    for temp in [None, Some("")] {
        refused(&bare(true, temp), "start brain with `confined`");
        // The person's own debug build, run by hand, is theirs to run.
        assert!(bare(false, temp).status.success());
    }
}

#[test]
fn a_throwaway_run_passes() {
    let r = Run::new();
    // Client folders in it too, one of them not there yet.
    let client = r.user().join("client/config");
    let out = r.init(&[("CODEX_HOME", &r.user()), ("CLAUDE_CONFIG_DIR", &client)]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(r.user().join("brain-home/config/config.toml").exists());
    assert_eq!(fs::read_dir(r.outside.path()).unwrap().count(), 0);
}

/// The temporary folder cannot be widened to hold the person's own: not by the root of a disk, nor
/// by their home folder or one that holds it, nor by a folder that is not there. So no test runs in
/// the account's own home folder, the only one from which brain may change the daemon.
/// Whose home it is, brain can ask on macOS and Linux only.
#[test]
fn a_folder_that_holds_the_accounts_home_is_no_temporary_folder() {
    let user = tempfile::tempdir().unwrap();
    let version = |temp: &Path, home: &Path| {
        crate::confined(&crate::built(), home)
            .env(MARK, temp)
            .arg("--version")
            .output()
            .unwrap()
    };
    let root = user.path().ancestors().last().unwrap();
    for temp in [root, &user.path().join("gone")] {
        refused(&version(temp, user.path()), MARK);
    }
    #[cfg(unix)]
    {
        let account = brain_platform::service::account_home().unwrap();
        for temp in [account.parent().unwrap_or(root), &account] {
            // A home folder in each, so only the folder's own fault refuses it.
            for home in [user.path(), &account.join("throwaway")] {
                refused(&version(temp, home), MARK);
            }
        }
        refused(&version(&std::env::temp_dir(), &account), "set HOME");
    }
}

/// The harness stops before any brain starts, so what it says must be what to change.
#[test]
fn the_harness_refuses_a_temporary_folder_that_is_or_holds_a_home() {
    let scratch = tempfile::tempdir().unwrap();
    let asked = |temp: &Path, home: &Path| {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args(["throwaway::temp_child", "--exact", "--ignored"])
            // With it the child's panic is not in the output read here.
            .env_remove("RUST_TEST_NOCAPTURE");
        for name in ["TMPDIR", "TMP", "TEMP"] {
            c.env(name, temp);
        }
        let out = c
            .env("HOME", home)
            .env("USERPROFILE", home)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            said.contains("running 1 test"),
            "the child ran none: {said}"
        );
        (out.status.success(), said)
    };
    let refused = |temp: &Path, home: &Path| {
        let (passed, said) = asked(temp, home);
        assert!(!passed && said.contains("set TMPDIR"), "{temp:?}: {said}");
    };
    refused(scratch.path(), scratch.path());
    #[cfg(unix)]
    {
        let account = brain_platform::service::account_home().unwrap();
        refused(&account, scratch.path());
        refused(account.parent().unwrap_or(&account), scratch.path());
    }
    // Two folders that are not there are not one folder.
    let (passed, said) = asked(&scratch.path().join("gone"), &scratch.path().join("none"));
    assert!(passed, "{said}");
}

/// Run by `the_harness_refuses_a_temporary_folder_that_is_or_holds_a_home`.
#[test]
#[ignore = "run by the_harness_refuses_a_temporary_folder_that_is_or_holds_a_home"]
fn temp_child() {
    brain_platform::throwaway::temp();
}

#[test]
fn a_confined_brain_is_told_the_temporary_folder() {
    let user = tempfile::tempdir().unwrap();
    let c = crate::confined(Path::new("brain"), user.path());
    let told = c.get_envs().find(|(k, _)| *k == MARK).unwrap().1.unwrap();
    assert_eq!(Path::new(told), std::env::temp_dir());
}

/// By where a path leads and not by how it is written.
#[cfg(unix)]
#[test]
fn a_path_that_leads_out_of_the_temporary_folder_is_refused() {
    let r = Run::new();
    let link = r.temp.path().join("link");
    std::os::unix::fs::symlink(r.outside.path(), &link).unwrap();
    let nowhere = r.temp.path().join("nowhere");
    std::os::unix::fs::symlink(r.outside.path().join("gone"), &nowhere).unwrap();
    let out = r.outside.path().file_name().unwrap();
    let up = r.temp.path().join("gone/../..").join(out);
    for path in [&link, &link.join("in"), &nowhere, &nowhere.join("in"), &up] {
        r.refuses(&[("HOME", path)], "set HOME");
        r.refuses(&[("BRAIN_HOME", path)], "set BRAIN_HOME");
    }
    // A link that stays inside is inside.
    let within = r.temp.path().join("within");
    std::os::unix::fs::symlink(r.user(), &within).unwrap();
    assert!(r.init(&[("HOME", &within)]).status.success());
}
