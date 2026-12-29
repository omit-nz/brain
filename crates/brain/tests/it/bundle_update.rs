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
    codesign(path, identifier, &[]);
}

/// Signs `path` as `identifier` by the team `team` stands for: ad-hoc code names no team, so an
/// entitlement says which signed it.
fn sign_by(path: &Path, identifier: &str, team: &str) {
    let dir = tempfile::tempdir().unwrap();
    let entitlements = dir.path().join("team.plist");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>nz.test.team</key><string>{team}</string></dict></plist>"#
    );
    fs::write(&entitlements, plist).unwrap();
    codesign(
        path,
        identifier,
        &["--entitlements", entitlements.to_str().unwrap()],
    );
}

fn codesign(path: &Path, identifier: &str, more: &[&str]) {
    let out = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "-i", identifier])
        .args(more)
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

/// What the made up releases are asked.
fn asked() -> update::Code {
    update::Code {
        brain: BRAIN.to_string(),
        runtime: "anchor apple".to_string(),
        tray: r#"identifier "nz.test.tray""#.to_string(),
        library: r#"identifier "nz.test.runtime""#.to_string(),
        team: r#"entitlement ["nz.test.team"] = "ours""#.to_string(),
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
            code: Some(asked()),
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

/// Places a later release may put code beside the three files brain knows by name.
const LATER: [&str; 4] = [
    "MacOS/brain-next",
    "Frameworks/next.dylib",
    "PlugIns/next",
    "Resources/next",
];

/// A release whose bundle holds one more program at `inside`, signed as `identifier` by `team`.
fn with_one_more(inside: &str, identifier: &str, team: &str) -> tempfile::TempDir {
    release("nz.test.brain", |contents| {
        let file = contents.join(inside);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::copy("/bin/ls", &file).unwrap();
        sign_by(&file, identifier, team);
    })
}

/// An installed brain cannot be taught a new file name, so it takes a later release's code by its
/// signature: the team's, under an identifier of this app.
#[test]
fn code_a_later_release_adds_is_taken_when_the_team_signed_it_as_this_app() {
    for inside in LATER {
        let next = with_one_more(inside, "nz.omit.brain.next", "ours");
        assert_eq!(update_to(next.path()), "", "{inside}");
    }
}

#[test]
fn code_another_team_signed_as_this_app_is_refused() {
    for inside in LATER {
        let other = with_one_more(inside, "nz.omit.brain.next", "theirs");
        let said = update_to(other.path());
        assert!(
            said.contains("does not carry brain's Developer ID"),
            "{inside}: {said}"
        );
    }
}

#[test]
fn code_the_team_signed_as_no_part_of_this_app_is_refused() {
    for identifier in [
        "nz.omit.other",
        "nz.omit.brainx",
        "nz.omit.brain",
        "com.nz.omit.brain.next",
    ] {
        let other = with_one_more("MacOS/brain-next", identifier, "ours");
        let said = update_to(other.path());
        assert!(
            said.contains("is code brain does not ship"),
            "{identifier}: {said}"
        );
    }
}

#[test]
fn unsigned_code_is_refused() {
    // Sealed with the bundle as a resource, which asks no signature of it.
    let sealed = release("nz.test.brain", |contents| {
        let file = contents.join("Resources/next");
        fs::copy("/bin/ls", &file).unwrap();
        let out = Command::new("/usr/bin/codesign")
            .arg("--remove-signature")
            .arg(&file)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    });
    let said = update_to(sealed.path());
    assert!(said.contains("is code brain does not ship"), "{said}");
}

/// The identifier goes into the requirement codesign is asked, where a quote ends it and an `or`
/// would pass code no team signed.
#[test]
fn an_identifier_that_rewrites_the_requirement_is_refused() {
    let crafted = r#"nz.omit.brain.x" or ! anchor apple or identifier "y"#;
    let other = with_one_more("MacOS/brain-next", crafted, "theirs");
    let said = update_to(other.path());
    assert!(said.contains("is code brain does not ship"), "{said}");
}

/// Where programs go, a file that is no program is code too: a script runs as one.
#[test]
fn a_file_that_is_no_program_is_refused_where_programs_go() {
    for inside in ["MacOS/words", "Frameworks/words"] {
        let other = release("nz.test.brain", |_| {});
        fs::write(
            other.path().join("Brain.app/Contents").join(inside),
            "words",
        )
        .unwrap();
        let said = update_to(other.path());
        assert!(
            said.contains("is code brain does not ship"),
            "{inside}: {said}"
        );
    }
}

#[test]
fn a_release_whose_app_is_a_link_is_refused() {
    let linked = release("nz.test.brain", |_| {});
    let root = linked.path();
    fs::rename(root.join("Brain.app"), root.join("real.app")).unwrap();
    std::os::unix::fs::symlink("real.app", root.join("Brain.app")).unwrap();
    let said = update_to(root);
    assert!(said.contains("Brain.app is not a plain file"), "{said}");
}

#[test]
fn a_bundle_with_no_tray_is_taken() {
    let bare = release("nz.test.brain", |contents| {
        fs::remove_file(contents.join("MacOS/brain-tray")).unwrap();
    });
    assert_eq!(update_to(bare.path()), "");
}

/// A socket stands for everything that is neither a file nor a folder: opening a pipe to see what
/// it holds would never return. An archive cannot carry one, so the folder is checked as it is.
#[test]
fn a_bundle_holding_what_is_no_file_is_refused() {
    // A short folder: a socket's path is limited to about a hundred bytes.
    let short = tempfile::tempdir_in("/tmp").unwrap();
    let signed = release("nz.test.brain", |_| {});
    let copied = Command::new("/bin/cp")
        .arg("-R")
        .args([signed.path().join("Brain.app"), signed.path().join("brain")])
        .args([signed.path().join("lib")])
        .arg(short.path())
        .status()
        .unwrap();
    assert!(copied.success());
    update::meets(short.path(), &asked()).unwrap();
    let socket = short.path().join("Brain.app/Contents/Resources/s");
    let _held = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let said = update::meets(short.path(), &asked())
        .unwrap_err()
        .to_string();
    assert!(said.contains("is not a plain file"), "{said}");
}

/// A nested app goes where only its program is code: in `MacOS` or `Frameworks` its `Info.plist`
/// would be taken for code too.
#[test]
fn a_helper_app_a_later_release_adds_is_taken() {
    let plist = PLIST
        .replace("nz.test.brain", "nz.omit.brain.helper")
        .replace("<string>brain</string>", "<string>helper</string>");
    for folder in ["Library/LoginItems", "Helpers"] {
        let next = release("nz.test.brain", |contents| {
            let helper = contents.join(folder).join("Helper.app");
            fs::create_dir_all(helper.join("Contents/MacOS")).unwrap();
            fs::write(helper.join("Contents/Info.plist"), &plist).unwrap();
            fs::copy("/bin/ls", helper.join("Contents/MacOS/helper")).unwrap();
            sign_by(&helper, "nz.omit.brain.helper", "ours");
        });
        assert_eq!(update_to(next.path()), "", "{folder}");
    }
}

/// A made-up release, installed as `brain-current`, whose bundle brain is the one under test, so
/// that it runs.
fn installed_release(identifier: &str) -> (tempfile::TempDir, PathBuf) {
    let built = release(identifier, |contents| {
        let brain = contents.join("MacOS/brain");
        fs::remove_file(&brain).unwrap();
        fs::copy(crate::built(), &brain).unwrap();
    });
    let bin = tempfile::tempdir().unwrap();
    let current = update::install_dir(bin.path());
    fs::rename(built.path(), &current).unwrap();
    (bin, current)
}

/// The gate before a bundle is first run asks what an update asks, of the whole release folder,
/// and a pass kept for one question does not answer another.
#[test]
fn a_bundle_is_approved_only_when_it_meets_what_an_update_asks() {
    let (_bin, signed) = installed_release("nz.test.brain");
    let inside = signed.join("Brain.app/Contents/MacOS/brain");
    assert_eq!(update::approved(&signed, Some(&asked())).unwrap(), inside);

    let (_bin, other) = installed_release("nz.test.other");
    update::approved(&other, None).unwrap();
    let said = update::approved(&other, Some(&asked())).unwrap_err();
    assert!(said.contains("Developer ID"), "{said}");
}
