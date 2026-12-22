//! The accessibility tree on macOS: the window an app has focused, a walk of it that reads roles
//! and never what an element says, and the file a window names.

use std::collections::VecDeque;
use std::ffi::c_float;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CFURL};

use super::{Mac, Unread};

/// The most elements one walk reads; a bigger window is not known to be free of what is sought.
pub(super) const BUDGET: usize = 2000;
/// The longest a sample may spend walking one window. Checked between reads, so a walk can run
/// past it by one read's timeout.
pub(super) const WALK: Duration = Duration::from_millis(1500);
/// How long one read of an app may take before it counts as unread.
const READ: c_float = 0.5;

// Apple's names, which the crate does not export: they are C macros.
pub(super) const ROLE: &str = "AXRole";
pub(super) const SUBROLE: &str = "AXSubrole";
pub(super) const TITLE: &str = "AXTitle";
pub(super) const DOCUMENT: &str = "AXDocument";
const URL: &str = "AXURL";
const CHILDREN: &str = "AXChildren";
const FOCUSED_WINDOW: &str = "AXFocusedWindow";
const FOCUSED_APPLICATION: &str = "AXFocusedApplication";
pub(super) const WEB_AREA: &str = "AXWebArea";
pub(super) const SECURE_TEXT_FIELD: &str = "AXSecureTextField";

pub(super) enum Found<E> {
    Yes(E),
    No,
    /// An element could not be read, or the walk ran past its budget or its deadline.
    Unknown,
}

/// The first element under `root`, itself included and nearest first, that `want` is true of,
/// reading at most `budget` elements and starting none after `until`.
pub(super) fn find<M: Mac>(
    mac: &M,
    root: &M::Element,
    budget: usize,
    until: Instant,
    want: impl Fn(&M::Element) -> Result<bool, Unread>,
) -> Found<M::Element> {
    let mut queue = VecDeque::from([root.clone()]);
    let mut read = 0;
    while let Some(element) = queue.pop_front() {
        read += 1;
        if read > budget || Instant::now() > until {
            return Found::Unknown;
        }
        match want(&element) {
            Err(Unread) => return Found::Unknown,
            Ok(true) => return Found::Yes(element),
            Ok(false) => {}
        }
        match mac.children(&element) {
            Ok(children) => queue.extend(children),
            Err(Unread) => return Found::Unknown,
        }
    }
    Found::No
}

/// `element`'s role and subrole. A secure text field is a text field by role and says what it
/// is in its subrole.
pub(super) fn roles<M: Mac>(mac: &M, element: &M::Element) -> Result<[Option<String>; 2], Unread> {
    Ok([
        mac.attribute(element, ROLE)?,
        mac.attribute(element, SUBROLE)?,
    ])
}

/// Whether an element of these [`roles`] is a `role`.
pub(super) fn has(roles: &[Option<String>; 2], role: &str) -> bool {
    roles.iter().any(|r| r.as_deref() == Some(role))
}

/// Whether `element`'s role or subrole is `role`. The subrole is read only when the role does
/// not match; a read that fails is unknown either way.
pub(super) fn is<M: Mac>(mac: &M, element: &M::Element, role: &str) -> Result<bool, Unread> {
    let named = |name| Ok::<_, Unread>(mac.attribute(element, name)?.as_deref() == Some(role));
    Ok(named(ROLE)? || named(SUBROLE)?)
}

/// The address of the first web area in `window`; text with no colon, such as
/// `missing value`, is none. The gate judges what passes.
pub(super) fn address<M: Mac>(mac: &M, window: &M::Element, until: Instant) -> Option<String> {
    match find(mac, window, BUDGET, until, |e| is(mac, e, WEB_AREA)) {
        Found::Yes(area) => mac.attribute(&area, URL).ok()?.filter(|a| a.contains(':')),
        Found::No | Found::Unknown => None,
    }
}

/// The file a window's `AXDocument` names: a local `file:` address, decoded. Anything else,
/// or an address that does not decode, names none.
pub fn document_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut it = path.bytes();
    while let Some(b) = it.next() {
        if b != b'%' {
            bytes.push(b);
            continue;
        }
        let hex = [it.next()?, it.next()?];
        let byte = u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?;
        // A slash written as `%2F` is part of a name, which a path cannot hold: keep it written.
        if byte == b'/' {
            bytes.extend_from_slice(b"%2F");
        } else {
            bytes.push(byte);
        }
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

/// Whether this process holds the Accessibility grant.
pub(super) fn trusted() -> bool {
    // SAFETY: takes no argument and only reads the process's own grant.
    unsafe { AXIsProcessTrusted() }
}

/// Bounds every read this process makes of any app by [`READ`]. A timeout set on the
/// system-wide element applies to every element; one set on an app's element reaches no
/// element under it.
pub(super) fn bound_reads() {
    // SAFETY: the system-wide element makes no call to an app.
    let everything = unsafe { AXUIElement::new_system_wide() };
    // SAFETY: a valid element and a plain number.
    unsafe { everything.set_messaging_timeout(READ) };
}

/// The pid of the app that has the keyboard; `None` when it cannot be read.
pub(super) fn focused_pid() -> Option<i32> {
    // SAFETY: the system-wide element makes no call to an app.
    let everything = unsafe { AXUIElement::new_system_wide() };
    let app = value(&everything, FOCUSED_APPLICATION).ok()??;
    let app = app.downcast::<AXUIElement>().ok()?;
    let mut pid = 0;
    // SAFETY: `pid` is a valid place for the answer.
    let error = unsafe { app.pid(NonNull::from(&mut pid)) };
    (error == AXError::Success && pid > 0).then_some(pid)
}

/// Asks app `pid` to build its windows' trees, as Electron does once `AXManualAccessibility`
/// is set. Never `AXEnhancedUserInterface`, which is reported to disturb window managers.
pub(super) fn ask_for_tree(pid: i32) {
    // SAFETY: creating an element for a pid makes no call to the app.
    let app = unsafe { AXUIElement::new_application(pid) };
    let name = CFString::from_static_str("AXManualAccessibility");
    // SAFETY: a valid element, name and value. An app that refuses it answers with an error,
    // which changes nothing.
    let _ = unsafe { app.set_attribute_value(&name, CFBoolean::new(true).as_ref()) };
}

/// The window app `pid` has focused.
pub(super) fn focused_window(pid: i32) -> Option<CFRetained<AXUIElement>> {
    // SAFETY: creating an element for a pid makes no call to the app; one that has gone
    // answers every read with an error.
    let app = unsafe { AXUIElement::new_application(pid) };
    value(&app, FOCUSED_WINDOW)
        .ok()??
        .downcast::<AXUIElement>()
        .ok()
}

/// One attribute of `element`: `Ok(None)` when it has none, `Err` when the app did not answer.
fn value(element: &AXUIElement, name: &str) -> Result<Option<CFRetained<CFType>>, Unread> {
    let name = CFString::from_str(name);
    let mut out: *const CFType = std::ptr::null();
    // SAFETY: `out` is a valid place for the answer, which the call hands over retained.
    let error = unsafe { element.copy_attribute_value(&name, NonNull::from(&mut out)) };
    if error == AXError::NoValue || error == AXError::AttributeUnsupported {
        return Ok(None);
    }
    if error != AXError::Success {
        return Err(Unread);
    }
    // SAFETY: on success `out` is null or a retained object the caller now owns.
    Ok(NonNull::new(out.cast_mut()).map(|p| unsafe { CFRetained::from_raw(p) }))
}

/// An attribute as text: a string as it is, a URL as its address, anything else as none.
pub(super) fn attribute(element: &AXUIElement, name: &str) -> Result<Option<String>, Unread> {
    let Some(v) = value(element, name)? else {
        return Ok(None);
    };
    if let Some(s) = v.downcast_ref::<CFString>() {
        return Ok(Some(s.to_string()));
    }
    Ok(v.downcast_ref::<CFURL>().map(|u| u.string().to_string()))
}

pub(super) fn children(element: &AXUIElement) -> Result<Vec<CFRetained<AXUIElement>>, Unread> {
    let Some(v) = value(element, CHILDREN)? else {
        return Ok(Vec::new());
    };
    let array = v.downcast::<CFArray>().map_err(|_| Unread)?;
    // SAFETY: an array holds CF objects, each checked for its type below.
    let array = unsafe { array.cast_unchecked::<CFType>() };
    let mut out = Vec::with_capacity(array.len());
    for i in 0..array.len() {
        let item = array.get(i).ok_or(Unread)?;
        out.push(item.downcast::<AXUIElement>().map_err(|_| Unread)?);
    }
    Ok(out)
}
