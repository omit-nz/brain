//! Lifting a no: the tool leaves a request, the daemon asks the person in a window, and only
//! their yes writes the grant. A request carries ids and the row each person was read at, never a
//! name.

use std::fs;
use std::path::Path;

use anyhow::bail;
use brain_index::people::Scope;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::daemon;
use crate::share::{File, REQUESTS, take_file};

const REQUEST: &str = "lift.json";
const FILE: File = File {
    name: REQUEST,
    taking: "lift.taking",
    gate: "BRAIN_TEST_LIFT_GATE",
    noun: "lift",
};
/// The store's key for what the last lift window did.
pub const RESULT: &str = "lift.result";
/// The store's key that is not empty while a lift window waits for its answer.
pub const OPEN: &str = "lift.open";
/// What a person is told once their request is left.
pub const ASKED: &str =
    "brain is asking you in a window on your screen; nothing is lifted until you say yes";
/// How long a request may wait for the daemon before it is said to be waiting.
pub const WAITING_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// A person asked about, and the newest row of their facts when they were read.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    pub person: String,
    pub newest: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub people: Vec<Held>,
    /// The id of a note brain holds, which is the lift's evidence.
    pub note: String,
    pub scope: String,
    pub at: Timestamp,
}

impl Request {
    pub fn scope(&self) -> Option<Scope> {
        self.scope.parse().ok()
    }
}

/// Leaves a request for the daemon to ask the person about, replacing any older one. With no
/// daemon, or no window to open, it fails with `no_daemon` and writes nothing.
pub fn ask(
    dirs: &Dirs,
    request: &Request,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    if !dialog::can_ask() {
        bail!("windows are macOS only at first, so a no cannot be lifted here yet");
    }
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(
        &dirs.data,
        &rel,
        &serde_json::to_vec(request)?,
        Privacy::Private,
    )?;
    Ok(())
}

/// Whether there is anything for `take` to read or clear away.
pub fn waiting(dirs: &Dirs) -> bool {
    let folder = dirs.data.join(REQUESTS);
    [FILE.name, FILE.taking]
        .iter()
        .any(|name| fs::symlink_metadata(folder.join(name)).is_ok())
}

/// Whether a request has been left for longer than `WAITING_AFTER`: no daemon is reading them.
pub fn unread(dirs: &Dirs) -> bool {
    fs::metadata(dirs.data.join(REQUESTS).join(REQUEST))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|left| left.elapsed().ok())
        .is_some_and(|age| age >= WAITING_AFTER)
}

/// The waiting request, moved aside before it is read.
pub fn take(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Request>> {
    take_file(dirs, now, &FILE, |r: &Request| r.at)
}

/// The title, text and button of the window asking to lift the no on `name`. The name is quoted
/// and escaped: it is what a guest typed, not the window's words.
pub fn window(name: &str, scope: Scope) -> (&'static str, String, &'static str) {
    let about = match scope {
        Scope::Record => "recording what they say or write",
        Scope::Ai => "letting an AI read what they say or write",
    };
    let text = format!(
        "Lift the no on {name:?}?\n\nbrain will go back to {about} when they take part, unless \
         they say no again. Only say yes if they told you so."
    );
    ("Lift this no?", text, "Lift it")
}
