//! The menu, built from what `brain screen` says, each line holding the command it runs.

use std::sync::atomic::{AtomicBool, Ordering};

use brain_platform::gui::Entry;

use crate::Brain;

const UNKNOWN: &str = "Screen context: unknown";

/// The command a mark runs, from the menu or the shortcut.
pub(crate) const MARK: &str = "screen mark";

/// Whether a command opens a window and waits for the person's answer.
pub(crate) fn asks(args: &[String]) -> bool {
    ["screen on", "screen off", "uninstall"].contains(&args.join(" ").as_str())
}

/// Whether a command records a mark, with a tag or without.
pub(crate) fn marks(args: &[String]) -> bool {
    args.starts_with(&words(MARK))
}

/// What came of a clicked line.
pub enum Clicked {
    Quit,
    /// A mark, and whether it was recorded.
    Marked(bool),
    Done,
}

pub struct Controller<B> {
    brain: B,
    /// The tray starts with brain, so the box begins ticked.
    login: AtomicBool,
}

pub(crate) fn words(command: &str) -> Vec<String> {
    command.split(' ').map(str::to_string).collect()
}

fn item(label: &str, command: &str) -> Entry {
    Entry::Item {
        label: label.into(),
        args: words(command),
    }
}

/// An item whose command ends in one value, joined to its flag so it stays one argument and is
/// never read as a flag itself, whatever it holds.
fn valued(value: &str, command: &str) -> Entry {
    let mut args = words(command);
    if let Some(flag) = args.last_mut() {
        *flag = format!("{flag}={value}");
    }
    Entry::Item {
        // One `&` would mark a shortcut letter and not show.
        label: value.replace('&', "&&"),
        args,
    }
}

/// A menu of its own under one line, unless it would be empty.
fn sub(label: &str, entries: Vec<Entry>) -> Option<Entry> {
    let label = label.into();
    (!entries.is_empty()).then_some(Entry::Sub { label, entries })
}

/// Whether a line of `menu`, or of a menu in it, runs `args`. An unread menu rules no line out.
pub(crate) fn offers(menu: &[Entry], args: &[String]) -> bool {
    menu.iter().any(|entry| match entry {
        Entry::Item { args: runs, .. } | Entry::Check { args: runs, .. } => runs == args,
        Entry::Sub { entries, .. } => offers(entries, args),
        Entry::Text(said) => said == UNKNOWN,
        Entry::Separator => false,
    })
}

impl<B: Brain> Controller<B> {
    pub fn new(brain: B) -> Controller<B> {
        let login = true.into();
        Controller { brain, login }
    }

    /// Runs a clicked line.
    pub fn click(&self, args: &[String]) -> Clicked {
        let ran = self.brain.run(args).is_some();
        if marks(args) {
            return Clicked::Marked(ran);
        }
        if !ran {
            return Clicked::Done;
        }
        match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["start"] => self.login.store(true, Ordering::Relaxed),
            ["stop"] => self.login.store(false, Ordering::Relaxed),
            ["tray", "off"] | ["uninstall"] => return Clicked::Quit,
            _ => {}
        }
        Clicked::Done
    }

    pub fn menu(&self) -> Vec<Entry> {
        let said = self.lines("screen state");
        let state = said.first().map_or("", String::as_str);
        match (state, state.strip_prefix("paused until ")) {
            ("off", _) => self.under(vec![item("Turn on screen context...", "screen on")]),
            ("on", _) => self.under(self.on(None)),
            (_, Some(until)) => self.under(self.on(Some(until))),
            _ => self.unread(),
        }
    }

    /// The menu before `brain` has answered, or when its answer cannot be read.
    pub(crate) fn unread(&self) -> Vec<Entry> {
        self.under(vec![Entry::Text(UNKNOWN.into())])
    }

    /// `menu` with the tray's own controls below it.
    fn under(&self, mut menu: Vec<Entry>) -> Vec<Entry> {
        let login = self.login.load(Ordering::Relaxed);
        menu.extend([
            Entry::Separator,
            Entry::Check {
                label: "Start brain at login".into(),
                checked: login,
                args: words(if login { "stop" } else { "start" }),
            },
            item("Hide this icon", "tray off"),
            item("Uninstall brain...", "uninstall"),
        ]);
        menu
    }

    fn lines(&self, command: &str) -> Vec<String> {
        let out = self.brain.run(&words(command)).unwrap_or_default();
        out.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn on(&self, paused: Option<&str>) -> Vec<Entry> {
        let mut menu = match paused {
            None => vec![Entry::Text("Screen context is recording".into())],
            Some(until) => vec![
                Entry::Text(format!("Screen context is paused until {until}")),
                item("Resume", "screen resume"),
            ],
        };
        menu.push(item("Mark this moment", MARK));
        let tags: Vec<Entry> = self
            .lines("screen tags")
            .iter()
            .take(5)
            .map(|tag| valued(tag, &format!("{MARK} --tag")))
            .collect();
        menu.extend(sub("Mark with tag", tags));
        if paused.is_none() {
            menu.extend([
                item("Pause for an hour", "screen pause --for 1h"),
                item("Pause until tomorrow", "screen pause --until tomorrow"),
            ]);
        }
        menu.extend([
            Entry::Separator,
            item("Delete last 15 minutes", "screen forget --last 15m"),
            item("Delete last hour", "screen forget --last 1h"),
            item("Delete today", "screen forget --today"),
            Entry::Separator,
            item("Don't record this app", "screen never --front-app"),
            item("Don't record this site", "screen never --front-site"),
        ]);
        let never: Vec<Entry> = self
            .lines("screen never --list")
            .iter()
            .filter_map(|line| {
                let (kind, value) = line.split_once(' ')?;
                matches!(kind, "app" | "site")
                    .then(|| valued(value, &format!("screen again --{kind}")))
            })
            .collect();
        menu.extend(sub("Not recorded", never));
        menu.extend([
            Entry::Separator,
            item("Turn off screen context...", "screen off"),
        ]);
        menu
    }
}
