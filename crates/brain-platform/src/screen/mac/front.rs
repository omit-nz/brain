//! The app in front, and the calls of [`Mac`] on this Mac.

use std::path::{Path, PathBuf};
use std::{fs, io};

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

/// The web engine the bundle of app `pid` carries among its frameworks, if any; unread when
/// the app or its bundle cannot be found.
fn embedded_web(pid: i32) -> Result<Option<Embedded>, Unread> {
    let bundle = autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        Some(PathBuf::from(app.bundleURL()?.path()?.to_string()))
    });
    engine(&bundle.ok_or(Unread)?)
}

/// The frameworks that carry Chromium: the Chromium Embedded Framework, nw.js and Qt WebEngine.
const CHROMIUM: [&str; 3] = [
    "Chromium Embedded Framework.framework",
    "nwjs Framework.framework",
    "QtWebEngineCore.framework",
];

/// What the `Info.plist` of an installed web app's shim names, whichever Chromium browser made
/// it: the web app's own id and its browser's bundle id.
const SHIM_KEYS: [&str; 2] = ["CrAppModeShortcutID", "CrBundleIdentifier"];

/// The web engine the app bundle at `bundle` carries among its frameworks, if any, or that of
/// the browser it is a web app of; unread when the bundle is not there or what it holds cannot
/// be told.
pub(super) fn engine(bundle: &Path) -> Result<Option<Embedded>, Unread> {
    if !bundle.try_exists().map_err(|_| Unread)? {
        return Err(Unread);
    }
    let frameworks = bundle.join("Contents/Frameworks");
    let has = |name: &str| frameworks.join(name).try_exists().map_err(|_| Unread);
    Ok(if has("Electron Framework.framework")? {
        Some(Embedded::Electron)
    } else if CHROMIUM
        .iter()
        .try_fold(false, |seen, name| Ok(seen || has(name)?))?
    {
        Some(Embedded::Chromium)
    } else if carries_browser(&frameworks)? || is_shim(bundle)? {
        Some(Embedded::Browser)
    } else {
        None
    })
}

/// What is not there, as `None`, told from what cannot be read.
fn there<T>(read: io::Result<T>) -> Result<Option<T>, Unread> {
    match read {
        Ok(found) => Ok(Some(found)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Unread),
    }
}

/// Whether one of `frameworks` is a Chromium browser's, whatever the browser is called: only a
/// whole browser carries the loader its installed web apps start from.
fn carries_browser(frameworks: &Path) -> Result<bool, Unread> {
    for entry in there(fs::read_dir(frameworks))?.into_iter().flatten() {
        let entry = entry.map_err(|_| Unread)?;
        let named = entry
            .file_name()
            .to_string_lossy()
            .ends_with(" Framework.framework");
        let loader = entry.path().join("Helpers/app_mode_loader");
        if named && loader.try_exists().map_err(|_| Unread)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `bundle` is the shim of an installed web app. A property list holds its keys as
/// plain bytes, in its XML and its binary form alike, so it is searched and not parsed.
fn is_shim(bundle: &Path) -> Result<bool, Unread> {
    let info = there(fs::read(bundle.join("Contents/Info.plist")))?.unwrap_or_default();
    let holds = |key: &str| info.windows(key.len()).any(|w| w == key.as_bytes());
    Ok(SHIM_KEYS.into_iter().any(holds))
}
