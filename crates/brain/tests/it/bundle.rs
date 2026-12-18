//! An install with `Brain.app` in it: where its binaries and runtime library are found.

use std::fs;
use std::path::Path;

use brain::update;

/// An install folder under `bin`, with an app bundle in it when `bundled`.
fn install(bin: &Path, bundled: bool) {
    let current = update::install_dir(bin);
    fs::create_dir_all(&current).unwrap();
    if bundled {
        fs::create_dir_all(current.join("Brain.app/Contents/MacOS")).unwrap();
    }
}

#[test]
fn program_is_the_bundle_binary_when_there_is_a_bundle() {
    let bin = tempfile::tempdir().unwrap();
    install(bin.path(), true);
    assert_eq!(
        update::program(bin.path()),
        update::install_dir(bin.path())
            .join("Brain.app/Contents/MacOS")
            .join(update::exe_name())
    );
}

#[test]
fn program_is_the_root_binary_without_one() {
    let bin = tempfile::tempdir().unwrap();
    install(bin.path(), false);
    assert_eq!(
        update::program(bin.path()),
        update::install_dir(bin.path()).join(update::exe_name())
    );
}

#[test]
fn tray_program_follows_program() {
    let tray = if cfg!(windows) {
        "brain-tray.exe"
    } else {
        "brain-tray"
    };
    for bundled in [true, false] {
        let bin = tempfile::tempdir().unwrap();
        install(bin.path(), bundled);
        let mut folder = bin.path().join("brain-current");
        if bundled {
            folder = folder.join("Brain.app/Contents/MacOS");
        }
        assert_eq!(
            update::tray_program(bin.path()),
            folder.join(tray),
            "bundled: {bundled}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_runtime_is_found_in_frameworks_inside_a_bundle() {
    let user = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    install(&bin, true);
    let program = update::program(&bin);
    fs::copy(crate::built(), &program).unwrap();
    let frameworks = update::install_dir(&bin).join("Brain.app/Contents/Frameworks");
    fs::create_dir_all(&frameworks).unwrap();
    let runtime = frameworks.join(update::runtime_name());
    fs::write(&runtime, "runtime").unwrap();
    let link = root.path().join("brain");
    std::os::unix::fs::symlink(&program, &link).unwrap();

    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = crate::confined(&link, user.path())
            .env("BRAIN_HOME", home.path())
            .env_remove("ORT_DYLIB_PATH")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    run(&[
        "init",
        "--me",
        "r",
        "--vault",
        vault.path().to_str().unwrap(),
    ]);
    let status: serde_json::Value = serde_json::from_slice(&run(&["status", "--json"])).unwrap();
    let found = status["runtime"]
        .as_str()
        .map(|p| fs::canonicalize(p).unwrap());
    assert_eq!(found, Some(fs::canonicalize(&runtime).unwrap()), "{status}");
}
