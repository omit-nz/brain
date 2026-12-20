//! What capture asks the operating system about the window in front, and the fake that
//! stands in for it in tests. A probe reads names and states, never what a window says.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Normal,
    Private,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frontmost {
    /// The app's id on this OS, as [`app_kind`](super::app_kind) reads it.
    pub bundle_id: String,
    pub name: String,
    pub pid: i32,
}

pub trait Probe: Send {
    fn frontmost(&mut self) -> Option<Frontmost>;
    fn secure_input(&self) -> bool;
    fn idle_secs(&self) -> u64;
    fn screen_locked(&self) -> bool;
    fn privacy(&mut self, app: &Frontmost) -> Privacy;
    /// Whether the focused window holds web content; `true` when that can't be told yet.
    fn web_area(&mut self, app: &Frontmost) -> bool;
    fn window_title(&mut self, app: &Frontmost) -> Option<String>;
    fn browser_url(&mut self, app: &Frontmost) -> Option<String>;
    /// Whether a password field is anywhere in the window, focused or not.
    fn password_present(&mut self, app: &Frontmost) -> bool;
    /// Tells one window of an app from another, to see that it changed during a sample.
    fn window_id(&mut self, app: &Frontmost) -> Option<u64>;
    /// The window's file, where the OS names it.
    fn document(&mut self, app: &Frontmost) -> Option<PathBuf>;
}

/// Each method answers from its own queue. An empty queue answers that nothing is there,
/// except [`Probe::privacy`] and [`Probe::web_area`], which answer as a probe that cannot
/// tell does.
#[derive(Debug, Default)]
pub struct FakeProbe {
    pub calls: RefCell<Vec<&'static str>>,
    pub frontmost: VecDeque<Option<Frontmost>>,
    pub secure_input: RefCell<VecDeque<bool>>,
    pub idle_secs: RefCell<VecDeque<u64>>,
    pub screen_locked: RefCell<VecDeque<bool>>,
    pub privacy: VecDeque<Privacy>,
    pub web_area: VecDeque<bool>,
    pub window_title: VecDeque<Option<String>>,
    pub browser_url: VecDeque<Option<String>>,
    pub password_present: VecDeque<bool>,
    pub window_id: VecDeque<Option<u64>>,
    pub document: VecDeque<Option<PathBuf>>,
    /// The next call by this name panics, once.
    pub panics: RefCell<Option<&'static str>>,
}

impl FakeProbe {
    fn called(&self, name: &'static str) {
        self.calls.borrow_mut().push(name);
        let panics = self.panics.borrow_mut().take_if(|p| *p == name).is_some();
        assert!(!panics, "{name} panicked");
    }
}

impl Probe for FakeProbe {
    fn frontmost(&mut self) -> Option<Frontmost> {
        self.called("frontmost");
        self.frontmost.pop_front().flatten()
    }

    fn secure_input(&self) -> bool {
        self.called("secure_input");
        self.secure_input.borrow_mut().pop_front().unwrap_or(false)
    }

    fn idle_secs(&self) -> u64 {
        self.called("idle_secs");
        self.idle_secs.borrow_mut().pop_front().unwrap_or(0)
    }

    fn screen_locked(&self) -> bool {
        self.called("screen_locked");
        self.screen_locked.borrow_mut().pop_front().unwrap_or(false)
    }

    fn privacy(&mut self, _app: &Frontmost) -> Privacy {
        self.called("privacy");
        self.privacy.pop_front().unwrap_or(Privacy::Unknown)
    }

    fn web_area(&mut self, _app: &Frontmost) -> bool {
        self.called("web_area");
        self.web_area.pop_front().unwrap_or(true)
    }

    fn window_title(&mut self, _app: &Frontmost) -> Option<String> {
        self.called("window_title");
        self.window_title.pop_front().flatten()
    }

    fn browser_url(&mut self, _app: &Frontmost) -> Option<String> {
        self.called("browser_url");
        self.browser_url.pop_front().flatten()
    }

    fn password_present(&mut self, _app: &Frontmost) -> bool {
        self.called("password_present");
        self.password_present.pop_front().unwrap_or(false)
    }

    fn window_id(&mut self, _app: &Frontmost) -> Option<u64> {
        self.called("window_id");
        self.window_id.pop_front().flatten()
    }

    fn document(&mut self, _app: &Frontmost) -> Option<PathBuf> {
        self.called("document");
        self.document.pop_front().flatten()
    }
}
