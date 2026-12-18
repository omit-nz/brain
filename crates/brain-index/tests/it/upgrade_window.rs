//! The upgrade's notice on Windows and Linux says what this computer can do.

use crate::fixture::Fixture;
use crate::upgrade::{old_brain, upgrade};

fn notice(tool: &std::path::Path) -> String {
    for var in ["BRAIN_ZENITY", "BRAIN_POWERSHELL"] {
        // SAFETY: nextest runs each test in its own process, and nothing else here reads these.
        unsafe { std::env::set_var(var, tool) };
    }
    // SAFETY: as above.
    unsafe { std::env::set_var("DISPLAY", ":99") };
    let f = Fixture::new();
    old_brain(&f, &[("bare.md", "no frontmatter\n")]);
    upgrade(&f);
    brain_index::store::Store::open(f.data.path())
        .unwrap()
        .meta("notice.silent_shared")
        .unwrap()
        .unwrap()
}

#[test]
fn the_upgrade_notice_names_a_window_on_a_desktop() {
    let tool = tempfile::NamedTempFile::new().unwrap();
    let said = notice(tool.path());
    assert!(said.contains("a window on your screen"), "{said}");
}

#[test]
fn the_upgrade_notice_names_no_window_where_none_opens() {
    let said = notice(std::path::Path::new("/nonexistent/tool"));
    assert!(said.contains("needs a desktop session"), "{said}");
}
