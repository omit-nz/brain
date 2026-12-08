#![cfg(unix)]

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use brain_platform::process::{Ended, Stderr, run_child, run_child_capped, system_path};

const LIMIT: Duration = Duration::from_secs(10);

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
    let listed = run_child(&words(&["/bin/ls", "-A"]), &[], LIMIT, Stderr::Drop).unwrap();
    assert!(matches!(listed.ended, Ended::Exit(0)), "{:?}", listed.ended);
    assert_eq!(String::from_utf8(listed.stdout).unwrap(), "");

    let folder = || {
        let ran = run_child(&words(&["/bin/pwd"]), &[], LIMIT, Stderr::Drop).unwrap();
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
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::TimedOut), "{:?}", ran.ended);
    assert!(started.elapsed() < limit + Duration::from_secs(1));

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
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
    assert_gone(&pid_file);
}

#[test]
fn an_empty_command_is_refused() {
    let Err(e) = run_child(&[], &[], LIMIT, Stderr::Drop) else {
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
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::TimedOut), "{:?}", ran.ended);
    assert!(started.elapsed() < limit + Duration::from_secs(1));
}

#[test]
fn output_past_the_cap_ends_the_run() {
    let ran = run_child_capped(
        &words(&["/usr/bin/yes"]),
        &[],
        LIMIT,
        Stderr::Drop,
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
        5,
    )
    .unwrap();
    assert!(matches!(ran.ended, Ended::Exit(0)), "{:?}", ran.ended);
    assert_eq!(ran.stdout, b"12345");
}

#[test]
fn how_a_child_ended_is_kept() {
    let exited = run_child(&script("exit 3", &[]), &[], LIMIT, Stderr::Drop).unwrap();
    assert!(matches!(exited.ended, Ended::Exit(3)), "{:?}", exited.ended);
    let killed = run_child(&script("kill -9 $$", &[]), &[], LIMIT, Stderr::Drop).unwrap();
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
