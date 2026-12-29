//! `codesign::check` on an ad-hoc signed bundle.

use std::fs;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::process::Command;

use brain_platform::codesign;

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
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_changed_byte_inside_nested_code_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Brain.app");
    let contents = bundle.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    fs::create_dir_all(contents.join("Frameworks")).unwrap();
    fs::write(contents.join("Info.plist"), PLIST).unwrap();
    fs::copy("/usr/bin/true", contents.join("MacOS/brain")).unwrap();
    let nested = contents.join("Frameworks/nested.dylib");
    fs::copy("/bin/cat", &nested).unwrap();
    sign(&nested, "nz.test.runtime");
    sign(&bundle, "nz.test.brain");
    let ask = r#"identifier "nz.test.brain""#;
    codesign::check(&bundle, ask).unwrap();

    let mut file = fs::OpenOptions::new().write(true).open(&nested).unwrap();
    file.seek(SeekFrom::Start(20_000)).unwrap();
    file.write_all(b"x").unwrap();
    drop(file);
    assert!(codesign::check(&bundle, ask).is_err());
}

/// The updater asks each Mach-O and program its own requirement, so a nested bundle of resources
/// alone is checked only by `--deep`.
#[test]
fn a_changed_resource_inside_a_nested_bundle_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Brain.app");
    let contents = bundle.join("Contents");
    let plugin = contents.join("PlugIns/words.bundle");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    fs::create_dir_all(plugin.join("Contents/Resources")).unwrap();
    fs::write(contents.join("Info.plist"), PLIST).unwrap();
    fs::write(plugin.join("Contents/Info.plist"), PLIST).unwrap();
    let word = plugin.join("Contents/Resources/word");
    fs::write(&word, "as signed").unwrap();
    fs::copy("/usr/bin/true", contents.join("MacOS/brain")).unwrap();
    sign(&plugin, "nz.test.words");
    sign(&bundle, "nz.test.brain");
    let ask = r#"identifier "nz.test.brain""#;
    codesign::check(&bundle, ask).unwrap();

    fs::write(&word, "changed after").unwrap();
    assert!(codesign::check(&bundle, ask).is_err());
}

#[test]
fn the_identifier_is_what_the_file_was_signed_with() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("program");
    fs::copy("/usr/bin/true", &file).unwrap();
    sign(&file, "nz.test.program");
    assert_eq!(
        codesign::identifier(&file),
        Ok("nz.test.program".to_string())
    );
    let out = Command::new("/usr/bin/codesign")
        .arg("--remove-signature")
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let unsigned = codesign::identifier(&file).unwrap_err();
    assert!(unsigned.contains("not signed"), "{unsigned}");
}
