//! What an update runs just before its swap: after every check of the release, under the lock.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use brain::update;
use brain_platform::fs::Lock;

use super::{archive, installed, key, public, trusting};

/// An install of an old release, and beside it a folder of releases.
fn install() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let current = root.path().join("brain-current");
    let releases = root.path().join("releases");
    fs::create_dir_all(current.join("lib")).unwrap();
    fs::create_dir(&releases).unwrap();
    fs::write(current.join(update::exe_name()), "binary old").unwrap();
    let runtime = current.join("lib").join(update::runtime_name());
    fs::write(runtime, "runtime old").unwrap();
    (root, current, releases)
}

/// Runs an update whose `before` says, each time it is run, whether the lock was held and what
/// was installed then.
fn newer(
    root: &Path,
    current: &Path,
    releases: &Path,
) -> (anyhow::Result<Option<String>>, Receiver<(bool, String)>) {
    let (tell, before) = channel();
    let at = root.to_path_buf();
    let from = releases.to_path_buf();
    let done = update::newer(
        || update::LocalDir(from.clone()),
        &trusting(&[public(&key(1))]),
        current,
        "0.1.0",
        move || {
            let held = Lock::is_held(&at.join("update.lock"));
            tell.send((held, installed(&at).0)).unwrap();
        },
    );
    (done, before)
}

#[test]
fn a_release_with_a_bad_signature_ends_nothing() {
    for signers in [vec![], vec![key(2)]] {
        let (root, current, releases) = install();
        archive(&releases, "9.9.9", &signers);
        let (done, before) = newer(root.path(), &current, &releases);
        done.unwrap_err();
        assert_eq!(before.try_iter().count(), 0, "{} signers", signers.len());
        assert_eq!(installed(root.path()).0, "binary old");
    }
}

#[test]
fn a_checked_release_ends_what_runs_under_the_lock_and_before_the_swap() {
    let (root, current, releases) = install();
    archive(&releases, "9.9.9", &[key(1)]);
    let (done, before) = newer(root.path(), &current, &releases);
    assert_eq!(done.unwrap().as_deref(), Some("9.9.9"));
    let before: Vec<_> = before.try_iter().collect();
    assert_eq!(before, [(true, "binary old".to_string())]);
    assert_eq!(installed(root.path()).0, "binary 9.9.9");
}
