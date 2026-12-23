//! The `brain` beside the tray, run as a real command.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use brain_tray::{Brain, Installed, LIMIT, trailing};

use super::words;

fn installed(program: &str) -> Installed {
    Installed {
        program: program.into(),
        limit: LIMIT,
    }
}

#[test]
fn installed_gives_what_was_printed_and_nothing_on_a_failure() {
    let (shell, flag) = if cfg!(windows) {
        ("cmd", "/c")
    } else {
        ("/bin/sh", "-c")
    };
    let run = |script: &str| installed(shell).run(&[flag.into(), script.into()]);
    assert_eq!(run("echo made-up").unwrap().trim(), "made-up");
    assert_eq!(run("exit 3"), None);
    assert_eq!(installed("no-such-brain").run(&words("screen state")), None);
}

#[test]
fn installed_gives_up_on_a_stuck_brain() {
    let (program, args) = if cfg!(windows) {
        ("ping", "-n 30 127.0.0.1")
    } else {
        ("sleep", "30")
    };
    let mut stuck = installed(program);
    stuck.limit = Duration::from_millis(200);
    let asked = Instant::now();
    assert_eq!(stuck.run(&words(args)), None);
    assert!(asked.elapsed() < Duration::from_secs(10));
}

/// `brain start` leaves the daemon behind, which may still hold the output it was given.
#[cfg(unix)]
#[test]
fn installed_does_not_wait_for_what_the_command_left_running() {
    let script = "echo made-up; sleep 5 2>/dev/null &";
    let asked = Instant::now();
    let out = installed("/bin/sh").run(&["-c".into(), script.into()]);
    assert_eq!(out.unwrap().trim(), "made-up");
    assert!(asked.elapsed() < Duration::from_secs(4), "it waited");
}

/// Nothing it printed is wanted, so nobody waits for more of it.
#[cfg(unix)]
#[test]
fn installed_does_not_read_on_after_a_failure() {
    let args = ["-c".into(), "sleep 5 2>/dev/null & exit 3".into()];
    // Reading on takes a second every time, and a busy machine stalls only now and then.
    let at_once = (0..5).any(|_| {
        let asked = Instant::now();
        assert_eq!(installed("/bin/sh").run(&args), None);
        asked.elapsed() < Duration::from_millis(900)
    });
    assert!(at_once, "every run waited");
}

/// It opens a window, and a person may take longer than a command does.
#[cfg(unix)]
#[test]
fn turning_off_waits_for_the_persons_answer() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("brain");
    std::fs::write(&program, "#!/bin/sh\nsleep 1 2>/dev/null\necho made-up\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut slow = installed(program.to_str().unwrap());
    slow.limit = Duration::from_millis(100);
    assert_eq!(slow.run(&words("screen off")).unwrap().trim(), "made-up");
    assert_eq!(slow.run(&words("screen state")), None);
}

/// A console window would flash for each command of every refresh.
#[test]
fn the_trays_brain_opens_no_console() {
    let installed = include_str!("../../src/installed.rs");
    assert!(installed.contains("process::no_window(&mut Command::new(&self.program))"));
    let process = include_str!("../../../brain-platform/src/process.rs");
    assert!(process.contains("creation_flags(command, 0x0800_0000)"));
}

/// The reader may stall past the end: what was already sent is all kept.
#[test]
fn what_was_already_sent_is_kept_after_the_end() {
    let end = Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap();
    let (say, said) = mpsc::channel();
    (0..20u8).for_each(|n| say.send(vec![n]).unwrap());
    assert_eq!(trailing(&said, end), (0..20).collect::<Vec<u8>>());
}

#[cfg(unix)]
#[test]
fn installed_keeps_only_so_much_of_what_is_printed() {
    let script = "head -c 3000000 /dev/zero";
    let out = installed("/bin/sh")
        .run(&["-c".into(), script.into()])
        .unwrap();
    let kept = (1 << 20)..=(1 << 20) + 4096;
    assert!(kept.contains(&out.len()), "{}", out.len());
}

/// What was printed is all there is to keep, so nobody waits for the output to be closed.
#[cfg(unix)]
#[test]
fn installed_does_not_wait_once_it_has_all_it_keeps() {
    let script = "head -c 3000000 /dev/zero; sleep 5 2>/dev/null &";
    // Reading on takes a second every time, and a busy machine stalls only now and then.
    let at_once = (0..5).any(|_| {
        let asked = Instant::now();
        let out = installed("/bin/sh").run(&["-c".into(), script.into()]);
        assert!(out.is_some());
        asked.elapsed() < Duration::from_millis(900)
    });
    assert!(at_once, "every run waited");
}

#[test]
fn no_more_is_taken_than_is_kept() {
    let end = Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap();
    let (say, said) = mpsc::channel();
    (0..3).for_each(|_| say.send(vec![0; 1 << 20]).unwrap());
    assert!(trailing(&said, end).len() <= 1 << 20);
}
