//! brain refuses to run for a test in the folders of whoever runs it. The person here is a stand-in,
//! so with the check gone these fail and the runner's own folders are still untouched.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use brain_platform::throwaway::MARK;

struct Person {
    dir: tempfile::TempDir,
    user: tempfile::TempDir,
}

impl Person {
    fn new() -> Person {
        Person {
            dir: tempfile::tempdir().unwrap(),
            user: tempfile::tempdir().unwrap(),
        }
    }

    fn own(&self, folder: &str) -> PathBuf {
        self.dir.path().join(folder)
    }

    /// `brain init` in a throwaway home, with `env` over it.
    fn init(&self, env: &[(&str, &Path)]) -> Output {
        let home = self.dir.path().to_str().unwrap();
        let theirs = ["", "/store/data", "/.codex", "/.claude"].map(|f| format!("{home}{f}"));
        let vault = self.user.path().join("vault");
        fs::create_dir_all(&vault).unwrap();
        crate::confined(&crate::built(), self.user.path())
            .env(MARK, theirs.join("\n"))
            .envs(env.iter().map(|(k, v)| (*k, v.as_os_str())))
            .args([OsStr::new("init"), "--me".as_ref(), "riley".as_ref()])
            .args([OsStr::new("--vault"), vault.as_os_str()])
            .output()
            .unwrap()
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
fn a_test_brain_in_the_persons_own_folders_is_refused() {
    let p = Person::new();
    let home = p.dir.path();
    refused(
        &p.init(&[("HOME", home), ("USERPROFILE", home)]),
        "set HOME",
    );
    refused(
        &p.init(&[("BRAIN_HOME", &p.own("store"))]),
        "set BRAIN_HOME",
    );
    refused(
        &p.init(&[("CODEX_HOME", &p.own(".codex"))]),
        "unset CODEX_HOME",
    );
    refused(
        &p.init(&[("CLAUDE_CONFIG_DIR", &p.own(".claude"))]),
        "unset CLAUDE_CONFIG_DIR",
    );
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    assert!(!p.user.path().join("brain-home").exists());
}

/// A hook always exits 0, which would hide the refusal, so it is asked first.
#[test]
fn a_test_hook_in_the_persons_own_home_is_refused() {
    let p = Person::new();
    let out = crate::confined(&crate::built(), p.user.path())
        .env(MARK, p.dir.path())
        .env("HOME", p.dir.path())
        .env("USERPROFILE", p.dir.path())
        .args(["hook", "prompt"])
        .output()
        .unwrap();
    refused(&out, "set HOME");
}

/// A test that starts brain by hand, past `confined`, is found by what nextest sets.
#[test]
fn a_brain_a_test_starts_without_the_harness_is_refused() {
    let user = tempfile::tempdir().unwrap();
    let bare = |nextest: bool| {
        let mut c = crate::confined(&crate::built(), user.path());
        c.env_remove(MARK).env_remove("NEXTEST").arg("--version");
        if nextest {
            c.env("NEXTEST", "1");
        }
        c.output().unwrap()
    };
    refused(&bare(true), "start brain with `confined`");
    // The person's own debug build, run by hand, is theirs to run.
    assert!(bare(false).status.success());
}

#[test]
fn a_throwaway_run_passes() {
    let p = Person::new();
    let out = p.init(&[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(p.user.path().join("brain-home/config/config.toml").exists());
    assert_eq!(fs::read_dir(p.dir.path()).unwrap().count(), 0);
}

/// The list starts with the home folder of whoever runs the tests.
#[test]
fn a_confined_brain_is_told_whose_home_to_refuse() {
    let user = tempfile::tempdir().unwrap();
    let c = crate::confined(Path::new("brain"), user.path());
    let told = c.get_envs().find(|(k, _)| *k == MARK).unwrap().1.unwrap();
    let first = told.to_str().unwrap().lines().next().unwrap();
    assert_eq!(Path::new(first), std::env::home_dir().unwrap());
}
