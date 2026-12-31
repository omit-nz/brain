//! Puts text on the clipboard with the system's own program.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How often a program that has not ended is looked at again.
const LOOK: Duration = Duration::from_millis(2);

/// Kept of the wait so that a program that has not ended is killed before the caller goes on.
const TO_KILL: Duration = Duration::from_millis(10);

/// Whether one program took `text` and ended well within `within`. It is never waited on longer,
/// its start included: one that has not ended is killed, and one that never reads its input holds
/// nothing up.
pub fn copy(text: &str, within: Duration) -> bool {
    let text = text.to_string();
    give(within, move || {
        program(
            stand_in(),
            std::env::consts::OS,
            std::env::var_os("WAYLAND_DISPLAY"),
            std::env::var_os("SystemRoot"),
            &text,
        )
    })
}

/// The program run in place of the system's: `BRAIN_CLIPBOARD`, read in debug builds only, so no
/// installed brain can be told to run another program on what a person typed.
fn stand_in() -> Option<OsString> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_CLIPBOARD"))
        .flatten()
}

/// A thread of its own, never joined. A system that gives none is an error here, where
/// `thread::spawn` would panic and a panic in the hook lets the prompt go.
fn apart(work: impl FnOnce() + Send + 'static) -> bool {
    thread::Builder::new().spawn(work).is_ok()
}

/// Reaped, so that no dead process is left while the hook goes on.
fn end_child(child: &mut Child) {
    if child.kill().is_ok() {
        let _ = child.wait();
    }
}

fn give(within: Duration, program: impl FnOnce() -> (Command, Vec<u8>) + Send + 'static) -> bool {
    // No time to wait past the kill is no time to start one: it could outlive the caller.
    if within <= TO_KILL {
        return false;
    }
    let end = Instant::now() + within.saturating_sub(TO_KILL);
    let (done, ran) = mpsc::channel();
    // Apart, as starting a program can itself block.
    apart(move || {
        let _ = done.send(run(end, program));
    }) && ran.recv_timeout(within) == Ok(true)
}

fn run(end: Instant, program: impl FnOnce() -> (Command, Vec<u8>)) -> bool {
    let (mut command, bytes) = program();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Some(mut child) = start(end, &mut command) else {
        return false;
    };
    let Some(mut stdin) = child.stdin.take() else {
        return false;
    };
    let (done, written) = mpsc::channel();
    // Apart, as a full pipe would otherwise block here. Dropping stdin is what tells the program
    // the text has ended.
    let writing = apart(move || {
        let _ = done.send(stdin.write_all(&bytes).is_ok());
    });
    if !writing {
        end_child(&mut child);
        return false;
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let left = end.saturating_duration_since(Instant::now());
                return status.success() && written.recv_timeout(left) == Ok(true);
            }
            Ok(None) if Instant::now() < end => thread::sleep(LOOK),
            _ => break,
        }
    }
    end_child(&mut child);
    false
}

/// The started program, or none once `end` has passed: a late start could still change the
/// clipboard after the caller was told the text is not on it.
fn start(end: Instant, command: &mut Command) -> Option<Child> {
    if Instant::now() >= end {
        return None;
    }
    command.spawn().ok()
}

/// The program to run and the bytes it reads.
fn program(
    named: Option<OsString>,
    os: &str,
    wayland: Option<OsString>,
    system_root: Option<OsString>,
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
            let mut pbcopy = Command::new("/usr/bin/pbcopy");
            pbcopy.env("LC_ALL", "en_US.UTF-8");
            (pbcopy, utf8())
        }
        "windows" => {
            // `clip.exe` reads the console's code page unless a mark says the text is UTF-16.
            let marked = std::iter::once(0xFEFF)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect();
            // By its full path, so no other folder on `PATH` can answer for it.
            let root = set(system_root).unwrap_or_else(|| r"C:\Windows".into());
            let clip = Path::new(&root).join("System32").join("clip.exe");
            (Command::new(clip), marked)
        }
        _ if wayland => {
            let mut wl_copy = Command::new("wl-copy");
            wl_copy.args(["--type", "text/plain;charset=utf-8"]);
            (wl_copy, utf8())
        }
        _ => {
            let mut xclip = Command::new("xclip");
            xclip.args(["-selection", "clipboard"]);
            (xclip, utf8())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// The program's name, its arguments, what it adds to the environment, and its input. Nothing
    /// here is ever run.
    fn chosen(os: &str, wayland: bool) -> (String, Vec<String>, Vec<String>, Vec<u8>) {
        let wayland = wayland.then(|| "wayland-0".into());
        let (command, bytes) = program(None, os, wayland, Some("root".into()), "é");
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
                "/usr/bin/pbcopy".into(),
                vec![],
                vec!["LC_ALL=en_US.UTF-8".into()],
                utf8.clone()
            )
        );
        assert_eq!(
            chosen("windows", false),
            (
                Path::new("root")
                    .join("System32")
                    .join("clip.exe")
                    .to_string_lossy()
                    .into_owned(),
                vec![],
                vec![],
                vec![0xFF, 0xFE, 0xE9, 0]
            )
        );
        let typed = vec!["--type".to_string(), "text/plain;charset=utf-8".to_string()];
        assert_eq!(
            chosen("linux", true),
            ("wl-copy".into(), typed, vec![], utf8.clone())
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
        let (command, _) = program(empty(), "macos", None, None, "é");
        assert_eq!(command.get_program(), "/usr/bin/pbcopy");
        let (command, _) = program(None, "linux", empty(), None, "é");
        assert_eq!(command.get_program(), "xclip");
    }

    #[test]
    fn no_program_is_started_with_no_time_to_wait() {
        let chose = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&chose);
        assert!(!give(Duration::ZERO, move || {
            seen.store(true, Ordering::SeqCst);
            (Command::new("no-such-program"), Vec::new())
        }));
        assert!(!chose.load(Ordering::SeqCst));
    }

    #[test]
    fn a_program_that_is_slow_to_start_is_not_waited_for() {
        let started = Instant::now();
        assert!(!give(Duration::from_millis(100), || {
            thread::sleep(Duration::from_secs(5));
            (Command::new("no-such-program"), Vec::new())
        }));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_wait_no_longer_than_the_kill_starts_nothing() {
        let chose = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&chose);
        assert!(!give(TO_KILL, move || {
            seen.store(true, Ordering::SeqCst);
            (Command::new("no-such-program"), Vec::new())
        }));
        thread::sleep(Duration::from_millis(200));
        assert!(!chose.load(Ordering::SeqCst));
    }

    #[test]
    fn no_program_is_started_after_the_end() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--list").stdout(Stdio::null());
        assert!(start(Instant::now(), &mut command).is_none());
        let later = Instant::now() + Duration::from_secs(60);
        let mut child = start(later, &mut command).expect("started");
        assert!(child.wait().unwrap().success());
    }
}
