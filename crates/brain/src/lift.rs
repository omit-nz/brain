//! Lifting a no: the tool leaves a request, the daemon asks the person in a window, and only
//! their yes writes the grant. A request carries ids and the row each person was read at, never a
//! name.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail, ensure};
use brain_index::people::Scope;
use brain_index::store::Store;
use brain_note::{Place, Vault, under};
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::daemon;
use crate::room::ROOMS;
use crate::share::{self, File, REQUESTS, take_file};

const REQUEST: &str = brain_index::files::LIFT_REQUEST;
pub const FILE: File = File {
    name: REQUEST,
    taking: brain_index::files::LIFT_TAKING,
    gate: "BRAIN_TEST_LIFT_GATE",
    noun: "lift",
};
/// The store's key for what the last lift window did.
pub const RESULT: &str = "lift.result";
/// The store's key that is not empty while a lift window waits for its answer.
pub const OPEN: &str = brain_index::people::LIFT_OPEN;
/// What a person is told once their request is left.
pub const ASKED: &str =
    "brain is asking you in a window on your screen; nothing is lifted until you say yes";
/// How long a request may wait for the daemon before it is said to be waiting.
pub const WAITING_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// How old a note must be to count as someone's word: what brain's tools wrote a moment ago is
/// not.
const EVIDENCE_AGE: SignedDuration = SignedDuration::from_mins(1);

/// Refuses a note that cannot be the evidence of a lift: one that is not kept, a link, a post in a
/// room or a copy of an AI tool's memory (both written by AI tools), or one written in the last
/// minute. It stops brain's own tools and a hurried mistake; the person's yes in the window is
/// what lifts.
pub fn evidence(vault: &Vault, path: &str, now: Timestamp) -> anyhow::Result<()> {
    let rel = Path::new(path);
    ensure!(
        vault.layout.place(rel) == Place::Kept,
        "{path} is not a kept note: a note brain just saved for you is not their word"
    );
    ensure!(
        !vault.layout.is_memory(rel) && !under(rel, Path::new(ROOMS)),
        "{path} is a post or a memory copy, which an AI tool writes: it is not their word"
    );
    let meta = fs::symlink_metadata(vault.root.join(rel))
        .with_context(|| format!("{path} could not be read"))?;
    ensure!(
        !meta.is_symlink(),
        "{path} is a link, not a note they wrote"
    );
    let written = meta.modified()?;
    ensure!(
        now.duration_since(Timestamp::try_from(written)?) >= EVIDENCE_AGE,
        "{path} was written a moment ago: a note brain's tools just wrote is not their word"
    );
    Ok(())
}

/// What the last window did, as it was kept and as it is said.
pub struct Said {
    pub text: String,
    kept: String,
}

/// What the last window did, to be said once: `forget` it after the reply that says it is built.
pub fn said(dirs: &Dirs) -> anyhow::Result<Option<Said>> {
    let Some(kept) = Store::open(&dirs.data)?
        .meta(RESULT)?
        .filter(|kept| !kept.is_empty())
    else {
        return Ok(None);
    };
    // What was kept ends in the time it was written, in brackets.
    let outcome = kept
        .rsplit_once(" (")
        .map_or(kept.as_str(), |(done, _)| done);
    let text = match share::last_failure(dirs, RESULT)? {
        Some(failed) => failed,
        None => match outcome {
            "yes" => "the last window was answered yes: the no is lifted".into(),
            "no" => "the last window was answered no: nothing was lifted".into(),
            other => format!(
                "the last window lifted nothing: {}",
                other.strip_prefix("no: ").unwrap_or(other)
            ),
        },
    };
    Ok(Some(Said { text, kept }))
}

/// Clears what `said` returned, unless a window has written a newer result since.
pub fn forget(dirs: &Dirs, said: Option<&Said>) -> anyhow::Result<()> {
    match said {
        Some(said) => Store::open(&dirs.data)?.clear_meta_if(RESULT, &said.kept),
        None => Ok(()),
    }
}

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

/// Whether a window can be opened to ask: with no window to open, or no daemon, it fails with
/// `no_daemon`. Checked before anything is read about the person, so a reply that opens no window
/// is the same whoever is named.
pub fn can_ask(dirs: &Dirs, no_daemon: impl FnOnce() -> String) -> anyhow::Result<()> {
    if !dialog::can_ask() {
        bail!("windows are macOS only at first, so a no cannot be lifted here yet");
    }
    if !daemon::running(dirs) {
        bail!(no_daemon());
    }
    Ok(())
}

/// Leaves a request for the daemon to ask the person about, replacing any older one. With no
/// daemon, or no window to open, it fails with `no_daemon` and writes nothing.
pub fn ask(
    dirs: &Dirs,
    request: &Request,
    no_daemon: impl FnOnce() -> String,
) -> anyhow::Result<()> {
    can_ask(dirs, no_daemon)?;
    let rel = Path::new(REQUESTS).join(REQUEST);
    write_atomic(
        &dirs.data,
        &rel,
        &serde_json::to_vec(request)?,
        Privacy::Private,
    )?;
    Ok(())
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
/// and escaped: it is what a guest typed, not the window's words. It comes last, so however long
/// it is, what a yes does and the warning are shown, and only its first 200 characters are.
pub fn window(name: &str, scope: Scope) -> (&'static str, String, &'static str) {
    let shown: String = name.chars().take(200).collect();
    let name = if shown.len() < name.len() {
        format!("{shown}...")
    } else {
        shown
    };
    let about = match scope {
        Scope::Record => "recording what they say or write",
        Scope::Ai => "letting an AI read what they say or write",
    };
    let text = format!(
        "brain will go back to {about} when this person takes part, unless they say no again. \
         Only say yes if they told you so.\n\nLift the no on {name:?}?"
    );
    ("Lift this no?", text, "Lift it")
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::dialog::{Ask, osascript_command};

    /// The name in a lift window is in the file osascript reads, never one of its arguments.
    #[test]
    fn the_name_is_never_an_argument_of_the_window() {
        let name = "Ana Example";
        let (title, text, yes) = window(name, Scope::Record);
        let (args, words) = osascript_command(&Ask::Confirm {
            title,
            text: &text,
            yes,
        })
        .unwrap();
        assert!(!args.iter().any(|a| a.contains(name)), "{args:?}");
        assert!(fs::read_to_string(words.path()).unwrap().contains(name));
    }

    /// However long the name, what a yes does and the warning come before it, and what is shown
    /// of it is cut, so it cannot push them or the question out of the window.
    #[test]
    fn a_long_name_comes_after_the_fixed_words() {
        let name = "A".repeat(600);
        let (_, text, _) = window(&name, Scope::Ai);
        assert!(text.len() < 800, "{}", text.len());
        let shown = format!("{}...", "A".repeat(200));
        let at = text.find(&shown).unwrap();
        assert!(text.ends_with(&format!("{shown:?}?")), "{text}");
        for fixed in ["letting an AI read", "Only say yes if they told you so."] {
            assert!(text.find(fixed).unwrap() < at, "{fixed}");
        }
        let name = "B".repeat(150);
        let (_, text, _) = window(&name, Scope::Ai);
        assert!(text.ends_with(&format!("{name:?}?")), "{text}");
    }
}
