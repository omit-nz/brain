//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use zeroize::Zeroizing;

use crate::process::apart;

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
    /// A value the person carries to another computer, such as an invite: shown where it can be
    /// selected, with a button that copies it where the system has one. Never for a secret that
    /// must not leave the screen, such as the recovery kit, which is `Show`.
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
/// argument, so `Show`, `Copy` and `Type` go to `osascript_window`, which reads them on standard input.
fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "a window of words reads them on standard input, never from a file or an argument",
    )
}

/// Opens the window and waits for the answer. A debug build with `BRAIN_TEST_DIALOG=<program>`
/// runs that program with the title, text and label instead. It asks a yes or no only: `Show`,
/// `Copy` and `Type` are refused (`Unsupported`). Task 9b adds the entry point that runs a `Window`, and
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

/// Seconds a question stays open, as the yes or no above; words to copy down stay longer.
const GIVE_UP: u32 = 300;
const SHOW_FOR: u32 = 900;

/// Opens a window that asks `ask` and returns its answer: for `Type` the line typed, for `Confirm`,
/// `Show` and `Copy` the button's label when it was pressed, and `None` for a no, a close or a give-up.
/// The window is `osascript` on macOS, PowerShell on a Windows desktop and `zenity` on a Linux
/// desktop. Where no window can open (no screen) it asks at a terminal, and refuses without one. A debug
/// build with `BRAIN_TEST_DIALOG=<program>` runs that program with the question's kind as its one
/// argument and the words on standard input; it answers on standard output, and exit 1 is a no.
pub fn typed(ask: &Ask<'_>) -> io::Result<Option<Zeroizing<String>>> {
    if let Some(program) = stand_in() {
        let window = Window {
            program,
            args: vec![kind(ask).to_string()],
            stdin: words(ask),
        };
        return open(window, None, ask, true);
    }
    match screen().then(|| built(ask)).flatten() {
        Some((window, after)) => open(window, after, ask, false),
        None => terminal_prompt(ask),
    }
}

/// This system's window of `ask` and what follows it, or `None` where the system has no window.
pub fn built(ask: &Ask<'_>) -> Option<(Window, Option<Window>)> {
    #[cfg(target_os = "macos")]
    return Some((osascript_window(ask), osascript_clear(ask)));
    #[cfg(windows)]
    return Some((powershell_window(ask), powershell_clear(ask)));
    // A `zenity` window has no Copy button, so brain puts nothing on the clipboard there.
    #[cfg(target_os = "linux")]
    return Some((zenity_window(ask), None));
    #[allow(unreachable_code)]
    None
}

/// Whether a screen is here to open a window on.
fn screen() -> bool {
    #[cfg(windows)]
    return windows_desktop();
    #[cfg(target_os = "linux")]
    return linux_desktop();
    #[allow(unreachable_code)]
    supported()
}

/// The question's kind, the one argument a stand-in is given.
fn kind(ask: &Ask<'_>) -> &'static str {
    match ask {
        Ask::Confirm { .. } => "confirm",
        Ask::Show { .. } => "show",
        Ask::Copy { .. } => "copy",
        Ask::Type { .. } => "type",
    }
}

/// The title, text and button label, then the value of a `Copy`, apart by the unit separator,
/// which is taken out of each.
fn words(ask: &Ask<'_>) -> Vec<u8> {
    let (title, text, label) = parts(ask);
    let value = match *ask {
        Ask::Copy { value, .. } => Some(value),
        _ => None,
    };
    let words = [title, text, label].into_iter().chain(value);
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
        Ask::Confirm { title, text, yes } => (title, text, yes),
        Ask::Show { title, text, done }
        | Ask::Copy {
            title, text, done, ..
        } => (title, text, done),
        Ask::Type { title, text, ok } => (title, text, ok),
    }
}

/// Starts `window`, set up by `set`, and hands it its words.
fn start(window: Window, set: fn(&mut Command)) -> io::Result<Child> {
    let mut command = Command::new(&window.program);
    command.args(&window.args).stdin(Stdio::piped());
    set(&mut command);
    let mut child = command.spawn()?;
    let sent = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(&window.stdin));
    match sent {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
        _ => Ok(child),
    }
}

/// Runs a built window: the words go in on standard input, then it is closed. Exit 0 is the
/// answer, `NO` (or 1 from a stand-in) is none, and anything else is an error. `after` starts
/// once the answer is a yes, set apart and not waited for: it outlives a `brain` that has ended.
pub fn open(
    window: Window,
    after: Option<Window>,
    ask: &Ask<'_>,
    stub: bool,
) -> io::Result<Option<Zeroizing<String>>> {
    let program = window.program.clone();
    let piped = |c: &mut Command| {
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
    };
    let out = start(window, piped)?.wait_with_output()?;
    let said = Zeroizing::new(out.stdout);
    match out.status.code() {
        Some(0) => {
            // The person has answered: what follows failing to start does not undo that.
            match after.map(|after| start(after, apart)) {
                Some(Ok(mut child)) => {
                    std::thread::spawn(move || child.wait());
                }
                Some(Err(e)) => eprintln!("the clipboard will not be cleared: {e}"),
                None => {}
            }
            Ok(answer(ask, &said))
        }
        Some(NO) => Ok(None),
        Some(1) if stub => Ok(None),
        _ => Err(io::Error::other(format!(
            "{} failed ({}): {}",
            program.display(),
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
    let text = Zeroizing::new(match ask {
        Ask::Copy { value, .. } => format!("{text}\n\n{value}"),
        _ => text.to_string(),
    });
    let prompt = match ask {
        Ask::Confirm { .. } => format!("{label}? Type yes, or press Enter for not now: "),
        Ask::Show { .. } => format!("Press Enter when you have copied it down ({label}): "),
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
        Ask::Show { .. } | Ask::Copy { .. } => Some(Zeroizing::new(label.to_string())),
        Ask::Type { .. } => (!said.is_empty()).then(|| Zeroizing::new(said.to_string())),
    })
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

/// The words may hold a code or an invite, so they are wiped however a window ends.
impl Drop for Window {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.stdin);
    }
}

/// JavaScript for Automation that reads the title, text and label, and a `Copy`'s value, on standard input. What follows
/// it differs by the question's kind only.
const JXA_READ: &str = "ObjC.import('Foundation');
ObjC.import('stdlib');
function run() {
    var data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
    var w = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js.split('\\u001f');
";

/// What a window adds to `JXA_READ`, up to its dialog.
const JXA_APP: &str = "    var app = Application.currentApplication();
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
        Ask::Show { .. } => format!(
            "r = app.displayDialog(w[1], {{withTitle: w[0], buttons: [w[2]], \
defaultButton: w[2], givingUpAfter: {SHOW_FOR}}});{JXA_END}    return '';"
        ),
        Ask::Copy { .. } => format!(
            "r = app.displayDialog(w[1] + '\\n\\n{clears}', {{withTitle: w[0], defaultAnswer: w[3], \
buttons: [w[2], 'Copy'], defaultButton: 'Copy', givingUpAfter: {SHOW_FOR}}});{JXA_END}    \
if (r.buttonReturned === 'Copy') {{{JXA_COPY}    }}
    return '';",
            clears = clears()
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
            format!("{JXA_READ}{JXA_APP}        {dialog}\n}}"),
        ],
        stdin: words(ask),
    }
}

/// Seconds a copied value stays on the clipboard.
const CLEAR_AFTER: u32 = 90;

/// What a window with a Copy button says of what it copies.
fn clears() -> String {
    format!(
        "What Copy puts on the clipboard is cleared after {CLEAR_AFTER} seconds, so paste it soon."
    )
}

/// The macOS process that empties the clipboard after `CLEAR_AFTER` seconds, if nothing was
/// copied in that time and it holds the value of a `Copy`. Nothing follows any other window.
pub fn osascript_clear(ask: &Ask<'_>) -> Option<Window> {
    matches!(ask, Ask::Copy { .. }).then(|| Window {
        program: PathBuf::from(OSASCRIPT),
        args: [
            "-l",
            "JavaScript",
            "-e",
            &format!(
                "{JXA_READ}    ObjC.import('AppKit');
    const board = $.NSPasteboard.generalPasteboard;
    const copies = board.changeCount;
    delay({CLEAR_AFTER});
    const held = board.stringForType($.NSPasteboardTypeString);
    if (board.changeCount === copies && !held.isNil() && held.js === w[3]) board.clearContents;
}}"
            ),
        ]
        .map(str::to_string)
        .to_vec(),
        stdin: words(ask),
    })
}

/// PowerShell that reads the words of a window on standard input.
const PS_READ: &str = r#"$ErrorActionPreference = 'Stop'
$in = [Console]::OpenStandardInput()
$buf = New-Object IO.MemoryStream
$in.CopyTo($buf)
$w = [Text.Encoding]::UTF8.GetString($buf.ToArray()).Split([char]0x1f)
Add-Type -AssemblyName System.Windows.Forms
"#;

/// PowerShell that puts the title and text read into a form. What is added for each kind is fixed
/// too, so the script holds no word of the window.
const PS_HEAD: &str = r#"Add-Type -AssemblyName System.Drawing
[Windows.Forms.Application]::EnableVisualStyles()
$f = New-Object Windows.Forms.Form
$f.Text = $w[0]
$f.StartPosition = 'CenterScreen'
$f.TopMost = $true
$f.FormBorderStyle = 'FixedDialog'
$f.MaximizeBox = $false
$f.MinimizeBox = $false
$f.AutoSize = $true
$f.AutoSizeMode = 'GrowAndShrink'
$f.Padding = New-Object Windows.Forms.Padding 12
$p = New-Object Windows.Forms.FlowLayoutPanel
$p.FlowDirection = 'TopDown'
$p.WrapContents = $false
$p.AutoSize = $true
$f.Controls.Add($p)
$l = New-Object Windows.Forms.Label
$l.Text = $w[1]
$l.UseMnemonic = $false
$l.AutoSize = $true
$l.MaximumSize = New-Object Drawing.Size 480, 0
$l.Margin = New-Object Windows.Forms.Padding 0, 0, 0, 12
$p.Controls.Add($l)
"#;

const PS_ENTRY: &str = r#"$e = New-Object Windows.Forms.TextBox
$e.Width = 480
$e.Margin = New-Object Windows.Forms.Padding 0, 0, 0, 12
$p.Controls.Add($e)
"#;

const PS_BUTTONS: &str = r#"$row = New-Object Windows.Forms.FlowLayoutPanel
$row.FlowDirection = 'RightToLeft'
$row.AutoSize = $true
$row.Width = 480
$p.Controls.Add($row)
$ok = New-Object Windows.Forms.Button
$ok.Text = $w[2]
$ok.UseMnemonic = $false
$ok.AutoSize = $true
$ok.DialogResult = 'OK'
$row.Controls.Add($ok)
$f.AcceptButton = $ok
"#;

const PS_NOT_NOW: &str = r#"$no = New-Object Windows.Forms.Button
$no.Text = 'Not now'
$no.AutoSize = $true
$no.DialogResult = 'Cancel'
$row.Controls.Add($no)
$f.CancelButton = $no
"#;

/// A yes or no takes Return as Not now: the accept button and the focused one, since a focused
/// button takes Return whatever the form's accept button is.
const PS_DEFAULT_NO: &str = r#"$f.AcceptButton = $no
$f.Add_Shown({ $no.Select() })
"#;

/// The value of a `Copy` in a field it can be selected in.
const PS_VALUE: &str = r#"$e = New-Object Windows.Forms.TextBox
$e.ReadOnly = $true
$e.Text = $w[3]
$e.Width = 480
$e.Margin = New-Object Windows.Forms.Padding 0, 0, 0, 12
$p.Controls.Add($e)
"#;

const PS_COPY: &str = r#"$c = New-Object Windows.Forms.Button
$c.Text = 'Copy'
$c.AutoSize = $true
$c.DialogResult = 'OK'
$c.Add_Click({
    try {
        $d = New-Object Windows.Forms.DataObject
        $d.SetText($w[3])
        foreach ($n in 'ExcludeClipboardContentFromMonitorProcessing', 'CanIncludeInClipboardHistory', 'CanUploadToCloudClipboard') {
            $d.SetData($n, (New-Object IO.MemoryStream (,(New-Object byte[] 4))))
        }
        [Windows.Forms.Clipboard]::SetDataObject($d, $true)
    } catch { $script:failed = $true }
})
$row.Controls.Add($c)
$f.AcceptButton = $c
$f.Add_Shown({ $c.Select() })
"#;

/// Not now, a close and the give-up all leave with `NO`; a script error leaves with 1.
const PS_SHOW: &str = r#"$t = New-Object Windows.Forms.Timer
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
        Ask::Show { .. } => (SHOW_FOR, "", "", "", ""),
        Ask::Copy { .. } => (SHOW_FOR, PS_VALUE, PS_COPY, "", ""),
        Ask::Type { .. } => (GIVE_UP, PS_ENTRY, PS_NOT_NOW, "", PS_ANSWER),
    };
    let note = match ask {
        Ask::Copy { .. } => format!(
            "$l.Text += [Environment]::NewLine + [Environment]::NewLine + '{}'\n",
            clears()
        ),
        _ => String::new(),
    };
    let script = format!(
        "$giveUp = {give_up}\n{PS_READ}{PS_HEAD}{note}{entry}{PS_BUTTONS}{not_now}{default}{PS_SHOW}{answer}exit 0\n"
    );
    powershell(&script, ask)
}

/// Windows PowerShell running `script`, with the words of `ask` on standard input.
fn powershell(script: &str, ask: &Ask<'_>) -> Window {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Window {
        program: Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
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

/// The Windows process of `osascript_clear`. Another program may hold the clipboard, so it tries
/// more than once. The count of copies reads 0 where it cannot be had (a locked screen, a policy
/// that blocks compiling its declaration), and then the same words are enough.
pub fn powershell_clear(ask: &Ask<'_>) -> Option<Window> {
    matches!(ask, Ask::Copy { .. }).then(|| {
        let script = format!(
            r#"{PS_READ}try {{
    Add-Type -Namespace brain -Name Clipboard -MemberDefinition '[DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();'
    $count = {{ [brain.Clipboard]::GetClipboardSequenceNumber() }}
}} catch {{ $count = {{ 0 }} }}
$copies = & $count
Start-Sleep -Seconds {CLEAR_AFTER}
foreach ($try in 1..5) {{
    try {{
        $now = & $count
        if (($now -eq $copies -or $now -eq 0) -and [Windows.Forms.Clipboard]::GetText() -ceq $w[3]) {{ [Windows.Forms.Clipboard]::Clear() }}
        break
    }} catch {{ Start-Sleep -Seconds 1 }}
}}
"#
        );
        powershell(&script, ask)
    })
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
/// window, whose own title is a fixed word, and the button labels, brain's own fixed words, are
/// the script's arguments. For `Type` a second window takes the line, with a fixed prompt.
/// Not now, a close and the give-up (`zenity` exits 1 or 5) leave with `NO`. Return presses OK in a
/// text window, so a yes or no has Not now as OK and the yes as a button of its own, which exits 1
/// and prints its label.
const ZENITY: &str = r#"answered() { case $1 in 0) ;; 1|5) exit 3 ;; *) exit 2 ;; esac; }
if [ "$4" = confirm ]; then
    said=$(zenity --text-info --title=brain --width=520 --height=360 --timeout="$2" \
        --ok-label='Not now' --cancel-label=Close --extra-button="$1")
    status=$?
    [ "$said" = "$1" ] && exit 0
    answered $status
    exit 3
fi
zenity --text-info --title=brain --width=520 --height=360 --timeout="$2" \
    --ok-label="$1" --cancel-label='Not now' ${3:+"$3"} >/dev/null
answered $?
[ "$4" = type ] || exit 0
zenity --entry --title=brain --text='Type it here:' --timeout="$2"
answered $?
"#;

/// The `zenity` window of `ask`, for a Linux desktop.
pub fn zenity_window(ask: &Ask<'_>) -> Window {
    let (title, text, label) = parts(ask);
    let (give_up, check) = match ask {
        Ask::Show { .. } => (SHOW_FOR, "--checkbox=I have copied them down"),
        Ask::Copy { .. } => (SHOW_FOR, ""),
        _ => (GIVE_UP, ""),
    };
    let args = vec![
        "-c".to_string(),
        ZENITY.to_string(),
        "brain-window".to_string(),
        label.to_string(),
        give_up.to_string(),
        check.to_string(),
        kind(ask).to_string(),
    ];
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

/// Whether a Linux desktop is here to open a `zenity` window on.
#[cfg(target_os = "linux")]
fn linux_desktop() -> bool {
    let set = |var| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    (set("DISPLAY") || set("WAYLAND_DISPLAY"))
        && std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| dir.join("zenity").is_file())
        })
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
}
