use std::fs;

use brain_platform::fs::{copy_private, remove_tree, set_private_tree};

#[test]
fn remove_tree_removes_every_file() {
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("screen");
    fs::create_dir_all(t.join("a/b")).unwrap();
    fs::write(t.join("a/b/x"), "1").unwrap();
    fs::write(t.join("y"), "2").unwrap();
    remove_tree(&t).unwrap();
    assert!(!t.exists());
    // Already gone is fine: a delete never fails because it ran twice.
    remove_tree(&t).unwrap();
}

#[test]
fn remove_tree_refuses_a_link() {
    #[cfg(unix)]
    {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("keep"), "1").unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(remove_tree(&link).is_err());
        assert!(real.join("keep").exists());
    }
}

#[cfg(unix)]
#[test]
fn set_private_tree_sets_modes() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("t");
    fs::create_dir_all(t.join("sub")).unwrap();
    fs::write(t.join("sub/f"), "1").unwrap();
    fs::set_permissions(t.join("sub/f"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(t.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
    set_private_tree(&t).unwrap();
    let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&t), 0o700);
    assert_eq!(mode(&t.join("sub")), 0o700);
    assert_eq!(mode(&t.join("sub/f")), 0o600);
}

#[test]
fn copy_private_keeps_content_and_makes_it_private() {
    let d = tempfile::tempdir().unwrap();
    let from = d.path().join("from");
    fs::create_dir_all(from.join("sub")).unwrap();
    fs::write(from.join("sub/f"), "content").unwrap();
    let to = d.path().join("to");
    copy_private(&from, &to).unwrap();
    assert_eq!(fs::read_to_string(to.join("sub/f")).unwrap(), "content");
    assert_eq!(fs::read_to_string(from.join("sub/f")).unwrap(), "content");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&to).unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(
            fs::metadata(to.join("sub/f")).unwrap().permissions().mode() & 0o077,
            0
        );
    }
}
