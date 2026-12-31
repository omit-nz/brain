//! The person's yes to the `fence_loss` notice, which lets brain record people again. Only a
//! person gives it: at a terminal, or in a window the daemon opens. A model, a pipe or a file a
//! model could write only asks for the window.

#[cfg(unix)]
use brain_platform::clock::{Clock, SystemClock};
use serde_json::json;
#[cfg(unix)]
use std::fs;
use std::path::PathBuf;
use std::process::Output;

use super::Home;
use super::confirm::{ASKED, lost, may_record};
#[cfg(unix)]
use super::daemon::{Daemon, until};
use super::mcp::Mcp;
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

/// `brain confirm fence_loss` with no stand-in named and none refused, so the platform itself
/// says whether there is a window.
#[cfg(not(target_os = "macos"))]
fn piped_on_the_platform(h: &Home, env: &[(&str, &str)]) -> Output {
    h.brain()
        .env_remove("BRAIN_TEST_DIALOG")
        .args(["confirm", "fence_loss"])
        .envs(env.iter().copied())
        .output()
        .unwrap()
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
        ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ("BRAIN_TEST_LOOKS", "1"),
    ];
    env.extend_from_slice(more);
    let d = Daemon::start_with(h, &env);
    d.wait_for_passes(1);
    d
}

/// What the daemon left to be said of its last window, if anything.
#[cfg(unix)]
fn left_said(h: &Home) -> Option<String> {
    let kept = brain_index::store::Store::open(&h.home.path().join("data"))
        .ok()?
        .meta("fence_loss.said")
        .unwrap()?;
    kept.split_once(' ').map(|(code, _)| code.to_string())
}

/// A clock the daemon reads from a file, set to `at`; the file is returned so it can be moved.
#[cfg(unix)]
fn clock_at(h: &Home, at: jiff::Timestamp) -> PathBuf {
    let file = h.home.path().join("clock");
    fs::write(&file, at.to_string()).unwrap();
    file
}

/// Waits for the daemon to have looked twice more, at what is left for it and at what it follows:
/// the first of the two may have begun before what was just done.
#[cfg(unix)]
fn looks(d: &Daemon) {
    for look in ["looked: poll", "looked: follow"] {
        let count = || d.stderr().matches(look).count();
        let then = count();
        until(look, || count() >= then + 2, || d.stderr());
    }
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
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    assert!(out.status.success(), "{}", said(&out));
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    assert_eq!(may_record(&h), DENY);
    assert!(h.run(&["status"]).contains(ASKED));
}

#[cfg(unix)]
#[test]
fn a_window_that_fails_is_no_yes() {
    let h = lost();
    let stub = window(&h, "exit 3");
    let d = asking(&h, &stub);
    let out = piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]);
    assert!(out.status.success(), "{}", said(&out));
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
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    assert_eq!(shown(&h).len(), 1);
    assert_eq!(may_record(&h), DENY);
    assert!(!request(&h).exists(), "the request was left");
}

#[cfg(unix)]
#[test]
fn a_second_request_while_the_window_is_open_opens_no_second_window() {
    let h = lost();
    let (gate, stub) = held(&h, 1);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    for _ in 0..2 {
        assert!(piped(&h, &env).status.success());
        until(
            "the request to be dropped",
            || !request(&h).exists(),
            || d.stderr(),
        );
    }
    assert_eq!(shown(&h).len(), 1, "a second window opened");
    fs::write(&gate, "").unwrap();
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    looks(&d);
    assert_eq!(left_said(&h).as_deref(), Some("no"), "asked again later");
    assert_eq!(shown(&h).len(), 1);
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
    let out = piped_on_the_platform(&h, &[]);
    assert!(!out.status.success(), "{}", said(&out));
    assert!(!said(&out).contains(TAKEN), "{}", said(&out));
    let (reply, failed) = Mcp::start_without(&h, "BRAIN_TEST_DIALOG", &[])
        .text("confirm", json!({"target": "fence_loss"}));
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
    looks(&d);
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
const ASKED_ALREADY: &str = "within 10 minutes of a window that brought no yes";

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
    let status = typed_status(&h);
    assert!(status.contains(NOT_OPENED), "{status}");
    let again = typed_status(&h);
    assert!(!again.contains(NOT_OPENED), "said twice: {again}");
}

#[cfg(unix)]
#[test]
fn a_no_is_said_by_the_next_reply() {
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
    assert!(typed_status(&h).contains(SAID_NO));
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
    assert!(typed_status(&h).contains(NOT_OPENED));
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
    let out = piped_on_the_platform(&h, &[]);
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
const NOT_THE_PERSON: [Who; 5] = [
    ("--caller", &["--caller", "x"], &[]),
    ("BRAIN_CALLER", &[], &[("BRAIN_CALLER", "x")]),
    ("a session", &[], &[("CLAUDE_CODE_SESSION_ID", "s-1")]),
    (
        "a session no file could carry",
        &[],
        &[("CLAUDE_CODE_SESSION_ID", "s_1")],
    ),
    (
        "an empty --caller beside BRAIN_CALLER",
        &["--caller", ""],
        &[("BRAIN_CALLER", "x")],
    ),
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

/// Where no window would be seen the terminal decides, so it must be the person's.
#[test]
fn with_no_screen_a_caller_id_or_a_session_at_a_terminal_is_no_yes() {
    let h = lost();
    let stub = h.home.path().join("no-window");
    for (who, args, env) in NOT_THE_PERSON {
        let out = h
            .brain()
            .args(args)
            .args(["confirm", "fence_loss"])
            .env("BRAIN_TEST_TERMINAL", "1")
            .env("BRAIN_TEST_DIALOG", &stub)
            .env("BRAIN_TEST_SCREEN", "without")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{who}: {}", said(&out));
        assert_eq!(may_record(&h), DENY, "{who} was taken as the person");
    }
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
    looks(&d);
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

/// Has the store refuse `write`, a change to its `meta` table, until the connection returned is
/// given to `take_again`. A lock would hold up every other writer in the daemon's loop as well,
/// each for its whole timeout, before the look a test waits for.
#[cfg(unix)]
fn refuse(h: &Home, write: &str) -> rusqlite::Connection {
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store
        .execute_batch(&format!(
            "CREATE TRIGGER refused BEFORE {write} BEGIN SELECT RAISE(ABORT, 'refused'); END"
        ))
        .unwrap();
    store
}

#[cfg(unix)]
fn take_again(store: &rusqlite::Connection) {
    store.execute_batch("DROP TRIGGER refused").unwrap();
}

/// A click the store does not take at once is kept as soon as it does.
#[cfg(unix)]
#[test]
fn a_yes_the_store_did_not_take_is_kept_later() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    let store = refuse(&h, "DELETE ON meta WHEN OLD.key = 'notice.fence_loss'");
    fs::write(&answer, "").unwrap();
    until(
        "the refusal to be said",
        || d.stderr().contains("could not be kept yet"),
        || d.stderr(),
    );
    assert_eq!(may_record(&h), DENY);
    take_again(&store);
    until(
        "the yes to be kept",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
    assert_eq!(shown(&h).len(), 1, "the person was asked twice");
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
    let status = typed_status(&h);
    assert!(
        status.contains("brain restarted while its window was open"),
        "{status}"
    );
    drop(d);
    let _d = asking(&h, &stub);
    let again = typed_status(&h);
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

/// Where a window can be seen, one that did not open is a no, never a way back to typing.
#[cfg(unix)]
#[test]
fn a_window_that_did_not_open_offers_no_typed_way() {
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
    assert!(reply.contains(NOT_OPENED), "{reply}");
    assert!(!reply.contains("brain confirm"), "{reply}");
}

#[cfg(unix)]
#[test]
fn where_a_window_can_be_seen_a_typed_yes_only_opens_it() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let typed = [
        ("BRAIN_TEST_DIALOG", stub.as_str()),
        ("BRAIN_TEST_TERMINAL", "1"),
    ];
    let out = piped(&h, &typed);
    assert!(out.status.success(), "{}", said(&out));
    tells_of_the_window(&said(&out));
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    assert_eq!(may_record(&h), DENY, "the typed yes was taken");
    fs::write(&answer, "").unwrap();
    until(
        "the click to be the yes",
        || may_record(&h) == ALLOW,
        || d.stderr(),
    );
}

#[cfg(unix)]
#[test]
fn with_no_screen_a_typed_yes_counts_and_no_window_opens() {
    let h = lost();
    let stub = window(&h, "exit 0");
    let none = [("BRAIN_TEST_SCREEN", "without")];
    let d = asking_with(&h, &stub, &none);
    let env = [
        ("BRAIN_TEST_DIALOG", stub.as_str()),
        ("BRAIN_TEST_SCREEN", "without"),
    ];
    let piped_out = piped(&h, &env);
    assert!(!piped_out.status.success(), "{}", said(&piped_out));
    fs::create_dir_all(request(&h).parent().unwrap()).unwrap();
    fs::write(request(&h), "").unwrap();
    until("the request to go", || !request(&h).exists(), || d.stderr());
    looks(&d);
    assert!(shown(&h).is_empty(), "a window opened with no screen");
    assert_eq!(may_record(&h), DENY);
    let out = piped(&h, &[env[0], env[1], ("BRAIN_TEST_TERMINAL", "1")]);
    assert!(said(&out).contains(TAKEN), "{}", said(&out));
    assert_eq!(may_record(&h), ALLOW);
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
            .env_remove("BRAIN_TEST_DIALOG")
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
    let (reply, failed) = Mcp::start_without(&h, "BRAIN_TEST_DIALOG", &env)
        .text("confirm", json!({"target": "fence_loss"}));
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
    let d = asking(h, &stub);
    assert!(piped(h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(h).len() == 1, || d.stderr());
    due(h);
    looks(&d);
    assert_eq!(shown(h).len(), 1, "a window opened over the fence window");
    fs::write(&answer, "").unwrap();
    until("the other window", || shown(h).len() == 2, || d.stderr());
    let other = &shown(h)[1];
    assert!(other.contains(&format!("|{text}")), "{other}");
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

#[cfg(unix)]
const TITLE_ASKED: &str = "Record people again?";
#[cfg(unix)]
const NAMES_ASKED: &str = "Forget removed names?|1 name that brain checked for";

#[cfg(unix)]
fn ask_about_names(h: &Home) {
    let requests = h.home.path().join("data/requests");
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("names"), "").unwrap();
}

#[cfg(unix)]
#[test]
fn a_names_question_while_the_fence_window_is_open_waits_for_it() {
    let h = lost();
    super::names::name_goes(&h);
    waits_for_the_fence_window(&h, NAMES_ASKED, ask_about_names);
}

#[cfg(unix)]
#[test]
fn a_fence_request_while_the_names_window_is_open_waits_for_it() {
    let h = lost();
    super::names::name_goes(&h);
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    ask_about_names(&h);
    until("the names window", || shown(&h).len() == 1, || d.stderr());
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    looks(&d);
    assert_eq!(shown(&h).len(), 1, "a window opened over the names window");
    fs::write(&answer, "").unwrap();
    until("the fence window", || shown(&h).len() == 2, || d.stderr());
    assert!(shown(&h)[0].starts_with(&format!("run|{NAMES_ASKED}")));
    assert!(shown(&h)[1].starts_with(&format!("run|{TITLE_ASKED}|")));
}

/// A window is about the loss it was opened for: its yes answers no loss that came since.
#[cfg(unix)]
#[test]
fn a_yes_in_the_window_answers_only_the_loss_it_was_shown_for() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('notice.fence_loss.id', 'later')",
            [],
        )
        .unwrap();
    fs::write(&answer, "").unwrap();
    until(
        "the yes to be found stale",
        || {
            d.stderr()
                .contains("the loss the window was about no longer waits")
        },
        || d.stderr(),
    );
    assert_eq!(may_record(&h), DENY, "a loss not yet shown was answered");
    assert!(h.run(&["status"]).contains(ASKED), "{}", d.stderr());
}

/// `brain status` as the person types it.
#[cfg(unix)]
fn typed_status(h: &Home) -> String {
    let out = h
        .brain()
        .arg("status")
        .env("BRAIN_TEST_TERMINAL", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    String::from_utf8(out.stdout).unwrap()
}

/// A tool or a pipe is told the result and does not use it up; the person's own look does.
#[cfg(unix)]
#[test]
fn a_result_told_to_a_tool_is_kept_until_the_person_sees_it() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until(
        "the no to be said",
        || d.stderr().contains(SAID_NO),
        || d.stderr(),
    );
    drop(d);
    assert!(h.run(&["status"]).contains(SAID_NO));
    // No daemon takes the request, so nothing new comes of it.
    let _daemon = super::share::daemon_lock(&h);
    let (reply, failed) =
        Mcp::start_with(&h, &env).text("confirm", json!({"target": "fence_loss"}));
    assert!(!failed, "{reply}");
    assert!(reply.contains(SAID_NO), "{reply}");
    let status = typed_status(&h);
    assert!(status.contains(SAID_NO), "used up unseen: {status}");
    let again = typed_status(&h);
    assert!(!again.contains(SAID_NO), "said twice: {again}");
}

/// What the requests folder holds is a request or nothing: no result is read from it.
#[cfg(unix)]
#[test]
fn a_result_put_in_the_requests_folder_is_never_said() {
    let h = lost();
    for code in [
        "no",
        "not-opened",
        "asked-already",
        "not-kept",
        "lost",
        "forged",
    ] {
        let folder = h.home.path().join("data/requests");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("fence_loss.said"), code).unwrap();
        let status = h.run(&["status"]);
        assert!(!status.contains("fence_loss:"), "{code}: {status}");
    }
}

#[cfg(unix)]
#[test]
fn nothing_put_beside_the_request_stops_the_window() {
    let h = lost();
    let (_answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    fs::create_dir_all(h.home.path().join("data/requests/fence_loss.open")).unwrap();
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
}

#[cfg(unix)]
#[test]
fn nothing_is_removed_through_a_linked_requests_folder() {
    let h = lost();
    let elsewhere = h.home.path().join("elsewhere");
    let kept = elsewhere.join("fence_loss/kept.txt");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, "theirs").unwrap();
    let requests = h.home.path().join("data/requests");
    let _ = fs::remove_dir_all(&requests);
    std::os::unix::fs::symlink(&elsewhere, &requests).unwrap();
    let d = asking(&h, &window(&h, "exit 1"));
    looks(&d);
    assert!(kept.exists(), "removed through the link");
    assert!(shown(&h).is_empty(), "asked through the link");
}

/// A look the store does not take leaves the request, and a later look opens the window.
#[cfg(unix)]
#[test]
fn a_request_the_store_did_not_take_is_taken_later() {
    let h = lost();
    let (_answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let store = refuse(&h, "INSERT ON meta WHEN NEW.key = 'fence_loss.open'");
    fs::create_dir_all(request(&h).parent().unwrap()).unwrap();
    fs::write(request(&h), "").unwrap();
    until(
        "a look at the request",
        || !request(&h).exists() || d.stderr().contains("could not be put on record yet"),
        || d.stderr(),
    );
    assert!(request(&h).exists(), "taken before the store had it");
    take_again(&store);
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    until("the request to go", || !request(&h).exists(), || d.stderr());
}

/// A result stands until the person has seen it, whatever is asked meanwhile.
#[cfg(unix)]
#[test]
fn an_unseen_result_stands_through_the_cool_down() {
    for (code, result) in [(1, SAID_NO), (3, NOT_OPENED)] {
        let h = lost();
        let stub = window(&h, &format!("exit {code}"));
        let d = asking(&h, &stub);
        let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
        assert!(piped(&h, &env).status.success());
        until(
            "the result to be kept",
            || left_said(&h).is_some(),
            || d.stderr(),
        );
        assert!(piped(&h, &env).status.success());
        until("the request to go", || !request(&h).exists(), || d.stderr());
        looks(&d);
        let status = typed_status(&h);
        assert!(status.contains(result), "{status}");
    }
}

/// A result kept while the person is shown the one before it is still theirs to see.
#[cfg(unix)]
#[test]
fn a_result_kept_while_another_is_shown_is_said_next() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    drop(d);
    let gate = h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let mut first = h
        .command()
        .arg("status")
        .env("BRAIN_TEST_TERMINAL", "1")
        .env("BRAIN_TEST_FENCE_SAID_GATE", &gate)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let waiting = h.home.path().join("gate.waiting");
    until("the look to be part-way", || waiting.exists(), String::new);
    let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
    let kept = store.meta("fence_loss.said").unwrap().unwrap();
    store
        .set_meta("fence_loss.said", &kept.replacen("no ", "not-opened ", 1))
        .unwrap();
    fs::remove_file(&waiting).unwrap();
    assert!(first.wait().unwrap().success());
    let status = typed_status(&h);
    assert!(status.contains(NOT_OPENED), "{status}");
}

/// A request that cannot be removed opens no window, and none is said to have been open.
#[cfg(unix)]
#[test]
fn a_request_that_cannot_be_removed_marks_no_window_open() {
    use std::os::unix::fs::PermissionsExt;
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    drop(d);
    let shut = request(&h).join("shut");
    fs::create_dir_all(&shut).unwrap();
    fs::write(shut.join("file"), "").unwrap();
    struct Reopen(PathBuf);
    impl Drop for Reopen {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    let reopen = Reopen(shut.clone());
    // One look only, so what it left is read with no other under way.
    let once = [("BRAIN_TEST_REQUEST_EVERY_MS", "600000")];
    let d = asking_with(&h, &stub, &once);
    until(
        "the look to fail",
        || d.stderr().contains("ermission denied"),
        || d.stderr(),
    );
    let open = brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .meta("fence_loss.open")
        .unwrap();
    drop(d);
    drop(reopen);
    fs::remove_dir_all(request(&h)).unwrap();
    assert_eq!(open.unwrap_or_default(), "", "marked open with no window");
    assert_eq!(shown(&h).len(), 1, "a window opened");
    let _d = asking(&h, &stub);
    let status = typed_status(&h);
    assert!(status.contains(SAID_NO), "{status}");
}

/// The window `open` makes due is answered before the fence window, asked for meanwhile, opens.
#[cfg(unix)]
fn the_fence_window_waits_for(h: &Home, text: &str, open: impl FnOnce(&Home)) {
    let (answer, stub) = held(h, 1);
    let d = asking(h, &stub);
    open(h);
    until("the other window", || shown(h).len() == 1, || d.stderr());
    assert!(shown(h)[0].contains(&format!("|{text}")), "{:?}", shown(h));
    assert!(piped(h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    looks(&d);
    assert_eq!(shown(h).len(), 1, "the fence window opened over another");
    fs::write(&answer, "").unwrap();
    until("the fence window", || shown(h).len() == 2, || d.stderr());
    assert!(shown(h)[1].starts_with(&format!("run|{TITLE_ASKED}|")));
}

#[cfg(unix)]
#[test]
fn a_fence_request_while_the_share_window_is_open_waits_for_it() {
    the_fence_window_waits_for(&lost(), "Share these notes?", |h| {
        super::share::leave(h, "3-permanent", SystemClock.now());
    });
}

#[cfg(unix)]
#[test]
fn a_fence_request_while_the_memory_trim_window_is_open_waits_for_it() {
    let claude = super::memory_trim::Claude::new(200);
    let projects = claude.projects.path().to_str().unwrap();
    the_fence_window_waits_for(&lost(), "Claude Code only loads", |h| {
        h.run(&["memory", "follow", projects]);
    });
}

#[cfg(unix)]
#[test]
fn a_fence_request_while_the_hours_window_is_open_waits_for_it() {
    let h = lost();
    h.run(&["clients"]);
    the_fence_window_waits_for(
        &h,
        "Let brain keep track",
        super::clients::window::name_a_capture,
    );
}

/// A trim question left on screen after memory is no longer followed holds no window back once
/// it is answered.
#[cfg(unix)]
#[test]
fn an_answered_trim_window_holds_nothing_back_once_memory_is_unfollowed() {
    let claude = super::memory_trim::Claude::new(200);
    let h = lost();
    let (answer, stub) = held(&h, 1);
    let d = asking(&h, &stub);
    h.run(&["memory", "follow", claude.projects.path().to_str().unwrap()]);
    until("the trim window", || shown(&h).len() == 1, || d.stderr());
    h.run(&["memory", "unfollow"]);
    fs::write(&answer, "").unwrap();
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the fence window", || shown(&h).len() == 2, || d.stderr());
}

/// A request about a loss that came while a window was open is asked once that window closes,
/// whatever the window was answered.
#[cfg(unix)]
#[test]
fn a_request_about_a_later_loss_is_not_dropped_with_the_open_window() {
    let h = lost();
    let (answer, stub) = held(&h, 1);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('notice.fence_loss.id', 'later')",
            [],
        )
        .unwrap();
    assert!(piped(&h, &env).status.success());
    looks(&d);
    assert!(request(&h).exists(), "the request was dropped");
    fs::write(&answer, "").unwrap();
    until("the second window", || shown(&h).len() == 2, || d.stderr());
}

/// A result the store is too busy to mark is still shown, and shown again the next time.
#[cfg(unix)]
#[test]
fn a_result_that_cannot_be_marked_is_still_said() {
    let h = lost();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until(
        "the no to be kept",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    drop(d);
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store.execute_batch("BEGIN IMMEDIATE").unwrap();
    let status = typed_status(&h);
    assert!(status.contains(SAID_NO), "{status}");
    store.execute_batch("ROLLBACK").unwrap();
    let again = typed_status(&h);
    assert!(again.contains(SAID_NO), "{again}");
}

/// What comes of this request is never told in its own reply as what came of the last.
#[cfg(unix)]
#[test]
fn a_reply_never_tells_its_own_result_as_the_last() {
    let h = lost();
    let stub = window(&h, "exit 3");
    let d = asking(&h, &stub);
    let gate = h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let child = h
        .command()
        .args(["confirm", "fence_loss"])
        .env("BRAIN_TEST_DIALOG", &stub)
        .env("BRAIN_TEST_FENCE_ASKED_GATE", &gate)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = h.home.path().join("gate.waiting");
    until("the request to be left", || waiting.exists(), String::new);
    until(
        "what comes of it",
        || left_said(&h).is_some(),
        || d.stderr(),
    );
    fs::remove_file(&waiting).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!said(&out).contains("Last time"), "{}", said(&out));
}

/// Under a sandbox that hides the hardware's properties brain cannot tell what the Mac has, on
/// whatever Mac this runs on. A typed yes does not count there.
#[cfg(target_os = "macos")]
#[test]
fn a_mac_that_will_not_say_what_screen_it_has_takes_no_typed_yes() {
    let h = lost();
    let mut brain = h.command();
    brain
        .env("BRAIN_TEST_TERMINAL", "1")
        .env_remove("BRAIN_TEST_DIALOG");
    let mut boxed = std::process::Command::new("/usr/bin/sandbox-exec");
    boxed
        .args([
            "-p",
            "(version 1)(allow default)(deny iokit-get-properties)",
        ])
        .arg(brain.get_program())
        .args(["confirm", "fence_loss"])
        .current_dir(brain.get_current_dir().unwrap());
    for (name, value) in brain.get_envs() {
        match value {
            Some(value) => boxed.env(name, value),
            None => boxed.env_remove(name),
        };
    }
    let out = boxed.output().unwrap();
    assert!(!out.status.success(), "{}", said(&out));
    assert_eq!(may_record(&h), DENY, "the typed yes was taken");
}

#[cfg(unix)]
#[test]
fn where_brain_cannot_tell_of_a_screen_a_typed_yes_only_asks_and_says_why() {
    let h = lost();
    let (_answer, stub) = held(&h, 1);
    let unknown = [("BRAIN_TEST_SCREEN", "unknown")];
    let d = asking_with(&h, &stub, &unknown);
    let out = piped(
        &h,
        &[
            ("BRAIN_TEST_DIALOG", &stub),
            unknown[0],
            ("BRAIN_TEST_TERMINAL", "1"),
        ],
    );
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("could not tell"), "{}", said(&out));
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    assert_eq!(may_record(&h), DENY, "the typed yes was taken");
}

/// The caller and the daemon can be told differently, as when a monitor is unplugged between.
#[cfg(unix)]
#[test]
fn a_request_the_daemon_has_no_screen_for_is_said() {
    let h = lost();
    let stub = window(&h, "exit 0");
    let d = asking_with(&h, &stub, &[("BRAIN_TEST_SCREEN", "without")]);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("it to be kept", || left_said(&h).is_some(), || d.stderr());
    assert_eq!(left_said(&h).as_deref(), Some("not-opened"));
    assert!(shown(&h).is_empty());
}

/// A look the store fails must not lose the window that is open.
#[cfg(unix)]
#[test]
fn a_store_that_fails_a_look_keeps_the_open_window() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    store
        .execute("ALTER TABLE meta RENAME TO meta_away", [])
        .unwrap();
    fs::write(request(&h), "").unwrap();
    until(
        "the failed look",
        || d.stderr().contains("no such table: meta"),
        || d.stderr(),
    );
    store
        .execute("ALTER TABLE meta_away RENAME TO meta", [])
        .unwrap();
    looks(&d);
    assert_eq!(
        shown(&h).len(),
        1,
        "a second window opened beside the first"
    );
    fs::write(&answer, "").unwrap();
    until("the first yes", || may_record(&h) == ALLOW, || d.stderr());
}

/// An answered window holds no other back while what it came to cannot be acted on.
#[cfg(unix)]
#[test]
fn an_answered_trim_window_holds_nothing_back_while_its_state_cannot_be_read() {
    let claude = super::memory_trim::Claude::new(200);
    let h = lost();
    let (answer, stub) = held(&h, 1);
    let d = asking(&h, &stub);
    h.run(&["memory", "follow", claude.projects.path().to_str().unwrap()]);
    until("the trim window", || shown(&h).len() == 1, || d.stderr());
    fs::write(h.home.path().join("data/memory-trim.json"), "{").unwrap();
    fs::write(&answer, "").unwrap();
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the fence window", || shown(&h).len() == 2, || d.stderr());
}

/// A change of notes folder starts the daemon's service again; the open window is still the one.
#[cfg(unix)]
#[test]
fn a_window_open_across_a_change_of_notes_folder_is_still_answered() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    let env = [("BRAIN_TEST_DIALOG", stub.as_str())];
    assert!(piped(&h, &env).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    let next = tempfile::tempdir().unwrap();
    let vault = next.path().to_str().unwrap();
    h.run(&["init", "--me", "riley", "--vault", vault]);
    fs::write(next.path().join("new.md"), "a note about egrets\n").unwrap();
    until(
        "the new folder served",
        || {
            let out = h.brain().args(["search", "egrets"]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).contains("new.md")
        },
        || d.stderr(),
    );
    looks(&d);
    assert_eq!(shown(&h).len(), 1, "a second window");
    fs::write(&answer, "").unwrap();
    until("the click", || may_record(&h) == ALLOW, || d.stderr());
}

#[cfg(unix)]
#[test]
fn a_clock_set_back_does_not_stretch_the_quiet_time() {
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
    let back = at - jiff::SignedDuration::from_hours(24);
    fs::write(&clock, back.to_string()).unwrap();
    assert!(piped(&h, &env).status.success());
    until("a second window", || shown(&h).len() == 2, || d.stderr());
}

/// A yes for a loss that another has replaced counts for nothing, and the person is told.
#[cfg(unix)]
#[test]
fn a_yes_for_a_loss_since_replaced_is_said() {
    let h = lost();
    let (answer, stub) = held_window(&h);
    let d = asking(&h, &stub);
    assert!(piped(&h, &[("BRAIN_TEST_DIALOG", &stub)]).status.success());
    until("the window to open", || shown(&h).len() == 1, || d.stderr());
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("notice.fence_loss.id", "another")
        .unwrap();
    fs::write(&answer, "").unwrap();
    until(
        "it to be kept",
        || left_said(&h).is_some_and(|s| s == "replaced"),
        || d.stderr(),
    );
    assert_eq!(may_record(&h), DENY);
}
