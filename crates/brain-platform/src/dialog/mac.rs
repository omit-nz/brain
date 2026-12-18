//! The macOS window: `osascript`, which reads the words on standard input.

use std::path::PathBuf;

use super::{Ask, Window, joined};

const OSASCRIPT: &str = "/usr/bin/osascript";

/// What runs first in every script: the words are read from standard input, so none of them is an
/// argument another account's `ps` shows, or in a file.
const WORDS: &str = "use framework \"Foundation\"
use scripting additions
set handle to current application's NSFileHandle's fileHandleWithStandardInput()
set bytes to handle's readDataToEndOfFile()
set said to (current application's NSString's alloc()'s initWithData:bytes \
encoding:(current application's NSUTF8StringEncoding)) as text
set AppleScript's text item delimiters to (ASCII character 31)
set parts to text items of said
set AppleScript's text item delimiters to \"\"
";

/// Fixed: the title, text and button label arrive on standard input, never in the script.
const CONFIRM: &str = "set shown to display dialog (item 2 of parts) with title (item 1 of parts) \
buttons {\"Not now\", (item 3 of parts)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
if gave up of shown then error number -128";

/// The words sit in a field, so the person can select and copy them.
const SHOW: &str = "set shown to display dialog (item 1 of parts) with title (item 1 of parts) \
default answer (item 2 of parts) \
buttons {\"Not now\", (item 3 of parts)} default button \"Not now\" cancel button \"Not now\" \
giving up after 300
if gave up of shown then error number -128";

const TYPE: &str = "set shown to display dialog (item 2 of parts) with title (item 1 of parts) \
default answer \"\" \
buttons {\"Not now\", (item 3 of parts)} default button (item 3 of parts) cancel button \"Not now\" \
giving up after 300
if gave up of shown then error number -128
return text returned of shown";

/// The macOS window of `ask`: `osascript` reads its words on standard input, never from a file or
/// an argument.
pub fn osascript_window(ask: &Ask<'_>) -> Window {
    let script = match ask {
        Ask::Confirm { .. } => CONFIRM,
        Ask::Show { .. } => SHOW,
        Ask::Type { .. } => TYPE,
    };
    // A script's last value is printed: only a typed line is wanted.
    let end = match ask {
        Ask::Type { .. } => "",
        _ => "\nreturn",
    };
    Window {
        program: PathBuf::from(OSASCRIPT),
        args: vec!["-e".to_string(), format!("{WORDS}{script}{end}")],
        stdin: joined(&ask.words()),
    }
}

/// `osascript` exits 1 for any failure; a person's cancel is error -128.
pub(super) fn said_no(code: Option<i32>, stderr: &str) -> bool {
    code == Some(1) && stderr.contains("(-128)")
}
