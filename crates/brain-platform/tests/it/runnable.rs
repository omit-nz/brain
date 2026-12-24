//! A program on the PATH is one the system would run.

#[cfg(unix)]
#[test]
fn a_file_is_runnable_only_with_an_execute_bit() {
    use std::os::unix::fs::PermissionsExt;

    use brain_platform::process::runnable;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tailscale");
    std::fs::write(&file, "").unwrap();
    let mode = |mode| {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o644);
    assert!(!runnable(&file));
    mode(0o755);
    assert!(runnable(&file));
    // A bit for others alone is none for the file's owner, which this test is. Root runs a file
    // with any bit.
    if !rustix::process::getuid().is_root() {
        mode(0o601);
        assert!(!runnable(&file));
    }
    assert!(
        !runnable(dir.path()),
        "a folder has the bit and is no program"
    );
}
