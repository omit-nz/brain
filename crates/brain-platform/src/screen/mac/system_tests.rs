//! The lock as a session dictionary says it and the web engine a bundle carries, over made-up
//! dictionaries and bundles, and the calls this Mac answers without the Accessibility grant,
//! against the session the tests run in.

use std::path::Path;

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};

use super::front::{System, engine};
use super::input::session_locked;
use super::{Embedded, Mac, MacProbe, Unavailable, Unread};
use crate::fs::{Privacy, create_dir_private, write_atomic};
use crate::screen::Probe;

fn session(pairs: &[(&str, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let keys: Vec<_> = pairs.iter().map(|(k, _)| CFString::from_str(k)).collect();
    let keys: Vec<&CFString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&CFType> = pairs.iter().map(|(_, v)| *v).collect();
    CFDictionary::from_slices(&keys, &values)
}

#[test]
fn a_lock_value_that_is_not_false_reads_locked() {
    let yes: &CFType = CFBoolean::new(true).as_ref();
    let no: &CFType = CFBoolean::new(false).as_ref();
    let one = CFNumber::new_i32(1);
    let ready = [
        ("kCGSSessionOnConsoleKey", yes),
        ("kCGSessionLoginDoneKey", yes),
    ];
    let locked = |extra: &[(&str, &CFType)]| {
        let pairs: Vec<_> = ready.iter().chain(extra).copied().collect();
        session_locked(session(&pairs).as_opaque())
    };
    assert!(!locked(&[]));
    assert!(!locked(&[("CGSSessionScreenIsLocked", no)]));
    assert!(locked(&[("CGSSessionScreenIsLocked", yes)]));
    assert!(locked(&[("CGSSessionScreenIsLocked", one.as_ref())]));
}

#[test]
fn a_session_off_the_console_or_not_logged_in_reads_locked() {
    let yes: &CFType = CFBoolean::new(true).as_ref();
    let no: &CFType = CFBoolean::new(false).as_ref();
    let on = ("kCGSSessionOnConsoleKey", yes);
    let done = ("kCGSessionLoginDoneKey", yes);
    let locked = |pairs: &[(&str, &CFType)]| session_locked(session(pairs).as_opaque());
    assert!(!locked(&[on, done]));
    assert!(locked(&[("kCGSSessionOnConsoleKey", no), done]));
    assert!(locked(&[on]));
    assert!(locked(&[done]));
    assert!(locked(&[]));
}

#[test]
fn this_mac_answers_idle_lock_and_secure_input() {
    let mac = System;
    // A session with no window server may answer none, which reads as idle and locked.
    let idle = mac.idle_secs();
    let locked = mac.locked();
    let secure = mac.secure_input();
    eprintln!("idle {idle:?}, locked {locked:?}, secure input {secure}");
    assert!(idle.is_none_or(|s| s < 10 * 365 * 24 * 3600), "{idle:?}");
}

#[test]
fn the_probe_opens_only_with_the_accessibility_grant() {
    let trusted = System.trusted();
    match MacProbe::open() {
        Ok(mut probe) => {
            assert!(trusted);
            // Reading the front app makes no read of any window.
            let front = probe.frontmost();
            eprintln!("front {:?}", front.map(|f| f.bundle_id));
        }
        Err(Unavailable::NoAccessibility) => assert!(!trusted),
    }
}

#[test]
fn a_bundle_says_which_web_engine_it_carries() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = |name: &str, framework: &str| {
        let app = dir.path().join(name);
        create_dir_private(&app.join("Contents/Frameworks").join(framework)).unwrap();
        app
    };
    let chat = bundle("Chat.app", "Electron Framework.framework");
    let shop = bundle("Shop.app", "Chromium Embedded Framework.framework");
    let notes = bundle("Notes.app", "Sparkle.framework");
    assert_eq!(engine(&chat), Ok(Some(Embedded::Electron)));
    assert_eq!(engine(&shop), Ok(Some(Embedded::Chromium)));
    assert_eq!(engine(&notes), Ok(None));
    // nw.js and Qt WebEngine carry Chromium under names of their own.
    for (name, framework) in [
        ("Kiosk.app", "nwjs Framework.framework"),
        ("Viewer.app", "QtWebEngineCore.framework"),
    ] {
        assert_eq!(
            engine(&bundle(name, framework)),
            Ok(Some(Embedded::Chromium)),
            "{framework}"
        );
    }

    // A bundle whose frameworks cannot be looked in may carry any engine: here `Contents` is a
    // file, so whether a framework is under it cannot be told.
    let odd = dir.path().join("Odd.app");
    create_dir_private(&odd).unwrap();
    write_atomic(&odd, Path::new("Contents"), b"", Privacy::Normal).unwrap();
    assert_eq!(engine(&odd), Err(Unread));

    // A bundle no longer at its path, as when an updater has moved it while the app runs.
    assert_eq!(engine(&dir.path().join("Gone.app")), Err(Unread));
}

#[test]
fn an_uncatalogued_chromium_browser_is_told_from_its_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let app = |name: &str, file: &str, bytes: &[u8]| {
        let app = dir.path().join(name);
        let file = Path::new("Contents").join(file);
        create_dir_private(app.join(&file).parent().unwrap()).unwrap();
        write_atomic(&app, &file, bytes, Privacy::Normal).unwrap();
        app
    };
    let browser = Ok(Some(Embedded::Browser));
    let loader = "Frameworks/Example Framework.framework/Helpers/app_mode_loader";
    assert_eq!(engine(&app("Example.app", loader, b"")), browser);
    // An app's own framework of such a name, with no loader in it, is no browser's.
    let helper = "Frameworks/Writer Framework.framework/Helpers/crash_handler";
    assert_eq!(engine(&app("Writer.app", helper, b"")), Ok(None));

    // The shim an installed web app runs as carries no framework, and says what it is in its
    // property list, by either key.
    for (name, key, want) in [
        ("Mail Shim.app", "CrAppModeShortcutID", browser),
        ("Docs Shim.app", "CrBundleIdentifier", browser),
        ("Notes.app", "CFBundleIdentifier", Ok(None)),
    ] {
        let info = format!("<dict><key>{key}</key><string>com.example.app</string></dict>");
        let shim = app(name, "Info.plist", info.as_bytes());
        assert_eq!(engine(&shim), want, "{key}");
    }
    // A property list that cannot be read, here a folder, may say so too.
    let odd = app("Odd.app", "Info.plist/inside", b"");
    assert_eq!(engine(&odd), Err(Unread));
}

#[test]
fn an_app_that_cannot_be_found_has_an_unread_engine() {
    // No process has this pid, so there is no app and no bundle to look in.
    assert_eq!(System.embedded_web(i32::MAX), Err(Unread));
}
