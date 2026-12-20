//! The Windows probe: the window in front from `GetForegroundWindow`, its title and its app,
//! a password box or web content in it from UI Automation, idle from the last input and lock
//! from the session. Every read that fails answers so the window is gated.

mod front;
mod input;
#[cfg(test)]
mod tests;
mod uia;

use std::cell::Cell;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use super::{AppKind, Frontmost, Os, Privacy, Probe, app_kind};

#[derive(Debug, Default)]
pub struct WindowsProbe {
    /// The window a test stands in front, as a handle's number so the probe stays `Send`.
    #[cfg(test)]
    front: Cell<Option<isize>>,
    /// How many times the probe has asked which app owns a window.
    #[cfg(test)]
    resolved: Cell<usize>,
    /// The window `frontmost` last read, its app's pid, and the pid of the process that owns
    /// the window itself (the frame host's, for a packaged app), so the rest of a sample checks
    /// that window is still in front without opening the app's process again.
    seen: Cell<Option<Seen>>,
    /// Whether the window `frontmost` last read was not the one in front at the read before:
    /// the first sample of a window that just came to the front.
    fresh: Cell<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    hwnd: isize,
    app: i32,
    owner: u32,
}

impl WindowsProbe {
    pub fn new() -> WindowsProbe {
        WindowsProbe::default()
    }

    /// A probe that sees `front` in front, as a test stands it there.
    #[cfg(test)]
    fn standing(front: isize) -> WindowsProbe {
        let probe = WindowsProbe::default();
        probe.stand(front);
        probe
    }

    /// Stands `front` in front, as another window coming to the front would.
    #[cfg(test)]
    fn stand(&self, front: isize) {
        self.front.set(Some(front));
    }

    /// The app that owns `hwnd`.
    fn resolve(&self, hwnd: HWND) -> Option<Frontmost> {
        #[cfg(test)]
        self.resolved.set(self.resolved.get() + 1);
        front::app(hwnd)
    }

    fn foreground(&self) -> HWND {
        #[cfg(test)]
        if let Some(front) = self.front.get() {
            return front as HWND;
        }
        // SAFETY: no arguments; a null window is handled by every reader.
        unsafe { GetForegroundWindow() }
    }

    /// The window in front, while it is still the one `frontmost` read for `app`, and still
    /// alive under the same process: a handle closed or reused mid-sample reads nothing.
    fn window(&self, app: &Frontmost) -> Option<HWND> {
        let hwnd = self.foreground();
        let seen = self.seen.get()?;
        (seen.hwnd == hwnd as isize && seen.app == app.pid && front::pid(hwnd) == Some(seen.owner))
            .then_some(hwnd)
    }
}

fn is_browser(app: &Frontmost) -> bool {
    matches!(
        app_kind(Os::Windows, &app.bundle_id),
        Some(AppKind::Browser(_))
    )
}

impl Probe for WindowsProbe {
    fn frontmost(&mut self) -> Option<Frontmost> {
        let hwnd = self.foreground();
        let app = self.resolve(hwnd);
        let seen = app.as_ref().and_then(|a| {
            Some(Seen {
                hwnd: hwnd as isize,
                app: a.pid,
                owner: front::pid(hwnd)?,
            })
        });
        let before = self.seen.replace(seen);
        self.fresh
            .set(before.map(|b| b.hwnd) != seen.map(|s| s.hwnd));
        app
    }

    /// Windows has no secure input; its secure desktop leaves no window in front.
    fn secure_input(&self) -> bool {
        false
    }

    fn idle_secs(&self) -> u64 {
        input::idle_secs()
    }

    fn screen_locked(&self) -> bool {
        input::locked()
    }

    /// No signal tells a private browser window on Windows yet, so every browser's is unknown.
    fn privacy(&mut self, app: &Frontmost) -> Privacy {
        if is_browser(app) {
            Privacy::Unknown
        } else {
            Privacy::Normal
        }
    }

    fn web_area(&mut self, app: &Frontmost) -> bool {
        if is_browser(app) {
            return true;
        }
        self.window(app).is_none_or(uia::shows_web)
    }

    fn window_title(&mut self, app: &Frontmost) -> Option<String> {
        front::title(self.window(app)?)
    }

    /// Not read yet: every browser window is gated on its privacy first.
    fn browser_url(&mut self, _app: &Frontmost) -> Option<String> {
        None
    }

    /// A web host's page may build its password box after the window comes to the front, so
    /// its first sample there is gated whatever the tree says.
    fn password_present(&mut self, app: &Frontmost) -> bool {
        self.window(app).is_none_or(|hwnd| {
            (self.fresh.get() && front::is_web_host(hwnd)) || uia::password_present(hwnd)
        })
    }

    fn window_id(&mut self, app: &Frontmost) -> Option<u64> {
        self.window(app).map(|hwnd| hwnd as usize as u64)
    }

    /// Windows names no window's file.
    fn document(&mut self, _app: &Frontmost) -> Option<PathBuf> {
        None
    }
}
