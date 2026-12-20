//! UI Automation, asked only whether an element of a kind is in a window: a password box,
//! or a page of web content. It reads no element's name or value. Any failure answers yes,
//! so the window is gated.

use std::cell::RefCell;

use ::windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCondition, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_FrameworkIdPropertyId,
    UIA_IsPasswordPropertyId,
};
use ::windows::core::{BSTR, Interface, Result};

use super::front;

/// How long one UI Automation call may wait on a window that does not answer.
const TIMEOUT_MS: u32 = 500;

/// The frameworks whose document element is web content: Chromium, Electron and WebView2
/// report the first, Firefox the second.
const CHROMIUM: &str = "Chrome";
const GECKO: &str = "Gecko";

thread_local! {
    /// One client a thread: COM objects stay on the thread that made them. Only a client
    /// that was made is kept, so one that failed is tried again at the next ask.
    static CLIENT: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// The next client this thread makes fails, as a test asks.
    pub(super) static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn client() -> Option<IUIAutomation> {
    CLIENT.with(|cell| {
        let mut client = cell.borrow_mut();
        if client.is_none() {
            *client = create().ok();
        }
        client.clone()
    })
}

fn create() -> Result<IUIAutomation> {
    #[cfg(test)]
    if FAIL_NEXT.with(|fail| fail.replace(false)) {
        return Err(::windows::Win32::Foundation::E_FAIL.into());
    }
    // SAFETY: each try calls CoInitializeEx, so a thread that retries after a failure calls
    // it again; a repeat call only counts up. CoUninitialize is never called: the apartment
    // ends with the thread. A thread that already started COM in the other mode can still
    // make the client.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if started.is_err() && started != RPC_E_CHANGED_MODE {
        return Err(started.into());
    }
    // SAFETY: the class id names UI Automation's Windows 8 client, which implements both
    // interfaces; the older class has no `IUIAutomation2`, so it could not take timeouts.
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)? };
    // A client that cannot bound its waits is not used: a hung window would stall a sample.
    let uia2: IUIAutomation2 = uia.cast()?;
    // SAFETY: plain setters on a live client.
    unsafe {
        uia2.SetConnectionTimeout(TIMEOUT_MS)?;
        uia2.SetTransactionTimeout(TIMEOUT_MS)?;
    }
    Ok(uia)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    Yes,
    No,
    /// The ask failed.
    Unknown,
}

/// Whether an element under `hwnd` meets the condition `make` builds.
fn find(
    hwnd: *mut core::ffi::c_void,
    make: impl FnOnce(&IUIAutomation) -> Result<IUIAutomationCondition>,
) -> Found {
    let Some(uia) = client() else {
        return Found::Unknown;
    };
    let found = (|| {
        let condition = make(&uia)?;
        // SAFETY: a stale `hwnd` makes the call fail, which answers unknown.
        let window = unsafe { uia.ElementFromHandle(HWND(hwnd))? };
        // SAFETY: a live element and condition from this client.
        unsafe { window.FindFirst(TreeScope_Descendants, &condition) }
    })();
    match found {
        Ok(_) => Found::Yes,
        // No element found comes back as a success code with no element.
        Err(e) if e.code().is_ok() => Found::No,
        Err(_) => Found::Unknown,
    }
}

/// Whether the window may hold an element `make` finds: yes when one is found, and when the
/// ask fails. A web host builds its tree only once something asks, and may build a password
/// box after its page (a navigation, a frame from another site), so an empty answer from one
/// is trusted only after its first sample in front (`first` false) and once its page is built.
fn may_hold(
    hwnd: *mut core::ffi::c_void,
    first: bool,
    make: impl FnOnce(&IUIAutomation) -> Result<IUIAutomationCondition>,
) -> bool {
    match find(hwnd, make) {
        Found::Yes | Found::Unknown => true,
        Found::No => front::is_chromium(hwnd) && (first || find(hwnd, document) != Found::Yes),
    }
}

/// Whether a document element is in the window, as a test checks its window holds one.
#[cfg(test)]
pub(super) fn holds_document(hwnd: *mut core::ffi::c_void) -> bool {
    find(hwnd, document) == Found::Yes
}

fn document(uia: &IUIAutomation) -> Result<IUIAutomationCondition> {
    let document = VARIANT::from(UIA_DocumentControlTypeId.0);
    // SAFETY: a property condition on a live client.
    unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &document) }
}

/// Whether a password box is anywhere in the window, focused or not; `first` when this is
/// the window's first sample in front.
pub(super) fn password_present(hwnd: *mut core::ffi::c_void, first: bool) -> bool {
    may_hold(hwnd, first, |uia| {
        // SAFETY: a property condition on a live client.
        unsafe { uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true)) }
    })
}

/// Whether the window holds a page of web content; `first` when this is the window's first
/// sample in front.
pub(super) fn shows_web(hwnd: *mut core::ffi::c_void, first: bool) -> bool {
    may_hold(hwnd, first, |uia| {
        // SAFETY: conditions built on a live client.
        unsafe {
            let framework = |name: &str| {
                let name = VARIANT::from(BSTR::from(name));
                uia.CreatePropertyCondition(UIA_FrameworkIdPropertyId, &name)
            };
            let web = uia.CreateOrCondition(&framework(CHROMIUM)?, &framework(GECKO)?)?;
            uia.CreateAndCondition(&document(uia)?, &web)
        }
    })
}
