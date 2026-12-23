//! Puts text on the clipboard with the system's own program, or the one `BRAIN_CLIPBOARD` names.

use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How often a program that has not ended is looked at again.
const LOOK: Duration = Duration::from_millis(2);

/// Whether one program took `text` and ended well within `within`. It is never waited on longer:
/// one that has not ended is killed, and one that never reads its input holds nothing up.
pub fn copy(text: &str, within: Duration) -> bool {
    give(within, || {
        program(
            std::env::var_os("BRAIN_CLIPBOARD"),
            std::env::consts::OS,
            std::env::var_os("WAYLAND_DISPLAY"),
            text,
        )
    })
}

fn give(within: Duration, program: impl FnOnce() -> (Command, Vec<u8>)) -> bool {
    // No time to wait is no time to start one: it could outlive the caller.
    if within.is_zero() {
        return false;
    }
    let end = Instant::now() + within;
    let (mut command, bytes) = program();
    let spawned = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        return false;
    };
    let Some(mut stdin) = child.stdin.take() else {
        return false;
    };
    let (done, written) = mpsc::channel();
    // Its own thread, never joined: a full pipe would otherwise block here. Dropping stdin is what
    // tells the program the text has ended.
    std::thread::spawn(move || done.send(stdin.write_all(&bytes).is_ok()));
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let left = end.saturating_duration_since(Instant::now());
                return status.success() && written.recv_timeout(left) == Ok(true);
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(LOOK),
            _ => break,
        }
    }
    // Reaped, so that no dead process is left while the hook goes on.
    if child.kill().is_ok() {
        let _ = child.wait();
    }
    false
}

/// The program to run and the bytes it reads.
fn program(
    named: Option<OsString>,
    os: &str,
    wayland: Option<OsString>,
    text: &str,
) -> (Command, Vec<u8>) {
    let set = |value: Option<OsString>| value.filter(|value| !value.is_empty());
    let (named, wayland) = (set(named), set(wayland).is_some());
    let utf8 = || text.as_bytes().to_vec();
    if let Some(named) = named {
        return (Command::new(named), utf8());
    }
    match os {
        "macos" => {
            // `pbcopy` reads the locale's encoding, and a hook may be started with none.
            let mut pbcopy = Command::new("pbcopy");
            pbcopy.env("LC_ALL", "en_US.UTF-8");
            (pbcopy, utf8())
        }
        "windows" => {
            // `clip.exe` reads the console's code page unless a mark says the text is UTF-16.
            let marked = std::iter::once(0xFEFF)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            (Command::new("clip.exe"), marked)
        }
        _ if wayland => (Command::new("wl-copy"), utf8()),
        _ => {
            let mut xclip = Command::new("xclip");
            xclip.args(["-selection", "clipboard"]);
            (xclip, utf8())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The program's name, its arguments, what it adds to the environment, and its input. Nothing
    /// here is ever run.
    fn chosen(os: &str, wayland: bool) -> (String, Vec<String>, Vec<String>, Vec<u8>) {
        let wayland = wayland.then(|| "wayland-0".into());
        let (command, bytes) = program(None, os, wayland, "é");
        let shown = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
        (
            shown(command.get_program()),
            command.get_args().map(shown).collect(),
            command
                .get_envs()
                .map(|(k, v)| format!("{}={}", shown(k), v.map(shown).unwrap_or_default()))
                .collect(),
            bytes,
        )
    }

    #[test]
    fn each_system_has_its_program_and_encoding() {
        let utf8 = "é".as_bytes().to_vec();
        assert_eq!(
            chosen("macos", false),
            (
                "pbcopy".into(),
                vec![],
                vec!["LC_ALL=en_US.UTF-8".into()],
                utf8.clone()
            )
        );
        assert_eq!(
            chosen("windows", false),
            ("clip.exe".into(), vec![], vec![], vec![0xFF, 0xFE, 0xE9, 0])
        );
        assert_eq!(
            chosen("linux", true),
            ("wl-copy".into(), vec![], vec![], utf8.clone())
        );
        let xclip = vec!["-selection".to_string(), "clipboard".to_string()];
        assert_eq!(
            chosen("linux", false),
            ("xclip".into(), xclip, vec![], utf8)
        );
    }

    #[test]
    fn a_variable_set_to_nothing_is_not_set() {
        let empty = || Some(OsString::new());
        let (command, _) = program(empty(), "macos", None, "é");
        assert_eq!(command.get_program(), "pbcopy");
        let (command, _) = program(None, "linux", empty(), "é");
        assert_eq!(command.get_program(), "xclip");
    }

    #[test]
    fn no_program_is_started_with_no_time_to_wait() {
        let mut chose = false;
        assert!(!give(Duration::ZERO, || {
            chose = true;
            (Command::new("no-such-program"), Vec::new())
        }));
        assert!(!chose);
    }
}
