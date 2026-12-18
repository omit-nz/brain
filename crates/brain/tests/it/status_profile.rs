//! `brain status` warns before an installed bundle's provisioning profile lapses.

use std::fs;

use brain::status_profile;
use jiff::civil::date;

#[test]
fn status_warns_30_days_before_the_profile_lapses() {
    let install = tempfile::tempdir().unwrap();
    let today = date(2026, 12, 19);
    assert_eq!(status_profile::warning(install.path(), today), None);
    let resources = install.path().join("Brain.app/Contents/Resources");
    fs::create_dir_all(&resources).unwrap();
    for (expires, warns) in [
        ("2027-01-19", false),
        ("2027-01-18", true),
        ("2026-12-01", true),
    ] {
        fs::write(resources.join("profile-expires"), format!("{expires}\n")).unwrap();
        let said = status_profile::warning(install.path(), today);
        assert_eq!(said.is_some(), warns, "{expires}: {said:?}");
    }

    // The command says it for the install it reads.
    let user = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let vault = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = crate::confined(&crate::built(), user.path())
            .env("BRAIN_HOME", home.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    run(&[
        "init",
        "--me",
        "r",
        "--vault",
        vault.path().to_str().unwrap(),
    ]);
    let current = run(&["install-dir"]);
    let resources = std::path::Path::new(current.trim()).join("Brain.app/Contents/Resources");
    assert!(current.trim().ends_with("brain-current"), "{current}");
    fs::create_dir_all(&resources).unwrap();
    fs::write(resources.join("profile-expires"), "2000-01-01\n").unwrap();
    assert!(run(&["status"]).contains("lapses on 2000-01-01"));
    assert!(run(&["status", "--json"]).contains("lapses on 2000-01-01"));
}
