//! The probe against real windows this test makes, each on a thread that pumps its messages,
//! since UI Automation asks a window over messages.

use std::sync::mpsc;
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::HINSTANCE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_MULTILINE, ES_PASSWORD,
    GW_CHILD, GetMessageW, GetWindow, MSG, PostThreadMessageW, RegisterClassW, TranslateMessage,
    WM_QUIT, WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use ::windows::Win32::UI::Accessibility::IUIAutomation2;
use ::windows::core::Interface;

use super::{Seen, WindowsProbe, front, input, uia};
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
    /// A window of `class` with no element in it yet, as a web host's window is before
    /// something first asks for its tree.
    Unbuilt(&'static str),
    /// A plain window holding one child window of `class` with no element in it yet, as an app
    /// that embeds a web view holds one.
    Embedding(&'static str),
    /// A window of Chromium's class holding a rich edit box, which UI Automation reads as a
    /// document, and no password box: a web host whose page is built.
    Built,
}

/// The class Chromium, and so Electron, gives its windows.
const CHROMIUM_CLASS: &str = "Chrome_WidgetWin_1";
/// The class of the child window a Chromium view draws in, inside any app that embeds one:
/// WebView2, CEF, Qt WebEngine.
const CHROMIUM_VIEW_CLASS: &str = "Chrome_RenderWidgetHostHWND";
/// The class Gecko gives its windows, in Firefox and in the apps built on it.
const GECKO_CLASS: &str = "MozillaWindowClass";

/// Registers a window class named `name` that does nothing of its own, and returns its name.
///
/// # Safety
/// A plain window call; `module` is this process's.
unsafe fn register(name: &str, module: HINSTANCE) -> Vec<u16> {
    let class = wide(name);
    // SAFETY: `class` outlives the call, which copies the struct.
    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(DefWindowProcW);
        wc.hInstance = module;
        wc.lpszClassName = class.as_ptr();
        // A second test in this process finds the class already made, which is as good.
        RegisterClassW(&wc);
    }
    class
}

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
                let class = match kind {
                    Kind::Unbuilt(class) => register(class, module),
                    Kind::Built => register(CHROMIUM_CLASS, module),
                    Kind::Plain | Kind::Password | Kind::Embedding(_) => wide("STATIC"),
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
                let child = match kind {
                    Kind::Plain => Some((wide("EDIT"), 0)),
                    Kind::Password => Some((wide("EDIT"), ES_PASSWORD as u32)),
                    Kind::Embedding(class) => Some((register(class, module), 0)),
                    Kind::Built => {
                        let loaded = LoadLibraryW(wide("Msftedit.dll").as_ptr());
                        assert!(!loaded.is_null(), "the rich edit library loads");
                        Some((wide("RICHEDIT50W"), ES_MULTILINE as u32))
                    }
                    Kind::Unbuilt(_) => None,
                };
                if let Some((class, style)) = child {
                    let child = CreateWindowExW(
                        0,
                        class.as_ptr(),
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
                    assert!(!child.is_null(), "the child window opens");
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

/// Samples a window of `kind` in front twice and checks both samples gate it.
fn an_unbuilt_host_gates(kind: Kind, what: &str) {
    let window = TestWindow::open("Made-up sign in", kind);
    let mut probe = window.probe();
    for sample in ["first", "second"] {
        let app = probe.frontmost().unwrap();
        assert!(
            probe.password_present(&app),
            "{what}, {sample} sample: it may hold a password box"
        );
        assert!(
            probe.web_area(&app),
            "{what}, {sample} sample: it may hold web content"
        );
    }
    window.close();
}

#[test]
fn an_unbuilt_chromium_window_gates() {
    an_unbuilt_host_gates(
        Kind::Unbuilt(CHROMIUM_CLASS),
        "a Chromium window with no tree yet",
    );
}

#[test]
fn an_unbuilt_embedded_chromium_view_gates() {
    an_unbuilt_host_gates(
        Kind::Embedding(CHROMIUM_VIEW_CLASS),
        "a window embedding a Chromium view with no tree yet",
    );
}

#[test]
fn an_unbuilt_view_of_any_chromium_class_gates() {
    an_unbuilt_host_gates(
        Kind::Embedding("Chrome_MadeUpView"),
        "a window embedding a view of a Chromium class not named here, with no tree yet",
    );
}

#[test]
fn an_unbuilt_gecko_window_gates() {
    an_unbuilt_host_gates(
        Kind::Unbuilt(GECKO_CLASS),
        "a Gecko window with no tree yet",
    );
}

#[test]
fn a_web_host_is_gated_on_its_first_sample_each_time_it_comes_to_the_front() {
    let host = TestWindow::open("Made-up page", Kind::Built);
    let other = TestWindow::open("Made-up notes", Kind::Plain);
    assert!(
        uia::holds_document(host.hwnd as _),
        "the test page is built"
    );
    let mut probe = host.probe();
    let app = probe.frontmost().unwrap();
    assert!(
        probe.password_present(&app),
        "first sample in front: the page may not have built its password box yet"
    );
    let app = probe.frontmost().unwrap();
    assert!(
        !probe.password_present(&app),
        "second sample in front: no password box is trusted"
    );

    probe.stand(other.hwnd);
    let _ = probe.frontmost().unwrap();
    probe.stand(host.hwnd);
    let app = probe.frontmost().unwrap();
    assert!(
        probe.password_present(&app),
        "back in front after another window: its first sample is gated again"
    );
    let app = probe.frontmost().unwrap();
    assert!(!probe.password_present(&app));
    host.close();
    other.close();
}

#[test]
fn a_built_web_host_with_no_password_box_is_not_gated_on_its_second_sample() {
    let host = TestWindow::open("Made-up page", Kind::Built);
    assert!(
        uia::holds_document(host.hwnd as _),
        "the test page is built"
    );
    let mut probe = host.probe();
    let app = probe.frontmost().unwrap();
    let _ = probe.password_present(&app);
    let app = probe.frontmost().unwrap();
    assert!(
        !probe.password_present(&app),
        "a built page with no password box is not gated after its first sample"
    );
    host.close();
}

#[test]
fn a_window_gone_inside_a_sample_reads_nothing() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    let mut probe = window.probe();
    let app = probe.frontmost().unwrap();
    // The stand-in keeps its handle in front, as a handle reused by another window would be.
    window.close();
    assert_eq!(probe.window_id(&app), None);
    assert_eq!(probe.window_title(&app), None);
    assert!(probe.password_present(&app));
    assert!(probe.web_area(&app));
}

/// A probe that has sampled `window` once and asked its tree, so the next sample trusts an
/// empty answer from it.
fn warmed(window: &TestWindow) -> WindowsProbe {
    let mut probe = window.probe();
    let app = probe.frontmost().unwrap();
    let _ = probe.password_present(&app);
    probe
}

#[test]
fn a_class_read_that_fails_gates() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    // SAFETY: a plain window call; the window is open.
    let child = unsafe { GetWindow(window.hwnd as _, GW_CHILD) } as isize;
    assert_ne!(child, 0, "the text box is the window's child");
    for (fails, whose) in [(window.hwnd, "the window's own"), (child, "its child's")] {
        let mut probe = warmed(&window);
        let app = probe.frontmost().unwrap();
        front::CLASS_FAILS.set(Some(fails));
        let password = probe.password_present(&app);
        let web = probe.web_area(&app);
        front::CLASS_FAILS.set(None);
        assert!(password, "{whose} class unread: it may hold a password box");
        assert!(web, "{whose} class unread: it may hold web content");
        assert!(
            !probe.password_present(&app) && !probe.web_area(&app),
            "{whose} class read: the plain window passes"
        );
    }
    window.close();
}

#[test]
fn a_window_closed_before_its_children_are_walked_gates() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    let mut probe = warmed(&window);
    let app = probe.frontmost().unwrap();
    front::BEFORE_WALK.with(|hook| *hook.borrow_mut() = Some(Box::new(move || window.close())));
    assert!(
        probe.password_present(&app),
        "a window closed before the walk may have held a web host"
    );
    assert!(
        front::BEFORE_WALK.with(|hook| hook.borrow().is_none()),
        "the window was closed between its class read and the walk"
    );
}

#[test]
fn a_handle_reused_by_another_window_is_gated_on_its_first_sample() {
    let host = TestWindow::open("Made-up page", Kind::Built);
    assert!(
        uia::holds_document(host.hwnd as _),
        "the test page is built"
    );
    let mut probe = warmed(&host);
    let app = probe.frontmost().unwrap();
    assert!(
        !probe.password_present(&app),
        "second sample in front: no password box is trusted"
    );

    // The window closed and a new one took its handle between two samples: another process's,
    // or, behind the same frame host, another packaged app's.
    let seen = probe.seen.get().unwrap();
    let others = [
        (
            Seen {
                owner: seen.owner + 1,
                ..seen
            },
            "another process's window",
        ),
        (
            Seen {
                app: seen.app + 1,
                ..seen
            },
            "another app's window under the same owner",
        ),
    ];
    for (other, what) in others {
        probe.seen.set(Some(other));
        let app = probe.frontmost().unwrap();
        assert!(
            probe.password_present(&app),
            "{what} on the same handle: its first sample is gated"
        );
        let app = probe.frontmost().unwrap();
        assert!(!probe.password_present(&app), "{what}: its second is not");
    }
    host.close();
}

#[test]
fn a_window_back_after_a_sample_with_none_in_front_is_gated_on_its_first_sample() {
    let host = TestWindow::open("Made-up page", Kind::Built);
    assert!(
        uia::holds_document(host.hwnd as _),
        "the test page is built"
    );
    let mut probe = warmed(&host);
    let app = probe.frontmost().unwrap();
    assert!(
        !probe.password_present(&app),
        "second sample in front: no password box is trusted"
    );

    // No window in front for a sample, as on the secure desktop.
    probe.stand(0);
    assert_eq!(probe.frontmost(), None);
    assert_eq!(
        probe.seen.get(),
        None,
        "the last sample saw no window, and the probe keeps none"
    );

    probe.stand(host.hwnd);
    let app = probe.frontmost().unwrap();
    assert!(
        probe.password_present(&app),
        "the first sample after the gap is gated"
    );
    let app = probe.frontmost().unwrap();
    assert!(!probe.password_present(&app), "the second is not");
    host.close();
}

#[test]
fn a_handle_reused_by_another_process_reads_nothing() {
    let window = TestWindow::open("Made-up notes", Kind::Plain);
    let mut probe = window.probe();
    let app = probe.frontmost().unwrap();
    let seen = probe.seen.get().unwrap();
    probe.seen.set(Some(Seen {
        owner: seen.owner + 1,
        ..seen
    }));
    assert_eq!(probe.window_id(&app), None);
    assert_eq!(probe.window_title(&app), None);
    assert!(probe.password_present(&app));
    assert!(probe.web_area(&app));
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
