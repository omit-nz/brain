//! `tray-icon` over each system's event loop: AppKit's on macOS, the message queue on Windows,
//! and none on Linux, where the StatusNotifierItem backend has its own thread.

use std::collections::HashMap;
use std::io;
use std::time::Duration;

use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, TrayIconBuilder};

use super::{App, Entry, Step};

const TICK: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
const PROBE: Duration = Duration::from_secs(3);

type Actions = HashMap<MenuId, Vec<String>>;

/// Shows the icon with `menu` until `app` says to quit. Call it on the main thread.
pub fn run(menu: &[Entry], app: &mut dyn App) -> io::Result<()> {
    // The loop comes first: macOS wants it running before the icon is made.
    let mut events = Events::start()?;
    events.wait(TICK);
    let (native, mut actions) = build(menu)?;
    let builder = TrayIconBuilder::new();
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(ring()?);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(ring()?);
    let icon = builder
        .with_menu(Box::new(native))
        .with_tooltip("brain")
        .build()
        .map_err(io::Error::other)?;
    loop {
        events.wait(TICK);
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(args) = actions.get(&event.id) {
                app.clicked(args);
            }
        }
        match app.tick() {
            Step::Stay => {}
            Step::Show(menu) => {
                let (native, next) = build(&menu)?;
                icon.set_menu(Some(Box::new(native)));
                actions = next;
            }
            Step::Quit => return Ok(()),
        }
    }
}

fn build(entries: &[Entry]) -> io::Result<(Menu, Actions)> {
    let menu = Menu::new();
    let mut actions = Actions::new();
    for entry in entries {
        menu.append(item(entry, &mut actions)?.as_ref())
            .map_err(io::Error::other)?;
    }
    Ok((menu, actions))
}

fn item(entry: &Entry, actions: &mut Actions) -> io::Result<Box<dyn IsMenuItem>> {
    Ok(match entry {
        Entry::Text(text) => Box::new(MenuItem::new(text, false, None)),
        Entry::Item { label, args } => {
            let item = MenuItem::new(label, true, None);
            actions.insert(item.id().clone(), args.clone());
            Box::new(item)
        }
        Entry::Check {
            label,
            checked,
            args,
        } => {
            let item = CheckMenuItem::new(label, true, *checked, None);
            actions.insert(item.id().clone(), args.clone());
            Box::new(item)
        }
        Entry::Sub { label, entries } => {
            let sub = Submenu::new(label, true);
            for entry in entries {
                sub.append(item(entry, actions)?.as_ref())
                    .map_err(io::Error::other)?;
            }
            Box::new(sub)
        }
        Entry::Separator => Box::new(PredefinedMenuItem::separator()),
    })
}

/// A grey ring, drawn here so no image file ships; macOS tints it as a template.
fn ring() -> io::Result<Icon> {
    const SIDE: u32 = 32;
    let middle = (SIDE as f32 - 1.0) / 2.0;
    let pixels = (0..SIDE * SIDE)
        .flat_map(|i| {
            let (x, y) = ((i % SIDE) as f32 - middle, (i / SIDE) as f32 - middle);
            let inside = (7.0..=13.0).contains(&x.hypot(y));
            [128, 128, 128, if inside { 255 } else { 0 }]
        })
        .collect();
    Icon::from_rgba(pixels, SIDE, SIDE).map_err(io::Error::other)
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
    // Asked first, since a call to a name nobody owns may start a program.
    if !bus.name_has_owner(WATCHER.try_into()?)? {
        return Ok(false);
    }
    zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(&session)
        .destination(WATCHER)?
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

#[cfg(windows)]
struct Events;

#[cfg(windows)]
impl Events {
    fn start() -> io::Result<Events> {
        Ok(Events)
    }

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
}

#[cfg(not(any(target_os = "macos", windows)))]
struct Events;

#[cfg(not(any(target_os = "macos", windows)))]
impl Events {
    fn start() -> io::Result<Events> {
        Ok(Events)
    }

    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}
