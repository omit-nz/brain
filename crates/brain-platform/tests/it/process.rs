//! A child fed on stdin, with `sh` for a program.

use std::io::ErrorKind;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use brain_platform::process::fed;

/// Long enough that only a test of the limit itself runs into it.
const PATIENCE: Duration = Duration::from_secs(60);
const MOST: u64 = 1 << 20;

fn sh(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[test]
fn a_child_is_given_its_input_and_what_it_wrote_comes_back() {
    // More than a pipe holds, read only after the child has written as much.
    let input = vec![7; 4 << 20];
    // On a thread of its own: a `fed` that wrote all of it before reading would never return.
    let (sender, done) = mpsc::channel();
    std::thread::spawn(move || {
        let said = fed(&mut sh("cat"), &input, PATIENCE, input.len() as u64);
        let _ = sender.send((said, input));
    });
    let (said, input) = done.recv_timeout(PATIENCE).expect("it never came back");
    assert!(
        said.unwrap() == Some(input),
        "it came back changed or short"
    );
}

#[test]
fn a_child_that_does_not_end_well_says_nothing() {
    let said = fed(&mut sh("echo usage; exit 2"), b"", PATIENCE, MOST).unwrap();
    assert_eq!(said, None);
}

/// What a speech engine prints may be the words it heard, so none of it reaches the daemon's log.
#[test]
fn a_childs_errors_go_nowhere() {
    let script = "[ /dev/stderr -ef /dev/null ] && echo null";
    let said = fed(&mut sh(script), b"", PATIENCE, MOST).unwrap();
    assert_eq!(said, Some(b"null\n".to_vec()));
}

#[test]
fn a_child_that_reads_none_of_its_input_is_not_waited_on_for_it() {
    let input = vec![7; 4 << 20];
    let said = fed(&mut sh("echo done"), &input, PATIENCE, MOST).unwrap();
    assert_eq!(said, Some(b"done\n".to_vec()));
}

#[test]
fn a_child_past_its_time_is_killed() {
    let marked = tempfile::tempdir().unwrap();
    let mark = marked.path().join("ran-on");
    // Closed, so that only the time ends the wait.
    let script = format!("exec >&-; sleep 5; : > '{}'", mark.display());
    let started = Instant::now();
    // Input nothing reads, so that giving it is not what the wait is on.
    let input = vec![7; 4 << 20];
    let e = fed(&mut sh(&script), &input, Duration::from_millis(200), MOST).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::TimedOut, "{e}");
    std::thread::sleep(Duration::from_secs(6).saturating_sub(started.elapsed()));
    assert!(!mark.exists(), "the child ran on");
}

#[test]
fn a_child_that_leaves_its_output_open_is_not_waited_on_past_its_time() {
    let started = Instant::now();
    // What it started holds the pipe after it has ended.
    let e = fed(
        &mut sh("sleep 20 & echo hi"),
        b"",
        Duration::from_millis(200),
        MOST,
    )
    .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::TimedOut, "{e}");
    assert!(started.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_child_that_writes_more_than_its_most_is_refused() {
    let e = fed(&mut sh("printf 12345"), b"", PATIENCE, 4).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidData, "{e}");
    let said = fed(&mut sh("printf 1234"), b"", PATIENCE, 4).unwrap();
    assert_eq!(said, Some(b"1234".to_vec()));
}

#[test]
fn no_more_is_read_of_a_child_than_its_most() {
    let marked = tempfile::tempdir().unwrap();
    let mark = marked.path().join("all-read");
    // Marks only when everything it wrote was taken.
    let script = format!("head -c 8388608 /dev/zero && : > '{}'", mark.display());
    let e = fed(&mut sh(&script), b"", PATIENCE, 4).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidData, "{e}");
    assert!(!mark.exists(), "it was all read");
}
