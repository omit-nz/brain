//! The Linux desktop window: `zenity`, whose text view reads the words on standard input.

use std::path::PathBuf;
use std::process::{Command, Output};

use super::{Ask, Window, debug_stub};

/// The person types under this line, in the one view that reads standard input.
const UNDER: &str = "Type your answer under this line:\n";

fn program() -> PathBuf {
    debug_stub("BRAIN_ZENITY").unwrap_or_else(|| {
        std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join("zenity"))
                    .find(|file| file.is_file())
            })
            .unwrap_or_else(|| PathBuf::from("/usr/bin/zenity"))
    })
}

/// The `zenity` window of `ask`, for a Linux desktop. `zenity` takes a window title and button
/// labels only as arguments, so the title of `ask` heads the text on standard input instead.
///
/// Its default button is the one Enter presses, so in a question that button is "Not now" and yes
/// is a second button that must be clicked: it prints its own label.
pub fn zenity_window(ask: &Ask<'_>) -> Window {
    let [title, text, yes] = ask.words();
    let mut args = [
        "--text-info",
        "--title=brain",
        "--width=560",
        "--height=360",
        "--timeout=300",
    ]
    .map(str::to_string)
    .to_vec();
    let mut shown = format!("{title}\n\n{text}\n");
    if matches!(ask, Ask::Type { .. }) {
        args.extend([
            "--editable".to_string(),
            format!("--ok-label={yes}"),
            "--cancel-label=Not now".to_string(),
        ]);
        shown.push('\n');
        shown.push_str(UNDER);
    } else {
        args.extend([
            "--ok-label=Not now".to_string(),
            "--cancel-label=Close".to_string(),
            format!("--extra-button={yes}"),
        ]);
    }
    Window {
        program: program(),
        args,
        stdin: shown.into_bytes(),
    }
}

/// The line under the marker, in what an editable view printed back.
pub(super) fn line(printed: &str) -> &str {
    printed.rsplit_once(UNDER).map_or("", |(_, line)| line)
}

/// `zenity` exits 1 both for a close and when it cannot open a display. It reads the status of each
/// way a window ends from these, so only a failure is left on 1.
const CLOSED: i32 = 10;
const SECOND_BUTTON: i32 = 11;
const TIMED_OUT: i32 = 5;

pub(super) fn exit_codes(command: &mut Command) {
    for (var, code) in [
        ("ZENITY_OK", 0),
        ("ZENITY_CANCEL", CLOSED),
        ("ZENITY_ESC", CLOSED),
        ("ZENITY_EXTRA", SECOND_BUTTON),
        ("ZENITY_TIMEOUT", TIMED_OUT),
    ] {
        command.env(var, code.to_string());
    }
}

/// Whether a finished window said yes, or no. Neither is a failure.
pub(super) fn said(ask: &Ask<'_>, out: &Output) -> (bool, bool) {
    let code = out.status.code();
    let closed = matches!(code, Some(CLOSED | TIMED_OUT));
    match ask {
        Ask::Type { .. } => (code == Some(0), closed),
        _ => {
            let [.., yes] = ask.words();
            let pressed = code == Some(SECOND_BUTTON)
                && String::from_utf8_lossy(&out.stdout).trim_end() == yes;
            // Status 0 is the default button, "Not now".
            (pressed, closed || code == Some(0))
        }
    }
}

/// Whether there is a desktop session and `zenity` is installed.
pub(super) fn supported() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
        && program().is_file()
}
