//! What an update that replaces nothing leaves of the login items.

use std::fs;

use brain_platform::service::Item;

use super::items::{register, restart_call};
use super::{Setup, newer_release, update_from};

const BOTH: [Item; 2] = [Item::Daemon, Item::Tray];

/// An install with both items started, a newer release, and the key it is signed with.
fn started() -> (Setup, tempfile::TempDir, String) {
    let s = Setup::new(true);
    for item in BOTH {
        register(&s, Some(s.h.home.path()), item);
    }
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    (s, releases, hex)
}

/// Windows cannot move a folder a program runs from, so both are ended before the swap; one that
/// then fails must not leave them ended.
#[test]
fn a_failed_swap_starts_again_what_it_ended() {
    let (s, releases, hex) = started();
    let before = s.stub.calls().len();
    let current =
        s.h.home
            .path()
            .join("data")
            .join("bin")
            .join("brain-current");
    // What is ended takes the unpacked release with it on Windows; elsewhere nothing is ended,
    // and a folder that cannot be written to cannot be moved to another.
    #[cfg(windows)]
    {
        let bin = current.parent().unwrap().display();
        let gone = format!(
            "@if \"%1\"==\"/end\" for /f \"delims=\" %%d in ('dir /b /ad \"{bin}\\.tmp*\"') do @rd /s /q \"{bin}\\%%d\"\r\n"
        );
        let stub = fs::read_to_string(s.stub.path()).unwrap();
        fs::write(s.stub.path(), gone + &stub).unwrap();
    }
    #[cfg(unix)]
    let writable = |yes| {
        use std::os::unix::fs::PermissionsExt;
        let mode = if yes { 0o755 } else { 0o555 };
        fs::set_permissions(&current, fs::Permissions::from_mode(mode)).unwrap();
    };
    #[cfg(unix)]
    {
        writable(false);
        if fs::write(current.join("probe"), "x").is_ok() {
            println!("skipped: this user writes a folder with no write permission");
            writable(true);
            return;
        }
    }
    let out = update_from(&s, releases.path(), &hex);
    #[cfg(unix)]
    writable(true);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains(&current.display().to_string()), "{said}");
    let calls = s.stub.calls().split_off(before);
    for item in BOTH {
        assert_eq!(
            calls.contains(&restart_call(item)),
            cfg!(windows),
            "{calls:?}"
        );
    }
    // In the order a swap that worked starts them.
    #[cfg(windows)]
    {
        let at = |item| calls.iter().position(|c| *c == restart_call(item));
        assert!(at(Item::Daemon) < at(Item::Tray), "{calls:?}");
    }
}

#[test]
fn an_update_that_fails_its_check_touches_neither_item() {
    let (s, releases, hex) = started();
    let before = s.stub.calls().len();
    let name = format!(
        "brain-9.9.9-{}.tar.gz",
        brain::update::host_target().unwrap()
    );
    let unsigned = releases.path().join(format!("unsigned-{name}"));
    fs::rename(&unsigned, releases.path().join(&name)).unwrap();
    let out = update_from(&s, releases.path(), &hex);
    assert_eq!(out.status.code(), Some(1));
    let calls = s.stub.calls().split_off(before);
    assert!(calls.is_empty(), "{calls:?}");
}

#[cfg(windows)]
#[test]
fn an_update_leaves_a_tray_the_person_quit() {
    let (s, releases, hex) = started();
    fs::remove_file(s.stub.path().with_file_name("up brain tray")).unwrap();
    let before = s.stub.calls().len();
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("restarted the daemon"), "{said}");
    assert!(!said.contains("restarted the tray"), "{said}");
    let calls = s.stub.calls().split_off(before);
    assert!(calls.contains(&restart_call(Item::Daemon)), "{calls:?}");
    assert!(!calls.contains(&restart_call(Item::Tray)), "{calls:?}");
}

/// An item whose end failed may still stop, so it is run again after the swap. The tray, for a
/// daemon is run again whatever is said of it.
#[cfg(windows)]
#[test]
fn an_item_whose_end_failed_is_run_again() {
    let (s, releases, hex) = started();
    // The first question after the tray's end is refused.
    refuse_once(&s, "if not exist \"%~dp0up brain tray\"");
    let before = s.stub.calls().len();
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("refused"), "{said}");
    let calls = s.stub.calls().split_off(before);
    assert!(calls.contains(&restart_call(Item::Tray)), "{calls:?}");
}

/// Nothing was asked to end, so a tray the person quit stays quit.
#[cfg(windows)]
#[test]
fn a_quit_tray_brain_could_not_ask_after_stays_quit() {
    let (s, releases, hex) = started();
    fs::remove_file(s.stub.path().with_file_name("up brain tray")).unwrap();
    refuse_once(&s, "");
    let before = s.stub.calls().len();
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("refused"), "{said}");
    let calls = s.stub.calls().split_off(before);
    assert!(!calls.contains(&restart_call(Item::Tray)), "{calls:?}");
}

/// Has the stub refuse the first question about the tray that comes `when`, a batch condition.
#[cfg(windows)]
fn refuse_once(s: &Setup, when: &str) {
    let refused = format!(
        "@if \"%1\"==\"/state\" if \"%~3\"==\"brain tray\" {when} if not exist \"%~dp0asked\" (echo x>\"%~dp0asked\"& echo refused>&2& exit /b 5)\r\n"
    );
    let stub = fs::read_to_string(s.stub.path()).unwrap();
    fs::write(s.stub.path(), refused + &stub).unwrap();
}
