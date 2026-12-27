//! How long since the person last typed or moved the pointer, and whether the session is
//! locked. A read that fails answers as idle and locked, so capture stops.

use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK, WTSFreeMemory,
    WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

/// Seconds since the last input; `u64::MAX` when it cannot be read.
pub(super) fn idle_secs() -> u64 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a sized `LASTINPUTINFO` that outlives the call.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return u64::MAX;
    }
    // SAFETY: no arguments.
    let now = unsafe { GetTickCount() };
    idle_between(info.dwTime, now)
}

/// Seconds from `last` to `now`, both in the tick count's milliseconds, which wraps after
/// 49.7 days.
pub(super) fn idle_between(last: u32, now: u32) -> u64 {
    u64::from(now.wrapping_sub(last)) / 1000
}

/// Whether this session is locked; `true` when that cannot be read.
pub(super) fn locked() -> bool {
    let mut buf = std::ptr::null_mut();
    let mut bytes = 0u32;
    // SAFETY: on success the call points `buf` at `bytes` bytes it allocated, freed below.
    let ok = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut bytes,
        )
    };
    if ok == 0 || buf.is_null() {
        return true;
    }
    let flags = if bytes as usize >= size_of::<WTSINFOEXW>() {
        // SAFETY: the buffer holds a whole `WTSINFOEXW`; it is read unaligned to be safe.
        let info = unsafe { std::ptr::read_unaligned(buf as *const WTSINFOEXW) };
        // SAFETY: level 1 is the only level the call returns, and the only member.
        let flags = unsafe { info.Data.WTSInfoExLevel1.SessionFlags };
        (info.Level == 1).then_some(flags)
    } else {
        None
    };
    // SAFETY: `buf` came from the call above and is freed once.
    unsafe { WTSFreeMemory(buf.cast()) };
    locked_from(flags)
}

/// A session is unlocked only when its flags say so.
pub(super) fn locked_from(flags: Option<i32>) -> bool {
    flags != Some(WTS_SESSIONSTATE_UNLOCK as i32)
}
