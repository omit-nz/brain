//! An install with `Brain.app` in it: where its binaries and runtime library are found.

use std::fs;
use std::path::{Path, PathBuf};

use brain::update;

/// A script at `path` that does `body`.
#[cfg(unix)]
fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The bundle's brain of an install under `bin`.
#[cfg(unix)]
fn inside(bin: &Path) -> PathBuf {
    update::install_dir(bin)
        .join("Brain.app/Contents/MacOS")
        .join(update::exe_name())
}

/// An install folder under `bin`, with an app bundle in it when `bundled`.
fn install(bin: &Path, bundled: bool) {
    let current = update::install_dir(bin);
    fs::create_dir_all(&current).unwrap();
    if bundled {
        fs::create_dir_all(current.join("Brain.app/Contents/MacOS")).unwrap();
    }
}

// A script stands in for the bundle's brain.
#[cfg(unix)]
#[test]
fn program_is_the_bundle_binary_when_there_is_a_bundle() {
    let bin = tempfile::tempdir().unwrap();
    install(bin.path(), true);
    script(&inside(bin.path()), "exit 0");
    assert_eq!(update::program(bin.path()), inside(bin.path()));
}

/// A door starts often and within a hook's budget, so a bundle is asked once, and a new file at
/// its path is asked again. One that was refused is asked at every start.
#[cfg(unix)]
#[test]
fn a_bundle_is_asked_once_and_a_new_one_again() {
    let bin = tempfile::tempdir().unwrap();
    install(bin.path(), true);
    let log = bin.path().join("asked");
    let asked = || fs::read_to_string(&log).map_or(0, |text| text.lines().count());
    let body = |code: u8| format!("echo \"$*\" >> '{}'\nexit {code}", log.display());
    let inside = inside(bin.path());
    let root = update::install_dir(bin.path()).join(update::exe_name());

    script(&inside, &body(0));
    assert_eq!(update::program(bin.path()), inside);
    assert_eq!(update::program(bin.path()), inside);
    assert_eq!(asked(), 1);

    // Written over in place, and longer, so the file's stamp changes on a coarse clock too.
    script(&inside, &body(10));
    assert_eq!(update::program(bin.path()), root);
    assert_eq!(asked(), 2);

    // As a swap leaves it: another file under the same path.
    let next = bin.path().join("next");
    script(&next, &body(1));
    fs::rename(&next, &inside).unwrap();
    assert_eq!(update::program(bin.path()), root);
    assert_eq!(update::program(bin.path()), root);
    assert_eq!(asked(), 4);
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

/// The brain that is missing is what is wrong, so `update` names it, not a folder around it. A
/// bundle with no brain is not used, so the one missing is the root one.
#[test]
fn update_names_the_brain_that_is_missing() {
    for bundled in [false, true] {
        let user = tempfile::tempdir().unwrap();
        let bin = user.path().join("brain-home").join("data").join("bin");
        install(&bin, bundled);
        let current = update::install_dir(&bin);
        let missing = current.join(update::exe_name());
        let out = crate::confined(&crate::built(), user.path())
            // A build with no release key asks GitHub nothing.
            .env("BRAIN_TEST_RELEASE_KEY", "0".repeat(64))
            .arg("update")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(&missing.display().to_string()), "{said}");
        assert_eq!(said.contains("Brain.app is not used"), bundled, "{said}");
    }
}

/// A program refuses a `Brain.app` that is a link, so a planted link cannot point brain's own
/// path at another folder's binary.
// Unix only: a Windows release holds no Brain.app, and making a link there needs a privilege.
#[cfg(unix)]
#[test]
fn program_refuses_a_bundle_that_is_a_link() {
    let bin = tempfile::tempdir().unwrap();
    install(bin.path(), false);
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(elsewhere.path().join("Contents/MacOS")).unwrap();
    script(
        &elsewhere
            .path()
            .join("Contents/MacOS")
            .join(update::exe_name()),
        "exit 0",
    );
    std::os::unix::fs::symlink(
        elsewhere.path(),
        update::install_dir(bin.path()).join("Brain.app"),
    )
    .unwrap();
    assert_eq!(
        update::program(bin.path()),
        update::install_dir(bin.path()).join(update::exe_name())
    );
}

/// The package leaves no `Brain.app` whose brain does not run.
// Unix only: the package is macOS's, and its script needs `sh`.
#[cfg(unix)]
#[test]
fn after_the_package_a_bundle_whose_brain_does_not_run_is_not_the_program() {
    use std::os::unix::fs::PermissionsExt;

    let user = tempfile::tempdir().unwrap();
    let bin = user
        .path()
        .join("Library/Application Support/nz.omit.brain/bin");
    install(&bin, true);
    let current = update::install_dir(&bin);
    let brains = [
        (current.join("brain"), "exit 0"),
        (inside(&bin), "exit 137"),
    ];
    for (path, body) in &brains {
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pkg/scripts/postinstall");

    let status = std::process::Command::new("sh")
        .arg(script)
        .env("HOME", user.path())
        .status()
        .unwrap();

    assert!(status.success());
    assert_eq!(update::program(&bin), current.join(update::exe_name()));
}

/// The runtime library brain started as `program` reports, run with no library named for it.
fn runtime_found(program: &Path) -> Option<PathBuf> {
    let user = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = crate::confined(program, user.path())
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
    status["runtime"]
        .as_str()
        .map(|p| fs::canonicalize(p).unwrap())
}

/// A runtime library at `libs`, named as a release names it.
fn runtime_in(libs: &Path) -> PathBuf {
    fs::create_dir_all(libs).unwrap();
    let runtime = libs.join(update::runtime_name());
    fs::write(&runtime, "runtime").unwrap();
    fs::canonicalize(runtime).unwrap()
}

#[cfg(unix)]
#[test]
fn the_runtime_is_found_in_frameworks_inside_a_bundle() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    install(&bin, true);
    let program = inside(&bin);
    fs::copy(crate::built(), &program).unwrap();
    let runtime = runtime_in(&update::install_dir(&bin).join("Brain.app/Contents/Frameworks"));
    let link = root.path().join("brain");
    std::os::unix::fs::symlink(&program, &link).unwrap();

    assert_eq!(runtime_found(&link), Some(runtime));
}

/// Without a bundle, as on Windows and Linux, the runtime is in `lib/` beside the binary.
#[test]
fn the_runtime_is_found_in_lib_beside_a_binary_with_no_bundle() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let program = bin.join(update::exe_name());
    fs::copy(crate::built(), &program).unwrap();
    let runtime = runtime_in(&bin.join("lib"));

    assert_eq!(runtime_found(&program), Some(runtime));
}

/// `Contents/MacOS` outside an `.app` is no bundle, so a `Frameworks` beside it is not read.
#[test]
fn frameworks_outside_an_app_are_not_the_runtime() {
    let root = tempfile::tempdir().unwrap();
    let macos = root.path().join("x/Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    let program = macos.join(update::exe_name());
    fs::copy(crate::built(), &program).unwrap();
    runtime_in(&root.path().join("x/Contents/Frameworks"));

    assert_eq!(runtime_found(&program), None);
}
