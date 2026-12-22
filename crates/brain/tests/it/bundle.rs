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

/// An install whose root brain is this build and whose bundle's is a script saying what it was
/// run with, and a link to the root one, as the package and install.sh make it.
#[cfg(unix)]
fn root_beside_a_bundle(home: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = home.join("data/bin");
    install(&bin, true);
    let root = update::install_dir(&bin).join(update::exe_name());
    fs::copy(crate::built(), &root).unwrap();
    let program = update::program(&bin);
    fs::write(&program, "#!/bin/sh\necho \"the bundle: $*\"\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let link = home.join("brain");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    link
}

#[cfg(unix)]
fn run(program: &Path, home: &Path, args: &[&str]) -> String {
    let out = crate::confined(program, home)
        .env("BRAIN_HOME", home)
        .env_remove("ORT_DYLIB_PATH")
        .args(args)
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    String::from_utf8_lossy(&said).into_owned()
}

/// A login item or a command link made before the bundle names the root brain, which the keychain
/// does not answer.
#[cfg(unix)]
#[test]
fn the_root_brain_hands_over_to_the_bundle_beside_it() {
    let home = tempfile::tempdir().unwrap();
    let link = root_beside_a_bundle(home.path());
    for args in [
        &["daemon"][..],
        &["sync", "answer"],
        &["search", "two words", "--json"],
    ] {
        let said = run(&link, home.path(), args);
        assert_eq!(said, format!("the bundle: {}\n", args.join(" ")));
    }
}

/// A bundle whose profile has lapsed does not start, so the update that replaces it must not
/// need it to.
#[cfg(unix)]
#[test]
fn an_update_run_by_the_root_brain_does_not_need_the_bundle() {
    let home = tempfile::tempdir().unwrap();
    let link = root_beside_a_bundle(home.path());
    let said = run(
        &link,
        home.path(),
        &["update", "--from-dir", "/no/such/folder"],
    );
    assert!(!said.contains("the bundle"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_brain_outside_the_install_or_with_no_bundle_program_runs_itself() {
    let home = tempfile::tempdir().unwrap();
    let link = root_beside_a_bundle(home.path());
    let outside = run(&crate::built(), home.path(), &["install-dir"]);
    assert!(!outside.contains("the bundle"), "{outside}");
    fs::remove_file(update::program(&home.path().join("data/bin"))).unwrap();
    let alone = run(&link, home.path(), &["install-dir"]);
    assert!(alone.contains("brain-current"), "{alone}");
}

/// macOS kills a bundle whose profile has lapsed once it is started, too late to run anything
/// else. An unreadable date may be a lapsed one.
#[cfg(unix)]
#[test]
fn the_root_brain_does_not_hand_over_to_a_bundle_whose_profile_has_lapsed() {
    let home = tempfile::tempdir().unwrap();
    let link = root_beside_a_bundle(home.path());
    let resources =
        update::install_dir(&home.path().join("data/bin")).join("Brain.app/Contents/Resources");
    fs::create_dir_all(&resources).unwrap();
    for (expires, hands_over) in [
        ("2999-01-01\n", true),
        ("2000-01-01\n", false),
        ("?", false),
    ] {
        fs::write(resources.join("profile-expires"), expires).unwrap();
        let said = run(&link, home.path(), &["install-dir"]);
        assert_eq!(said.contains("the bundle"), hands_over, "{expires}: {said}");
    }
}
