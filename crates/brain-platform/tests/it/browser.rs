//! Finding the default browser for `http`, with a planted data folder and `xdg-settings`.

#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brain_platform::browser::default_for_http_in;

fn stub_xdg_settings(dir: &Path, answer: &str) -> PathBuf {
    let stub = dir.join("xdg-settings");
    std::fs::write(
        &stub,
        format!("#!/bin/sh\n[ \"$1 $2\" = \"get default-web-browser\" ] && echo '{answer}'\n"),
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    stub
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

#[test]
fn the_default_browser_for_http_is_found() {
    let root = tempfile::tempdir().unwrap();
    let xdg = stub_xdg_settings(root.path(), "example-browser.desktop");
    let home = root.path().join("home");
    let (first, second) = (root.path().join("first"), root.path().join("second"));
    std::fs::create_dir_all(&first).unwrap();
    let dirs = [first.clone(), second.clone()];

    // In a data folder after one that lacks it, by its full path.
    let shared = plant(&second, "example-browser.desktop");
    let found = default_for_http_in(&xdg, &home, &dirs).unwrap();
    assert_eq!(found.program, Path::new("gio"));
    assert_eq!(found.args, launched(&shared));

    // The person's own data folder comes first.
    let own = plant(&home, "example-browser.desktop");
    assert_eq!(
        default_for_http_in(&xdg, &home, &dirs).unwrap().args,
        launched(&own)
    );

    // A named file that is nowhere, no answer, or no xdg-settings: the browser cannot be opened.
    let missing = stub_xdg_settings(&first, "other-browser.desktop");
    let none = stub_xdg_settings(&second, "");
    for program in [missing, none, root.path().join("no-xdg-settings")] {
        let err = default_for_http_in(&program, &home, &dirs).unwrap_err();
        assert!(
            err.to_string().starts_with("could not open your browser"),
            "{err}"
        );
    }
}
