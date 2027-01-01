//! The one place a system window opens: it asks a person one yes or no and answers by exit
//! status, so nothing parses what a window printed.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use zeroize::Zeroizing;

use crate::debug;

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

/// What this computer has to show a window on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Has,
    Without,
    Unknown,
}

/// What a framebuffer says of itself only once a panel or a monitor is on it.
#[cfg(any(target_os = "macos", all(test, unix)))]
const OF_A_PANEL: [&str; 5] = [
    "DisplayWidth",
    "DisplayHeight",
    "DisplayAttributes",
    "DPTimingModeId",
    "EDID UUID",
];

/// The entries of an `ioreg` list, each the properties it lists.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn entries(listed: &str) -> Vec<Vec<(&str, &str)>> {
    let mut entries: Vec<Vec<(&str, &str)>> = Vec::new();
    for line in listed.lines() {
        let line = line.trim_start_matches([' ', '|']);
        if line.starts_with("+-o ") {
            entries.push(Vec::new());
        } else if let (Some(entry), Some((key, value))) =
            (entries.last_mut(), line.split_once(" = "))
        {
            entry.push((key.trim_matches('"'), value));
        }
    }
    entries
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn says<'a>(entry: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    entry.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Reads `ioreg`'s list of the framebuffers, one for each built-in panel and each port. Only a
/// list in which every one is empty can mean there is no screen; a sleeping panel or a closed
/// laptop is not empty.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn read_framebuffers(listed: &str) -> Screen {
    let framebuffers = entries(listed);
    let mut read = !framebuffers.is_empty();
    for framebuffer in &framebuffers {
        match says(framebuffer, "NormalModeEnable") {
            Some("No")
                if says(framebuffer, "external") == Some("Yes")
                    && OF_A_PANEL
                        .iter()
                        .all(|key| says(framebuffer, key).is_none()) => {}
            Some(_) => return Screen::Has,
            None => read = false,
        }
    }
    if read {
        Screen::Without
    } else {
        Screen::Unknown
    }
}

/// Reads `ioreg`'s list of the ports. A port that can carry video has to say itself that none is
/// on it: a sandbox can hide what a port says, never have it say something else.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn read_ports(listed: &str) -> Screen {
    let video = "\"DisplayPort\"";
    let mut video_ports = 0;
    let mut read = true;
    for port in entries(listed) {
        let Some(supported) = says(&port, "TransportsSupported") else {
            read = false;
            continue;
        };
        if !supported.contains(video) {
            continue;
        }
        video_ports += 1;
        match (
            says(&port, "ConnectionActive"),
            says(&port, "TransportsActive"),
        ) {
            (_, Some(active)) if active.contains(video) => return Screen::Has,
            (Some("No"), Some(_)) => {}
            // Something else is on it, such as a drive.
            (Some(_), Some(active)) if active != "()" => {}
            _ => read = false,
        }
    }
    if read && video_ports > 0 {
        Screen::Without
    } else {
        Screen::Unknown
    }
}

/// What the registry's lists say there is, where `list` gives the entries of a class. There is no
/// screen only where the framebuffers and the ports both say so.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn read_screens(list: impl Fn(&str) -> Option<String>) -> Screen {
    let read = |class, reads: fn(&str) -> Screen| {
        list(class).map_or(Screen::Unknown, |listed| reads(&listed))
    };
    match read("IOMobileFramebuffer", read_framebuffers) {
        Screen::Without => read("IOPort", read_ports),
        other => other,
    }
}

/// Asked of the hardware registry, which reads the same to a command and the daemon: over SSH,
/// from launchd, and where the window server cannot be reached.
#[cfg(target_os = "macos")]
fn hardware() -> Screen {
    read_screens(|class| {
        let out = Command::new("/usr/sbin/ioreg")
            .args(["-r", "-c", class, "-d", "1", "-w", "0"])
            .env_clear()
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

#[cfg(not(target_os = "macos"))]
fn hardware() -> Screen {
    Screen::Without
}

/// What there is to show a window on. A debug build's stand-in window has a screen, unless
/// `BRAIN_TEST_SCREEN` says `without` or `unknown`.
pub fn screen() -> Screen {
    match debug::var("BRAIN_TEST_SCREEN")
        .as_deref()
        .and_then(|said| said.to_str())
    {
        Some("without") => Screen::Without,
        Some("unknown") => Screen::Unknown,
        _ if test_dialog().is_some() => Screen::Has,
        _ => hardware(),
    }
}

/// Whether a window may be seen: `can_ask`, and no sure word that there is no screen. Where this
/// holds, a typed yes does not count.
pub fn can_show() -> bool {
    can_ask() && screen() != Screen::Without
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

    /// A framebuffer as `ioreg` lists one.
    fn port(properties: &[&str]) -> String {
        let lines: String = properties.iter().map(|p| format!("      {p}\n")).collect();
        format!(
            "+-o IOMobileFramebufferShim  <class IOMobileFramebufferShim>\n    {{\n{lines}    }}\n\n"
        )
    }

    #[test]
    fn only_a_list_of_empty_ports_says_there_is_no_screen() {
        let empty = port(&["\"external\" = Yes", "\"NormalModeEnable\" = No"]);
        let panel = port(&["\"NormalModeEnable\" = Yes", "\"DisplayWidth\" = 3024"]);
        let dozing = port(&["\"NormalModeEnable\" = No"]);
        let monitor = port(&["\"external\" = Yes", "\"NormalModeEnable\" = Yes"]);
        assert_eq!(read_framebuffers(&empty.repeat(2)), Screen::Without);
        for there in [&panel, &dozing, &monitor] {
            assert_eq!(
                read_framebuffers(&format!("{empty}{there}")),
                Screen::Has,
                "{there}"
            );
        }
        // A monitor that is off or asleep still tells of itself.
        for key in OF_A_PANEL {
            let asleep = port(&[
                "\"external\" = Yes",
                "\"NormalModeEnable\" = No",
                &format!("\"{key}\" = 1"),
            ]);
            assert_eq!(read_framebuffers(&asleep), Screen::Has, "{key}");
        }
    }

    #[test]
    fn a_registry_that_will_not_say_is_not_no_screen() {
        let empty = port(&["\"external\" = Yes", "\"NormalModeEnable\" = No"]);
        let hidden = port(&[]);
        assert_eq!(read_framebuffers(""), Screen::Unknown);
        assert_eq!(read_framebuffers(&hidden.repeat(3)), Screen::Unknown);
        assert_eq!(
            read_framebuffers(&format!("{empty}{hidden}")),
            Screen::Unknown
        );
    }

    const VIDEO: &str = "\"TransportsSupported\" = (\"CC\",\"USB2\",\"DisplayPort\")";
    const IDLE: [&str; 3] = [
        VIDEO,
        "\"ConnectionActive\" = No",
        "\"TransportsActive\" = ()",
    ];

    /// The registry of a Mac whose framebuffers are all empty and whose ports are `ports`.
    fn with_ports(ports: &str) -> Screen {
        let empty = port(&["\"external\" = Yes", "\"NormalModeEnable\" = No"]);
        read_screens(|class| {
            Some(match class {
                "IOMobileFramebuffer" => empty.clone(),
                _ => ports.to_string(),
            })
        })
    }

    /// A sandbox that hides only what a framebuffer says of a monitor leaves it looking empty;
    /// the port it is on does not.
    #[test]
    fn a_monitor_whose_framebuffer_looks_empty_is_still_on_its_port() {
        let monitor = port(&[
            VIDEO,
            "\"ConnectionActive\" = Yes",
            "\"TransportsActive\" = (\"CC\",\"DisplayPort\")",
        ]);
        assert_eq!(with_ports(&(port(&IDLE) + &monitor)), Screen::Has);
    }

    #[test]
    fn there_is_no_screen_only_where_every_video_port_says_it_is_empty() {
        let other = port(&["\"TransportsSupported\" = (\"USB2\",\"USB3\")"]);
        let drive = port(&[
            VIDEO,
            "\"ConnectionActive\" = Yes",
            "\"TransportsActive\" = (\"CC\",\"USB3\")",
        ]);
        let screenless = port(&IDLE) + &other + &drive;
        assert_eq!(with_ports(&screenless), Screen::Without);
        // Whatever one port keeps back, brain cannot tell.
        for kept in 0..IDLE.len() {
            let mut says = IDLE.to_vec();
            says.remove(kept);
            assert_eq!(
                with_ports(&(screenless.clone() + &port(&says))),
                Screen::Unknown,
                "{says:?}"
            );
        }
        let silent = port(&[
            VIDEO,
            "\"ConnectionActive\" = Yes",
            "\"TransportsActive\" = ()",
        ]);
        for unsure in ["", &other, &silent] {
            assert_eq!(with_ports(unsure), Screen::Unknown, "{unsure}");
        }
        assert_eq!(read_screens(|_| None), Screen::Unknown);
    }

    /// A window left unanswered gives up after 300 seconds; osascript then says -128, as for a
    /// close, and that is a no, never a yes or an error.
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
