//! The probe against real windows this test makes, each on a thread that pumps its messages,
//! since UI Automation asks a window over messages.

use std::sync::mpsc;
use std::thread::JoinHandle;

use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_PASSWORD, GetMessageW,
    MSG, PostThreadMessageW, RegisterClassW, TranslateMessage, WM_QUIT, WNDCLASSW, WS_CHILD,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use ::windows::Win32::UI::Accessibility::IUIAutomation2;
use ::windows::core::Interface;

use super::{WindowsProbe, front, input, uia};
use crate::screen::{Frontmost, Privacy, Probe};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// What a test window is.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A window holding one text box.
    Plain,
    /// A window holding one password box.
    Password,
    /// A window of Chromium's class, as Chromium and Electron make, with no element in it yet,
    /// as their windows are before something first asks for their tree.
    Unbuilt,
}

/// The class Chromium, and so Electron, gives its windows.
const CHROMIUM_CLASS: &str = "Chrome_WidgetWin_1";

/// A window titled `title`, of `kind`.
struct TestWindow {
    hwnd: isize,
    thread: u32,
    pump: Option<JoinHandle<()>>,
}

impl TestWindow {
    fn open(title: &str, kind: Kind) -> TestWindow {
        let title = wide(title);
        let (tx, rx) = mpsc::channel();
        let pump = std::thread::spawn(move || {
            // SAFETY: plain window calls on this thread; every pointer outlives its call.
            unsafe {
                let module = GetModuleHandleW(std::ptr::null());
                let class = if kind == Kind::Unbuilt {
                    let class = wide(CHROMIUM_CLASS);
                    let mut wc: WNDCLASSW = std::mem::zeroed();
                    wc.lpfnWndProc = Some(DefWindowProcW);
                    wc.hInstance = module;
                    wc.lpszClassName = class.as_ptr();
                    // A second test in this process finds the class already made, which is as good.
                    RegisterClassW(&wc);
                    class
                } else {
                    wide("STATIC")
                };
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    0,
                    0,
                    400,
                    200,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    module,
                    std::ptr::null(),
                );
                assert!(!hwnd.is_null(), "the test window opens");
                if kind != Kind::Unbuilt {
                    let style = if kind == Kind::Password {
                        ES_PASSWORD as u32
                    } else {
                        0
                    };
                    let edit = CreateWindowExW(
                        0,
                        wide("EDIT").as_ptr(),
                        wide("").as_ptr(),
                        WS_CHILD | WS_VISIBLE | style,
                        10,
                        10,
                        200,
                        24,
                        hwnd,
                        std::ptr::null_mut(),
                        module,
                        std::ptr::null(),
                    );
                    assert!(!edit.is_null(), "the text box opens");
                }
                tx.send((hwnd as isize, GetCurrentThreadId())).unwrap();
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                DestroyWindow(hwnd);
            }
        });
        let (hwnd, thread) = rx.recv().expect("the window thread starts");
        TestWindow {
            hwnd,
            thread,
            pump: Some(pump),
        }
    }

    fn probe(&self) -> WindowsProbe {
        WindowsProbe::standing(self.hwnd)
    }

    fn close(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(pump) = self.pump.take() {
            // SAFETY: no pointers.
            unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
            pump.join().unwrap();
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.stop();
    }
}

fn this_exe() -> (String, String) {
    let exe = std::env::current_exe().unwrap();
    let file = exe.file_name().unwrap().to_string_lossy().into_owned();
    let stem = exe.file_stem().unwrap().to_string_lossy().into_owned();
    (file, stem)
}

#[test]
fn the_foreground_window_is_read() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    let mut probe = window.probe();

    let app = probe.frontmost().expect("the window in front is read");
    let (file, stem) = this_exe();
    assert_eq!(app.pid, std::process::id() as i32);
    assert!(
        app.bundle_id.eq_ignore_ascii_case(&file),
        "{}",
        app.bundle_id
    );
    assert_eq!(app.name, stem);
    assert_eq!(probe.window_title(&app).as_deref(), Some("Made-up notes"));
    assert_eq!(probe.window_id(&app), Some(window.hwnd as usize as u64));
    assert!(!probe.web_area(&app), "a plain window holds no web content");
    assert_eq!(probe.privacy(&app), Privacy::Normal);
    assert_eq!(probe.document(&app), None);

    // Another app's process: the window in front is no longer its.
    let other = Frontmost {
        pid: app.pid + 1,
        ..app.clone()
    };
    assert_eq!(probe.window_title(&other), None);
    assert_eq!(probe.window_id(&other), None);
    assert!(
        probe.web_area(&other),
        "a window that cannot be read may hold web content"
    );
    window.close();
}

#[test]
fn a_password_field_gates_the_window() {
    let plain = TestWindow::open("Made-up form", Kind::Plain);
    let mut probe = plain.probe();
    let app = probe.frontmost().unwrap();
    assert!(
        !probe.password_present(&app),
        "a text box is not a password box"
    );
    plain.close();

    let login = TestWindow::open("Made-up sign in", Kind::Password);
    let mut probe = login.probe();
    let app = probe.frontmost().unwrap();
    assert!(
        probe.password_present(&app),
        "the password box is seen, focused or not"
    );

    // A window gone mid-read answers as one with a password box.
    let gone = login.hwnd;
    login.close();
    let mut probe = WindowsProbe::standing(gone);
    assert!(probe.password_present(&app));
    assert_eq!(probe.frontmost(), None);
}

#[test]
fn a_window_not_yet_read_by_chromium_gates() {
    let window = TestWindow::open("Made-up sign in", Kind::Unbuilt);
    let mut probe = window.probe();
    let app = probe.frontmost().unwrap();
    assert!(
        probe.password_present(&app),
        "a Chromium window with no tree yet may hold a password box"
    );
    assert!(
        probe.web_area(&app),
        "a Chromium window with no tree yet may hold web content"
    );
    window.close();
}

#[test]
fn a_sample_reads_the_window_s_app_once() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    let mut probe = window.probe();
    let app = probe.frontmost().unwrap();
    let _ = probe.privacy(&app);
    let _ = probe.web_area(&app);
    let _ = probe.window_title(&app);
    let _ = probe.password_present(&app);
    let _ = probe.window_id(&app);
    let _ = probe.document(&app);
    assert_eq!(
        probe.resolved.get(),
        1,
        "one sample opens the app's process once"
    );

    // The next sample reads it again.
    let _ = probe.frontmost().unwrap();
    assert_eq!(probe.resolved.get(), 2);
    window.close();
}

#[test]
fn ui_automation_waits_at_most_500_ms() {
    let uia = uia::client().expect("the client is made");
    let uia: IUIAutomation2 = uia.cast().expect("the client is one that takes timeouts");
    // SAFETY: plain getters on a live client.
    unsafe {
        assert_eq!(uia.ConnectionTimeout().unwrap(), 500);
        assert_eq!(uia.TransactionTimeout().unwrap(), 500);
    }
}

#[test]
fn a_client_that_failed_is_made_again() {
    uia::FAIL_NEXT.with(|fail| fail.set(true));
    assert!(uia::client().is_none(), "the client fails");
    assert!(uia::client().is_some(), "the failure is not kept");
}

#[test]
fn idle_and_lock_are_read() {
    assert_eq!(input::idle_between(1_000, 61_000), 60);
    assert_eq!(
        input::idle_between(u32::MAX - 999, 1_000),
        2,
        "the tick count wraps"
    );
    assert_ne!(input::idle_secs(), u64::MAX, "the last input is read");

    assert!(!input::locked_from(Some(1)), "unlocked");
    assert!(input::locked_from(Some(0)), "locked");
    assert!(input::locked_from(Some(-1)), "unknown counts as locked");
    assert!(input::locked_from(None), "unreadable counts as locked");
    let probe = WindowsProbe::new();
    let _ = probe.screen_locked();
    assert!(!probe.secure_input());
}

#[test]
fn an_unknown_browser_privacy_gates() {
    let mut probe = WindowsProbe::new();
    for exe in ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe"] {
        let browser = Frontmost {
            bundle_id: exe.into(),
            name: exe.trim_end_matches(".exe").into(),
            pid: 1,
        };
        assert_eq!(probe.privacy(&browser), Privacy::Unknown, "{exe}");
        assert!(probe.web_area(&browser), "{exe}");
        assert_eq!(probe.browser_url(&browser), None, "{exe}");
    }
    let editor = Frontmost {
        bundle_id: "Code.exe".into(),
        name: "Code".into(),
        pid: 1,
    };
    assert_eq!(probe.privacy(&editor), Privacy::Normal);
}

#[test]
fn a_packaged_app_is_named_as_the_catalogue_names_it() {
    let aumid = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";
    assert_eq!(
        front::app_id("WhatsApp.Root.exe".into(), Some(aumid.into())),
        aumid
    );
    assert_eq!(
        front::app_id("WindowsTerminal.exe".into(), Some("Made.Up_0!App".into())),
        "WindowsTerminal.exe",
        "a catalogued executable wins"
    );
    assert_eq!(
        front::app_id("madeup.exe".into(), Some("Made.Up_0!App".into())),
        "madeup.exe",
        "an uncatalogued app keeps its executable"
    );
}
