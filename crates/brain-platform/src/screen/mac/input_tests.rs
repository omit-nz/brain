//! The lock as a session dictionary says it, over made-up dictionaries.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};

use super::session_locked;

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
