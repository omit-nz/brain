use super::walk::{WalkBudget, WindowText};
use std::cell::RefCell;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Normal,
    Private,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frontmost {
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
    /// `None` means the window can't be read yet (no OCR); `Some` with little text may go to OCR.
    fn window_text(&mut self, app: &Frontmost, budget: &WalkBudget) -> Option<WindowText>;
    fn ocr_window(&mut self, app: &Frontmost) -> Option<String>;
}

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
    pub window_text: VecDeque<Option<WindowText>>,
    pub ocr_window: VecDeque<Option<String>>,
    /// The next call by this name panics, once.
    pub panics: RefCell<Option<&'static str>>,
}

impl FakeProbe {
    fn called(&self, name: &'static str) {
        self.calls.borrow_mut().push(name);
        if self.panics.borrow().is_some_and(|p| p == name) {
            self.panics.borrow_mut().take();
            panic!("{name} panicked");
        }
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

    fn window_text(&mut self, _app: &Frontmost, _budget: &WalkBudget) -> Option<WindowText> {
        self.called("window_text");
        self.window_text.pop_front().flatten()
    }

    fn ocr_window(&mut self, _app: &Frontmost) -> Option<String> {
        self.called("ocr_window");
        self.ocr_window.pop_front().flatten()
    }
}
