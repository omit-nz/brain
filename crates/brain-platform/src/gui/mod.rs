//! The tray icon and its menu. A caller describes the menu as data and says what a click does;
//! the native menu and each system's event loop stay here.

mod hotkey;
mod icons;
mod tray;

pub use hotkey::{KEYS, Key, Shortcut, claim, press, refusal, x11_session};
pub use icons::mask;
pub use tray::{act, args_from_id, follow, host_present, id_from_args, menu_label, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Ring,
    /// A mark was recorded.
    Tick,
    /// A mark was not.
    Cross,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A line that only says something.
    Text(String),
    Item {
        label: String,
        args: Vec<String>,
    },
    Check {
        label: String,
        checked: bool,
        args: Vec<String>,
    },
    Sub {
        label: String,
        entries: Vec<Entry>,
    },
    Separator,
}

pub enum Step {
    Stay,
    Show(Vec<Entry>),
    Face(Face),
    Quit,
}

pub trait App {
    /// The menu to start with.
    fn menu(&self) -> &[Entry];
    /// Whether the shortcut should be held now. Changes only in a `tick` that shows a menu.
    fn wants_shortcut(&self) -> bool;
    /// Told how asking for the shortcut went, each time it comes to be wanted, and again when a
    /// later try answers otherwise.
    fn shortcut(&mut self, shortcut: Shortcut);
    /// A person pressed the shortcut; must not block.
    fn pressed(&mut self);
    /// Asked at least about ten times a second; must not block.
    fn tick(&mut self) -> Step;
    /// A person chose the line holding `args`; must not block.
    fn clicked(&mut self, args: &[String]);
}
