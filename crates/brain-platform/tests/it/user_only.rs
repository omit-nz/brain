//! Files only this user can read, and the process group a scheduled task's program runs in, on a
//! real temporary folder of the machine the tests run on.

use std::path::Path;

use brain_platform::fs::{lock_to_user, open_append_user_only, write_user_only};

/// The rules on `path`: on Windows the SIDs its access list grants, whether that list ignores
/// its folder's, and this user's SID; on Unix its mode.
#[cfg(windows)]
fn readers(path: &Path) -> (Vec<String>, bool, String) {
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "$acl = Get-Acl -LiteralPath '{}'; \
                 [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
                 $acl.AreAccessRulesProtected; \
                 $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | \
                 ForEach-Object {{ $_.IdentityReference.Value }}",
                // A single-quoted PowerShell string doubles a quote.
                path.display().to_string().replace('\'', "''")
            ),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines().map(|l| l.trim().to_string());
    let me = lines.next().unwrap();
    let protected = lines.next().unwrap() == "True";
    (lines.collect(), protected, me)
}

#[cfg(windows)]
fn assert_mine(path: &Path) {
    let (sids, protected, me) = readers(path);
    assert_eq!(sids, [me], "{}", path.display());
    assert!(protected, "{} takes its folder's rules", path.display());
}

#[cfg(unix)]
fn assert_mine(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let want = if path.is_dir() { 0o700 } else { 0o600 };
    assert_eq!(mode, want, "{}", path.display());
}

#[test]
fn a_user_only_file_and_its_folder_are_this_users_alone() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("O'Brien folder").join("chatgpt");
    write_user_only(&dir, "key", b"first").unwrap();
    assert_mine(&dir);
    assert_mine(&dir.join("key"));
    assert_eq!(std::fs::read(dir.join("key")).unwrap(), b"first");
    // Someone else was granted the file; writing it again takes that away.
    #[cfg(windows)]
    {
        let granted = std::process::Command::new("icacls")
            .arg(dir.join("key"))
            .args(["/grant", "*S-1-1-0:R"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        assert_eq!(readers(&dir.join("key")).0.len(), 2);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("key"), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    write_user_only(&dir, "key", b"second").unwrap();
    assert_mine(&dir.join("key"));
    assert_eq!(std::fs::read(dir.join("key")).unwrap(), b"second");
    // A log made in the folder is the user's alone too.
    let log = dir.join("tunnel.log");
    drop(open_append_user_only(&log).unwrap());
    assert_mine(&log);
}

#[test]
fn a_link_is_not_locked() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target");
    std::fs::write(&target, "x").unwrap();
    let link = root.path().join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&target, &link).is_err() {
        // Making a link needs developer mode or admin rights.
        return;
    }
    assert!(lock_to_user(&link).is_err());
}

/// Outside Windows there is no group, so nothing is ended or waited for. On Windows the group is
/// proven by brain's own test of the scheduled task, whose program joins one.
#[cfg(not(windows))]
#[test]
fn outside_windows_there_is_no_group() {
    use brain_platform::process::{end_group, group_exists};
    let name = format!("brain-test-group-{}", std::process::id());
    assert!(!group_exists(&name));
    assert!(!end_group(&name, std::time::Duration::from_secs(1)).unwrap());
}
