//! What `brain start` refuses to write.

use brain_platform::service::Item;

use super::{Setup, TOOL, items::item_file};

/// A task with no account in it is one Windows may take for anyone's.
#[test]
fn a_task_is_not_written_without_the_account_it_is_for() {
    let s = Setup::new(true);
    s.h.init();
    for domain in ["", "PC"] {
        let mut brain = s.h.brain();
        let out = brain
            .env("USERPROFILE", s.user.path())
            .env(TOOL, s.stub.path())
            .env("USERDOMAIN", domain)
            .env_remove("USERNAME")
            .arg("start")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains("USERNAME"), "{said}");
        assert!(!item_file(s.user.path(), Item::Daemon).exists());
        assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
    }
}
