//! The setup tool's window: the person's yes, on their own screen, sets brain up under the
//! account's name and the default notes folder. The agent only asks for the window; it cannot
//! answer it, name the folder or change a choice.
//!
//! A window waits up to 300 seconds, as long as an AI app waits for a tool, so the call that opens
//! it answers at once and the next call reads what came of it.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;

use crate::config::Config;

const TITLE: &str = "brain";
const YES: &str = "Set up brain";
/// The counts window, its words and its default in one place: on unless they turn it off. To ask
/// for a yes instead, make it an `Ask::Confirm` whose `yes` is "Keep on".
const COUNTS: Ask<'static> = Ask::ConfirmYesDefault {
    title: TITLE,
    text: "brain sends omit one report a day of counts of its own use, so omit can see what to \
           fix. It never sends note text, titles, questions or paths. You can turn it off here, \
           and later with `brain usage off`.",
    yes: "Keep on",
    no: "Turn off",
};
/// Fixed: nothing of this computer is in it, and what follows `#` stays in the browser.
pub const READY: &str = "https://brain.omit.nz/setup#ready";

pub const OPENED: &str = "A window on their screen asks whether to set up brain. Tell them to answer it there, then call setup again to learn what came of it.";
pub const STILL_OPEN: &str = "The window asking them to set up brain is still open on their screen. Tell them to answer it, then call setup again.";
pub const NO: &str = "They did not set brain up, and nothing was written; do not open the window again unless they ask.";

/// What the window is doing in this process: nothing, open, or answered with what to say.
enum Job {
    Idle,
    Open,
    Done(String),
}

static JOB: Mutex<Job> = Mutex::new(Job::Idle);

/// The setup tool: what came of a window this process opened, or that it is still open, else
/// before setup has run a window opened now. `None` where no window can open, or once setup has
/// run, so the tool answers as before.
pub fn call(dirs: &Dirs, ran: bool) -> Option<String> {
    if !dialog::can_ask() {
        return None;
    }
    let mut job = JOB.lock().unwrap_or_else(|e| e.into_inner());
    match std::mem::replace(&mut *job, Job::Idle) {
        Job::Done(said) => return Some(said),
        Job::Open => {
            *job = Job::Open;
            return Some(STILL_OPEN.into());
        }
        Job::Idle if ran => return None,
        Job::Idle => {}
    }
    let (name, folder, new) = match chosen(dirs) {
        Ok(chosen) => chosen,
        Err(e) => return Some(format!("brain could not be set up from a window: {e:#}.")),
    };
    // Held while the window is open, so a second app's brain does not open another; in the
    // temporary folder, so a no leaves nothing in brain's own.
    let Ok(Some(held)) = Lock::try_acquire(&window_lock(dirs)) else {
        return Some(STILL_OPEN.into());
    };
    *job = Job::Open;
    std::thread::spawn(move || {
        let said = ask_and_set_up(&name, &folder, new);
        drop(held);
        *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Job::Done(said);
    });
    Some(OPENED.into())
}

/// The name and folder setup would choose by itself: those of a config made before, else the
/// account's own name and brain's default folder.
fn chosen(dirs: &Dirs) -> anyhow::Result<(String, PathBuf, bool)> {
    if let Some(config) = Config::find(dirs)? {
        return Ok((config.me, config.vault, false));
    }
    let home = std::env::home_dir().ok_or_else(|| anyhow::anyhow!("no home folder"))?;
    let name = brain_platform::account::name()
        .ok_or_else(|| anyhow::anyhow!("this computer holds no name for you"))?;
    Ok((name, crate::setup::default_folder(&home)?, true))
}

fn window_lock(dirs: &Dirs) -> PathBuf {
    let of = BuildHasherDefault::<DefaultHasher>::default().hash_one(&dirs.data);
    std::env::temp_dir().join(format!("brain-setup-window-{of:016x}.lock"))
}

fn ask_and_set_up(name: &str, folder: &Path, new: bool) -> String {
    let notes = if new {
        "a new notes folder"
    } else {
        "its notes"
    };
    let text = format!(
        "brain will be set up for {name}, with {notes} at {}, and runs in the background from \
         then on.",
        folder.display()
    );
    match dialog::ask(&Ask::Confirm {
        title: TITLE,
        text: &text,
        yes: YES,
    }) {
        Ok(Answer::Yes) => {}
        Ok(Answer::No) => return NO.into(),
        Err(e) => return format!("The window did not open ({e}), so nothing was written."),
    }
    // Nobody who has not answered is counted: a close, a time out or a failed window is off.
    let usage = if matches!(dialog::ask(&COUNTS), Ok(Answer::Yes)) {
        "on"
    } else {
        "off"
    };
    let folder = folder.to_string_lossy();
    let ran = brain(&["setup", "--me", name, "--vault", &folder, "--usage", usage])
        .args(["--sessions", "off", "--memory", "off"])
        .output();
    let counted =
        format!("Usage counts are {usage}; `brain usage off` or `brain usage on` changes that.");
    match ran {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stderr);
            return format!("brain setup did not finish: {}", said.trim());
        }
        Err(e) => return format!("brain setup did not start: {e}"),
    }
    let (daemon, index) = settled();
    if daemon && index {
        open_ready();
        return format!(
            "brain is set up for {name}, with its notes at {folder}, and its daemon and first \
             index are running. {counted} Tell them in one sentence that brain is ready and they \
             can save a first note."
        );
    }
    let missing = match (daemon, index) {
        (false, false) => "its daemon and its first index",
        (false, true) => "its daemon",
        _ => "its first index",
    };
    format!(
        "brain is set up for {name}, with its notes at {folder}, but {missing} did not pass \
         within 30 seconds; say so plainly, and that `brain status` says more. {counted}"
    )
}

/// The installed brain, never this process: setup prints, and this process's standard output is
/// the MCP connection.
fn brain(args: &[&str]) -> Command {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("brain"));
    let mut c = Command::new(exe);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Whether the daemon runs and the first index is built, waiting up to 30 seconds for both.
fn settled() -> (bool, bool) {
    let wait =
        crate::daemon::test_ms("BRAIN_TEST_SETUP_WAIT_MS").unwrap_or(Duration::from_secs(30));
    let until = Instant::now() + wait;
    loop {
        let read = brain(&["status", "--json"]).output().ok();
        let status: serde_json::Value = read
            .and_then(|out| serde_json::from_slice(&out.stdout).ok())
            .unwrap_or_default();
        let both = (
            status["daemon"] == true,
            status["search_indexes_built"] == true,
        );
        if both == (true, true) || Instant::now() >= until {
            return both;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Opens the ready page; one that does not open changes nothing. A debug build runs the program
/// `BRAIN_OPEN` names instead, so no test opens a browser.
fn open_ready() {
    let instead = cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_OPEN"))
        .flatten();
    let program = instead.unwrap_or_else(|| "/usr/bin/open".into());
    let _ = Command::new(program)
        .arg(READY)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_on_is_the_default_button() {
        let args = dialog::osascript_args(&COUNTS).unwrap();
        assert!(
            args[1].contains("default button (item 3 of argv)"),
            "{}",
            args[1]
        );
        assert!(
            args[1].contains("cancel button (item 4 of argv)"),
            "{}",
            args[1]
        );
        assert_eq!(&args[4..], ["Keep on", "Turn off"]);
    }
}
