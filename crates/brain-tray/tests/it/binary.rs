//! The built program. Each test holds the tray's lock where the program should look, so it ends
//! before it shows an icon.

use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;

fn held(home: &std::path::Path) -> Lock {
    let lock = home.join("data").join(brain_index::files::TRAY_LOCK);
    Lock::try_acquire(&lock).unwrap().unwrap()
}

/// `brain-tray` under `home`, given `args`, once it has ended.
fn tray(home: &std::path::Path, args: &[&std::ffi::OsStr]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_brain-tray"))
        .args(args)
        .env("BRAIN_HOME", home)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            child.kill().unwrap();
            panic!("it did not end, so it did not see the lock in the folder it was given");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn the_binary_exits_while_another_tray_holds_the_lock() {
    let home = tempfile::tempdir().unwrap();
    let _first = held(home.path());
    assert!(tray(home.path(), &[]).status.success());
}

/// The Windows login task carries no environment, so it names the folder in an argument.
#[test]
fn the_binary_takes_its_folder_from_brain_home() {
    let (named, inherited) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let _first = held(named.path());
    let args = ["--brain-home".as_ref(), named.path().as_os_str()];
    assert!(tray(inherited.path(), &args).status.success());
}

/// Ignoring one would run the tray on a folder nobody named.
#[test]
fn the_binary_refuses_arguments_it_cannot_read() {
    let home = tempfile::tempdir().unwrap();
    let _first = held(home.path());
    let folder = home.path().to_str().unwrap();
    let joined = format!("--brain-home={folder}");
    for args in [
        &[joined.as_str()][..],
        &["--brain-home"],
        &["--other"],
        &["--other", "--brain-home", folder],
        &["--brain-home", folder, "--other"],
        &["--brain-home", folder, "--brain-home", folder],
    ] {
        let args: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_ref()).collect();
        let out = tray(home.path(), &args);
        assert!(!out.status.success(), "{args:?} was taken");
        let said = String::from_utf8(out.stderr).unwrap();
        assert_eq!(said.lines().count(), 1, "{args:?} said {said:?}");
    }
}
