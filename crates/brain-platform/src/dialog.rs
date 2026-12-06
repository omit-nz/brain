//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OSASCRIPT: &str = "/usr/bin/osascript";

/// Fixed: the title, text and button label arrive as `argv`, never in the script.
const SCRIPT: &str = "on run argv
    display dialog (item 2 of argv) with title (item 1 of argv) \
buttons {\"Not now\", (item 3 of argv)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
    if gave up of the result then error number -128
end run";

/// The fixed script of a window whose words arrive on standard input as one JSON object
/// `{title, text, yes}`, so none of them is in an argument, the process list or the script.
const PRIVATE_SCRIPT: &str = "ObjC.import('Foundation');
const data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
const words = JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding)));
const app = Application.currentApplication();
app.includeStandardAdditions = true;
const answer = app.displayDialog(words.text, {withTitle: words.title, buttons: ['Not now', words.yes], defaultButton: 'Not now', cancelButton: 'Not now', givingUpAfter: 300});
if (answer.gaveUp) throw new Error('gave up (-128)');";

/// The most of a private window's text that is shown.
const PRIVATE_TEXT_CHARS: usize = 500;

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

/// Like `ask`, but the words reach the window's process on its standard input, so a name in them
/// is never in a process list. The text is cut at `PRIVATE_TEXT_CHARS`.
pub fn ask_private(title: &str, text: &str, yes: &str) -> io::Result<Answer> {
    let text: String = text.chars().take(PRIVATE_TEXT_CHARS).collect();
    let words = serde_json::json!({"title": title, "text": text, "yes": yes}).to_string();
    if let Some(stub) = stand_in() {
        return run_with(&stub, &[], true, Some(words.as_bytes()));
    }
    if !supported() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "windows are macOS only at first",
        ));
    }
    run_with(
        Path::new(OSASCRIPT),
        &private_args(),
        false,
        Some(words.as_bytes()),
    )
}

/// What `osascript` is given for `ask_private`: the same four arguments whatever the words are.
pub fn private_args() -> Vec<String> {
    ["-l", "JavaScript", "-e", PRIVATE_SCRIPT]
        .map(str::to_string)
        .to_vec()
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
    run_with(program, args, stub, None)
}

/// `run`, with `input` on the program's standard input. A program that ends without reading it is
/// not an error.
pub fn run_with(
    program: &Path,
    args: &[String],
    stub: bool,
    input: Option<&[u8]>,
) -> io::Result<Answer> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // The words are small enough for a pipe to hold, so this never waits for the program.
        let _ = stdin.write_all(input);
    }
    let out = child.wait_with_output()?;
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
