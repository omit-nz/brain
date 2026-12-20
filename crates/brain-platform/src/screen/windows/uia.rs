//! UI Automation, asked only whether an element of a kind is in a window: a password box,
//! or a page of web content. It reads no element's name or value. Any failure answers yes,
//! so the window is gated.

use std::cell::OnceCell;

use ::windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationCondition, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_FrameworkIdPropertyId,
    UIA_IsPasswordPropertyId,
};
use ::windows::core::{BSTR, Interface, Result};

/// How long one UI Automation call may wait on a window that does not answer.
const TIMEOUT_MS: u32 = 500;

/// The frameworks whose document element is web content: Chromium, Electron and WebView2
/// report the first, Firefox the second.
const CHROMIUM: &str = "Chrome";
const GECKO: &str = "Gecko";

thread_local! {
    /// One client a thread: COM objects stay on the thread that made them.
    static CLIENT: OnceCell<Option<IUIAutomation>> = const { OnceCell::new() };
}

#[cfg(test)]
thread_local! {
    /// The next client this thread makes fails, as a test asks.
    pub(super) static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn client() -> Option<IUIAutomation> {
    CLIENT.with(|cell| cell.get_or_init(|| create().ok()).clone())
}

fn create() -> Result<IUIAutomation> {
    #[cfg(test)]
    if FAIL_NEXT.with(|fail| fail.replace(false)) {
        return Err(::windows::Win32::Foundation::E_FAIL.into());
    }
    // SAFETY: COM is started once on this thread and kept for its life. A thread that
    // already started it in the other mode can still make the client.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if started.is_err() && started != RPC_E_CHANGED_MODE {
        return Err(started.into());
    }
    // SAFETY: the class id names UI Automation's client, which implements the interface.
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
    if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
        // SAFETY: plain setters on a live client.
        unsafe {
            uia2.SetConnectionTimeout(TIMEOUT_MS)?;
            uia2.SetTransactionTimeout(TIMEOUT_MS)?;
        }
    }
    Ok(uia)
}

/// Whether an element under `hwnd` meets the condition `make` builds; `true` when it cannot
/// be told.
fn any_under(
    hwnd: *mut core::ffi::c_void,
    make: impl FnOnce(&IUIAutomation) -> Result<IUIAutomationCondition>,
) -> bool {
    let Some(uia) = client() else {
        return true;
    };
    let found = (|| {
        let condition = make(&uia)?;
        // SAFETY: a stale `hwnd` makes the call fail, which answers yes.
        let window = unsafe { uia.ElementFromHandle(HWND(hwnd))? };
        // SAFETY: a live element and condition from this client.
        unsafe { window.FindFirst(TreeScope_Descendants, &condition) }
    })();
    match found {
        Ok(_) => true,
        // No element found comes back as a success code with no element.
        Err(e) => !e.code().is_ok(),
    }
}

/// Whether a password box is anywhere in the window, focused or not.
pub(super) fn password_present(hwnd: *mut core::ffi::c_void) -> bool {
    any_under(hwnd, |uia| {
        // SAFETY: a property condition on a live client.
        unsafe { uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(true)) }
    })
}

/// Whether the window holds a page of web content.
pub(super) fn shows_web(hwnd: *mut core::ffi::c_void) -> bool {
    any_under(hwnd, |uia| {
        // SAFETY: conditions built on a live client.
        unsafe {
            let framework = |name: &str| {
                let name = VARIANT::from(BSTR::from(name));
                uia.CreatePropertyCondition(UIA_FrameworkIdPropertyId, &name)
            };
            let web = uia.CreateOrCondition(&framework(CHROMIUM)?, &framework(GECKO)?)?;
            let document = VARIANT::from(UIA_DocumentControlTypeId.0);
            let kind = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &document)?;
            uia.CreateAndCondition(&kind, &web)
        }
    })
}
