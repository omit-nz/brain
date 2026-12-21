//! What the commands ask of the parts they do not own: the screen store (Task 5a), the window in
//! front and its gates (Task 6a), the tray's login item (Task 2a's `Item::Tray`) and the one
//! system window. Each is a trait so the commands hold no store, probe or service code of their
//! own, and a test hands them fakes.

use std::io;

use anyhow::Result;
use brain_platform::dialog::{Answer, Ask};
use brain_platform::screen::Frontmost;

/// What a never row is about, as the store's `never` table names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Site,
    Client,
    Folder,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::App => "app",
            Kind::Site => "site",
            Kind::Client => "client",
            Kind::Folder => "folder",
        }
    }
}

/// Counts of a span, never what they count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub segments: u64,
    pub marks: u64,
    pub untagged: u64,
}

/// The screen store, as the commands write it. Every write is one transaction, made by the
/// command itself; the daemon's next sample reads it again inside its own. Times are Unix
/// milliseconds.
pub trait Screen {
    fn is_on(&self) -> Result<bool>;
    fn set_on(&self, on: bool) -> Result<()>;
    fn pause(&self, now: i64, until: i64) -> Result<()>;
    fn resume(&self, now: i64) -> Result<()>;
    fn paused_until(&self, now: i64) -> Result<Option<i64>>;
    /// Removes the segments and marks in `[from, to)`.
    fn forget(&self, from: i64, to: i64) -> Result<()>;
    /// Removes every segment and mark.
    fn forget_all(&self) -> Result<()>;
    /// A never row; `names` are what else gates it (a client's names, domains and contacts as
    /// they are now).
    fn never(&self, kind: Kind, key: &str, names: &[String]) -> Result<()>;
    /// Removes a never row; whether there was one.
    fn again(&self, kind: Kind, key: &str) -> Result<bool>;
    /// Turns on a catalogue entry that is off by default.
    fn sensitive_on(&self, kind: Kind, key: &str) -> Result<()>;
    fn never_list(&self) -> Result<Vec<(Kind, String)>>;
    /// A request row the daemon folds onto the stretch `at` falls in.
    fn mark(&self, at: i64, tag: Option<&str>) -> Result<()>;
    /// Tags the newest mark; whether there was one.
    fn tag_last(&self, tag: &str) -> Result<bool>;
    /// The newest distinct tags, newest first.
    fn tags(&self, n: usize) -> Result<Vec<String>>;
    fn counts(&self, from: i64, to: i64) -> Result<Counts>;
}

/// The window in front, read at the moment a command runs, so the tray never reads one itself.
pub trait Front {
    fn app(&mut self) -> Option<Frontmost>;
    /// The address in a browser in front; `None` for any other app.
    fn url(&mut self) -> Option<String>;
    /// Whether a sample now would be kept: every gate passes, the tray's lock included.
    fn readable(&mut self) -> Result<bool>;
}

/// The tray's login item.
pub trait LoginItem {
    fn registered(&self) -> Result<bool>;
    /// Registers the item and starts the tray.
    fn start(&self) -> Result<()>;
    /// Removes the item and quits the tray.
    fn stop(&self) -> Result<()>;
}

/// The one system window.
pub trait Asker {
    fn can_ask(&self) -> bool;
    fn ask(&self, ask: &Ask<'_>) -> io::Result<Answer>;
}

/// `brain_platform::dialog` itself.
pub struct Dialog;

impl Asker for Dialog {
    fn can_ask(&self) -> bool {
        brain_platform::dialog::can_ask()
    }

    fn ask(&self, ask: &Ask<'_>) -> io::Result<Answer> {
        brain_platform::dialog::ask(ask)
    }
}
