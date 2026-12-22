//! The macOS grants behind a fake, so no test ever makes macOS ask anyone for anything.

use std::cell::RefCell;

use brain_platform::dialog::Answer;
use brain_platform::screen::mac::{Grants, Permission, ask, screen_recording_lapse};

#[derive(Default)]
struct Fake {
    screen_recording: bool,
    requested: RefCell<Vec<Permission>>,
}

impl Grants for Fake {
    fn screen_recording(&self) -> bool {
        self.screen_recording
    }

    fn request(&self, permission: Permission) {
        self.requested.borrow_mut().push(permission);
    }
}

#[test]
fn permissions_are_asked_after_the_yes_only() {
    let grants = Fake::default();

    ask(Answer::No, &grants);

    assert_eq!(*grants.requested.borrow(), []);

    ask(Answer::Yes, &grants);

    let browsers = [
        "com.google.Chrome",
        "com.google.Chrome.beta",
        "com.google.Chrome.canary",
        "org.chromium.Chromium",
        "com.microsoft.edgemac",
        "com.brave.Browser",
        "company.thebrowser.Browser",
        "company.thebrowser.dia",
        "com.operasoftware.Opera",
        "com.vivaldi.Vivaldi",
    ];
    let mut expected = vec![Permission::Accessibility, Permission::ScreenRecording];
    expected.extend(browsers.map(Permission::Automation));
    assert_eq!(*grants.requested.borrow(), expected);
}

#[test]
fn a_lapsed_screen_recording_grant_is_said_in_the_tray_and_status() {
    let mut grants = Fake {
        screen_recording: true,
        ..Fake::default()
    };
    assert_eq!(screen_recording_lapse(&grants), None);

    grants.screen_recording = false;
    let lapse = screen_recording_lapse(&grants).unwrap();

    assert_eq!(lapse.tray, "Screen Recording is not allowed");
    assert_eq!(
        lapse.status,
        "screen context: brain is not allowed Screen Recording in System Settings, \
         Privacy & Security"
    );
    // Saying that it lapsed asks for nothing.
    assert_eq!(*grants.requested.borrow(), []);
}
