//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use zeroize::Zeroizing;

const OSASCRIPT: &str = "/usr/bin/osascript";

/// Separates the words of a window in the file `osascript` reads them from.
const SEPARATOR: &str = "\u{1f}";

/// What runs first: the window's words are read from the file named by the one argument, so none
/// of them is an argument another account's `ps` shows.
const WORDS_FROM_FILE: &str = "on run args
    set AppleScript's text item delimiters to (ASCII character 31)
    set argv to text items of (read (POSIX file (item 1 of args)) as «class utf8»)
    set AppleScript's text item delimiters to \"\"
    return my main(argv)
end run
on main(argv)";

/// Fixed: the title, text and button label arrive as `argv`, never in the script.
const SCRIPT: &str = "on run argv
    display dialog (item 2 of argv) with title (item 1 of argv) \
buttons {\"Not now\", (item 3 of argv)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
    if gave up of the result then error number -128
end run";

/// `SCRIPT` with the yes button as the default, so Return says yes; the other button, a close and
/// the give-up are still a no.
const SCRIPT_YES_DEFAULT: &str = "on run argv
    display dialog (item 2 of argv) with title (item 1 of argv) \
buttons {(item 4 of argv), (item 3 of argv)} default button (item 3 of argv) \
cancel button (item 4 of argv) giving up after 300
    if gave up of the result then error number -128
end run";

/// What a window asks.
pub enum Ask<'a> {
    Confirm {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
    },
    /// A yes or no whose default button is `yes`, and whose other button is `no`.
    ConfirmYesDefault {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
        no: &'a str,
    },
    /// Words the person copies down, such as the recovery kit. `done` is the button that closes it.
    Show {
        title: &'a str,
        text: &'a str,
        done: &'a str,
    },
    /// A line the person types, such as a code. `typed` takes the answer, which is never an
    /// argument of the window's process.
    Type {
        title: &'a str,
        text: &'a str,
        ok: &'a str,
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

/// What a debug build's `BRAIN_TEST_DIALOG` says: unset, empty (no window can open), or the
/// program run in the window's place.
fn test_dialog() -> Option<PathBuf> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_TEST_DIALOG"))
        .flatten()
        .map(PathBuf::from)
}

/// The program a debug build with `BRAIN_TEST_DIALOG=<program>` runs in the window's place.
fn stand_in() -> Option<PathBuf> {
    test_dialog().filter(|program| !program.as_os_str().is_empty())
}

/// A debug build with `BRAIN_TEST_DIALOG` empty, as every test of brain runs it: no real window.
fn none_in_tests() -> bool {
    test_dialog().is_some_and(|program| program.as_os_str().is_empty())
}

/// Whether `ask` has anything to open: a window, or the program in its place.
pub fn can_ask() -> bool {
    !none_in_tests() && (supported() || stand_in().is_some())
}

/// What macOS names, as vendor and model, the display it makes up for a Mac that has none.
const MADE_UP: (u32, u32) = (u32::from_be_bytes(*b"unkn"), u32::from_be_bytes(*b"virt"));

/// Whether one of `displays`, each a vendor and a model, is a screen a person could look at.
fn any_screen(displays: &[(u32, u32)]) -> bool {
    displays.iter().any(|display| *display != MADE_UP)
}

/// Whether a screen is connected, asleep or not. What the system will not say counts as one, so
/// that a failed read never lets a typed yes count.
#[cfg(target_os = "macos")]
fn screen() -> bool {
    use objc2_core_graphics::{
        CGDisplayModelNumber, CGDisplayVendorNumber, CGError, CGGetOnlineDisplayList,
    };
    let mut ids = [0; 32];
    let mut count = 0;
    // SAFETY: `ids` has room for the 32 named, and both outlive the call.
    let read = unsafe { CGGetOnlineDisplayList(32, ids.as_mut_ptr(), &mut count) };
    if read != CGError::Success {
        return true;
    }
    let displays: Vec<_> = ids
        .iter()
        .take(count as usize)
        .map(|&id| (CGDisplayVendorNumber(id), CGDisplayModelNumber(id)))
        .collect();
    any_screen(&displays)
}

#[cfg(not(target_os = "macos"))]
fn screen() -> bool {
    any_screen(&[])
}

/// Whether a window would be seen: `can_ask`, and a screen to show it on. A debug build's
/// stand-in window has a screen unless `BRAIN_TEST_NO_SCREEN` is set.
pub fn can_show() -> bool {
    let without = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_NO_SCREEN").is_some();
    can_ask() && !without && (stand_in().is_some() || screen())
}

/// A window of words is not the file builder's: the recovery kit and a code are in no file and no
/// argument, so `Show` and `Type` go to `osascript_window`, which reads them on standard input.
fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "a window of words reads them on standard input, never from a file or an argument",
    )
}

/// Opens the window and waits for the answer. A debug build with `BRAIN_TEST_DIALOG=<program>`
/// runs that program with the title, text and label instead. It asks a yes or no only: `Show` and
/// `Type` are refused (`Unsupported`). Task 9b adds the entry point that runs a `Window`, and
/// rewrites the test that pins this refusal.
pub fn ask(ask: &Ask<'_>) -> io::Result<Answer> {
    let args = osascript_args(ask).ok_or_else(refused)?;
    if let Some(stub) = stand_in() {
        return run(&stub, &args[2..], true);
    }
    if !supported() || none_in_tests() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "windows are macOS only at first",
        ));
    }
    // The words' file is owner-only, and goes when the window is answered.
    let (args, _words) = osascript_command(ask)?;
    run(Path::new(OSASCRIPT), &args, false)
}

/// What `osascript` is run with for `ask`, and the file its words are in until that is dropped.
/// `Show` and `Type` are refused: their words are never in a file.
pub fn osascript_command(ask: &Ask<'_>) -> io::Result<(Vec<String>, tempfile::NamedTempFile)> {
    let args = osascript_args(ask).ok_or_else(refused)?;
    let spaced: Vec<String> = args[2..]
        .iter()
        .map(|word| word.replace(SEPARATOR, " "))
        .collect();
    let mut words = tempfile::NamedTempFile::new()?;
    words.write_all(spaced.join(SEPARATOR).as_bytes())?;
    Ok((osascript_file_args(&args[1], words.path()), words))
}

/// `script`, whose `on run argv` becomes `on main(argv)`, behind the handler that reads `argv`
/// from the file at `words`.
pub fn osascript_file_args(script: &str, words: &Path) -> Vec<String> {
    let (head, body) = script
        .split_once("on run argv")
        .expect("a window script runs with argv");
    let body = body
        .strip_suffix("end run")
        .expect("a window script ends its run");
    vec![
        "-e".to_string(),
        format!("{head}{WORDS_FROM_FILE}{body}end main"),
        words.to_string_lossy().into_owned(),
    ]
}

/// The script for `ask` and the words it takes; a stub in a window's place is given the words.
/// `None` for `Show` and `Type`, whose words are never in a file or an argument.
pub fn osascript_args(ask: &Ask<'_>) -> Option<Vec<String>> {
    match ask {
        Ask::Confirm { title, text, yes } => Some(
            ["-e", SCRIPT, title, text, yes]
                .map(str::to_string)
                .to_vec(),
        ),
        Ask::ConfirmYesDefault {
            title,
            text,
            yes,
            no,
        } => Some(
            ["-e", SCRIPT_YES_DEFAULT, title, text, yes, no]
                .map(str::to_string)
                .to_vec(),
        ),
        Ask::Show { .. } | Ask::Type { .. } => None,
    }
}

/// Runs a program that answers by exit status: 0 is the yes button; 1 is a no when it is a stub
/// or says a person cancelled; anything else, or a program that cannot start, is an error.
pub fn run(program: &Path, args: &[String], stub: bool) -> io::Result<Answer> {
    let out = Command::new(program).args(args).output()?;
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

/// Opens a window that takes a line and returns what was typed, or `None` when the person closed
/// it. With no window on this system it asks at a terminal, and refuses without one.
pub fn typed(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    let _ = ask;
    todo!("Task 9b")
}

/// The same question at a terminal: refuses to run unless standard input and output are one.
pub fn terminal_prompt(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    let _ = ask;
    todo!("Task 9b")
}

/// A window's process as it is built: the program, its arguments and what it reads on standard
/// input. The words are only ever in `stdin`, never in `args` or a file.
pub struct Window {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
}

/// The macOS window of `ask` that shows or takes words: `osascript` reads them on standard input,
/// never from a file or an argument.
pub fn osascript_window(ask: &Ask<'_>) -> Window {
    let _ = ask;
    todo!("Task 9b")
}

/// The PowerShell window of `ask`, for Windows.
pub fn powershell_window(ask: &Ask<'_>) -> Window {
    let _ = ask;
    todo!("Task 9b")
}

/// The `zenity` window of `ask`, for a Linux desktop.
pub fn zenity_window(ask: &Ask<'_>) -> Window {
    let _ = ask;
    todo!("Task 9b")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A window left unanswered gives up after 300 seconds; osascript then says -128, as for a
    /// close, and that is a no, never a yes or an error.
    #[test]
    fn the_display_made_up_for_a_mac_with_none_is_no_screen() {
        let real = (1552, 41057);
        assert!(!any_screen(&[]));
        assert!(!any_screen(&[MADE_UP]));
        assert!(any_screen(&[real]));
        assert!(any_screen(&[MADE_UP, real]));
    }

    #[test]
    fn a_window_that_gives_up_is_a_no() {
        for ask in [
            Ask::Confirm {
                title: "t",
                text: "x",
                yes: "y",
            },
            Ask::ConfirmYesDefault {
                title: "t",
                text: "x",
                yes: "y",
                no: "n",
            },
        ] {
            let args = osascript_args(&ask).unwrap();
            assert!(args[1].contains("giving up after 300"), "{}", args[1]);
            assert!(
                args[1].contains("if gave up of the result then error number -128"),
                "{}",
                args[1]
            );
        }
        let gave_up = [
            "-c".to_string(),
            "echo 'execution error: User canceled. (-128)' >&2; exit 1".to_string(),
        ];
        assert!(matches!(
            run(Path::new("/bin/sh"), &gave_up, false),
            Ok(Answer::No)
        ));
    }
}
