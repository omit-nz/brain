//! The window in front and the app that owns it: the window's title, its process, and the
//! process's executable or app user model id, whichever the catalogue names.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND, LPARAM};
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow,
};
use windows_sys::core::BOOL;

use super::super::{Frontmost, Os, app_kind};

/// The host of every packaged app's window on Windows; the app itself owns a child window.
const FRAME_HOST: &str = "ApplicationFrameHost.exe";

/// The id of the process that owns `hwnd`, or `None` for no window.
pub(super) fn pid(hwnd: HWND) -> Option<u32> {
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` outlives the call; a stale `hwnd` makes the call return 0.
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (thread != 0 && pid != 0).then_some(pid)
}

/// The window's title as the taskbar shows it; `None` when it has none or is gone.
pub(super) fn title(hwnd: HWND) -> Option<String> {
    // SAFETY: a stale `hwnd` makes both calls return 0.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: `buf` holds `buf.len()` u16s, the count passed.
    let wrote = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    let wrote = usize::try_from(wrote).ok().filter(|&n| n > 0)?;
    Some(String::from_utf16_lossy(&buf[..wrote]))
}

/// The class prefix of every window Chromium makes: its own and Electron's top windows
/// (`Chrome_WidgetWin_*`) and the view WebView2 and CEF embed in other apps
/// (`Chrome_RenderWidgetHostHWND`). A class of it unknown here gates too: a gated window is
/// only one brain does not record.
const CHROMIUM: &str = "Chrome_";
/// The class Gecko gives its windows, in Firefox and in the apps built on it.
const GECKO_WINDOW: &str = "MozillaWindowClass";

#[cfg(test)]
thread_local! {
    /// The window whose class read fails on this thread, as a test asks.
    pub(super) static CLASS_FAILS: std::cell::Cell<Option<isize>> =
        const { std::cell::Cell::new(None) };
    /// What runs once between reading a window's own class and walking its children, as a
    /// test closes the window there.
    pub(super) static BEFORE_WALK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// The window's class; `None` when it cannot be read, as for a window gone.
fn class(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 64];
    // SAFETY: `buf` holds `buf.len()` u16s, the count passed; a stale `hwnd` returns 0.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    #[cfg(test)]
    let len = if CLASS_FAILS.get() == Some(hwnd as isize) {
        0
    } else {
        len
    };
    let len = usize::try_from(len).ok().filter(|&n| n > 0)?;
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Whether a window of `class` may be a web engine's: one whose class could not be read may.
fn is_web_class(class: Option<String>) -> bool {
    class.is_none_or(|class| class.starts_with(CHROMIUM) || class == GECKO_WINDOW)
}

/// Whether a web engine may draw in `hwnd` or in any window under it: yes when one does, and
/// when a class cannot be read or the window is gone by the end of the walk, since a window
/// gone mid-walk may have hidden a child the walk never reached.
pub(super) fn is_web_host(hwnd: HWND) -> bool {
    unsafe extern "system" fn visit(child: HWND, found: LPARAM) -> BOOL {
        if is_web_class(class(child)) {
            // SAFETY: `found` is the `&mut bool` passed below, alive for the whole enumeration.
            unsafe { *(found as *mut bool) = true };
            return 0;
        }
        1
    }
    if is_web_class(class(hwnd)) {
        return true;
    }
    #[cfg(test)]
    if let Some(hook) = BEFORE_WALK.with(|hook| hook.borrow_mut().take()) {
        hook();
    }
    let mut found = false;
    // SAFETY: `visit` writes `found` only during this call.
    unsafe { EnumChildWindows(hwnd, Some(visit), &mut found as *mut bool as LPARAM) };
    // SAFETY: no pointers; a stale `hwnd` answers 0.
    found || unsafe { IsWindow(hwnd) } == 0
}

/// The app that owns `hwnd`, as the catalogue names it.
pub(super) fn app(hwnd: HWND) -> Option<Frontmost> {
    let window_pid = pid(hwnd)?;
    let exe = exe(window_pid)?;
    // A packaged app's window belongs to the frame host; the app is the child's process.
    let (pid, exe) = match exe.file_name() {
        Some(name) if name.eq_ignore_ascii_case(FRAME_HOST) => {
            let child = hosted(hwnd, window_pid)?;
            (child, self::exe(child)?)
        }
        _ => (window_pid, exe),
    };
    let file = exe.file_name()?.to_string_lossy().into_owned();
    let name = exe.file_stem()?.to_string_lossy().into_owned();
    let bundle_id = app_id(file, aumid(pid));
    Some(Frontmost {
        bundle_id,
        name,
        pid: i32::try_from(pid).ok()?,
    })
}

/// The id the catalogue is asked about: the executable when it names it, else the app user
/// model id when it names that, else the executable, so an uncatalogued app stays
/// uncatalogued.
pub(super) fn app_id(file: String, aumid: Option<String>) -> String {
    if app_kind(Os::Windows, &file).is_some() {
        return file;
    }
    match aumid {
        Some(id) if app_kind(Os::Windows, &id).is_some() => id,
        _ => file,
    }
}

/// An open process handle, closed when dropped.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Process> {
        // SAFETY: no pointers; a null handle is checked before use.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null()).then_some(Process(handle))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from `OpenProcess` and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The full path of the process's executable.
pub(crate) fn exe(pid: u32) -> Option<PathBuf> {
    let process = Process::open(pid)?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `len` is `buf`'s length in u16s, and the call writes at most that many.
    let ok = unsafe {
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
    };
    (ok != 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
}

/// The process's app user model id, which only a packaged app has.
fn aumid(pid: u32) -> Option<String> {
    let process = Process::open(pid)?;
    let mut buf = vec![0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: `len` is `buf`'s length in u16s, and the call writes at most that many.
    let status = unsafe { GetApplicationUserModelId(process.0, &mut len, buf.as_mut_ptr()) };
    if status != ERROR_SUCCESS {
        return None;
    }
    // `len` counts the closing nul.
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

/// The process of the first child window that the frame host does not own.
fn hosted(hwnd: HWND, host: u32) -> Option<u32> {
    struct Search {
        host: u32,
        found: Option<u32>,
    }
    unsafe extern "system" fn visit(child: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the `&mut Search` passed below, alive for the whole enumeration.
        let search = unsafe { &mut *(search as *mut Search) };
        match pid(child) {
            Some(p) if p != search.host => {
                search.found = Some(p);
                0
            }
            _ => 1,
        }
    }
    let mut search = Search { host, found: None };
    // SAFETY: `visit` reads `search` only during this call.
    unsafe { EnumChildWindows(hwnd, Some(visit), &mut search as *mut Search as LPARAM) };
    search.found
}
