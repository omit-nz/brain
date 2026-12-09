//! The one place a system window opens. A window answers by exit status; only a list of things to
//! tick prints what was ticked, as numbers brain wrote itself.

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

const OSASCRIPT: &str = "/usr/bin/osascript";

/// Separates the words of a window in the file `osascript` reads them from.
const SEPARATOR: char = '\u{1f}';

/// What runs first: the window's words are read from the file named by the one argument, so none
/// of them is an argument another account's `ps` shows. The file is read as an alias because a
/// bare `POSIX file` fails in a script that loads AppKit.
const WORDS_FROM_FILE: &str = "on run args
    set AppleScript's text item delimiters to (ASCII character 31)
    set argv to text items of (read ((POSIX file (item 1 of args)) as alias) as «class utf8»)
    set AppleScript's text item delimiters to \"\"
    return my main(argv)
end run
on main(argv)";

/// Fixed: the title, text and button label arrive as `argv`, never in the script.
const CONFIRM: &str = "on run argv
    display dialog (item 2 of argv) with title (item 1 of argv) \
buttons {\"Not now\", (item 3 of argv)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
    if gave up of the result then error number -128
end run";

/// The things to tick arrive after the button's label, and what was ticked is printed, one to a
/// line.
const PICK: &str = "on run argv
    set chosen to choose from list (items 4 thru -1 of argv) with title (item 1 of argv) \
with prompt (item 2 of argv) OK button name (item 3 of argv) cancel button name \"Not now\" \
with multiple selections allowed and empty selection allowed
    if chosen is false then error number -128
    set AppleScript's text item delimiters to linefeed
    return chosen as text
end run";

/// The text to copy arrives last, and is copied only by the second button.
const OFFER: &str = "on run argv
    set shown to display dialog (item 2 of argv) default answer (item 4 of argv) \
with title (item 1 of argv) buttons {\"Close\", (item 3 of argv)} default button \"Close\" \
giving up after 900
    if button returned of shown is (item 3 of argv) then set the clipboard to text returned of shown
end run";

/// A window with the picture, read from its file again twice a second, until it is closed or five
/// minutes pass.
const IMAGE: &str = "use framework \"AppKit\"
use scripting additions

on run argv
    set shared to current application's NSApplication's sharedApplication()
    shared's setActivationPolicy:1
    set win to current application's NSWindow's alloc()'s initWithContentRect:(current application's NSMakeRect(0, 0, 420, 500)) styleMask:3 backing:2 defer:false
    win's setReleasedWhenClosed:false
    win's setTitle:(item 1 of argv)
    set caption to current application's NSTextField's wrappingLabelWithString:(item 2 of argv)
    caption's setFrame:(current application's NSMakeRect(20, 420, 380, 60))
    set pane to current application's NSImageView's alloc()'s initWithFrame:(current application's NSMakeRect(20, 20, 380, 380))
    pane's setImageScaling:3
    win's contentView()'s addSubview:caption
    win's contentView()'s addSubview:pane
    win's |center|()
    win's makeKeyAndOrderFront:(missing value)
    shared's activateIgnoringOtherApps:true
    set giveUp to current application's NSDate's dateWithTimeIntervalSinceNow:300
    repeat while ((win's isVisible()) as boolean) and ((giveUp's timeIntervalSinceNow()) as real) > 0
        set codeImage to current application's NSImage's alloc()'s initWithContentsOfFile:(item 3 of argv)
        if codeImage is not missing value then pane's setImage:codeImage
        set soon to current application's NSDate's dateWithTimeIntervalSinceNow:0.5
        repeat
            set waiting to shared's nextEventMatchingMask:(current application's NSEventMaskAny) untilDate:soon inMode:(current application's NSDefaultRunLoopMode) dequeue:true
            if waiting is missing value then exit repeat
            shared's sendEvent:waiting
        end repeat
    end repeat
    error number -128
end run";

/// What a window asks.
pub enum Ask<'a> {
    Confirm {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
    },
    /// A list to tick any number of.
    Pick {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
        items: &'a [String],
    },
    /// Text the person may copy: `yes` puts it on their clipboard. Nothing is sent anywhere.
    Offer {
        title: &'a str,
        text: &'a str,
        yes: &'a str,
        copy: &'a str,
    },
    /// The picture in the file at `image`, drawn again as the file changes, until it is closed.
    Image {
        title: &'a str,
        text: &'a str,
        image: &'a Path,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// Not now, a close, or the 300 second give-up.
    No,
}

/// A window that is open. Dropping it closes it.
pub trait Window: Send {
    /// `None` while there is no answer. Then which things were ticked, none unless it asked for
    /// that, or `None` for a no, a close or a give-up.
    fn answer(&mut self) -> Option<io::Result<Option<Vec<usize>>>>;
}

/// What opens windows.
pub trait Windows: Send + Sync {
    fn open(&self, ask: &Ask<'_>) -> io::Result<Box<dyn Window>>;
}

/// This computer's windows.
pub struct SystemWindows;

impl Windows for SystemWindows {
    fn open(&self, ask: &Ask<'_>) -> io::Result<Box<dyn Window>> {
        let (program, args, stub, words) = command(ask)?;
        spawn_keeping(&program, &args, stub, ask, words)
    }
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

/// The program that opens `ask`, what it is given, and whether it is a test's stub: the program in
/// a window's place is given the window's words only.
fn command(
    ask: &Ask<'_>,
) -> io::Result<(PathBuf, Vec<String>, bool, Option<tempfile::NamedTempFile>)> {
    let mut args = osascript_args(ask);
    if let Some(stub) = stand_in() {
        return Ok((stub, args.split_off(2), true, None));
    }
    if !supported() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "windows are macOS only at first",
        ));
    }
    let (args, words) = words_to_file(args)?;
    Ok((PathBuf::from(OSASCRIPT), args, false, Some(words)))
}

/// `args` as `osascript_args` made them, with the words moved into a private file: what is
/// returned is what `osascript` is run with, and the file, which goes when it is dropped.
pub fn words_to_file(mut args: Vec<String>) -> io::Result<(Vec<String>, tempfile::NamedTempFile)> {
    let mut words = tempfile::NamedTempFile::new()?;
    let joined: Vec<String> = args
        .split_off(2)
        .iter()
        .map(|word| word.replace(SEPARATOR, " "))
        .collect();
    words.write_all(joined.join(&SEPARATOR.to_string()).as_bytes())?;
    words.flush()?;
    Ok((osascript_file_args(&args[1], words.path()), words))
}

/// What `osascript` is given when the words are in a file: the script and the file's path, and no
/// word of the window.
pub fn osascript_file_args(script: &str, words: &Path) -> Vec<String> {
    vec![
        "-e".to_string(),
        reading_words_from_file(script),
        words.to_string_lossy().into_owned(),
    ]
}

/// `script`, whose `on run argv` becomes `on main(argv)`, behind the handler that reads `argv`
/// from the file.
pub fn reading_words_from_file(script: &str) -> String {
    let (head, body) = script
        .split_once("on run argv")
        .expect("a window script runs with argv");
    let body = body
        .strip_suffix("end run")
        .expect("a window script ends its run");
    format!("{head}{WORDS_FROM_FILE}{body}end main")
}

/// Opens the window and waits for the answer.
pub fn ask(ask: &Ask<'_>) -> io::Result<Answer> {
    let (program, args, stub, _words) = command(ask)?;
    run(&program, &args, stub)
}

/// Runs a program that answers by exit status and waits for it, as `answered` reads it.
pub fn run(program: &Path, args: &[String], stub: bool) -> io::Result<Answer> {
    let out = Command::new(program).args(args).output()?;
    answered(
        program,
        out.status,
        &String::from_utf8_lossy(&out.stderr),
        stub,
    )
}

/// What `osascript` is given for `ask`.
pub fn osascript_args(ask: &Ask<'_>) -> Vec<String> {
    let owned = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let (script, words) =
        match ask {
            Ask::Confirm { title, text, yes } => (CONFIRM, owned(&[title, text, yes])),
            Ask::Pick {
                title,
                text,
                yes,
                items,
            } => {
                let mut words = owned(&[title, text, yes]);
                // A thing spelled over two lines would come back as two.
                words.extend(items.iter().enumerate().map(|(i, item)| {
                    format!("{}. {}", i + 1, item.replace(char::is_control, " "))
                }));
                (PICK, words)
            }
            Ask::Offer {
                title,
                text,
                yes,
                copy,
            } => (OFFER, owned(&[title, text, yes, copy])),
            Ask::Image { title, text, image } => {
                (IMAGE, owned(&[title, text, &image.to_string_lossy()]))
            }
        };
    let mut args = vec!["-e".to_string(), script.to_string()];
    args.extend(words);
    args
}

/// A window whose program is running.
struct Running {
    program: PathBuf,
    child: Child,
    stub: bool,
    /// How many things there were to tick.
    items: Option<usize>,
    /// What the program printed, in files so that none of it can keep the program waiting.
    out: File,
    said: File,
    /// The file the words are read from, removed when the window is.
    _words: Option<tempfile::NamedTempFile>,
}

impl Window for Running {
    fn answer(&mut self) -> Option<io::Result<Option<Vec<usize>>>> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(self.read(status)),
            Err(e) => Some(Err(e)),
        }
    }
}

impl Running {
    fn read(&mut self, status: ExitStatus) -> io::Result<Option<Vec<usize>>> {
        let said = text_of(&mut self.said)?;
        if answered(&self.program, status, &said, self.stub)? == Answer::No {
            return Ok(None);
        }
        let Some(items) = self.items else {
            return Ok(Some(Vec::new()));
        };
        let unread = |line: &str| {
            io::Error::other(format!("the window's answer could not be read: {line:?}"))
        };
        text_of(&mut self.out)?
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                line.split_once(". ")
                    .and_then(|(number, _)| number.parse::<usize>().ok())
                    .filter(|number| (1..=items).contains(number))
                    .map(|number| number - 1)
                    .ok_or_else(|| unread(line))
            })
            .collect::<io::Result<_>>()
            .map(Some)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text_of(file: &mut File) -> io::Result<String> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Starts the program of the window `ask` and returns without waiting for it.
pub fn spawn(
    program: &Path,
    args: &[String],
    stub: bool,
    ask: &Ask<'_>,
) -> io::Result<Box<dyn Window>> {
    spawn_keeping(program, args, stub, ask, None)
}

/// Starts a window and keeps the file its words are read from until the window is gone.
fn spawn_keeping(
    program: &Path,
    args: &[String],
    stub: bool,
    ask: &Ask<'_>,
    words: Option<tempfile::NamedTempFile>,
) -> io::Result<Box<dyn Window>> {
    let (out, said) = (tempfile::tempfile()?, tempfile::tempfile()?);
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(said.try_clone()?)
        .spawn()?;
    let items = match ask {
        Ask::Pick { items, .. } => Some(items.len()),
        _ => None,
    };
    Ok(Box::new(Running {
        program: program.to_path_buf(),
        child,
        stub,
        items,
        out,
        said,
        _words: words,
    }))
}

/// What a window's exit means: 0 is the yes button; 1 is a no when it is a stub or says a person
/// cancelled; anything else is an error.
fn answered(program: &Path, status: ExitStatus, said: &str, stub: bool) -> io::Result<Answer> {
    match status.code() {
        Some(0) => Ok(Answer::Yes),
        Some(1) if stub || said.contains("(-128)") => Ok(Answer::No),
        _ => Err(io::Error::other(format!(
            "{} failed ({status}): {}",
            program.display(),
            said.trim()
        ))),
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn outside_macos_a_window_is_unsupported() {
        let ask = Ask::Confirm {
            title: "t",
            text: "x",
            yes: "y",
        };
        let err = command(&ask).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    }
}
