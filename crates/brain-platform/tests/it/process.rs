#![cfg(unix)]

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use brain_platform::dialog::{self, Answer};
use brain_platform::process::{Ended, Stderr, Stop, run_child, run_child_capped, system_path};

const LIMIT: Duration = Duration::from_secs(10);
/// A child the 2 s limit kills ends well inside this, and one that sleeps its 30 s out does not.
const KILLED_WITHIN: Duration = Duration::from_secs(15);

fn words(command: &[&str]) -> Vec<String> {
    command.iter().map(|word| word.to_string()).collect()
}

fn script(text: &str, args: &[&str]) -> Vec<String> {
    words(&[&["/bin/sh", "-c", text, "sh"], args].concat())
}

fn path_only() -> [(&'static str, OsString); 1] {
    [("PATH", system_path())]
}

/// Waits up to 5 s for the process whose pid is in `pid_file` to be gone.
fn assert_gone(pid_file: &Path) {
    let pid: i32 = std::fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    // A killed process is gone once its new parent has reaped it.
    let deadline = Instant::now() + Duration::from_secs(5);
    while rustix::process::test_kill_process(pid).is_ok() {
        assert!(
            Instant::now() < deadline,
            "the background sleep outlived the run"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_child_gets_only_the_environment_it_is_given() {
    unsafe { std::env::set_var("BRAIN_HOME", "/tmp/brain-home-of-the-test") };
    let ran = run_child(
        &words(&["/usr/bin/env"]),
        &[
            ("BRAIN_SOURCE_CURSOR", OsString::from("page-2")),
            ("PATH", system_path()),
        ],
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
    let mut printed: Vec<_> = std::str::from_utf8(&ran.stdout).unwrap().lines().collect();
    printed.sort();
    // Names only on a failure: the test's own environment can hold secrets.
    let names: Vec<_> = printed.iter().map(|line| line.split('=').next()).collect();
    assert_eq!(names, [Some("BRAIN_SOURCE_CURSOR"), Some("PATH")]);
    assert_eq!(
        printed,
        [
            "BRAIN_SOURCE_CURSOR=page-2",
            "PATH=/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        ]
    );
}

#[test]
fn a_child_runs_in_an_empty_folder_of_its_own() {
    let listed = run_child(
        &words(&["/bin/ls", "-A"]),
        &[],
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(listed.ended, Ended::Exit(0)), "{:?}", listed.ended);
    assert_eq!(String::from_utf8(listed.stdout).unwrap(), "");

    let folder = || {
        let ran = run_child(
            &words(&["/bin/pwd"]),
            &[],
            LIMIT,
            Stderr::Drop,
            &Stop::default(),
        )
        .unwrap();
        assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
        PathBuf::from(String::from_utf8(ran.stdout).unwrap().trim_end())
    };
    let first = folder();
    let second = folder();
    assert_ne!(first, second);
    assert_ne!(first, std::env::current_dir().unwrap());
    assert!(!first.exists(), "{} is left behind", first.display());
    assert!(!second.exists(), "{} is left behind", second.display());
}

#[test]
fn the_time_limit_kills_the_process_group() {
    let owned = tempfile::tempdir().unwrap();
    let pid_file = owned.path().join("background.pid");
    let limit = Duration::from_secs(2);
    let started = Instant::now();
    let ran = run_child(
        &script(
            r#"sleep 30 & echo $! > "$1"; sleep 30"#,
            &[pid_file.to_str().unwrap()],
        ),
        &path_only(),
        limit,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::TimedOut), "{:?}", ran.ended);
    assert!(started.elapsed() < KILLED_WITHIN);

    assert_gone(&pid_file);
}

#[test]
fn a_finished_run_leaves_nothing_running() {
    let owned = tempfile::tempdir().unwrap();
    let pid_file = owned.path().join("background.pid");
    let ran = run_child(
        &script(
            r#"sleep 30 >/dev/null 2>&1 & echo $! > "$1"; exit 0"#,
            &[pid_file.to_str().unwrap()],
        ),
        &path_only(),
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
    assert_gone(&pid_file);
}

#[test]
fn an_empty_command_is_refused() {
    let Err(e) = run_child(&[], &[], LIMIT, Stderr::Drop, &Stop::default()) else {
        panic!("an empty command ran");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
}

#[test]
fn a_child_that_closes_its_output_is_still_timed() {
    let limit = Duration::from_secs(2);
    let started = Instant::now();
    let ran = run_child(
        &script("exec >&-; sleep 30", &[]),
        &path_only(),
        limit,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::TimedOut), "{:?}", ran.ended);
    assert!(started.elapsed() < KILLED_WITHIN);
}

#[test]
fn output_past_the_cap_ends_the_run() {
    let ran = run_child_capped(
        &words(&["/usr/bin/yes"]),
        &[],
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
        1024 * 1024,
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::TooMuchOutput), "{:?}", ran.ended);
}

#[test]
fn output_up_to_the_cap_is_kept() {
    let ran = run_child_capped(
        &script("printf 12345", &[]),
        &path_only(),
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
        5,
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
    assert_eq!(ran.stdout, b"12345");
}

#[test]
fn how_a_child_ended_is_kept() {
    let exited = run_child(
        &script("exit 3", &[]),
        &[],
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(exited.ended, Ended::Exit(3)), "{:?}", exited.ended);
    let killed = run_child(
        &script("kill -9 $$", &[]),
        &[],
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap();
    assert!(matches!(killed.ended, Ended::Signal), "{:?}", killed.ended);
}

/// Run by `run_in_a_child`: runs `cat` and writes to standard error through `run_child`, with
/// `BRAIN_TEST_STDERR` choosing where that goes, and prints what the run printed.
#[test]
#[ignore]
fn run_child_child() {
    let stderr = match std::env::var("BRAIN_TEST_STDERR").unwrap().as_str() {
        "drop" => Stderr::Drop,
        _ => Stderr::Inherit,
    };
    let ran = run_child(
        &script("cat; echo said-on-stderr >&2", &[]),
        &path_only(),
        LIMIT,
        stderr,
        &Stop::default(),
    )
    .unwrap();
    println!("ran: {}", String::from_utf8(ran.stdout).unwrap());
}

/// Runs `run_child_child` with `typed` waiting on its standard input, and returns its standard
/// output and error.
fn run_in_a_child(stderr: &str) -> (String, String) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "process::run_child_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BRAIN_TEST_STDERR", stderr)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"typed\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn a_child_reads_nothing_and_its_errors_go_where_asked() {
    let (stdout, stderr) = run_in_a_child("drop");
    assert!(stdout.contains("ran: \n"), "{stdout}");
    assert!(!stdout.contains("typed"), "{stdout}");
    assert!(!stderr.contains("said-on-stderr"), "{stderr}");

    let (stdout, stderr) = run_in_a_child("inherit");
    assert!(stdout.contains("ran: \n"), "{stdout}");
    assert!(!stdout.contains("typed"), "{stdout}");
    assert!(stderr.contains("said-on-stderr"), "{stderr}");
}

#[test]
fn a_stop_kills_a_run_and_everything_it_started() {
    let owned = tempfile::tempdir().unwrap();
    let pid_file = owned.path().join("background.pid");
    let stop = Stop::default();
    let stopper = stop.clone();
    let pid = pid_file.clone();
    let started = Instant::now();
    std::thread::spawn(move || {
        // Once the background sleep's pid is written whole.
        while !std::fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n')) {
            std::thread::sleep(Duration::from_millis(10));
        }
        stopper.now();
    });
    let ran = run_child(
        &script(
            r#"sleep 30 & echo $! > "$1"; sleep 30"#,
            &[pid_file.to_str().unwrap()],
        ),
        &path_only(),
        LIMIT,
        Stderr::Drop,
        &stop,
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Signal), "{:?}", ran.ended);
    assert!(started.elapsed() < LIMIT);
    assert_gone(&pid_file);
}

#[test]
fn a_run_stopped_before_it_starts_never_runs() {
    let owned = tempfile::tempdir().unwrap();
    let ran_file = owned.path().join("ran");
    let stop = Stop::default();
    stop.now();
    let Err(e) = run_child(
        &script(r#"touch "$1""#, &[ran_file.to_str().unwrap()]),
        &path_only(),
        LIMIT,
        Stderr::Drop,
        &stop,
    ) else {
        panic!("a stopped run ran");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::Interrupted);
    assert!(!ran_file.exists());
}

/// Run by `end_in_a_child`: listens for an end request, sends itself the signal
/// `BRAIN_TEST_SIGNAL` numbers held or after a hold as `BRAIN_TEST_END` says, and prints what it
/// saw if it is still there.
#[test]
#[ignore]
fn end_request_child() {
    use brain_platform::process::EndRequest;
    let signal: i32 = std::env::var("BRAIN_TEST_SIGNAL").unwrap().parse().unwrap();
    let term = || {
        let signal = rustix::process::Signal::from_named_raw(signal).unwrap();
        rustix::process::kill_process(rustix::process::getpid(), signal).unwrap()
    };
    let end = EndRequest::listen().unwrap();
    if std::env::var("BRAIN_TEST_END").unwrap() == "held" {
        let _held = end.hold();
        term();
        // The handler marks the request when the system gets to it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !end.asked() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("asked: {}", end.asked());
    } else {
        drop(end.hold());
        term();
        // Long past any delay in ending: the request ends it at once.
        std::thread::sleep(Duration::from_secs(30));
        println!("still here");
    }
}

/// `end_request_child` in `mode`, sent `signal`: what it printed, and the signal that ended it.
fn end_in_a_child(mode: &str, signal: i32) -> (String, Option<i32>) {
    end_in(Command::new(std::env::current_exe().unwrap()), mode, signal)
}

/// `end_in_a_child` started by `command`, which runs this test binary with what follows it.
fn end_in(mut command: Command, mode: &str, signal: i32) -> (String, Option<i32>) {
    use std::os::unix::process::ExitStatusExt;
    let out = command
        .args([
            "process::end_request_child",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("BRAIN_TEST_END", mode)
        .env("BRAIN_TEST_SIGNAL", signal.to_string())
        .output()
        .unwrap();
    (String::from_utf8(out.stdout).unwrap(), out.status.signal())
}

#[test]
fn an_end_request_waits_for_a_hold_and_ends_the_process_after_it() {
    let (printed, signal) = end_in_a_child("held", 15);
    assert!(printed.contains("asked: true"), "{printed}");
    assert_eq!(signal, Some(15), "{printed}");
}

#[test]
fn an_interrupt_or_a_hang_up_is_an_end_request_and_ends_the_process_as_itself() {
    for sent in [2, 1] {
        let (printed, signal) = end_in_a_child("held", sent);
        assert!(printed.contains("asked: true"), "{sent}: {printed}");
        assert_eq!(signal, Some(sent), "{printed}");
    }
}

#[test]
fn an_ignored_hang_up_stays_ignored() {
    let mut nohup = Command::new("nohup");
    nohup.arg(std::env::current_exe().unwrap());
    let (printed, signal) = end_in(nohup, "held", 1);
    assert!(printed.contains("asked: false"), "{printed}");
    assert_eq!(signal, None, "{printed}");
}

#[test]
fn an_end_request_with_no_hold_ends_the_process_at_once() {
    let (printed, signal) = end_in_a_child("after", 15);
    assert!(!printed.contains("still here"), "{printed}");
    assert_eq!(signal, Some(15), "{printed}");
}

#[test]
fn a_slow_run_holds_no_other_runs_output() {
    // Each round starts slow and quick runs at one moment on their own threads, so each slow
    // run's start falls inside the quick runs' starts.
    const SLOW: usize = 60;
    const QUICK: usize = 40;
    for _ in 0..60 {
        let start = std::sync::Arc::new(std::sync::Barrier::new(SLOW + QUICK));
        let stops: Vec<Stop> = (0..SLOW).map(|_| Stop::default()).collect();
        let slow: Vec<_> = stops
            .iter()
            .map(|stop| {
                let (start, stop) = (start.clone(), stop.clone());
                std::thread::spawn(move || {
                    start.wait();
                    // Stopped before it starts, it is refused: only the quick runs are under test.
                    let _ = run_child(
                        &script("exec sleep 300", &[]),
                        &path_only(),
                        Duration::from_secs(20),
                        Stderr::Drop,
                        &stop,
                    );
                })
            })
            .collect();
        let quick: Vec<_> = (0..QUICK)
            .map(|_| {
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    run_child(
                        &script("exit 3", &[]),
                        &path_only(),
                        LIMIT,
                        Stderr::Drop,
                        &Stop::default(),
                    )
                    .unwrap()
                    .ended
                })
            })
            .collect();
        let held = quick
            .into_iter()
            .map(|q| q.join().unwrap())
            .filter(|ended| !matches!(ended, Ended::Exit(3)))
            .count();
        for stop in &stops {
            stop.now();
        }
        for s in slow {
            s.join().unwrap();
        }
        assert_eq!(held, 0, "quick runs held up by a slow one");
    }
}

#[test]
fn a_window_and_a_run_never_start_with_each_others_pipes() {
    // Windows and runs start at one moment on their own threads. A child with more files open
    // than one started alone got the pipe of a child starting beside it, and would hold it open
    // for as long as it runs. Counting them sees every such start, whether or not the holder
    // lives long enough to hold anything up.
    const WINDOWS: usize = 60;
    const RUNS: usize = 40;
    // Leaves how many files the shell has open in `$#`.
    let count = "set -- /dev/fd/*";
    let alone = run_child(
        &script(&format!("{count}; echo $#"), &[]),
        &path_only(),
        LIMIT,
        Stderr::Drop,
        &Stop::default(),
    )
    .unwrap()
    .stdout;
    let alone: usize = String::from_utf8(alone).unwrap().trim().parse().unwrap();
    // Ends 0 when it has as many files open as a child started alone.
    let as_alone = script(
        &format!(r#"n=$1; {count}; [ $# -eq "$n" ]"#),
        &[&alone.to_string()],
    );
    let mut leaked = 0;
    for _ in 0..20 {
        let start = std::sync::Arc::new(std::sync::Barrier::new(WINDOWS + RUNS));
        let windows: Vec<_> = (0..WINDOWS)
            .map(|_| {
                let (start, stub) = (start.clone(), as_alone.clone());
                std::thread::spawn(move || {
                    start.wait();
                    dialog::run(Path::new(&stub[0]), &stub[1..], true).unwrap()
                })
            })
            .collect();
        let runs: Vec<_> = (0..RUNS)
            .map(|_| {
                let (start, command) = (start.clone(), as_alone.clone());
                std::thread::spawn(move || {
                    start.wait();
                    run_child(
                        &command,
                        &path_only(),
                        LIMIT,
                        Stderr::Drop,
                        &Stop::default(),
                    )
                    .unwrap()
                    .ended
                })
            })
            .collect();
        leaked += windows
            .into_iter()
            .map(|w| w.join().unwrap())
            .filter(|answer| *answer == Answer::No)
            .count();
        leaked += runs
            .into_iter()
            .map(|r| r.join().unwrap())
            .filter(|ended| !matches!(ended, Ended::Exit(0)))
            .count();
    }
    assert_eq!(leaked, 0, "children started with another's pipe");
}
