//! The one place a system window opens: it shows words, asks a person one yes or no, or takes a
//! line they type. The words reach the window's process on standard input, never in a file, and
//! the answer is its exit status, or what it printed for a typed line.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use zeroize::{Zeroize, Zeroizing};

mod linux;
mod mac;
mod terminal;
mod windows;

pub use linux::zenity_window;
pub use mac::osascript_window;
pub use terminal::terminal_prompt;
pub use windows::powershell_window;

/// Separates the words of a window on the standard input of the process that shows it.
const SEPARATOR: char = '\u{1f}';

/// What a window asks. A button label is `&'static str`: `zenity` takes it only as an argument,
/// so none is built from a note, a name or a code.
pub enum Ask<'a> {
    Confirm {
        title: &'a str,
        text: &'a str,
        yes: &'static str,
    },
    /// Words the person copies down, such as the recovery kit. `done` is the button that closes it.
    Show {
        title: &'a str,
        text: &'a str,
        done: &'static str,
    },
    /// A line the person types, such as a code. `typed` takes the answer, which is never an
    /// argument of the window's process.
    Type {
        title: &'a str,
        text: &'a str,
        ok: &'static str,
    },
}

impl<'a> Ask<'a> {
    /// The title, the text and the label of the button that says yes.
    fn words(&self) -> [&'a str; 3] {
        match *self {
            Ask::Confirm { title, text, yes } => [title, text, yes],
            Ask::Show { title, text, done } => [title, text, done],
            Ask::Type { title, text, ok } => [title, text, ok],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// Not now, a close, or the 300 second give-up.
    No,
}

/// A window's process as it is built: the program, its arguments and what it reads on standard
/// input. The words are only ever in `stdin`, never in `args` or a file.
pub struct Window {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
}

/// The system this build opens windows on.
#[derive(Clone, Copy)]
enum System {
    Mac,
    Windows,
    Linux,
}

const SYSTEM: System = if cfg!(target_os = "macos") {
    System::Mac
} else if cfg!(windows) {
    System::Windows
} else {
    System::Linux
};

impl System {
    fn window(self, ask: &Ask<'_>) -> Window {
        match self {
            System::Mac => osascript_window(ask),
            System::Windows => powershell_window(ask),
            System::Linux => zenity_window(ask),
        }
    }

    /// What a finished window of `ask` answered.
    fn answer(self, ask: &Ask<'_>, out: &Output) -> io::Result<Answer> {
        let code = out.status.code();
        let (yes, no) = match self {
            System::Mac => (
                code == Some(0),
                mac::said_no(code, &String::from_utf8_lossy(&out.stderr)),
            ),
            System::Windows => (code == Some(0), windows::said_no(code)),
            System::Linux => linux::said(ask, out),
        };
        answer(out, yes, no)
    }

    /// The line a person typed, from what the window printed.
    fn line(self, printed: &str) -> &str {
        match self {
            System::Linux => linux::line(printed),
            System::Mac | System::Windows => printed,
        }
    }
}

/// The program a debug build runs in place of the one `var` names.
fn debug_stub(var: &str) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    return std::env::var_os(var).map(PathBuf::from);
    #[cfg(not(debug_assertions))]
    {
        let _ = var;
        None
    }
}

/// Whether a window can open here: a desktop session, and the program that draws it.
pub fn supported() -> bool {
    match SYSTEM {
        System::Mac => true,
        System::Windows => windows::supported(),
        System::Linux => linux::supported(),
    }
}

/// The program a debug build with `BRAIN_TEST_DIALOG=<program>` runs in the window's place.
fn stand_in() -> Option<PathBuf> {
    debug_stub("BRAIN_TEST_DIALOG")
}

/// Whether `ask` has anything to open: a window, or the program in its place.
pub fn can_ask() -> bool {
    supported() || stand_in().is_some()
}

fn unsupported(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, why)
}

const NO_WINDOW: &str = "this computer cannot open a window";

/// Opens the window of a yes or no question, or of words to copy down, and waits for the answer. A
/// debug build with `BRAIN_TEST_DIALOG=<program>` runs that program in the window's place: a
/// question gives it the title, text and label as arguments, words to copy go to its standard
/// input. A line to type is `typed`'s.
pub fn ask(ask: &Ask<'_>) -> io::Result<Answer> {
    if matches!(ask, Ask::Type { .. }) {
        return Err(unsupported("a line to type is asked by `typed`"));
    }
    if let Some(stub) = stand_in() {
        if matches!(ask, Ask::Confirm { .. }) {
            return run(&stub, &ask.words().map(str::to_string), true);
        }
        return stubbed(&open(stand_in_window(stub, ask))?);
    }
    if !supported() {
        return Err(unsupported(NO_WINDOW));
    }
    SYSTEM.answer(ask, &open(SYSTEM.window(ask))?)
}

/// What a stand-in answered: 0 is yes, 1 is no.
fn stubbed(out: &Output) -> io::Result<Answer> {
    let code = out.status.code();
    answer(out, code == Some(0), code == Some(1))
}

/// Opens a window that takes a line and returns what was typed, or `None` when the person closed
/// it or typed nothing. With no window on this system it asks at a terminal, and refuses without
/// one.
pub fn typed(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    if !matches!(ask, Ask::Type { .. }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only a line to type is typed",
        ));
    }
    let stub = stand_in();
    if stub.is_none() && !supported() {
        return terminal_prompt(ask);
    }
    let system = stub.is_none().then_some(SYSTEM);
    let mut out = open(match stub {
        Some(stub) => stand_in_window(stub, ask),
        None => SYSTEM.window(ask),
    })?;
    let answered = match system {
        Some(system) => system.answer(ask, &out)?,
        None => stubbed(&out)?,
    };
    // What the person typed is cleared from memory when this returns.
    let stdout = Zeroizing::new(std::mem::take(&mut out.stdout));
    if answered == Answer::No {
        return Ok(None);
    }
    let printed = std::str::from_utf8(&stdout)
        .map_err(|_| io::Error::other("the window printed something that is not text"))?;
    let line = system.map_or(printed, |system| system.line(printed)).trim();
    Ok((!line.is_empty()).then(|| Zeroizing::new(line.to_string())))
}

fn stand_in_window(program: PathBuf, ask: &Ask<'_>) -> Window {
    Window {
        program,
        args: Vec::new(),
        stdin: joined(&ask.words()),
    }
}

/// `words` as a window's process reads them: none of them can hold the separator.
fn joined(words: &[&str]) -> Vec<u8> {
    words
        .iter()
        .map(|word| word.replace(SEPARATOR, " "))
        .collect::<Vec<_>>()
        .join(&SEPARATOR.to_string())
        .into_bytes()
}

/// A window's program, set up as every one is run.
fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    windows::without_console(&mut command);
    linux::exit_codes(&mut command);
    command
}

/// Runs `window`, writing its words to its standard input, and waits for it to end.
fn open(mut window: Window) -> io::Result<Output> {
    let mut child = command(&window.program)
        .args(&window.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let wrote = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(&window.stdin));
    window.stdin.zeroize();
    let out = child.wait_with_output()?;
    match wrote {
        // A window that ended without reading says why by how it ended.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(e),
        _ => Ok(out),
    }
}

/// The answer a window gave, or an error when it gave neither.
fn answer(out: &Output, yes: bool, no: bool) -> io::Result<Answer> {
    match (yes, no) {
        (true, _) => Ok(Answer::Yes),
        (false, true) => Ok(Answer::No),
        _ => Err(io::Error::other(format!(
            "the window failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// Runs a program that answers by exit status: 0 is the yes button; 1 is a no when it is a stub
/// or says a person cancelled; anything else, or a program that cannot start, is an error.
pub fn run(program: &Path, args: &[String], stub: bool) -> io::Result<Answer> {
    let out = command(program).args(args).output()?;
    let code = out.status.code();
    let cancelled = mac::said_no(code, &String::from_utf8_lossy(&out.stderr));
    answer(
        &out,
        code == Some(0),
        (stub && code == Some(1)) || cancelled,
    )
}
