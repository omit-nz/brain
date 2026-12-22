//! The app in front and the number of its front window, and the calls of [`Mac`] on this Mac.

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowLayer,
    kCGWindowNumber, kCGWindowOwnerPID,
};

use super::{Mac, Unread, ax, input};
use crate::screen::Frontmost;

/// macOS itself.
pub(super) struct System;

impl Mac for System {
    type Element = CFRetained<AXUIElement>;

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

    fn window_number(&self, pid: i32) -> Option<u64> {
        window_number(pid)
    }

    fn focused_window(&self, pid: i32) -> Option<Self::Element> {
        ax::focused_window(pid)
    }

    fn attribute(&self, element: &Self::Element, name: &str) -> Result<Option<String>, Unread> {
        ax::attribute(element, name)
    }

    fn children(&self, element: &Self::Element) -> Result<Vec<Self::Element>, Unread> {
        ax::children(element)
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

/// The number of the frontmost normal window `pid` has on screen. The window list's numbers,
/// owners and layers need no permission; its names and images are never asked for.
fn window_number(pid: i32) -> Option<u64> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;
    // SAFETY: the keys are statics the framework defines for the life of the process.
    let (owner, layer, number) = unsafe { (kCGWindowOwnerPID, kCGWindowLayer, kCGWindowNumber) };
    // SAFETY: the list holds CF objects, each checked for its type below.
    let list = unsafe { list.cast_unchecked::<CFType>() };
    // The list runs front to back.
    for i in 0..list.len() {
        let Some(entry) = list.get(i).and_then(|e| e.downcast::<CFDictionary>().ok()) else {
            continue;
        };
        let read = |key: &CFString| number_of(&entry, key);
        if read(owner) == Some(i64::from(pid)) && read(layer) == Some(0) {
            return read(number).and_then(|n| u64::try_from(n).ok());
        }
    }
    None
}

fn number_of(entry: &CFDictionary, key: &CFString) -> Option<i64> {
    // SAFETY: a window list entry's keys and values are CF objects.
    let entry = unsafe { entry.cast_unchecked::<CFType, CFType>() };
    let value = entry.get(key.as_ref())?;
    value.downcast_ref::<CFNumber>()?.as_i64()
}
