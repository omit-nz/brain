//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// What a window asks. A button label is a `&'static str`, a fixed word of brain's, because
/// `zenity` takes it only as an argument. The title and text may hold a name a teammate wrote: the
/// caller takes control and formatting characters, line ends included, out of such a name first.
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
    if !supported() {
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

/// The exit status a window's process gives for a no, a close or a give-up. Every other status but
/// 0 is an error, so a script that failed is never read as a no.
const NO: i32 = 3;

/// Seconds a question stays open, as the yes or no above; words to copy down stay longer.
const GIVE_UP: u32 = 300;
const SHOW_FOR: u32 = 900;

/// Opens a window that asks `ask` and returns its answer: for `Type` the line typed, for `Confirm`
/// and `Show` the button's label when it was pressed, and `None` for a no, a close or a give-up.
/// Where no window can open (no screen) it asks at a terminal, and refuses without one. A debug
/// build with `BRAIN_TEST_DIALOG=<program>` runs that program with the question's kind as its one
/// argument and the words on standard input; it answers on standard output, and exit 1 is a no.
pub fn typed(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    let (mut window, stub) = match (stand_in(), screen()) {
        (Some(program), _) => {
            let window = Window {
                program,
                args: vec![kind(ask).to_string()],
                stdin: words(ask),
            };
            (window, true)
        }
        (None, Some(build)) => (build(ask), false),
        (None, None) => return terminal_prompt(ask),
    };
    let answer = open(&window, ask, stub);
    zeroize::Zeroize::zeroize(&mut window.stdin);
    answer
}

/// The window builder for this computer's screen, or `None` where there is none to open on.
fn screen() -> Option<fn(&Ask<'_>) -> Window> {
    if cfg!(target_os = "macos") {
        return Some(osascript_window);
    }
    None
}

/// The question's kind, the one argument a stand-in is given.
fn kind(ask: &Ask<'_>) -> &'static str {
    match ask {
        Ask::Confirm { .. } => "confirm",
        Ask::Show { .. } => "show",
        Ask::Type { .. } => "type",
    }
}

/// The title, text and button label, apart by the unit separator, which is taken out of each.
fn words(ask: &Ask<'_>) -> Vec<u8> {
    let (title, text, label) = parts(ask);
    [title, text, label]
        .map(|word| word.replace(SEPARATOR, " "))
        .join(SEPARATOR)
        .into_bytes()
}

fn parts<'a>(ask: &'a Ask<'_>) -> (&'a str, &'a str, &'static str) {
    match *ask {
        Ask::Confirm { title, text, yes } => (title, text, yes),
        Ask::Show { title, text, done } => (title, text, done),
        Ask::Type { title, text, ok } => (title, text, ok),
    }
}

/// Runs a built window: the words go in on standard input, then it is closed. Exit 0 is the
/// answer, `NO` (or 1 from a stand-in) is none, and anything else is an error.
fn open(window: &Window, ask: &Ask<'_>, stub: bool) -> io::Result<Option<Zeroizing<String>>> {
    let mut child = Command::new(&window.program)
        .args(&window.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        match stdin.write_all(&window.stdin) {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => return Err(e),
            _ => {}
        }
    }
    let out = child.wait_with_output()?;
    let said = Zeroizing::new(out.stdout);
    match out.status.code() {
        Some(0) => Ok(answer(ask, &said)),
        Some(NO) => Ok(None),
        Some(1) if stub => Ok(None),
        _ => Err(io::Error::other(format!(
            "{} failed ({}): {}",
            window.program.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// What a window that said yes answers: the line it printed for `Type`, the label otherwise. An
/// empty line is no answer.
fn answer(ask: &Ask<'_>, said: &[u8]) -> Option<Zeroizing<String>> {
    let Ask::Type { .. } = ask else {
        return Some(Zeroizing::new(parts(ask).2.to_string()));
    };
    let line = Zeroizing::new(String::from_utf8_lossy(said).into_owned());
    let line = line.strip_suffix('\n').unwrap_or(&line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    (!line.is_empty()).then(|| Zeroizing::new(line.to_string()))
}

/// The same question at a terminal, answered as `typed` is. It refuses (`Unsupported`) unless
/// standard input and output are both a terminal, before it prints a word or reads a byte, so a
/// tool call, whose input and output are pipes, cannot show or take a code.
pub fn terminal_prompt(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this question is asked only in a terminal a person types in, and this is not one",
        ));
    }
    converse(ask, &mut io::stdin().lock(), &mut io::stdout().lock())
}

/// The terminal prompt's conversation over any input and output.
pub(crate) fn converse(
    ask: &Ask<'_>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<Option<Zeroizing<String>>> {
    let (title, text, label) = parts(ask);
    let prompt = match ask {
        Ask::Confirm { .. } => format!("{label}? Type yes, or press Enter for not now: "),
        Ask::Show { .. } => format!("Press Enter when you have copied it down ({label}): "),
        Ask::Type { .. } => {
            format!("Type it and press Enter ({label}), or press Enter for not now: ")
        }
    };
    write!(
        output,
        "\n{}\n\n{}\n\n{prompt}",
        printable(&title.replace('\n', " ")),
        printable(text)
    )?;
    output.flush()?;
    let mut line = Zeroizing::new(String::new());
    if input.read_line(&mut line)? == 0 {
        writeln!(output)?;
        return Ok(None);
    }
    let said = line.trim();
    Ok(match ask {
        Ask::Confirm { .. } => {
            let yes = ["y", "yes", label]
                .iter()
                .any(|w| said.eq_ignore_ascii_case(w));
            yes.then(|| Zeroizing::new(label.to_string()))
        }
        Ask::Show { .. } => Some(Zeroizing::new(label.to_string())),
        Ask::Type { .. } => (!said.is_empty()).then(|| Zeroizing::new(said.to_string())),
    })
}

/// `text` with what could move the cursor, recolour the terminal or reorder a line taken out:
/// control characters other than line ends and tabs, and the formatting characters of bidi text.
fn printable(text: &str) -> String {
    text.chars()
        .filter(|&c| !(c.is_control() && c != '\n' && c != '\t') && !formatting(c))
        .collect()
}

/// Unicode's invisible formatting characters that can make a line read other than it is.
fn formatting(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0001}'..='\u{e007f}'
    )
}

/// A window's process as it is built: the program, its arguments and what it reads on standard
/// input. The words are only ever in `stdin`, never in `args` or a file.
pub struct Window {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Vec<u8>,
}

/// JavaScript for Automation that reads the title, text and label on standard input. What follows
/// it differs by the question's kind only.
const JXA_WORDS: &str = "ObjC.import('Foundation');
ObjC.import('stdlib');
function run() {
    var data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
    var w = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js.split('\\u001f');
    var app = Application.currentApplication();
    app.includeStandardAdditions = true;
    var r;
    try {
";

/// Not now, a close and a give-up all leave with `NO`.
const JXA_END: &str = "
    } catch (e) {
        if (e.errorNumber === -128) { $.exit(3); }
        throw e;
    }
    if (r.gaveUp) { $.exit(3); }
";

/// The macOS window of `ask` that shows or takes words: `osascript` reads them on standard input,
/// never from a file or an argument.
pub fn osascript_window(ask: &Ask<'_>) -> Window {
    let dialog = match ask {
        Ask::Confirm { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: ['Not now', w[2]], \
defaultButton: w[2], cancelButton: 'Not now', givingUpAfter: {GIVE_UP}}});{JXA_END}    return '';"
        ),
        Ask::Show { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: [w[2]], \
defaultButton: w[2], givingUpAfter: {SHOW_FOR}}});{JXA_END}    return '';"
        ),
        Ask::Type { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: ['Not now', w[2]], \
defaultButton: w[2], cancelButton: 'Not now', defaultAnswer: '', givingUpAfter: {GIVE_UP}}});\
{JXA_END}    return r.textReturned;"
        ),
    };
    Window {
        program: PathBuf::from(OSASCRIPT),
        args: vec![
            "-l".to_string(),
            "JavaScript".to_string(),
            "-e".to_string(),
            format!("{JXA_WORDS}        {dialog}\n}}"),
        ],
        stdin: words(ask),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn said(ask: &Ask<'_>, typed: &str) -> (Option<String>, String) {
        let mut out = Vec::new();
        let answer = converse(ask, &mut typed.as_bytes(), &mut out).unwrap();
        (
            answer.map(|a| a.to_string()),
            String::from_utf8(out).unwrap(),
        )
    }

    const TYPE: Ask<'static> = Ask::Type {
        title: "Join a team",
        text: "Type the code you were sent",
        ok: "Continue",
    };

    #[test]
    fn a_typed_line_is_the_answer_and_an_empty_one_is_none() {
        let (answer, shown) = said(&TYPE, "  4817-2290 \n");
        assert_eq!(answer.as_deref(), Some("4817-2290"));
        assert!(
            shown.contains("Join a team\n\nType the code you were sent\n\n"),
            "{shown}"
        );
        assert_eq!(said(&TYPE, "\n").0, None);
        assert_eq!(said(&TYPE, "").0, None, "an end of input is no answer");
    }

    #[test]
    fn a_question_takes_only_a_yes() {
        let ask = Ask::Confirm {
            title: "t",
            text: "Join?",
            yes: "Join",
        };
        for yes in ["y\n", "YES\n", "join\n"] {
            assert_eq!(said(&ask, yes).0.as_deref(), Some("Join"), "{yes:?}");
        }
        for no in ["\n", "n\n", "joined\n", ""] {
            assert_eq!(said(&ask, no).0, None, "{no:?}");
        }
    }

    #[test]
    fn words_to_copy_down_are_shown_whole_and_closed_with_enter() {
        let ask = Ask::Show {
            title: "Your recovery kit",
            text: "orbit lamp\nriver stone",
            done: "Done",
        };
        let (answer, shown) = said(&ask, "\n");
        assert_eq!(answer.as_deref(), Some("Done"));
        assert!(shown.contains("orbit lamp\nriver stone"), "{shown}");
    }

    /// A name a caller failed to clean cannot move the cursor, recolour the terminal or reorder
    /// the line, and a title stays one line.
    #[test]
    fn the_terminal_is_not_driven_by_the_words() {
        let ask = Ask::Confirm {
            title: "Dana\n\u{1b}[2Jowner",
            text: "Fox\u{1b}[31m \u{202e}evil\u{7} done",
            yes: "Join",
        };
        let (_, shown) = said(&ask, "\n");
        for c in ['\u{1b}', '\u{202e}', '\u{7}'] {
            assert!(!shown.contains(c), "{shown:?}");
        }
        assert!(shown.contains("Dana [2Jowner\n"), "{shown:?}");
    }

    #[test]
    fn a_separator_in_a_word_cannot_move_the_words_after_it() {
        let ask = Ask::Confirm {
            title: "a\u{1f}b",
            text: "c",
            yes: "Join",
        };
        assert_eq!(words(&ask), b"a b\x1fc\x1fJoin");
    }
}
