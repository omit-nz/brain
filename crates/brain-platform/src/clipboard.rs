//! Puts text on the clipboard with the system's own program, or the one `BRAIN_CLIPBOARD` names.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How often a program that has not ended is looked at again.
const LOOK: Duration = Duration::from_millis(2);

/// Whether one program took `text` and ended well within `within`. It is never waited on longer:
/// one that has not ended is killed, and one that never reads its input holds nothing up.
pub fn copy(text: &str, within: Duration) -> bool {
    let end = Instant::now() + within;
    let (mut command, bytes) = program(text);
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
fn program(text: &str) -> (Command, Vec<u8>) {
    let utf8 = || text.as_bytes().to_vec();
    if let Some(named) = std::env::var_os("BRAIN_CLIPBOARD") {
        return (Command::new(named), utf8());
    }
    if cfg!(target_os = "macos") {
        (Command::new("pbcopy"), utf8())
    } else if cfg!(windows) {
        // `clip.exe` reads the console's code page unless a mark says the text is UTF-16.
        let marked = std::iter::once(0xFEFF)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        (Command::new("clip.exe"), marked)
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        (Command::new("wl-copy"), utf8())
    } else {
        let mut xclip = Command::new("xclip");
        xclip.args(["-selection", "clipboard"]);
        (xclip, utf8())
    }
}
