//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use crate::process::spawn_alone;

const OSASCRIPT: &str = "/usr/bin/osascript";

/// Fixed: the title, text and button label arrive as `argv`, never in the script.
const SCRIPT: &str = "on run argv
    display dialog (item 2 of argv) with title (item 1 of argv) \
buttons {\"Not now\", (item 3 of argv)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
    if gave up of the result then error number -128
end run";

/// What a window asks.
pub enum Ask<'a> {
    Confirm {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// Not now, a close, or the 300 second give-up.
    No,
}

/// Whether this computer can open a window.
pub fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// The program a debug build with `BRAIN_TEST_DIALOG=<program>` runs in the window's place.
fn stand_in() -> Option<PathBuf> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_TEST_DIALOG"))
        .flatten()
        .map(PathBuf::from)
}

/// Whether `ask` has anything to open: a window, or the program in its place.
pub fn can_ask() -> bool {
    supported() || stand_in().is_some()
}

/// Opens the window and waits for the answer. A debug build with `BRAIN_TEST_DIALOG=<program>`
/// runs that program with the title, text and label instead.
pub fn ask(ask: &Ask<'_>) -> io::Result<Answer> {
    let args = osascript_args(ask);
    if let Some(stub) = stand_in() {
        return run(&stub, &args[2..], true);
    }
    if !supported() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "windows are macOS only at first",
        ));
    }
    run(Path::new(OSASCRIPT), &args, false)
}

/// Opens a confirm window on a thread of its own, for a loop that must not wait: the answer
/// arrives on the receiver.
pub fn ask_beside(
    title: &'static str,
    text: String,
    yes: &'static str,
) -> Receiver<io::Result<Answer>> {
    let (tx, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(ask(&Ask::Confirm {
            title,
            text: &text,
            yes,
        }));
    });
    answer
}

/// What `osascript` is given for `ask`.
pub fn osascript_args(ask: &Ask<'_>) -> Vec<String> {
    let Ask::Confirm { title, text, yes } = ask;
    ["-e", SCRIPT, title, text, yes]
        .map(str::to_string)
        .to_vec()
}

/// Runs a program that answers by exit status: 0 is the yes button; 1 is a no when it is a stub
/// or says a person cancelled; anything else, or a program that cannot start, is an error.
pub fn run(program: &Path, args: &[String], stub: bool) -> io::Result<Answer> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = spawn_alone(&mut command)?.wait_with_output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    match out.status.code() {
        Some(0) => Ok(Answer::Yes),
        Some(1) if stub || said.contains("(-128)") => Ok(Answer::No),
        _ => Err(io::Error::other(format!(
            "{} failed ({}): {}",
            program.display(),
            out.status,
            said.trim()
        ))),
    }
}
