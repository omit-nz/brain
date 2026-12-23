//! The person's yes to the `fence_loss` notice, which lets brain record people again. Only a
//! person gives it: at a terminal, or in a window the daemon opens. A model, a pipe or a file a
//! model could write only asks for the window.

#[cfg(unix)]
use std::fs;
use std::path::PathBuf;
use std::process::Output;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use brain_platform::clock::{Clock, SystemClock};
use serde_json::json;

use super::Home;
use super::confirm::{ASKED, lost, may_record};
#[cfg(unix)]
use super::daemon::{Daemon, until};
use super::mcp::Mcp;
#[cfg(unix)]
use super::printed_within_a_limit;
#[cfg(not(target_os = "macos"))]
use super::share::daemon_lock;
#[cfg(unix)]
use super::share::{held, held_window, shown, window};

const DENY: &str = r#"{"verdict":"deny","pids":[]}"#;
const ALLOW: &str = r#"{"verdict":"allow"}"#;
const TAKEN: &str = "brain may record people again";
const OPENED: &str = "a window on their screen";

fn request(h: &Home) -> PathBuf {
    h.home.path().join("data/requests/fence_loss")
}

/// `brain confirm fence_loss` with `env`: run by a pipe or a model, with no terminal.
fn piped(h: &Home, env: &[(&str, &str)]) -> Output {
    h.brain()
        .args(["confirm", "fence_loss"])
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// A reply that tells the person of the window, and gives them no command to type.
#[cfg(unix)]
fn tells_of_the_window(said: &str) {
    assert!(said.contains(OPENED), "{said}");
    assert!(!said.contains('`'), "{said}");
    assert!(!said.contains("brain confirm"), "{said}");
    assert!(!said.contains(TAKEN), "{said}");
}

/// A daemon whose window is `stub`, looking for requests every 50 milliseconds.
#[cfg(unix)]
fn asking(h: &Home, stub: &str) -> Daemon {
    asking_with(h, stub, &[])
}

#[cfg(unix)]
fn asking_with(h: &Home, stub: &str, more: &[(&str, &str)]) -> Daemon {
    let mut env = vec![
        ("BRAIN_TEST_DIALOG", stub),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ];
    env.extend_from_slice(more);
    let d = Daemon::start_with(h, &env);
    d.wait_for_passes(1);
    d
}

/// What the daemon left to be said of its last window, if anything.
#[cfg(unix)]
fn left_said(h: &Home) -> Option<String> {
    fs::read_to_string(h.home.path().join("data/requests/fence_loss.said")).ok()
}

/// A clock the daemon reads from a file, set to `at`; the file is returned so it can be moved.
#[cfg(unix)]
fn clock_at(h: &Home, at: jiff::Timestamp) -> PathBuf {
    let file = h.home.path().join("clock");
    fs::write(&file, at.to_string()).unwrap();
    file
}

/// Long enough for the daemon to look for a request many times over.
#[cfg(unix)]
fn a_while() {
    std::thread::sleep(Duration::from_millis(800));
}

#[test]
fn at_a_terminal_the_command_takes_the_yes() {
    let h = lost();
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains(TAKEN), "{}", said(&out));
    assert_eq!(may_record(&h), ALLOW);
    assert!(!h.run(&["status"]).contains(ASKED));
}

#[test]
fn with_no_notice_the_command_says_none_waits() {
    let h = lost();
    piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(!out.status.success());
    assert!(
        said(&out).contains("no fence_loss notice is waiting"),
        "{}",
        said(&out)
    );
}

#[cfg(unix)]
#[test]
fn without_a_terminal_only_the_persons_click_in_the_window_is_the_yes() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    assert!(out.status.success(), "{}", said(&out));
    tells_of_the_window(&said(&out));
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    assert_eq!(may_record(&h), DENY, "the request was taken as the yes");
    fs::write(&answer, "").unwrap();
    until(
        "the yes to be kept",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
    let window = &shown(&h)[0];
    assert!(window.starts_with("run|Record people again?|"), "{window}");
    assert!(!h.run(&["status"]).contains(ASKED));
}

#[cfg(unix)]
#[test]
fn the_tool_never_takes_the_yes_itself_even_beside_a_terminal() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let env = [
        ("BRAIN_TEST_DIALOG", stub.as_str()),
        ("BRAIN_TEST_TERMINAL", "1"),
    ];
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(!failed, "{reply}");
    tells_of_the_window(&reply);
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    assert_eq!(may_record(&h), DENY, "the tool's call was taken as the yes");
    fs::write(&answer, "").unwrap();
    until(
        "the yes to be kept",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
}

#[cfg(unix)]
#[test]
fn a_window_answered_no_leaves_recording_paused() {
    let h = lost();
    let d = asking(&h, &window(&h, "exit 1"));
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &window(&h, "exit 1"))]);
    assert!(out.status.success(), "{}", said(&out));
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    a_while();
    assert_eq!(may_record(&h), DENY);
    assert!(h.run(&["status"]).contains(ASKED));
}

#[cfg(unix)]
#[test]
fn a_window_that_fails_is_no_yes() {
    let h = lost();
    let d = asking(&h, &window(&h, "exit 3"));
    piped(&h, &[("BRAIN_TEST_DIALOG", &window(&h, "exit 3"))]);
    until(
        "the failure to be said",
        || d.stderr().contains("fence_loss: the window did not open"),
        || d.stderr(),
    );
    assert_eq!(may_record(&h), DENY);
}

#[cfg(unix)]
#[test]
fn a_request_file_opens_the_window_and_is_never_the_answer() {
    let h = lost();
    let d = asking(&h, &window(&h, "exit 1"));
    fs::create_dir_all(request(&h).parent().unwrap()).unwrap();
    fs::write(request(&h), "yes").unwrap();
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    a_while();
    assert_eq!(may_record(&h), DENY);
    assert!(!request(&h).exists(), "the request was left");
}

#[cfg(unix)]
#[test]
fn a_second_request_while_the_window_is_open_opens_no_second_window() {
    let h = lost();
    let gate = h.home.path().join("answer");
    let then = format!(
        "n=0; while [ ! -f '{}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done; exit 1",
        gate.display()
    );
    let stub = window(&h, &then);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    for _ in 0..2 {
        assert!(piped(&h, &env).status.success());
        a_while();
    }
    assert_eq!(shown(&h).len(), 1, "a second window opened");
    fs::write(&gate, "").unwrap();
    a_while();
    assert_eq!(
        shown(&h).len(),
        1,
        "a request made while it was open opened one later"
    );
    assert_eq!(may_record(&h), DENY);
}

#[test]
fn with_no_daemon_the_yes_is_refused_and_recording_stays_paused() {
    let h = lost();
    let stub = h.home.path().join("no-window");
    let env = [("BRAIN_TEST_DIALOG", stub.to_str().unwrap())];
    let out = piped(&h, &env);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!said(&out).contains(TAKEN), "{}", said(&out));
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(failed, "{reply}");
    assert!(!reply.contains(TAKEN), "{reply}");
    assert!(!reply.contains(OPENED), "{reply}");
    assert!(!request(&h).exists(), "a request was left");
    assert_eq!(may_record(&h), DENY);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn with_no_window_the_yes_is_refused_and_recording_stays_paused() {
    let h = lost();
    let _daemon = daemon_lock(&h);
    let out = piped(&h, &[]);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!said(&out).contains(TAKEN), "{}", said(&out));
    let (reply, failed) = Mcp::start(&h).text("confirm", json!({"target": "fence_loss"}));
    assert!(failed, "{reply}");
    assert!(!reply.contains(TAKEN), "{reply}");
    assert!(!reply.contains(OPENED), "{reply}");
    assert!(!request(&h).exists(), "a request was left");
    assert_eq!(may_record(&h), DENY);
}

#[cfg(unix)]
#[test]
fn a_share_request_while_the_fence_window_is_open_waits_for_it() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    super::share::leave(&h, "3-permanent", SystemClock.now());
    a_while();
    assert_eq!(
        shown(&h).len(),
        1,
        "the share window opened over the fence window"
    );
    fs::write(&answer, "").unwrap();
    until(
        "the share window after it",
        || shown(&h).len() == 2,
        || d.stderr(),
    );
    assert!(
        shown(&h)[1].starts_with("run|Share these notes?|"),
        "{:?}",
        shown(&h)
    );
}

/// How every result ends or goes on: what is untrue once the person has said yes.
#[cfg(unix)]
const PAUSED: &str = "recording stays paused";
#[cfg(unix)]
const NOT_OPENED: &str = "the window did not open, so recording stays paused";
#[cfg(unix)]
const SAID_NO: &str = "the person did not say yes in the window, so recording stays paused";
#[cfg(unix)]
const ASKED_ALREADY: &str = "brain asked in a window less than 10 minutes ago";

#[cfg(unix)]
#[test]
fn a_window_that_did_not_open_is_said_once_by_the_next_status() {
    let h = lost();
    let stub = window(&h, "exit 3");
    let d = asking(&h, &stub);
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    assert!(out.status.success(), "{}", said(&out));
    until(
        "the result to be left",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let status = h.run(&["status"]);
    assert!(status.contains(NOT_OPENED), "{status}");
    let again = h.run(&["status"]);
    assert!(!again.contains(NOT_OPENED), "said twice: {again}");
}

#[cfg(unix)]
#[test]
fn a_no_is_said_once_by_the_next_reply() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the result to be left",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(!failed, "{reply}");
    assert!(reply.contains(SAID_NO), "{reply}");
    assert!(!h.run(&["status"]).contains(SAID_NO));
    assert_eq!(may_record(&h), DENY);
}

#[cfg(unix)]
#[test]
fn after_a_no_no_window_opens_for_ten_minutes() {
    let h = lost();
    let at = SystemClock.now();
    let clock = clock_at(&h, at);
    let stub = window(&h, "exit 1");
    let d = asking_with(
        &h,
        &stub,
        &[("BRAIN_TEST_CLOCK_FILE", clock.to_str().unwrap())],
    );
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some_and(|s| s == "no"),
        || d.stderr(),
    );
    fs::write(
        &clock,
        (at + jiff::SignedDuration::from_mins(9)).to_string(),
    )
    .unwrap();
    assert!(piped(&h, &env).status.success());
    until(
        "the request to be answered as asked already",
        || !request(&h).exists() && left_said(&h).is_some_and(|s| s == "asked-already"),
        || d.stderr(),
    );
    assert_eq!(shown(&h).len(), 1, "a window opened in the cool-down");
    fs::write(
        &clock,
        (at + jiff::SignedDuration::from_mins(11)).to_string(),
    )
    .unwrap();
    assert!(piped(&h, &env).status.success());
    until(
        "a window once it is over",
        || shown(&h).len() == 2,
        || d.stderr(),
    );
}

#[cfg(unix)]
#[test]
fn after_a_window_that_did_not_open_no_window_opens_for_a_while() {
    let h = lost();
    let stub = window(&h, "exit 3");
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the failure to be kept",
        || left_said(&h).is_some_and(|s| s == "not-opened"),
        || d.stderr(),
    );
    assert!(piped(&h, &env).status.success());
    until(
        "the request to be answered as asked already",
        || !request(&h).exists() && left_said(&h).is_some_and(|s| s == "asked-already"),
        || d.stderr(),
    );
    assert_eq!(shown(&h).len(), 1, "a window opened in the cool-down");
    let status = h.run(&["status"]);
    assert!(status.contains(ASKED_ALREADY), "{status}");
}

#[cfg(unix)]
#[test]
fn the_cool_down_never_holds_the_person_at_a_terminal() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains(TAKEN), "{}", said(&out));
    assert_eq!(may_record(&h), ALLOW);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn with_no_window_the_refusal_and_the_notice_name_the_terminal() {
    let h = lost();
    let _daemon = daemon_lock(&h);
    let out = piped(&h, &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim_end(),
        "brain: brain cannot open a window on this computer, so it cannot take the person's yes \
         from here, and nobody is recorded. They can say yes by typing `brain confirm fence_loss` \
         in a terminal on this computer. Say so in plain words."
    );
    let status = h.run(&["status"]);
    let notice = "brain lost its record and could not bring back all of what you had deleted or \
         left out of past sessions, or who had said no to being recorded. Past sessions are \
         paused, and `brain transcripts resume` may read again what you deleted or left out. \
         brain lets nobody be recorded until you say that is all right. This computer cannot \
         open brain's window, so type `brain confirm fence_loss` in a terminal on this computer \
         to say yes.";
    assert!(status.contains(notice), "{status}");
}

/// Who runs the command, by its flags and its environment.
type Who = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);

/// Not the person, though a terminal is there: a tool that names its caller id, by the flag or
/// the launcher's variable, or a Claude Code session.
const NOT_THE_PERSON: [Who; 3] = [
    ("--caller", &["--caller", "x"], &[]),
    ("BRAIN_CALLER", &[], &[("BRAIN_CALLER", "x")]),
    ("a session", &[], &[("CLAUDE_CODE_SESSION_ID", "s-1")]),
];

#[cfg(unix)]
#[test]
fn a_caller_id_or_a_session_at_a_terminal_gets_the_window_never_the_yes() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    for (who, args, env) in NOT_THE_PERSON {
        let out = h
            .brain()
            .args(args)
            .args(["confirm", "fence_loss"])
            .env("BRAIN_TEST_TERMINAL", "1")
            .env("BRAIN_TEST_DIALOG", &stub)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(out.status.success(), "{who}: {}", said(&out));
        tells_of_the_window(&said(&out));
        assert_eq!(may_record(&h), DENY, "{who} was taken as the person");
    }
    until(
        "the window to open",
        || !shown(&h).is_empty(),
        || d.stderr(),
    );
    fs::write(&answer, "").unwrap();
    until(
        "the click to be the yes",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
}

#[test]
fn with_a_caller_id_and_no_daemon_the_terminal_is_no_way_round_the_window() {
    let h = lost();
    let stub = h.home.path().join("no-window");
    for (who, args, env) in NOT_THE_PERSON {
        let out = h
            .brain()
            .args(args)
            .args(["confirm", "fence_loss"])
            .env("BRAIN_TEST_TERMINAL", "1")
            .env("BRAIN_TEST_DIALOG", &stub)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{who}: {}", said(&out));
        assert!(
            said(&out).contains("background updating is not running"),
            "{who}: {}",
            said(&out)
        );
        assert_eq!(may_record(&h), DENY, "{who} was taken as the person");
    }
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(
        said(&out).contains(TAKEN),
        "the person at the terminal: {}",
        said(&out)
    );
}

/// The result file, written by hand.
#[cfg(unix)]
fn leave_said_raw(h: &Home, said: &str) -> PathBuf {
    let path = h.home.path().join("data/requests/fence_loss.said");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, said).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn a_result_that_is_a_link_is_dropped_unread() {
    let h = lost();
    let elsewhere = h.home.path().join("elsewhere.txt");
    fs::write(&elsewhere, "words from another file").unwrap();
    let path = h.home.path().join("data/requests/fence_loss.said");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    let status = h.run(&["status"]);
    assert!(!status.contains("words from another file"), "{status}");
    assert!(fs::symlink_metadata(&path).is_err(), "the link was left");
    assert_eq!(
        fs::read_to_string(&elsewhere).unwrap(),
        "words from another file"
    );
}

#[cfg(unix)]
#[test]
fn the_reply_does_not_say_the_window_is_up_before_it_is() {
    let h = lost();
    let (_answer, stub) = held_window(&h);
    let _d = asking(&h, &stub);
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    let said = said(&out);
    assert!(!said.contains("is asking"), "{said}");
    assert!(
        said.contains("If the window cannot open, brain says so"),
        "{said}"
    );
}

#[cfg(unix)]
#[test]
fn a_result_that_is_a_fifo_is_dropped_unread() {
    let h = lost();
    let path = h.home.path().join("data/requests/fence_loss.said");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let mut brain = h.command();
    brain.arg("status");
    let status = printed_within_a_limit(brain);
    assert!(!status.contains("fence_loss:"), "{status}");
    assert!(fs::symlink_metadata(&path).is_err(), "the fifo was left");
}

/// A read that fails says nothing, and leaves the result for the next reply to say.
#[cfg(unix)]
#[test]
fn a_result_that_cannot_be_read_yet_is_kept_and_said_later() {
    use std::os::unix::fs::PermissionsExt;
    let h = lost();
    let path = leave_said_raw(&h, "not-opened");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let status = h.run(&["status"]);
    assert!(!status.contains(NOT_OPENED), "{status}");
    assert!(path.exists(), "the result was removed unsaid");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let status = h.run(&["status"]);
    assert!(status.contains(NOT_OPENED), "{status}");
    assert!(!path.exists(), "the result was left once said");
}

#[cfg(unix)]
#[test]
fn a_reply_in_the_cool_down_says_the_window_is_not_opened_again_for_now() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let out = piped(&h, &env);
    assert!(out.status.success(), "{}", said(&out));
    tells_of_the_window(&said(&out));
    assert!(
        said(&out).contains("the window is not opened again for now"),
        "{}",
        said(&out)
    );
    assert!(
        !said(&out).contains("is opening a window"),
        "{}",
        said(&out)
    );
    until("the request to go", || !request(&h).exists(), || d.stderr());
    a_while();
    assert_eq!(shown(&h).len(), 1, "a window opened in the cool-down");
}

#[cfg(unix)]
#[test]
fn a_no_is_not_said_once_the_person_has_said_yes() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(said(&out).contains(TAKEN), "{}", said(&out));
    assert_eq!(left_said(&h), None, "the old result was left");
    let status = h.run(&["status"]);
    assert!(!status.contains(PAUSED), "{status}");
}

/// A window still open when the person says yes at a terminal, and then answered no.
#[cfg(unix)]
#[test]
fn a_no_after_the_yes_at_a_terminal_is_not_said() {
    let h = lost();
    let (answer, stub) = held(&h, 1);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    let out = piped(&h, &[("BRAIN_TEST_TERMINAL", "1")]);
    assert!(said(&out).contains(TAKEN), "{}", said(&out));
    fs::write(&answer, "").unwrap();
    until(
        "the no to be taken",
        || d.stderr().contains("the person did not say yes"),
        || d.stderr(),
    );
    let status = h.run(&["status"]);
    assert!(!status.contains(PAUSED), "{status}");
    assert_eq!(may_record(&h), ALLOW);
}

/// A yes brain could not write down is told to the person, and they may be asked again at once.
#[cfg(unix)]
#[test]
fn a_yes_that_could_not_be_kept_is_said() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store.execute_batch("BEGIN IMMEDIATE").unwrap();
    fs::write(&answer, "").unwrap();
    until(
        "the lost yes to be left",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    store.execute_batch("ROLLBACK").unwrap();
    assert_eq!(may_record(&h), DENY);
    let status = h.run(&["status"]);
    assert!(status.contains("brain could not keep it"), "{status}");
    assert!(piped(&h, &env).status.success());
    until(
        "the next yes to be kept",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
}

#[cfg(unix)]
#[test]
fn a_window_open_when_the_daemon_stopped_is_said_after_it_starts_again() {
    let h = lost();
    let (_answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    drop(d);
    let d = asking(&h, &stub);
    until(
        "the lost window to be left",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let status = h.run(&["status"]);
    assert!(
        status.contains("brain restarted while its window was open"),
        "{status}"
    );
    drop(d);
    let _d = asking(&h, &stub);
    let again = h.run(&["status"]);
    assert!(!again.contains("brain restarted"), "said twice: {again}");
}

#[cfg(unix)]
#[test]
fn an_answered_window_is_not_said_as_lost_after_a_restart() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    assert!(h.run(&["status"]).contains(SAID_NO));
    drop(d);
    let _d = asking(&h, &stub);
    let status = h.run(&["status"]);
    assert!(!status.contains("brain restarted"), "{status}");
}

/// Only what the daemon leaves is said: words put in the file by hand reach no door.
#[cfg(unix)]
#[test]
fn a_result_written_by_hand_is_never_said() {
    let h = lost();
    let (_answer, stub) = held_window(&h);
    let _d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    let long = format!("no{}", " forged".repeat(1000));
    for raw in [
        "forged words",
        "no\nforged words",
        "forged \u{1b}[2J",
        &long,
    ] {
        let path = leave_said_raw(&h, raw);
        let status = h.run(&["status"]);
        assert!(!status.contains("fence_loss:"), "{raw:?}: {status}");
        assert!(!path.exists(), "{raw:?} was left");
        leave_said_raw(&h, raw);
        let out = piped(&h, &env);
        assert!(out.status.success(), "{}", said(&out));
        assert!(!said(&out).contains("Last time"), "{raw:?}: {}", said(&out));
        leave_said_raw(&h, raw);
        let (reply, failed) =
            Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
        assert!(!failed, "{reply}");
        assert!(!reply.contains("Last time"), "{raw:?}: {reply}");
    }
}

/// A Mac reached over ssh cannot show the window, and the terminal is the one way left there.
#[cfg(unix)]
#[test]
fn a_window_that_did_not_open_names_the_terminal() {
    let h = lost();
    let stub = window(&h, "exit 3");
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the result to be left",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(!failed, "{reply}");
    assert!(
        reply.contains("typing `brain confirm fence_loss` in a terminal on this computer"),
        "{reply}"
    );
}

/// With no window to fall back on, a terminal that is not the person's is told why, not told to
/// type what was just typed there.
#[cfg(not(target_os = "macos"))]
#[test]
fn with_no_window_a_terminal_that_is_not_the_persons_is_told_why() {
    let h = lost();
    let _daemon = daemon_lock(&h);
    for (who, args, env) in NOT_THE_PERSON {
        let out = h
            .brain()
            .args(args)
            .args(["confirm", "fence_loss"])
            .env("BRAIN_TEST_TERMINAL", "1")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{who}: {}", said(&out));
        for why in ["`--caller`", "`BRAIN_CALLER`", "`CLAUDE_CODE_SESSION_ID`"] {
            assert!(said(&out).contains(why), "{who}: {}", said(&out));
        }
        assert_eq!(may_record(&h), DENY, "{who} was taken as the person");
    }
    let env = [("BRAIN_TEST_TERMINAL", "1")];
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(failed, "{reply}");
    assert!(!reply.contains("CLAUDE_CODE_SESSION_ID"), "{reply}");
}

#[cfg(unix)]
#[test]
fn a_folder_where_the_request_goes_is_cleared_and_the_next_request_asks() {
    let h = lost();
    fs::create_dir_all(request(&h).join("in")).unwrap();
    let (_answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    until(
        "the folder to be cleared",
        || !request(&h).exists(),
        || d.stderr(),
    );
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    assert!(out.status.success(), "{}", said(&out));
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    assert_eq!(may_record(&h), DENY);
}

/// Opens the fence window, makes another window due with `due`, and holds that the other, whose
/// text starts with `text`, opens only once the fence window is answered.
#[cfg(unix)]
fn waits_for_the_fence_window(h: &Home, text: &str, due: impl FnOnce(&Home)) {
    let (answer, stub) = held_window(h);
    let d = asking_with(h, &stub, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    assert!(piped(h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(h).len() == 1, || d.stderr());
    due(h);
    a_while();
    assert_eq!(shown(h).len(), 1, "a window opened over the fence window");
    fs::write(&answer, "").unwrap();
    until("the other window", || shown(h).len() == 2, || d.stderr());
    let other = &shown(h)[1];
    assert!(other.starts_with(&format!("run|brain|{text}")), "{other}");
}

#[cfg(unix)]
#[test]
fn a_memory_trim_question_while_the_fence_window_is_open_waits_for_it() {
    let claude = super::memory_trim::Claude::new(200);
    let projects = claude.projects.path().to_str().unwrap();
    waits_for_the_fence_window(&lost(), "Claude Code only loads", |h| {
        h.run(&["memory", "follow", projects]);
    });
}

#[cfg(unix)]
#[test]
fn an_hours_question_while_the_fence_window_is_open_waits_for_it() {
    let h = lost();
    h.run(&["clients"]);
    waits_for_the_fence_window(
        &h,
        "Let brain keep track",
        super::clients::window::name_a_capture,
    );
}
