//! The one place a system window opens: it asks a person a yes or no, shows a value to copy or a
//! code to read out, or takes a line. A button is answered by exit status, so nothing a window
//! printed is read but a line a person typed.

use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

use zeroize::Zeroizing;

const OSASCRIPT: &str = "/usr/bin/osascript";

/// Where a Linux system keeps what it installs. `zenity` is taken from the first of these that has
/// it and from nowhere else.
const ZENITY_FOLDERS: [&str; 3] = ["/usr/bin", "/bin", "/run/current-system/sw/bin"];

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

/// What a window asks. A button label is a `&'static str`, a fixed word of brain's, because
/// `zenity` takes it only as an argument. The title and text may hold a name a teammate wrote: the
/// caller takes control and formatting characters, line ends included, out of such a name first.
pub enum Ask<'a> {
    Confirm {
        title: &'a str,
        text: &'a str,
        yes: &'static str,
    },
    /// A yes or no whose default button is `yes`, and whose other button is `no`.
    ConfirmYesDefault {
        title: &'a str,
        text: &'a str,
        yes: &'static str,
        no: &'static str,
    },
    /// A code the person reads out to the other person. `done` is the button that closes it, and
    /// Return alone does not press it.
    Show {
        title: &'a str,
        text: &'a str,
        done: &'static str,
    },
    /// A value the person carries to another computer, such as an invite: shown where it can be
    /// selected, with a button that copies it where the system has one. A code that is only read
    /// out is `Show`, which offers no copy.
    Copy {
        title: &'a str,
        text: &'a str,
        value: &'a str,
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

/// A window of words is not the file builder's: a code and an invite are in no file and no
/// argument, so `Show`, `Copy` and `Type` go to `osascript_window`, which reads them on standard
/// input.
fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "a window of words reads them on standard input, never from a file or an argument",
    )
}

/// Opens the window and waits for the answer. A debug build with `BRAIN_TEST_DIALOG=<program>`
/// runs that program with the title, text and label instead. It asks a yes or no only: `Show`,
/// `Copy` and `Type` are refused (`Unsupported`), and `typed` opens those.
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
/// `Show`, `Copy` and `Type` are refused: their words are never in a file.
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
/// `None` for `Show`, `Copy` and `Type`, whose words are never in a file or an argument.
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
        Ask::Show { .. } | Ask::Copy { .. } | Ask::Type { .. } => None,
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

/// Seconds a question stays open, as the yes or no above; a code to read out and a value to copy
/// stay longer.
const GIVE_UP: u32 = 300;
const SHOW_FOR: u32 = 900;

/// Opens a window that asks `ask` and returns its answer: for `Type` the line typed, for any other
/// the label of `yes` or `done` when it was pressed, and `None` for a no, a close or a give-up.
/// The window is `osascript` on macOS, PowerShell on a Windows desktop and `zenity` on a Linux
/// desktop. Where there is no screen to open one on (a service or a remote shell on Windows, no
/// display or no `zenity` on Linux) it asks at a terminal, and refuses without one. On macOS it
/// always opens a window, and one that cannot open is an error. A
/// debug build with `BRAIN_TEST_DIALOG=<program>` runs that program with the question's kind as its
/// one argument and the words on standard input; it answers on standard output, and exit 1 is a
/// no.
pub fn typed(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    let program = stand_in();
    let stub = program.is_some();
    let mut window = match (program, screen()) {
        (Some(program), _) => Window {
            program,
            args: vec![kind(ask).to_string()],
            stdin: words(ask),
        },
        (None, Some(build)) => build(ask),
        (None, None) => return terminal_prompt(ask),
    };
    let answer = open(&window, ask, stub);
    zeroize::Zeroize::zeroize(&mut window.stdin);
    answer
}

/// The window builder for this computer's screen, or `None` where there is none to open on, as
/// in a debug build with `BRAIN_TEST_DIALOG` empty.
fn screen() -> Option<fn(&Ask<'_>) -> Window> {
    if none_in_tests() {
        return None;
    }
    #[cfg(target_os = "macos")]
    return Some(osascript_window);
    #[cfg(windows)]
    return windows_desktop().then_some(powershell_window as fn(&Ask<'_>) -> Window);
    #[cfg(target_os = "linux")]
    return linux_desktop().then_some(zenity_window as fn(&Ask<'_>) -> Window);
    #[allow(unreachable_code)]
    None
}

/// The question's kind, the one argument a stand-in is given.
fn kind(ask: &Ask<'_>) -> &'static str {
    match ask {
        Ask::Confirm { .. } => "confirm",
        Ask::ConfirmYesDefault { .. } => "confirm-yes",
        Ask::Show { .. } => "show",
        Ask::Copy { .. } => "copy",
        Ask::Type { .. } => "type",
    }
}

/// The title, text and button label, then the value of a `Copy` or the other button of a
/// `ConfirmYesDefault`, apart by the unit separator, which is taken out of each.
fn words(ask: &Ask<'_>) -> Vec<u8> {
    let (title, text, label) = parts(ask);
    let fourth = match *ask {
        Ask::Copy { value, .. } => Some(value),
        Ask::ConfirmYesDefault { no, .. } => Some(no),
        _ => None,
    };
    let words = [title, text, label].into_iter().chain(fourth);
    // Sized whole, so no half-built copy of a value is left behind in memory.
    let mut out = String::with_capacity(words.clone().map(|w| w.len() + SEPARATOR.len()).sum());
    for (i, word) in words.enumerate() {
        if i > 0 {
            out.push_str(SEPARATOR);
        }
        for (j, part) in word.split(SEPARATOR).enumerate() {
            if j > 0 {
                out.push(' ');
            }
            out.push_str(part);
        }
    }
    out.into_bytes()
}

fn parts<'a>(ask: &'a Ask<'_>) -> (&'a str, &'a str, &'static str) {
    match *ask {
        Ask::Confirm { title, text, yes }
        | Ask::ConfirmYesDefault {
            title, text, yes, ..
        } => (title, text, yes),
        Ask::Show { title, text, done }
        | Ask::Copy {
            title, text, done, ..
        } => (title, text, done),
        Ask::Type { title, text, ok } => (title, text, ok),
    }
}

/// Runs a built window: the words go in on standard input, then it is closed. Exit 0 is the
/// answer, `NO` (or 1 from a stand-in) is none, and anything else is an error.
fn open(window: &Window, ask: &Ask<'_>, stub: bool) -> io::Result<Option<Zeroizing<String>>> {
    let mut command = Command::new(&window.program);
    command
        .args(&window.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The daemon has no console to share, so without this PowerShell opens one beside its window.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // A window's script runs as written: from what this process inherited, its shell takes no
    // options or functions and PowerShell no folder of modules.
    command.env_remove("PSModulePath");
    for (name, _) in std::env::vars_os() {
        if name == "SHELLOPTS" || name.as_encoded_bytes().starts_with(b"BASH_FUNC_") {
            command.env_remove(name);
        }
    }
    let mut child = command.spawn()?;
    let stdin = child.stdin.take().expect("standard input is piped");
    let (status, said, errors) = finish(child, stdin, &window.stdin)?;
    match status.code() {
        Some(0) => answer(ask, &said),
        Some(NO) => Ok(None),
        Some(1) if stub => Ok(None),
        _ => Err(io::Error::other(format!(
            "{} failed ({}): {}",
            window.program.display(),
            status,
            String::from_utf8_lossy(&errors).trim()
        ))),
    }
}

/// A window's process, killed and waited for when this is let go, so no way out leaves it running.
/// `osascript` and PowerShell hold their window themselves. On Linux the process is the shell and
/// `zenity` is its child, which the kill does not reach: a `zenity` window then stays until it is
/// answered or its own time is up.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // Neither does anything to a process already waited for.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How a window's process ended, what it printed and what it said on standard error.
type Ended = (ExitStatus, Zeroizing<Vec<u8>>, Vec<u8>);

/// Hands `words` to a window on `stdin`, closes it and reads the window to its end.
fn finish(child: Child, mut stdin: impl Write, words: &[u8]) -> io::Result<Ended> {
    let mut window = Running(child);
    match stdin.write_all(words) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => return Err(e),
        _ => {}
    }
    drop(stdin);
    // Both are read at once, so a window that fills one while the other is read does not stall.
    let mut stderr = window.0.stderr.take().expect("standard error is piped");
    let errors = std::thread::spawn(move || {
        let mut errors = Vec::new();
        stderr.read_to_end(&mut errors).map(|_| errors)
    });
    let mut said = Zeroizing::new(Vec::new());
    let mut stdout = window.0.stdout.take().expect("standard output is piped");
    stdout.read_to_end(&mut said)?;
    let status = window.0.wait()?;
    let errors = errors.join().expect("reading a pipe does not panic")?;
    Ok((status, said, errors))
}

/// What a person typed, at a window or at a terminal: the line without the space around it, and
/// `None` where that leaves nothing.
fn typed_line(line: &str) -> Option<&str> {
    Some(line.trim()).filter(|line| !line.is_empty())
}

/// What a window that said yes answers: the line it printed for `Type`, the label otherwise.
fn answer(ask: &Ask<'_>, said: &[u8]) -> io::Result<Option<Zeroizing<String>>> {
    let Ask::Type { .. } = ask else {
        return Ok(Some(Zeroizing::new(parts(ask).2.to_string())));
    };
    let line = std::str::from_utf8(said)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a window's answer is not text"))?;
    Ok(typed_line(line).map(|line| Zeroizing::new(line.to_string())))
}

/// The same question at a terminal, answered as `typed` is. It refuses (`Unsupported`) unless
/// standard input and output are both a terminal, before it prints a word or reads a byte, so a
/// call whose input and output are pipes cannot show or take a code.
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
fn converse(
    ask: &Ask<'_>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<Option<Zeroizing<String>>> {
    let (title, text, label) = parts(ask);
    let text = Zeroizing::new(match ask {
        Ask::Copy { value, .. } => format!("{text}\n\n{value}"),
        _ => text.to_string(),
    });
    let prompt = match ask {
        Ask::Confirm { .. } => format!("{label}? Type yes, or press Enter for not now: "),
        Ask::ConfirmYesDefault { no, .. } => {
            format!("{label}? Press Enter for yes, or type no ({no}): ")
        }
        Ask::Show { .. } => {
            format!("{label}? Type yes when you have read it out, or press Enter for not now: ")
        }
        Ask::Copy { .. } => format!("Press Enter when you have copied it ({label}): "),
        Ask::Type { .. } => {
            format!("Type it and press Enter ({label}), or press Enter for not now: ")
        }
    };
    write!(
        output,
        "\n{}\n\n{}\n\n{prompt}",
        printable(&title.replace('\n', " ")),
        *Zeroizing::new(printable(&text))
    )?;
    output.flush()?;
    let Some(line) = read_typed(input)? else {
        writeln!(output)?;
        return Ok(None);
    };
    let said = typed_line(&line);
    let agreed = said.is_some_and(|said| {
        ["y", "yes", label]
            .iter()
            .any(|w| said.eq_ignore_ascii_case(w))
    });
    let done = || Zeroizing::new(label.to_string());
    Ok(match ask {
        Ask::Confirm { .. } | Ask::Show { .. } => agreed.then(done),
        Ask::ConfirmYesDefault { .. } => (agreed || said.is_none()).then(done),
        Ask::Copy { .. } => Some(done()),
        Ask::Type { .. } => said.map(|said| Zeroizing::new(said.to_string())),
    })
}

/// More than a terminal hands over in one line, so the buffer a code is read into never grows and
/// leaves part of it behind.
const TERMINAL_LINE: usize = 4096;

/// A line typed at the terminal, or `None` at the end of input.
fn read_typed(input: &mut impl BufRead) -> io::Result<Option<Zeroizing<String>>> {
    let mut line = Zeroizing::new(String::with_capacity(TERMINAL_LINE));
    let read = input.read_line(&mut line)?;
    Ok((read > 0).then_some(line))
}

/// `text` with what could move the cursor, recolour the terminal or reorder a line taken out:
/// control characters other than line ends and tabs, and the formatting characters of bidi text.
fn printable(text: &str) -> String {
    // Never longer than `text`, so a value in it is not left behind by a growing copy.
    let mut out = String::with_capacity(text.len());
    out.extend(
        text.chars()
            .filter(|&c| !(c.is_control() && c != '\n' && c != '\t') && !formatting(c)),
    );
    out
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

/// JavaScript for Automation that reads the words of a window on standard input. What follows it
/// differs by the question's kind only.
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

/// Copies `w[3]` to this computer's clipboard only, marked so clipboard managers do not keep it.
const JXA_COPY: &str = r#"
        ObjC.import('AppKit');
        const board = $.NSPasteboard.generalPasteboard;
        board.prepareForNewContentsWithOptions($.NSPasteboardContentsCurrentHostOnly);
        board.setStringForType('', 'org.nspasteboard.ConcealedType');
        if (!board.setStringForType(w[3], $.NSPasteboardTypeString)) throw new Error('not copied');
"#;

/// The macOS window of `ask` that shows or takes words: `osascript` reads them on standard input,
/// never from a file or an argument.
pub fn osascript_window(ask: &Ask<'_>) -> Window {
    let dialog = match ask {
        Ask::Confirm { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: ['Not now', w[2]], \
defaultButton: 'Not now', cancelButton: 'Not now', givingUpAfter: {GIVE_UP}}});{JXA_END}    return '';"
        ),
        Ask::ConfirmYesDefault { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: [w[3], w[2]], \
defaultButton: w[2], cancelButton: w[3], givingUpAfter: {GIVE_UP}}});{JXA_END}    return '';"
        ),
        Ask::Show { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: [w[2]], \
givingUpAfter: {SHOW_FOR}}});{JXA_END}    return '';"
        ),
        Ask::Copy { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], defaultAnswer: w[3], \
buttons: [w[2], 'Copy'], defaultButton: 'Copy', givingUpAfter: {SHOW_FOR}}});{JXA_END}    \
if (r.buttonReturned === 'Copy') {{{JXA_COPY}    }}
    return '';"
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

/// PowerShell that reads the words of a window on standard input into a form.
/// What is added for each kind is fixed too, so the script holds no word of the window. It calls
/// .NET and no cmdlet, so no module is looked for.
const PS_HEAD: &str = r#"$ErrorActionPreference = 'Stop'
$in = [Console]::OpenStandardInput()
$buf = [IO.MemoryStream]::new()
$in.CopyTo($buf)
$w = [Text.Encoding]::UTF8.GetString($buf.ToArray()).Split([char]0x1f)
[void][Reflection.Assembly]::LoadWithPartialName('System.Windows.Forms')
[void][Reflection.Assembly]::LoadWithPartialName('System.Drawing')
[Windows.Forms.Application]::EnableVisualStyles()
$f = [Windows.Forms.Form]::new()
$f.Text = $w[0]
$f.StartPosition = 'CenterScreen'
$f.TopMost = $true
$f.FormBorderStyle = 'FixedDialog'
$f.MaximizeBox = $false
$f.MinimizeBox = $false
$f.AutoSize = $true
$f.AutoSizeMode = 'GrowAndShrink'
$f.Padding = [Windows.Forms.Padding]::new(12)
$p = [Windows.Forms.FlowLayoutPanel]::new()
$p.FlowDirection = 'TopDown'
$p.WrapContents = $false
$p.AutoSize = $true
$f.Controls.Add($p)
$l = [Windows.Forms.Label]::new()
$l.Text = $w[1]
$l.UseMnemonic = $false
$l.AutoSize = $true
$l.MaximumSize = [Drawing.Size]::new(480, 0)
$l.Margin = [Windows.Forms.Padding]::new(0, 0, 0, 12)
$p.Controls.Add($l)
"#;

const PS_ENTRY: &str = r#"$e = [Windows.Forms.TextBox]::new()
$e.Width = 480
$e.Margin = [Windows.Forms.Padding]::new(0, 0, 0, 12)
$p.Controls.Add($e)
"#;

const PS_BUTTONS: &str = r#"$row = [Windows.Forms.FlowLayoutPanel]::new()
$row.FlowDirection = 'RightToLeft'
$row.AutoSize = $true
$row.Width = 480
$p.Controls.Add($row)
$ok = [Windows.Forms.Button]::new()
$ok.Text = $w[2]
$ok.UseMnemonic = $false
$ok.AutoSize = $true
$ok.DialogResult = 'OK'
$row.Controls.Add($ok)
"#;

const PS_NOT_NOW: &str = r#"$no = [Windows.Forms.Button]::new()
$no.Text = 'Not now'
$no.AutoSize = $true
$no.DialogResult = 'Cancel'
$row.Controls.Add($no)
$f.CancelButton = $no
"#;

/// A typed line is sent with Return.
const PS_ENTER_SENDS: &str = "$f.AcceptButton = $ok\n";

/// A code to read out takes no Return: there is no accept button, and the one button is out of
/// the tab order while the form comes up, so it is not focused. Tab reaches it after that.
const PS_NO_DEFAULT: &str = r#"$ok.TabStop = $false
$f.Add_Shown({ $ok.TabStop = $true })
"#;

/// A yes or no takes Return as Not now: the accept button and the focused one, since a focused
/// button takes Return whatever the form's accept button is.
const PS_DEFAULT_NO: &str = r#"$f.AcceptButton = $no
$f.Add_Shown({ $no.Select() })
"#;

/// Return says yes, and the other button says the words' own no.
const PS_DEFAULT_YES: &str = r#"$no.Text = $w[3]
$no.UseMnemonic = $false
$f.AcceptButton = $ok
$f.Add_Shown({ $ok.Select() })
"#;

/// The value of a `Copy` in a field it can be selected in.
const PS_VALUE: &str = r#"$e = [Windows.Forms.TextBox]::new()
$e.ReadOnly = $true
$e.Text = $w[3]
$e.Width = 480
$e.Margin = [Windows.Forms.Padding]::new(0, 0, 0, 12)
$p.Controls.Add($e)
"#;

const PS_COPY: &str = r#"$c = [Windows.Forms.Button]::new()
$c.Text = 'Copy'
$c.AutoSize = $true
$c.DialogResult = 'OK'
$c.Add_Click({
    try {
        $d = [Windows.Forms.DataObject]::new()
        $d.SetText($w[3])
        foreach ($n in 'ExcludeClipboardContentFromMonitorProcessing', 'CanIncludeInClipboardHistory', 'CanUploadToCloudClipboard') {
            $d.SetData($n, [IO.MemoryStream]::new([byte[]]::new(4)))
        }
        [Windows.Forms.Clipboard]::SetDataObject($d, $true)
    } catch { $script:failed = $true }
})
$row.Controls.Add($c)
$f.AcceptButton = $c
$f.Add_Shown({ $c.Select() })
"#;

/// Not now, a close and the give-up all leave with `NO`; a script error leaves with 1.
const PS_SHOW: &str = r#"$t = [Windows.Forms.Timer]::new()
$t.Interval = [int]$giveUp * 1000
$t.Add_Tick({ $t.Stop(); $f.DialogResult = 'Cancel'; $f.Close() })
$t.Start()
$f.Add_Shown({ $f.Activate() })
if ($f.ShowDialog() -ne 'OK') { exit 3 }
if ($script:failed) { throw 'the value did not reach the clipboard' }
"#;

const PS_ANSWER: &str = r#"$out = [Console]::OpenStandardOutput()
$bytes = [Text.Encoding]::UTF8.GetBytes($e.Text)
$out.Write($bytes, 0, $bytes.Length)
$out.Flush()
"#;

/// The PowerShell window of `ask`, for Windows. The script goes in `-EncodedCommand`, so no
/// quoting of a command line can change it, and it reads the words on standard input.
pub fn powershell_window(ask: &Ask<'_>) -> Window {
    let (give_up, entry, not_now, default, answer) = match ask {
        Ask::Confirm { .. } => (GIVE_UP, "", PS_NOT_NOW, PS_DEFAULT_NO, ""),
        Ask::ConfirmYesDefault { .. } => (GIVE_UP, "", PS_NOT_NOW, PS_DEFAULT_YES, ""),
        Ask::Show { .. } => (SHOW_FOR, "", "", PS_NO_DEFAULT, ""),
        Ask::Copy { .. } => (SHOW_FOR, PS_VALUE, PS_COPY, "", ""),
        Ask::Type { .. } => (GIVE_UP, PS_ENTRY, PS_NOT_NOW, PS_ENTER_SENDS, PS_ANSWER),
    };
    let script = format!(
        "$giveUp = {give_up}\n{PS_HEAD}{entry}{PS_BUTTONS}{not_now}{default}{PS_SHOW}{answer}exit 0\n"
    );
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    Window {
        program: system_folder().join(r"WindowsPowerShell\v1.0\powershell.exe"),
        args: [
            "-NoProfile",
            "-NonInteractive",
            "-Sta",
            "-EncodedCommand",
            &base64(&utf16),
        ]
        .map(str::to_string)
        .to_vec(),
        stdin: words(ask),
    }
}

/// Windows' system folder, as Windows names it and not as the environment does.
fn system_folder() -> PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        // SAFETY: the call writes no more than the length passed, which is the buffer's.
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        // Zero is a failure, and a length past the buffer means nothing was written.
        if let Some(folder) = buf.get(..len as usize).filter(|folder| !folder.is_empty()) {
            return std::ffi::OsString::from_wide(folder).into();
        }
    }
    PathBuf::from(r"C:\Windows\System32")
}

/// Standard base64 with padding, as `-EncodedCommand` takes it.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// What the `zenity` window runs: the title and text are shown from standard input in a text
/// window, whose own title is a fixed word. The script's arguments are the path of `zenity` and
/// brain's own fixed words. For `Type` a second window takes the line, with a fixed prompt.
/// Not now, a close and the give-up leave with `NO`. `zenity` exits 1 both for a close and when it
/// cannot open a display, so the script sets the status of each way a window ends, over whatever
/// it inherits, and only a failure is left on 1. `zenity` has no text window without a default:
/// Return presses OK. So a yes or no, and a code to read out, have Not now as OK and the yes or
/// done as a button of its own, which exits 1 and prints its label. A question whose default is
/// the yes has it as OK, and its other button's word is a fifth argument.
const ZENITY: &str = r#"export ZENITY_OK=0 ZENITY_CANCEL=10 ZENITY_ESC=10 ZENITY_EXTRA=1 ZENITY_ERROR=255 ZENITY_TIMEOUT=5
zenity=$1
shift
answered() { case $1 in 0) ;; 5|10) exit 3 ;; *) exit 2 ;; esac; }
if [ "$3" = confirm ] || [ "$3" = show ]; then
    said=$("$zenity" --text-info --title=brain --width=520 --height=360 --timeout="$2" \
        --ok-label='Not now' --cancel-label=Close --extra-button="$1")
    status=$?
    [ "$said" = "$1" ] && exit 0
    answered $status
    exit 3
fi
"$zenity" --text-info --title=brain --width=520 --height=360 --timeout="$2" \
    --ok-label="$1" --cancel-label="${4:-Not now}" >/dev/null
answered $?
[ "$3" = type ] || exit 0
"$zenity" --entry --title=brain --text='Type it here:' --timeout="$2"
answered $?
"#;

/// The `zenity` window of `ask`, for a Linux desktop.
pub fn zenity_window(ask: &Ask<'_>) -> Window {
    let (title, text, label) = parts(ask);
    let give_up = match ask {
        Ask::Show { .. } | Ask::Copy { .. } => SHOW_FOR,
        _ => GIVE_UP,
    };
    let mut args = vec![
        "-c".to_string(),
        ZENITY.to_string(),
        "brain-window".to_string(),
        // With none installed this names one that is not there, and the window is an error.
        zenity()
            .unwrap_or_else(|| Path::new(ZENITY_FOLDERS[0]).join("zenity"))
            .to_string_lossy()
            .into_owned(),
        label.to_string(),
        give_up.to_string(),
        kind(ask).to_string(),
    ];
    if let Ask::ConfirmYesDefault { no, .. } = *ask {
        args.push(no.to_string());
    }
    // A text window's words can be selected and copied, so a `Copy` needs no button here.
    let value: &[&str] = match ask {
        Ask::Copy { value, .. } => &["\n", value, "\n"],
        _ => &[],
    };
    Window {
        program: PathBuf::from("/bin/sh"),
        args,
        // `concat` sizes the whole first, so the value is copied once.
        stdin: [&[title, "\n\n", text, "\n"], value]
            .concat()
            .concat()
            .into_bytes(),
    }
}

/// The `zenity` brain runs, by its full path. Whether there is a window to open and what opens it
/// are both asked here.
fn zenity() -> Option<PathBuf> {
    zenity_in(&ZENITY_FOLDERS.map(Path::new))
}

fn zenity_in(folders: &[&Path]) -> Option<PathBuf> {
    folders
        .iter()
        .map(|folder| folder.join("zenity"))
        .find(|program| program.is_file())
}

/// Whether a Linux desktop is here to open a `zenity` window on.
#[cfg(target_os = "linux")]
fn linux_desktop() -> bool {
    let set = |var| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    (set("DISPLAY") || set("WAYLAND_DISPLAY")) && zenity().is_some()
}

/// Whether this process runs on a desktop a person sees, not in a service or over SSH, whose
/// window stations are not visible.
#[cfg(windows)]
fn windows_desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
    };
    const WSF_VISIBLE: u32 = 1;
    // SAFETY: the station handle is the process's own and is not closed; the flags are written
    // into a struct of the size passed.
    unsafe {
        let station = GetProcessWindowStation();
        if station.is_null() {
            return false;
        }
        let mut flags: USEROBJECTFLAGS = std::mem::zeroed();
        let mut needed = 0;
        let read = GetUserObjectInformationW(
            station,
            UOI_FLAGS,
            (&raw mut flags).cast(),
            size_of::<USEROBJECTFLAGS>() as u32,
            &mut needed,
        );
        read != 0 && flags.dwFlags & WSF_VISIBLE != 0
    }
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
    fn a_code_to_read_out_is_closed_only_by_a_yes() {
        let ask = Ask::Show {
            title: "Your code",
            text: "orbit lamp\nriver stone",
            done: "Done",
        };
        for yes in ["y\n", "YES\n", " done \n"] {
            assert_eq!(said(&ask, yes).0.as_deref(), Some("Done"), "{yes:?}");
        }
        for other in ["\n", "no\n", "not now\n", "\u{1b}\n", ""] {
            assert_eq!(said(&ask, other).0, None, "{other:?}");
        }
        let shown = said(&ask, "\n").1;
        assert!(shown.contains("orbit lamp\nriver stone"), "{shown}");
    }

    #[test]
    fn a_line_is_read_into_a_buffer_sized_before_it() {
        for typed in ["4817\n".to_string(), "x".repeat(4000) + "\n"] {
            let line = read_typed(&mut typed.as_bytes()).unwrap().unwrap();
            assert_eq!((line.as_str(), line.capacity()), (typed.as_str(), 4096));
        }
        assert!(read_typed(&mut "".as_bytes()).unwrap().is_none());
    }

    /// A window that prints `printed`, asked for a line.
    #[cfg(unix)]
    fn printing(printed: &str) -> io::Result<Option<String>> {
        let ask = Ask::Type {
            title: "t",
            text: "x",
            ok: "Continue",
        };
        let window = Window {
            program: "/usr/bin/printf".into(),
            args: vec![printed.into()],
            stdin: Vec::new(),
        };
        open(&window, &ask, false).map(|a| a.map(|a| a.to_string()))
    }

    #[cfg(unix)]
    #[test]
    fn a_line_from_a_window_is_trimmed_as_one_from_a_terminal_is() {
        assert_eq!(printing("  4817 \\n").unwrap().as_deref(), Some("4817"));
        assert_eq!(printing("   \\n").unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_that_is_not_text_is_an_error() {
        let err = printing("ab\\377\\376\\n").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_window_is_killed_and_waited_for_when_its_words_cannot_be_written() {
        struct Refuses;
        impl Write for Refuses {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("the pipe broke some other way"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let child = Command::new("/bin/sleep")
            .arg("20")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let id = rustix::process::Pid::from_raw(child.id().try_into().unwrap()).unwrap();
        let started = std::time::Instant::now();
        assert!(finish(child, Refuses, b"words").is_err());
        assert!(
            started.elapsed().as_secs() < 10,
            "the window was waited out"
        );
        // Signal nothing, only ask: a process that was waited for has no id left.
        assert_eq!(
            rustix::process::test_kill_process(id),
            Err(rustix::io::Errno::SRCH)
        );
    }

    /// A window's script runs as written: the environment gives its shell no option or function
    /// and PowerShell no folder of modules. The test runs itself again with each set.
    #[cfg(unix)]
    #[test]
    fn a_window_takes_no_options_functions_or_modules_from_the_environment() {
        const CHILD: &str = "BRAIN_TEST_SHELL_ENV";
        if std::env::var_os(CHILD).is_some() {
            let ask = Ask::Confirm {
                title: "t",
                text: "x",
                yes: "Join",
            };
            let window = Window {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "[ -z \"${PSModulePath+x}\" ] || exit 1; [ a = b ] && exit 0; exit 3".into(),
                ],
                stdin: Vec::new(),
            };
            assert!(open(&window, &ask, false).unwrap().is_none());
            return;
        }
        for (name, value) in [
            ("SHELLOPTS", "noexec"),
            ("BASH_FUNC_[%%", "() { true; }"),
            ("PSModulePath", "/nonexistent/modules"),
        ] {
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "dialog::tests::a_window_takes_no_options_functions_or_modules_from_the_environment",
                    "--exact",
                ])
                .env(CHILD, "1")
                .env(name, value)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{name}: {said}");
            assert!(said.contains("1 passed"), "the child ran no test: {said}");
        }
    }

    #[test]
    fn zenity_is_the_first_in_the_folders_given() {
        let (none, first, second) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        for dir in [&first, &second] {
            let name = Path::new("zenity");
            crate::fs::create_new(dir.path(), name, b"", crate::fs::Privacy::Normal).unwrap();
        }
        let folders = [none.path(), first.path(), second.path()];
        assert_eq!(zenity_in(&folders), Some(first.path().join("zenity")));
        assert_eq!(zenity_in(&folders[..1]), None);
    }

    /// A name a caller failed to clean cannot move the cursor, recolour the terminal or reorder
    /// the line, and a title stays one line.
    #[test]
    fn the_terminal_is_not_driven_by_the_words() {
        let ask = Ask::Confirm {
            title: "Dana\n\u{1b}[2Jowner",
            text: "Fox\u{1b}[31m \u{202e}evil\u{7}\tdone",
            yes: "Join",
        };
        let (_, shown) = said(&ask, "\n");
        for c in ['\u{1b}', '\u{202e}', '\u{7}'] {
            assert!(!shown.contains(c), "{shown:?}");
        }
        assert!(shown.contains("Dana [2Jowner\n"), "{shown:?}");
        assert!(shown.contains("evil\tdone"), "{shown:?}");
    }

    #[test]
    fn base64_is_the_standard_alphabet_with_padding() {
        for (plain, coded) in [
            ("", ""),
            ("M", "TQ=="),
            ("Ma", "TWE="),
            ("Man", "TWFu"),
            ("\u{fb}\u{ff}\u{fe}", "w7vDv8O+"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain:?}");
        }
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

    /// A window left unanswered gives up after `GIVE_UP` seconds, which the two fixed scripts
    /// spell out themselves; osascript then says -128, as for a close, and that is a no, never a
    /// yes or an error.
    #[cfg(unix)]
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
            let gives_up = format!("giving up after {GIVE_UP}\n");
            assert!(args[1].contains(&gives_up), "{}", args[1]);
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

    /// A debug build with `BRAIN_TEST_DIALOG` empty has no screen, so `typed` asks at a terminal,
    /// and with none it is an error. The test runs itself again as a child with no terminal.
    #[cfg(debug_assertions)]
    #[test]
    fn with_no_screen_typed_opens_no_window_and_is_refused_without_a_terminal() {
        const CHILD: &str = "BRAIN_TEST_NO_SCREEN";
        if std::env::var_os(CHILD).is_some() {
            // Asked first, so a screen found by mistake fails here and opens no window.
            assert!(screen().is_none());
            let ask = Ask::Type {
                title: "t",
                text: "x",
                ok: "Continue",
            };
            assert_eq!(typed(&ask).unwrap_err().kind(), io::ErrorKind::Unsupported);
            return;
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "dialog::tests::with_no_screen_typed_opens_no_window_and_is_refused_without_a_terminal",
                "--exact",
            ])
            .env(CHILD, "1")
            .env("BRAIN_TEST_DIALOG", "")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("1 passed"), "the child ran no test: {said}");
    }

    #[test]
    fn a_value_to_copy_is_shown_at_a_terminal_and_enter_closes_it() {
        let ask = Ask::Copy {
            title: "Your invite",
            text: "Send this",
            value: "brain1-abc-def",
            done: "Done",
        };
        let (answer, shown) = said(&ask, "\n");
        assert_eq!(answer.as_deref(), Some("Done"));
        assert!(shown.contains("Send this\n\nbrain1-abc-def\n\n"), "{shown}");
        assert_eq!(said(&ask, "").0, None, "an end of input is no answer");
    }

    #[test]
    fn a_yes_default_question_takes_return_as_yes_and_an_end_of_input_as_no() {
        let ask = Ask::ConfirmYesDefault {
            title: "Counts",
            text: "Keep them on?",
            yes: "Keep on",
            no: "Keep off",
        };
        for yes in ["\n", "y\n", "keep on\n"] {
            assert_eq!(said(&ask, yes).0.as_deref(), Some("Keep on"), "{yes:?}");
        }
        for no in ["no\n", "n\n", "keep off\n", "what\n", ""] {
            assert_eq!(said(&ask, no).0, None, "{no:?}");
        }
    }

    /// How a window's process ends is its answer: 0 is yes, 3 is none, and any other status is
    /// an error, so a script that failed is never read as a yes or a no. A stand-in's 1 is a no.
    #[cfg(unix)]
    #[test]
    fn a_window_that_failed_is_an_error_never_a_yes_or_a_no() {
        let ask = Ask::Confirm {
            title: "t",
            text: "x",
            yes: "Join",
        };
        let ended = |script: &str, stub| {
            let window = Window {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                stdin: b"words".to_vec(),
            };
            open(&window, &ask, stub).map(|a| a.map(|a| a.to_string()))
        };
        assert_eq!(ended("exit 0", false).unwrap().as_deref(), Some("Join"));
        assert_eq!(ended("exit 3", false).unwrap(), None);
        assert_eq!(ended("exit 1", true).unwrap(), None);
        for failed in ["exit 1", "exit 2", "exit 127"] {
            assert!(ended(failed, false).is_err(), "{failed}");
        }
        assert!(ended("exit 2", true).is_err());
        // A window that ends without reading its words is answered by how it ended.
        let deaf = Window {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 3".into()],
            stdin: vec![b'x'; 1 << 20],
        };
        assert!(open(&deaf, &ask, false).unwrap().is_none());
        let missing = Window {
            program: "/nonexistent/window".into(),
            args: Vec::new(),
            stdin: Vec::new(),
        };
        assert!(open(&missing, &ask, false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn an_empty_line_from_a_window_is_no_answer() {
        let ask = Ask::Type {
            title: "t",
            text: "x",
            ok: "Continue",
        };
        let typed = |printed: &str| {
            let window = Window {
                program: "/usr/bin/printf".into(),
                args: vec![printed.into()],
                stdin: Vec::new(),
            };
            open(&window, &ask, false).unwrap().map(|a| a.to_string())
        };
        assert_eq!(typed("4817 2290\\r\\n").as_deref(), Some("4817 2290"));
        assert_eq!(typed("\\n"), None);
    }
}
