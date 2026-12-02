#[cfg(unix)]
#[test]
fn screen_folder_and_files_are_private() {
    use std::os::unix::fs::PermissionsExt;

    use brain_screen::{Key, NewSegment, Store};

    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("screen");
    let store = Store::open(&dir, &Key([5; 32])).unwrap();
    store
        .open_segment(&NewSegment {
            bundle_id: "com.example.notes".into(),
            title: "t".into(),
            url: String::new(),
            started_at: 1,
            private: false,
            company_id: None,
        })
        .unwrap();
    store.set_app_enabled("com.example.notes", false).unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    let mut seen = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        assert_eq!(mode(&p) & 0o077, 0, "{}", p.display());
        seen += 1;
    }
    assert!(seen >= 2, "the store and never.json are both there");
}
