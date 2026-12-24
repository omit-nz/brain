//! `tray-icon` over each system's event loop: AppKit's on macOS, the message queue on Windows,
//! and none on Linux, where the StatusNotifierItem backend has its own thread.

use std::io;
use std::time::{Duration, Instant};

use global_hotkey::GlobalHotKeyManager;
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{TrayIcon, TrayIconBuilder};

use super::{App, Entry, Face, Key, Shortcut, Step, hotkey, icons};

const TICK: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
const PROBE: Duration = Duration::from_secs(3);

/// Shows the icon until `app` says to quit, and holds the shortcut while it is wanted. Call it on
/// the main thread.
pub fn run(app: &mut dyn App) -> io::Result<()> {
    // The loop comes first: macOS wants it running before the icon is made.
    let mut events = Events::start()?;
    events.wait(TICK);
    let mut key = Key::new();
    let native = build(app.menu())?;
    let builder = TrayIconBuilder::new();
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(icons::draw(Face::Ring)?);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(icons::draw(Face::Ring)?);
    let icon = builder
        .with_menu(Box::new(native))
        .with_tooltip("brain")
        .build()
        .map_err(io::Error::other)?;
    while pooled(|| turn(&mut events, &mut key, &icon, app))? {}
    Ok(())
}

/// One turn of the loop. False when `app` says to quit.
fn turn(
    events: &mut Events,
    key: &mut Key<GlobalHotKeyManager>,
    icon: &TrayIcon,
    app: &mut dyn App,
) -> io::Result<bool> {
    events.wait(TICK);
    while let Ok(event) = MenuEvent::receiver().try_recv() {
        if let Some(args) = args_from_id(&event.id.0) {
            app.clicked(&args);
        }
    }
    hotkey::press(hotkey::states(), app);
    let step = app.tick();
    act(
        follow(key, app, step, Instant::now(), hotkey::grab),
        |menu| {
            icon.set_menu(Some(Box::new(build(&menu)?)));
            Ok(())
        },
        |face| show(icon, face),
    )
}

/// Has `key` follow what `app` wants after `step`, taking it by `grab`. When asking gave a new
/// answer, the step becomes the menu that says it. A step that quits or shows a face is left as it
/// is, and the key waits for the next turn.
pub fn follow<M>(
    key: &mut Key<M>,
    app: &mut dyn App,
    step: Step,
    now: Instant,
    grab: impl FnOnce() -> (Shortcut, Option<M>),
) -> Step {
    if matches!(step, Step::Quit | Step::Face(_)) {
        return step;
    }
    let Some(shortcut) = key.follow(app.wants_shortcut(), now, grab) else {
        return step;
    };
    app.shortcut(shortcut);
    Step::Show(app.menu().to_vec())
}

/// Does what `app` said, by the two setters. False when it said to quit.
pub fn act(
    step: Step,
    set_menu: impl FnOnce(Vec<Entry>) -> io::Result<()>,
    set_face: impl FnOnce(Face) -> io::Result<()>,
) -> io::Result<bool> {
    match step {
        Step::Stay => {}
        Step::Show(menu) => set_menu(menu)?,
        // The icon is only a sign: a face that cannot be drawn is no reason to stop recording.
        Step::Face(face) => {
            if let Err(e) = set_face(face) {
                eprintln!("the tray's icon: {e}");
            }
        }
        Step::Quit => return Ok(false),
    }
    Ok(true)
}

/// Runs `work` in an autorelease pool of its own, which AppKit's own loop would give each turn.
fn pooled<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| work());
    #[cfg(not(target_os = "macos"))]
    work()
}

fn build(entries: &[Entry]) -> io::Result<Menu> {
    let menu = Menu::new();
    for entry in entries {
        menu.append(item(entry)?.as_ref())
            .map_err(io::Error::other)?;
    }
    Ok(menu)
}

/// A menu line's id is its command, one argument a line, so a click on a menu already replaced
/// still runs.
pub fn id_from_args(args: &[String]) -> String {
    args.join("\n")
}

/// The command in a clicked id. A line with none has an empty id.
pub fn args_from_id(id: &str) -> Option<Vec<String>> {
    (!id.is_empty()).then(|| id.split('\n').map(str::to_string).collect())
}

/// `text` as a native label shows it: one `&` would mark a shortcut letter and not show.
pub fn menu_label(text: &str) -> String {
    text.replace('&', "&&")
}

fn item(entry: &Entry) -> io::Result<Box<dyn IsMenuItem>> {
    Ok(match entry {
        Entry::Text(text) => Box::new(MenuItem::with_id("", menu_label(text), false, None)),
        Entry::Item { label, args } => Box::new(MenuItem::with_id(
            id_from_args(args),
            menu_label(label),
            true,
            None,
        )),
        Entry::Check {
            label,
            checked,
            args,
        } => Box::new(CheckMenuItem::with_id(
            id_from_args(args),
            menu_label(label),
            true,
            *checked,
            None,
        )),
        Entry::Sub { label, entries } => {
            let sub = Submenu::with_id("", menu_label(label), true);
            for entry in entries {
                sub.append(item(entry)?.as_ref())
                    .map_err(io::Error::other)?;
            }
            Box::new(sub)
        }
        Entry::Separator => Box::new(PredefinedMenuItem::separator()),
    })
}

/// macOS tints the ring as a template; a tick and a cross keep their colour.
fn show(icon: &TrayIcon, face: Face) -> io::Result<()> {
    let drawn = Some(icons::draw(face)?);
    #[cfg(target_os = "macos")]
    if face == Face::Ring {
        return icon.set_icon_templated(drawn).map_err(io::Error::other);
    }
    icon.set_icon(drawn).map_err(io::Error::other)
}

/// Whether there is somewhere to show the icon. Linux desktops can have no tray host, and the
/// tray crate says nothing when there is none.
pub fn host_present() -> bool {
    #[cfg(target_os = "linux")]
    {
        // A bus that does not answer is no host: nobody may be seeing the icon.
        let (say, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || say.send(host_registered().unwrap_or(false)));
        said.recv_timeout(PROBE).unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(target_os = "linux")]
fn host_registered() -> zbus::Result<bool> {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    let session = zbus::blocking::Connection::session()?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&session)?;
    // The owner is called, not the name: a call to a name nobody owns may start a program.
    let Ok(owner) = bus.get_name_owner(WATCHER.try_into()?) else {
        return Ok(false);
    };
    zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(&session)
        .destination(owner)?
        .path("/StatusNotifierWatcher")?
        .interface(WATCHER)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()?
        .get_property("IsStatusNotifierHostRegistered")
}

#[cfg(target_os = "macos")]
struct Events(objc2::rc::Retained<objc2_app_kit::NSApplication>);

#[cfg(target_os = "macos")]
impl Events {
    fn start() -> io::Result<Events> {
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
        let main = objc2::MainThreadMarker::new()
            .ok_or_else(|| io::Error::other("the tray needs the main thread"))?;
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        Ok(Events(app))
    }

    fn wait(&mut self, time: Duration) {
        use objc2_app_kit::NSEventMask;
        use objc2_foundation::{NSDate, NSDefaultRunLoopMode};
        let until = NSDate::dateWithTimeIntervalSinceNow(time.as_secs_f64());
        // SAFETY: the mode is AppKit's own constant, and this is the main thread.
        while let Some(event) = unsafe {
            self.0.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                NSDefaultRunLoopMode,
                true,
            )
        } {
            self.0.sendEvent(&event);
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct Events;

#[cfg(not(target_os = "macos"))]
impl Events {
    fn start() -> io::Result<Events> {
        Ok(Events)
    }

    #[cfg(windows)]
    fn wait(&mut self, time: Duration) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
            TranslateMessage,
        };
        // SAFETY: it waits on no handle, only on this thread's queue.
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, time.as_millis() as u32, QS_ALLINPUT)
        };
        // SAFETY: an all-zero MSG is a valid one to be written over.
        let mut message: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: `message` outlives each call, and only this thread's queue is read.
        unsafe {
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    #[cfg(not(windows))]
    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}
