//! brain refuses to run for a test in the folders of whoever runs it. The person here is a stand-in,
//! so with the check gone these fail and the runner's own folders are still untouched.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use brain_platform::dirs::Dirs;
use brain_platform::throwaway::{CLIENTS, MARK, real};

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

/// What a run of the tests by `person`, with `env` theirs, tells the brains it starts.
fn told_by(person: &Path, env: &[(&str, &Path)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let told = dir.path().join("told");
    // Windows gives no app data folder that is not there.
    for folder in ["AppData/Local", "AppData/Roaming"] {
        fs::create_dir_all(person.join(folder)).unwrap();
    }
    let out = crate::confined(&std::env::current_exe().unwrap(), person)
        .args(["throwaway::tells", "--exact", "--ignored"])
        .env_remove(MARK)
        .env_remove("BRAIN_HOME")
        .envs(env.iter().copied())
        .env("BRAIN_TEST_TOLD", &told)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    fs::read_to_string(told).unwrap()
}

#[test]
#[ignore = "run by told_by, in the environment of a stand-in"]
fn tells() {
    if let Some(told) = std::env::var_os("BRAIN_TEST_TOLD") {
        let list = real();
        // Whatever BRAIN_HOME this run has, the store kept without one is theirs too.
        let dirs = Dirs::of_the_account().unwrap();
        for theirs in [&dirs.data, &dirs.config] {
            assert!(list.lines().any(|l| Path::new(l) == theirs), "{list}");
        }
        fs::write(told, list).unwrap();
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
    refused(&p.init(&[("BRAIN_HOME", home)]), "set BRAIN_HOME");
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
    let bare = |nextest: bool, told: Option<&str>| {
        let mut c = crate::confined(&crate::built(), user.path());
        c.env_remove(MARK).env_remove("NEXTEST").arg("--version");
        if nextest {
            c.env("NEXTEST", "1");
        }
        if let Some(told) = told {
            c.env(MARK, told);
        }
        c.output().unwrap()
    };
    // An empty list names nobody's folders, so it is no list.
    for told in [None, Some("")] {
        refused(&bare(true, told), "start brain with `confined`");
        // The person's own debug build, run by hand, is theirs to run.
        assert!(bare(false, told).status.success());
    }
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

#[test]
fn a_confined_brain_is_told_every_folder_to_refuse() {
    let p = Person::new();
    let store = p.own("store");
    let told = told_by(p.dir.path(), &[("BRAIN_HOME", &store)]);
    let told: Vec<_> = told.lines().map(Path::new).collect();
    let clients = CLIENTS.map(|(_, folder)| p.own(folder));
    for theirs in [store.join("data"), store.join("config")]
        .iter()
        .chain(&clients)
    {
        assert!(told.contains(&theirs.as_path()), "{theirs:?}: {told:?}");
    }
}

/// A run pointed at other XDG folders leaves the store in the home the person's still.
#[cfg(target_os = "linux")]
#[test]
fn the_store_in_the_home_is_refused_whichever_one_the_run_names() {
    let p = Person::new();
    let named = p.own("named");
    let told = told_by(
        p.dir.path(),
        &[("XDG_DATA_HOME", &named), ("XDG_CONFIG_HOME", &named)],
    );
    let told: Vec<_> = told.lines().map(Path::new).collect();
    for theirs in [
        p.own(".local/share/brain"),
        p.own(".config/brain"),
        named.join("brain"),
    ] {
        assert!(told.contains(&theirs.as_path()), "{theirs:?}: {told:?}");
    }
}

/// A run pointed at another client folder leaves the one in the home the person's still.
#[test]
fn a_client_folder_is_refused_whichever_one_the_run_names() {
    let p = Person::new();
    let named = p.own("named");
    for (name, folder) in CLIENTS {
        let told = told_by(p.dir.path(), &[(name, &named)]);
        for theirs in [&p.own(folder), &named] {
            refused(
                &p.init(&[(MARK, Path::new(&told)), (name, theirs)]),
                &format!("unset {name}"),
            );
        }
    }
}

#[test]
fn an_empty_list_from_the_runner_is_made_anew() {
    let p = Person::new();
    let told = told_by(p.dir.path(), &[(MARK, Path::new(""))]);
    assert_eq!(told.lines().next().map(Path::new), Some(p.dir.path()));
}

/// The config folder is refused by itself: on Linux it is nowhere near the data.
#[test]
fn a_store_whose_config_alone_is_the_persons_is_refused() {
    let p = Person::new();
    let theirs = [p.own(""), p.own("store/config")].map(|f| f.to_str().unwrap().to_string());
    refused(
        &p.init(&[
            (MARK, Path::new(&theirs.join("\n"))),
            ("BRAIN_HOME", &p.own("store")),
        ]),
        "set BRAIN_HOME",
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_the_persons_home_is_refused() {
    let p = Person::new();
    let link = p.user.path().join("link");
    std::os::unix::fs::symlink(p.dir.path(), &link).unwrap();
    refused(&p.init(&[("HOME", &link)]), "set HOME");
    refused(&p.init(&[("BRAIN_HOME", &link)]), "set BRAIN_HOME");
}
