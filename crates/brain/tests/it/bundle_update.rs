//! A release that holds `Brain.app` is checked whole before it is installed. Ad-hoc signatures
//! stand in for omit's: an identifier for brain's requirement, `anchor apple` for the team's.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use brain::update;

use crate::update::{Entry, NEW, archive_with, install_and_update_with, installed, key, public};

const BRAIN: &str = r#"identifier "nz.test.brain""#;
const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>nz.test.brain</string>
<key>CFBundleExecutable</key><string>brain</string>
<key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#;

fn sign(path: &Path, identifier: &str) {
    let out = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "-i", identifier])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A release folder of the bridge layout: brain and its library at the root, and a bundle holding
/// brain, brain-tray and the library. `before` changes the bundle before it is sealed under
/// `identifier`.
fn release(identifier: &str, before: impl Fn(&Path)) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let contents = root.join("Brain.app/Contents");
    for folder in ["MacOS", "Frameworks", "Resources"] {
        fs::create_dir_all(contents.join(folder)).unwrap();
    }
    fs::create_dir_all(root.join("lib")).unwrap();
    fs::copy("/usr/bin/true", root.join("brain")).unwrap();
    sign(&root.join("brain"), "nz.test.brain");
    fs::copy("/bin/cat", root.join("lib").join(update::runtime_name())).unwrap();
    fs::write(contents.join("Info.plist"), PLIST).unwrap();
    fs::copy("/usr/bin/true", contents.join("MacOS/brain")).unwrap();
    fs::copy("/bin/ls", contents.join("MacOS/brain-tray")).unwrap();
    fs::copy(
        "/bin/cat",
        contents.join("Frameworks").join(update::runtime_name()),
    )
    .unwrap();
    sign(&contents.join("MacOS/brain-tray"), "nz.test.tray");
    sign(
        &contents.join("Frameworks").join(update::runtime_name()),
        "nz.test.runtime",
    );
    before(&contents);
    sign(&root.join("Brain.app"), identifier);
    dir
}

/// Every file and link under `dir`, as paths inside `root`.
fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && !path.is_symlink() {
            walk(root, &path, out);
        } else {
            out.push(path.strip_prefix(root).unwrap().to_path_buf());
        }
    }
}

/// Updates an old install to `release`, and says what the update said: nothing when it installed.
/// A refused release leaves the old install.
fn update_to(release: &Path) -> String {
    let mut paths = Vec::new();
    walk(release, release, &mut paths);
    let held: Vec<(String, Vec<u8>, Option<PathBuf>)> = paths
        .iter()
        .map(|p| {
            let full = release.join(p);
            let link = fs::read_link(&full).ok();
            let body = if link.is_some() {
                Vec::new()
            } else {
                fs::read(&full).unwrap()
            };
            (p.to_string_lossy().into_owned(), body, link)
        })
        .collect();
    let entries: Vec<(String, Entry)> = held
        .iter()
        .map(|(path, body, link)| {
            let entry = match link {
                Some(target) => Entry::Link(target),
                None => Entry::File(body),
            };
            (path.clone(), entry)
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let k = key(1);
    let archive = archive_with(dir.path(), NEW, std::slice::from_ref(&k), &entries);
    let (root, r) = install_and_update_with(
        &archive,
        &update::Trust {
            keys: vec![public(&k)],
            code: Some(update::Code {
                brain: BRAIN.to_string(),
                runtime: "anchor apple".to_string(),
                tray: r#"identifier "nz.test.tray""#.to_string(),
                library: r#"identifier "nz.test.runtime""#.to_string(),
            }),
        },
    );
    match r {
        Ok(_) => String::new(),
        Err(e) => {
            assert_eq!(
                installed(root.path()),
                ("binary old".into(), "runtime old".into())
            );
            format!("{e:#}")
        }
    }
}

#[test]
fn a_bundle_release_verifies_the_bundle() {
    let signed = release("nz.test.brain", |_| {});
    assert_eq!(update_to(signed.path()), "");
    let changed = signed.path().join("Brain.app/Contents/Resources/added");
    fs::write(changed, "after signing").unwrap();
    let said = update_to(signed.path());
    assert!(said.contains("Brain.app"), "{said}");
}

#[test]
fn a_bundle_signed_by_another_team_is_refused() {
    let other = release("nz.test.other", |_| {});
    let said = update_to(other.path());
    assert!(
        said.contains("does not carry brain's Developer ID"),
        "{said}"
    );
}

#[test]
fn a_bundle_with_foreign_code_inside_is_refused() {
    for inside in ["MacOS/brain-tray", "Frameworks"] {
        let other = release("nz.test.brain", |contents| {
            let mut file = contents.join(inside);
            if file.is_dir() {
                file = file.join(update::runtime_name());
            }
            sign(&file, "nz.test.elsewhere");
        });
        let said = update_to(other.path());
        assert!(
            said.contains("does not carry brain's Developer ID"),
            "{inside}: {said}"
        );
    }
}

#[test]
fn a_bundle_with_code_brain_does_not_ship_is_refused() {
    for inside in [
        "Resources/helper",
        "PlugIns/helper",
        "MacOS/helper",
        "Frameworks/helper.dylib",
    ] {
        let other = release("nz.test.brain", |contents| {
            let file = contents.join(inside);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::copy("/bin/ls", &file).unwrap();
            sign(&file, "nz.test.tray");
        });
        let said = update_to(other.path());
        assert!(
            said.contains("is code brain does not ship"),
            "{inside}: {said}"
        );
    }
}

#[test]
fn a_bundle_with_a_link_inside_is_refused() {
    let linked = release("nz.test.brain", |contents| {
        std::os::unix::fs::symlink("/bin/ls", contents.join("Resources/link")).unwrap();
    });
    let said = update_to(linked.path());
    assert!(said.contains("not a plain file"), "{said}");
}

#[test]
fn an_old_layout_release_still_verifies() {
    let old = release("nz.test.brain", |_| {});
    fs::remove_dir_all(old.path().join("Brain.app")).unwrap();
    assert_eq!(update_to(old.path()), "");
}

#[test]
fn a_tray_at_the_release_root_is_checked_too() {
    let tray = |identifier: &str| {
        let dir = release("nz.test.brain", |_| {});
        let file = dir.path().join("brain-tray");
        fs::copy("/bin/ls", &file).unwrap();
        sign(&file, identifier);
        dir
    };
    assert_eq!(update_to(tray("nz.test.tray").path()), "");
    let said = update_to(tray("nz.test.elsewhere").path());
    assert!(
        said.contains("does not carry brain's Developer ID"),
        "{said}"
    );
    let linked = release("nz.test.brain", |_| {});
    std::os::unix::fs::symlink("/bin/ls", linked.path().join("brain-tray")).unwrap();
    let said = update_to(linked.path());
    assert!(said.contains("brain-tray is not a plain file"), "{said}");
}
