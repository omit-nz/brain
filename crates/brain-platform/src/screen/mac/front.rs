//! The app in front, and the calls of [`Mac`] on this Mac.

use std::path::{Path, PathBuf};

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_application_services::AXUIElement;
use objc2_core_foundation::CFRetained;

use super::{Embedded, Frontmost, Mac, Unread, ax, input};

/// macOS itself.
pub(super) struct System;

/// An element of an app's tree, equal to another when macOS says they are one element.
#[derive(Clone)]
pub(super) struct Element(CFRetained<AXUIElement>);

// SAFETY: an element is an immutable reference to one element of another process's tree.
// CoreFoundation retains and releases it safely from any thread, and the accessibility calls
// are not tied to one. The probe moves it between threads and never shares it (no `Sync`).
unsafe impl Send for Element {}

impl PartialEq for Element {
    fn eq(&self, other: &Element) -> bool {
        *self.0 == *other.0
    }
}

impl Mac for System {
    type Element = Element;

    fn trusted(&self) -> bool {
        ax::trusted()
    }

    fn frontmost(&self) -> Option<Frontmost> {
        frontmost()
    }

    fn secure_input(&self) -> bool {
        input::secure_input()
    }

    fn idle_secs(&self) -> Option<u64> {
        input::idle_secs()
    }

    fn locked(&self) -> Option<bool> {
        input::locked()
    }

    fn alone(&self, pid: i32) -> bool {
        alone(pid).unwrap_or(false)
    }

    fn focused_window(&self, pid: i32) -> Option<Self::Element> {
        ax::focused_window(pid).map(Element)
    }

    fn embedded_web(&self, pid: i32) -> Result<Option<Embedded>, Unread> {
        embedded_web(pid)
    }

    fn ask_for_tree(&self, pid: i32) {
        ax::ask_for_tree(pid)
    }

    fn attribute(&self, element: &Self::Element, name: &str) -> Result<Option<String>, Unread> {
        ax::attribute(&element.0, name)
    }

    fn children(&self, element: &Self::Element) -> Result<Vec<Self::Element>, Unread> {
        Ok(ax::children(&element.0)?.into_iter().map(Element).collect())
    }
}

/// The app that has the keyboard, as the accessibility tree says it now. The workspace's
/// front app only changes as a main run loop turns, which the daemon has none of. An app
/// that does not answer, or has no bundle id, is not read: the catalogue and the never list
/// know apps by it. Objects the lookup hands back autoreleased are freed here, since no run
/// loop drains them.
fn frontmost() -> Option<Frontmost> {
    autoreleasepool(|_| {
        let pid = ax::focused_pid()?;
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        about(&app, pid)
    })
}

fn about(app: &NSRunningApplication, pid: i32) -> Option<Frontmost> {
    Some(Frontmost {
        bundle_id: app.bundleIdentifier()?.to_string(),
        name: app
            .localizedName()
            .map(|n| n.to_string())
            .unwrap_or_default(),
        pid,
    })
}

/// Whether app `pid` is the one running instance of its bundle; `None` when it has gone or has
/// no bundle id.
fn alone(pid: i32) -> Option<bool> {
    autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &*app.bundleIdentifier()?,
        );
        let running: Vec<i32> = (0..all.count())
            .map(|i| all.objectAtIndex(i).processIdentifier())
            .collect();
        Some(only(&running, pid))
    })
}

/// Whether `pid` is all there is of the `running` instances of its bundle.
pub(super) fn only(running: &[i32], pid: i32) -> bool {
    running == [pid]
}

/// The web engine the bundle of app `pid` carries among its frameworks, if any; unread when
/// the app or its bundle cannot be found.
fn embedded_web(pid: i32) -> Result<Option<Embedded>, Unread> {
    let bundle = autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        Some(PathBuf::from(app.bundleURL()?.path()?.to_string()))
    });
    engine(&bundle.ok_or(Unread)?)
}

/// The web engine the app bundle at `bundle` carries among its frameworks, if any; unread when
/// the bundle is not there or a framework's presence cannot be told.
pub(super) fn engine(bundle: &Path) -> Result<Option<Embedded>, Unread> {
    if !bundle.try_exists().map_err(|_| Unread)? {
        return Err(Unread);
    }
    let frameworks = bundle.join("Contents/Frameworks");
    let has = |name: &str| frameworks.join(name).try_exists().map_err(|_| Unread);
    Ok(if has("Electron Framework.framework")? {
        Some(Embedded::Electron)
    } else if has("Chromium Embedded Framework.framework")? {
        Some(Embedded::Chromium)
    } else {
        None
    })
}
