//! Whether another screen capture runs here: one that holds its segment file open.

use brain_platform::screen::other_capturer;

#[test]
fn no_capture_file_is_no_second_capturer() {
    let root = tempfile::tempdir().unwrap();

    assert!(!other_capturer(None));
    assert!(!other_capturer(Some(&root.path().join("never-made.db"))));
}

/// A stand-in for the other capture: a process of this test's own, holding the file open.
#[cfg(target_os = "macos")]
#[test]
fn a_second_capturer_is_seen() {
    use std::fs::File;
    use std::process::{Command, Stdio};

    let root = tempfile::tempdir().unwrap();
    let segments = root.path().join("segments.db");
    std::fs::write(&segments, b"made up").unwrap();
    // This process reading the file, as the hours bridge does, is not a second capturer.
    let _own = File::open(&segments).unwrap();
    assert!(!other_capturer(Some(&segments)));

    let mut capture = Command::new("/bin/sleep")
        .arg("60")
        .stdin(File::open(&segments).unwrap())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let running = other_capturer(Some(&segments));
    capture.kill().unwrap();
    capture.wait().unwrap();

    assert!(running);
    assert!(!other_capturer(Some(&segments)));
}

#[cfg(target_os = "macos")]
#[test]
fn a_capture_file_that_cannot_be_looked_at_counts_as_running() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let closed = root.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    let mode = |bits| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits));
    mode(0o000).unwrap();

    let running = other_capturer(Some(&closed.join("segments.db")));
    mode(0o700).unwrap();

    assert!(running);
}

/// No capture ran on the other systems, so there is none to look for.
#[cfg(not(target_os = "macos"))]
#[test]
fn another_system_has_no_second_capturer() {
    let root = tempfile::tempdir().unwrap();
    let segments = root.path().join("segments.db");
    std::fs::write(&segments, b"made up").unwrap();

    assert!(!other_capturer(Some(&segments)));
}
