//! COM, for the parts of Windows that are asked through it.

use ::windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// Starts COM on this thread. A thread that already started it in the other mode can still make
/// a client, so that is no failure.
pub(crate) fn start_com() -> ::windows::core::Result<()> {
    // SAFETY: a repeat call only counts up. CoUninitialize is never called: the apartment ends
    // with the thread.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if started == RPC_E_CHANGED_MODE {
        return Ok(());
    }
    started.ok()
}
