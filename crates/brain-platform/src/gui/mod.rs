//! The tray icon and its menu. A caller describes the menu as data and says what a click does;
//! the native menu and each system's event loop stay here.

mod tray;

pub use tray::{args_from_id, host_present, id_from_args, menu_label, run};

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
    Quit,
}

pub trait App {
    /// Asked at least about ten times a second; must not block.
    fn tick(&mut self) -> Step;
    /// A person chose the line holding `args`; must not block.
    fn clicked(&mut self, args: &[String]);
}
