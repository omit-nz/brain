//! `brain share`: the request a person, or their AI tool, can make, and the clearing anyone may do.

use std::fs;

#[cfg(unix)]
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::Lock;
use serde_json::{Value, json};

use crate::Home;
#[cfg(unix)]
use crate::daemon::{Daemon, until};
use crate::mcp::Mcp;

/// A home over a vault with a note in `work` and one in `other`, indexed, nothing shared.
fn two() -> Home {
    let h = Home::new();
    h.init();
    h.put("work/a.md", "quokka alpha\n");
    h.put("other/b.md", "quokka bravo\n");
    h.run(&["index"]);
    h
}

fn shared_folder(h: &Home) -> Option<String> {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap()
}

fn requests(h: &Home) -> std::path::PathBuf {
    h.home.path().join("data").join("requests")
}

fn request(h: &Home) -> Option<Value> {
    let raw = fs::read(requests(h).join("share.json")).ok()?;
    Some(serde_json::from_slice(&raw).unwrap())
}

/// `brain index` and the others hold the writer's lock too, and open no window.
#[test]
fn another_writer_is_not_read_as_the_daemon() {
    let h = two();
    let _writer = Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    let said = refused(&h, "work");
    assert!(
        said.contains("brain is not running") || said.contains("macOS only"),
        "{said}"
    );
    assert_eq!(h.json(&["status", "--json"])["daemon"], false);
}

#[cfg(unix)]
#[test]
fn a_daemon_waiting_for_a_writer_is_running() {
    let h = two();
    let _writer = Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    let d = Daemon::start_with(&h, &[]);
    until(
        "the daemon waiting",
        || d.stderr().contains("waiting for another brain writer"),
        || d.stderr(),
    );
    assert_eq!(h.json(&["status", "--json"])["daemon"], true);
    #[cfg(target_os = "macos")]
    {
        h.run(&["share", "work"]);
        assert!(request(&h).is_some());
    }
}

/// Holds the daemon's lock, as a running daemon does.
fn daemon_lock(h: &Home) -> Lock {
    Lock::acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::DAEMON_LOCK),
    )
    .unwrap()
}

/// What a refused `brain share` said.
fn refused(h: &Home, folder: &str) -> String {
    let out = h.brain().args(["share", folder]).output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{folder}: {said}");
    assert_eq!(request(h), None, "{folder} left a request");
    said
}

fn company(h: &Home) -> String {
    h.run(&["search", "--shared-only", "quokka"])
}

#[test]
fn share_off_clears_at_once_with_no_daemon() {
    let h = two();
    h.share(Some("work"));
    assert!(company(&h).contains("work/a.md"));
    fs::create_dir_all(requests(&h)).unwrap();
    fs::write(requests(&h).join("share.json"), "{}").unwrap();
    let ran = h.home.path().join("window-ran");
    let mut off = h.brain();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let stub = h.home.path().join("window");
        fs::write(&stub, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        off.env("BRAIN_TEST_DIALOG", stub);
    }
    let out = off.args(["share", "off"]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "nothing is shared\n"
    );
    assert_eq!(shared_folder(&h), None);
    assert!(!company(&h).contains("work/a.md"));
    assert!(!requests(&h).join("share.json").exists());
    assert!(!ran.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn share_says_to_start_the_daemon() {
    let h = two();
    let said = refused(&h, "work");
    assert!(said.contains("brain is not running"), "{said}");
    assert!(said.contains("`brain start`"), "{said}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn share_outside_macos_says_so() {
    let h = two();
    let _daemon = daemon_lock(&h);
    let said = refused(&h, "work");
    assert!(said.contains("macOS only"), "{said}");
}

#[test]
fn share_refusal_does_not_echo_raw_input() {
    let h = two();
    let said = refused(&h, "no\u{1b}[31m\nbrain: shared");
    assert!(!said.contains('\u{1b}'), "{said:?}");
    assert_eq!(said.lines().count(), 1, "{said:?}");
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "no\u{1b}[31m</note>"}));
    assert!(err, "{reply}");
    assert!(reply.contains("is not a folder in your notes"), "{reply}");
    assert!(reply.contains("&lt;/note&gt;"), "{reply}");
    assert!(
        !reply.contains('\u{1b}') && !reply.contains("</note>"),
        "{reply:?}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn share_stores_the_folder_as_the_disk_spells_it() {
    let h = two();
    h.put("Notes/Deep/c.md", "quokka\n");
    let _daemon = daemon_lock(&h);
    let absolute = h.vault.path().join("Notes");
    for (typed, spelled) in [
        ("./Notes/", "Notes"),
        ("Notes", "Notes"),
        ("NOTES", "Notes"),
        (absolute.to_str().unwrap(), "Notes"),
        ("notes/deep", "Notes/Deep"),
        (".", ""),
    ] {
        let out = h.run(&["share", typed]);
        assert!(out.contains("nothing is shared until you say yes"), "{out}");
        let held = request(&h).unwrap();
        assert_eq!(held["folder"], spelled, "{typed}");
        held["at"]
            .as_str()
            .unwrap()
            .parse::<jiff::Timestamp>()
            .unwrap();
    }
    assert_eq!(shared_folder(&h), None);
}

#[test]
fn share_refuses_a_folder_outside_the_vault() {
    let h = two();
    let _daemon = daemon_lock(&h);
    let outside = tempfile::tempdir().unwrap();
    for typed in ["../x", "work/../..", outside.path().to_str().unwrap()] {
        let said = refused(&h, typed);
        assert!(said.contains("is not inside your notes folder"), "{said}");
    }
    for typed in ["nowhere", "work/a.md"] {
        let said = refused(&h, typed);
        assert!(said.contains("is not a folder"), "{said}");
    }
}

#[cfg(unix)]
#[test]
fn share_refuses_a_folder_reached_through_a_link() {
    let h = two();
    h.put("work/sub/c.md", "quokka\n");
    std::os::unix::fs::symlink(h.vault.path().join("work"), h.vault.path().join("linked")).unwrap();
    let _daemon = daemon_lock(&h);
    for typed in ["linked", "linked/sub"] {
        let said = refused(&h, typed);
        assert!(said.contains("reached through a link"), "{said}");
    }
}

#[test]
fn share_refuses_a_folder_that_is_never_shared() {
    let h = two();
    for rel in [
        "private/x.md",
        "a/inbox/y.md",
        "0-inbox/z.md",
        "saved/in/w.md",
    ] {
        h.put(rel, "quokka\n");
    }
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE vaults SET save_folder = 'saved'", [])
        .unwrap();
    let _daemon = daemon_lock(&h);
    for typed in ["private", "a/inbox", "0-inbox"] {
        let said = refused(&h, typed);
        assert!(said.contains("is always private"), "{said}");
    }
    for typed in ["saved", "saved/in", "SAVED"] {
        if h.vault.path().join(typed).is_dir() {
            let said = refused(&h, typed);
            assert!(said.contains("where brain saves"), "{said}");
        }
    }
}

#[test]
fn a_shared_folder_that_goes_missing_shares_nothing_and_status_says_so() {
    let h = two();
    assert!(
        h.run(&["status"])
            .contains("shared folder: none, nothing is shared")
    );
    assert_eq!(h.json(&["status", "--json"])["shared_folder"], Value::Null);
    h.share(Some("work"));
    assert!(h.run(&["status"]).contains("shared folder: work\n"));
    assert_eq!(h.json(&["status", "--json"])["shared_folder"], "work");
    h.share(Some(""));
    assert!(
        h.run(&["status"])
            .contains("shared folder: the whole notes folder\n")
    );
    h.share(Some("work"));
    fs::rename(h.vault.path().join("work"), h.vault.path().join("work2")).unwrap();
    h.run(&["index"]);
    assert!(!company(&h).contains("a.md"));
    let status = h.run(&["status"]);
    assert!(
        status.contains("shared folder: work is not there, so nothing is shared"),
        "{status}"
    );
}

#[test]
fn status_says_a_shared_folder_renamed_in_case_alone_is_not_there() {
    let h = two();
    h.share(Some("work"));
    fs::rename(h.vault.path().join("work"), h.vault.path().join("Work")).unwrap();
    h.run(&["index"]);
    assert!(!company(&h).contains("a.md"));
    let status = h.run(&["status"]);
    assert!(
        status.contains("shared folder: work is not there, so nothing is shared"),
        "{status}"
    );
}

#[test]
fn status_and_the_next_ask_say_a_window_that_did_not_work() {
    let h = two();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: no screen to ask on")
        .unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("the last window did not work: no screen to ask on"),
        "{status}"
    );
    let _daemon = daemon_lock(&h);
    let out = h.brain().args(["share", "work"]).output().unwrap();
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("the last window did not work: no screen to ask on"),
        "{said}"
    );
}

/// A stand-in for the system window: it adds the title, text and button of each run to `shown`,
/// on one line, then runs `then`.
#[cfg(unix)]
fn window(h: &Home, then: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let stub = h.home.path().join("window");
    let shown = h.home.path().join("shown");
    let record = r#"printf 'run|%s\n' "$(printf '%s|%s|%s' "$1" "$2" "$3" | tr '\n' ' ')""#;
    fs::write(
        &stub,
        format!("#!/bin/sh\n{record} >> '{}'\n{then}\n", shown.display()),
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    stub.to_str().unwrap().to_string()
}

/// A window that says yes once the file returned is there, and waits half a minute for it at most.
#[cfg(unix)]
fn held_window(h: &Home) -> (std::path::PathBuf, String) {
    let gate = h.home.path().join("answer");
    let then = format!(
        "n=0; while [ ! -f '{}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done; exit 0",
        gate.display()
    );
    (gate, window(h, &then))
}

#[cfg(unix)]
fn shown(h: &Home) -> Vec<String> {
    fs::read_to_string(h.home.path().join("shown"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
fn asking(h: &Home, stub: &str, more: &[(&str, &str)]) -> Daemon {
    let mut env = vec![
        ("BRAIN_TEST_DIALOG", stub),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ];
    env.extend(more);
    Daemon::start_with(h, &env)
}

/// Leaves `raw` where `brain share` leaves its request, whole, as it writes it.
#[cfg(unix)]
fn leave_raw(h: &Home, raw: &str) {
    fs::create_dir_all(requests(h)).unwrap();
    let tmp = requests(h).join("tmp");
    fs::write(&tmp, raw).unwrap();
    fs::rename(tmp, requests(h).join("share.json")).unwrap();
}

/// A request as `brain share` writes it for this home's notes folder, asked at `at`.
#[cfg(unix)]
fn leave(h: &Home, folder: &str, at: jiff::Timestamp) {
    leave_for(h, h.vault.path(), folder, at);
}

#[cfg(unix)]
fn leave_for(h: &Home, vault: &std::path::Path, folder: &str, at: jiff::Timestamp) {
    let offs: u64 = brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .meta("share.offs")
        .unwrap()
        .map_or(0, |n| n.parse().unwrap());
    let vault = vault.canonicalize().unwrap();
    let request = json!({"vault": vault, "folder": folder, "at": at, "offs": offs});
    leave_raw(h, &request.to_string());
}

#[cfg(unix)]
fn result(h: &Home) -> String {
    brain_index::store::Store::open(&h.home.path().join("data"))
        .ok()
        .and_then(|s| s.meta("share.result").unwrap())
        .unwrap_or_default()
}

#[cfg(unix)]
fn wait_result(h: &Home, d: &Daemon, outcome: &str) {
    until(
        &format!("a window answered {outcome}"),
        || result(h).starts_with(outcome),
        || d.stderr(),
    );
}

#[cfg(unix)]
fn wait_said(d: &Daemon, what: &str) {
    until(what, || d.stderr().contains(what), || d.stderr());
}

/// Asks as a person does: through the command, which is macOS only.
#[cfg(target_os = "macos")]
fn share_when_up(h: &Home, d: &Daemon, folder: &str) {
    d.wait_for_passes(1);
    h.run(&["share", folder]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_confirmed_share_sets_the_folder() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    share_when_up(&h, &d, "work");
    wait_result(&h, &d, "yes");
    assert_eq!(shared_folder(&h).as_deref(), Some("work"));
    let found = company(&h);
    assert!(found.contains("work/a.md"), "{found}");
    assert!(!found.contains("other/b.md"), "{found}");
}

#[cfg(unix)]
#[test]
fn the_window_says_how_many_notes_will_be_shared() {
    let h = two();
    h.put("work/c.md", "quokka charlie\n");
    h.put("work/private/p.md", "quokka\n");
    h.put("work/d.md", "---\nvisibility: private\n---\nquokka\n");
    h.run(&["index"]);
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "no");
    let said = &shown(&h)[0];
    assert!(said.starts_with("run|Share these notes?|"), "{said}");
    assert!(said.contains("2 notes in \"work\""), "{said}");
    assert!(said.contains("private"), "{said}");
    assert!(said.contains("search_company"), "{said}");
    assert!(said.ends_with("|Share"), "{said}");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn the_window_names_the_whole_notes_folder_and_one_note() {
    let h = Home::new();
    h.init();
    h.put("a.md", "quokka\n");
    h.run(&["index"]);
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    leave(&h, "", SystemClock.now());
    wait_result(&h, &d, "yes");
    let said = &shown(&h)[0];
    assert!(said.contains("1 note in your whole notes folder"), "{said}");
    assert_eq!(shared_folder(&h).as_deref(), Some(""));
}

#[cfg(target_os = "macos")]
#[test]
fn a_share_asked_with_no_daemon_leaves_an_earlier_grant() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "yes");
    drop(d);
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "other"}));
    assert!(err, "{reply}");
    assert!(reply.contains("what is shared has not changed"), "{reply}");
    assert_eq!(shared_folder(&h).as_deref(), Some("work"));
    assert!(company(&h).contains("work/a.md"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_session_cannot_grant_a_share() {
    let h = two();
    h.install();
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "work"}));
    assert!(err, "{reply}");
    assert_eq!(
        reply,
        format!(
            "brain's background updating is not running, so it cannot ask them on their screen, \
             and what is shared has not changed. Say so in plain words. {}",
            super::record::stopped_tail()
        )
    );
    assert_eq!(request(&h), None);
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    d.wait_for_passes(1);
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "work"}));
    assert!(!err, "{reply}");
    assert!(reply.contains("in a window on your screen"), "{reply}");
    assert!(
        reply.contains("nothing is shared until you say yes"),
        "{reply}"
    );
    wait_result(&h, &d, "no");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(target_os = "macos")]
#[test]
fn a_long_window_failure_does_not_flood_a_session() {
    let h = two();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", &format!("failed: {}", "<".repeat(100_000)))
        .unwrap();
    let _daemon = daemon_lock(&h);
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "work"}));
    assert!(!err, "{reply}");
    assert!(reply.len() < 3_000, "{} bytes", reply.len());
    assert!(
        reply.ends_with("nothing is shared until you say yes"),
        "{reply}"
    );
}

#[test]
fn a_session_can_stop_sharing_at_once() {
    let h = two();
    h.share(Some("work"));
    let (reply, err) = Mcp::start(&h).text("share_off", json!({}));
    assert!(!err, "{reply}");
    assert_eq!(reply, "nothing is shared");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_yes_after_share_off_is_ignored() {
    let h = two();
    let (gate, stub) = held_window(&h);
    let d = asking(&h, &stub, &[]);
    leave(&h, "work", SystemClock.now());
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    h.run(&["share", "off"]);
    fs::write(gate, "").unwrap();
    wait_result(&h, &d, "no");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_killed_daemon_leaves_nothing_shared() {
    let h = two();
    let d = asking(&h, &window(&h, "exec sleep 20"), &[]);
    leave(&h, "work", SystemClock.now());
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    drop(d);
    assert_eq!(shared_folder(&h), None);
    assert!(!requests(&h).join("share.json").exists());
    assert!(!requests(&h).join("share.taking").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_window_that_fails_is_said_to_the_person() {
    let h = two();
    let d = asking(&h, &window(&h, "echo boom >&2; exit 2"), &[]);
    share_when_up(&h, &d, "work");
    wait_result(&h, &d, "failed: ");
    for _ in 0..2 {
        let status = h.run(&["status"]);
        assert!(
            status.contains("the last window did not work: "),
            "{status}"
        );
        assert!(status.contains("boom"), "{status}");
        let before = result(&h);
        let said = h.run(&["share", "work"]);
        assert!(said.contains("the last window did not work: "), "{said}");
        until("the next window", || result(&h) != before, || d.stderr());
    }
    let (reply, err) = Mcp::start(&h).text("share", json!({"folder": "work"}));
    assert!(!err, "{reply}");
    assert!(
        reply.starts_with("the last window did not work: "),
        "{reply}"
    );
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_malformed_request_opens_no_window() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    let no_folder = json!({"at": SystemClock.now()}).to_string();
    for (n, raw) in ["{", no_folder.as_str()].into_iter().enumerate() {
        leave_raw(&h, raw);
        until(
            "the refusal",
            || d.stderr().matches("could not be read").count() > n,
            || d.stderr(),
        );
        assert!(!requests(&h).join("share.json").exists());
    }
    assert_eq!(shown(&h), Vec::<String>::new());
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_request_naming_a_folder_the_daemon_refuses_opens_no_window() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    leave(&h, "../..", SystemClock.now());
    wait_result(&h, &d, "failed: ");
    wait_said(&d, "is not inside your notes folder");
    assert_eq!(shown(&h), Vec::<String>::new());
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_request_from_the_future_is_dropped() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    let later = SystemClock.now() + jiff::SignedDuration::from_hours(1);
    leave(&h, "work", later);
    wait_said(&d, "from the future");
    assert!(!requests(&h).join("share.json").exists());
    assert_eq!(shown(&h), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_stale_request_opens_no_window() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    let old = SystemClock.now() - jiff::SignedDuration::from_mins(11);
    leave(&h, "work", old);
    wait_said(&d, "too old");
    assert!(!requests(&h).join("share.json").exists());
    assert_eq!(shown(&h), Vec::<String>::new());
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_second_ask_during_the_read_is_not_lost() {
    let h = two();
    let gate = h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = asking(
        &h,
        &window(&h, "exit 1"),
        &[("BRAIN_TEST_SHARE_GATE", gate.to_str().unwrap())],
    );
    leave(&h, "work", SystemClock.now());
    until("the held read", || waiting.exists(), || d.stderr());
    leave(&h, "other", SystemClock.now());
    fs::remove_file(&waiting).unwrap();
    until("both windows", || shown(&h).len() == 2, || d.stderr());
    let shown = shown(&h);
    assert!(shown[0].contains("\"work\""), "{shown:?}");
    assert!(shown[1].contains("\"other\""), "{shown:?}");
}

#[cfg(unix)]
#[test]
fn one_request_opens_one_window() {
    let h = two();
    let (gate, stub) = held_window(&h);
    let d = asking(&h, &stub, &[]);
    leave(&h, "work", SystemClock.now());
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    leave(&h, "other", SystemClock.now());
    // Twenty polls with the first window still open.
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(shown(&h).len(), 1, "{:?}", shown(&h));
    fs::write(gate, "").unwrap();
    until(
        "the second yes",
        || shared_folder(&h).as_deref() == Some("other"),
        || d.stderr(),
    );
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(shown(&h).len(), 2, "{:?}", shown(&h));
    assert!(!requests(&h).join("share.json").exists());
}

#[cfg(unix)]
#[test]
fn a_request_left_for_another_notes_folder_opens_no_window() {
    let h = two();
    let other = tempfile::tempdir().unwrap();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    d.wait_for_passes(1);
    leave_for(&h, other.path(), "work", SystemClock.now());
    wait_result(&h, &d, "failed: ");
    wait_said(&d, "another notes folder");
    assert_eq!(shown(&h), Vec::<String>::new());
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_request_half_taken_when_brain_stopped_is_cleared_and_said() {
    let h = two();
    fs::create_dir_all(requests(&h)).unwrap();
    fs::write(requests(&h).join("share.taking"), "{}").unwrap();
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    wait_said(&d, "was lost");
    assert!(!requests(&h).join("share.taking").exists());
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "no");
    assert_eq!(shown(&h).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_request_taken_and_open_when_brain_stopped_is_said_lost_once() {
    let h = two();
    let gate = h.home.path().join("open-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let stub = window(&h, "exit 1");
    let d = asking(
        &h,
        &stub,
        &[("BRAIN_TEST_SHARE_OPEN_GATE", gate.to_str().unwrap())],
    );
    leave(&h, "work", SystemClock.now());
    // The window is on record as open and the request is still taken: stop here.
    until("the held open", || waiting.exists(), || d.stderr());
    drop(d);
    let d = asking(&h, &stub, &[]);
    wait_said(&d, "was lost when brain stopped");
    d.wait_for_passes(1);
    assert!(!d.stderr().contains("left unanswered"), "{}", d.stderr());
    assert!(shown(&h).is_empty(), "{:?}", shown(&h));
    let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
    assert_eq!(store.meta("share.open").unwrap().unwrap_or_default(), "");
    assert!(result(&h).starts_with("failed: "), "{}", result(&h));
}

#[cfg(unix)]
#[test]
fn what_came_of_a_request_is_kept_before_it_is_said() {
    let h = two();
    // The record is refused, and the refusal is said where the write is made.
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON meta WHEN NEW.key = 'share.result'
             BEGIN SELECT RAISE(ABORT, 'record refused'); END",
        )
        .unwrap();
    fs::create_dir_all(requests(&h)).unwrap();
    fs::write(requests(&h).join("share.taking"), "{}").unwrap();
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    wait_said(&d, "was lost");
    let said = d.stderr();
    let (before, _) = said.split_once("was lost").unwrap();
    assert!(before.contains("record refused"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_dropped_request_says_why_even_when_it_cannot_be_cleared_away() {
    use std::os::unix::fs::PermissionsExt;
    let h = two();
    let gate = h.home.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = asking(
        &h,
        &window(&h, "exit 1"),
        &[("BRAIN_TEST_SHARE_GATE", gate.to_str().unwrap())],
    );
    let old = SystemClock.now() - jiff::SignedDuration::from_hours(48);
    leave(&h, "work", old);
    until("the held read", || waiting.exists(), || d.stderr());
    // Taken already, so only clearing it away is refused.
    fs::set_permissions(requests(&h), fs::Permissions::from_mode(0o555)).unwrap();
    fs::remove_file(&waiting).unwrap();
    wait_said(&d, "too old");
    fs::set_permissions(requests(&h), fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_request_that_cannot_be_released_after_its_window_opened_is_said_twice() {
    use std::os::unix::fs::PermissionsExt;
    let h = two();
    let gate = h.home.path().join("open-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let stub = window(&h, "exit 1");
    let d = asking(
        &h,
        &stub,
        &[("BRAIN_TEST_SHARE_OPEN_GATE", gate.to_str().unwrap())],
    );
    leave(&h, "work", SystemClock.now());
    until("the held open", || waiting.exists(), || d.stderr());
    // Decided: the failure to release is said now and the request is said lost next serve, two
    // true messages, since saying it once would take a state of its own.
    fs::set_permissions(requests(&h), fs::Permissions::from_mode(0o555)).unwrap();
    fs::remove_file(&waiting).unwrap();
    wait_said(&d, "Permission denied");
    fs::set_permissions(requests(&h), fs::Permissions::from_mode(0o755)).unwrap();
    drop(d);
    let d = asking(&h, &stub, &[]);
    wait_said(&d, "was lost when brain stopped");
}

#[cfg(unix)]
#[test]
fn a_folder_where_a_request_goes_does_not_stop_sharing() {
    let h = two();
    fs::create_dir_all(requests(&h).join("share.json").join("in")).unwrap();
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    until(
        "the folder cleared",
        || !requests(&h).join("share.json").exists() && !requests(&h).join("share.taking").exists(),
        || d.stderr(),
    );
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "no");
    assert_eq!(shown(&h).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_window_left_unanswered_is_said_after_a_restart() {
    let h = two();
    let stub = window(&h, "exec sleep 20");
    let d = asking(&h, &stub, &[]);
    leave(&h, "work", SystemClock.now());
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    drop(d);
    let d = asking(&h, &stub, &[]);
    wait_result(&h, &d, "failed: ");
    wait_said(&d, "left unanswered");
    assert!(result(&h).contains("ask again"), "{}", result(&h));
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn an_answered_window_is_not_said_as_unanswered_after_a_restart() {
    let h = two();
    let stub = window(&h, "exit 1");
    let d = asking(&h, &stub, &[]);
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "no");
    drop(d);
    let d = asking(&h, &stub, &[]);
    d.wait_for_passes(1);
    assert!(result(&h).starts_with("no"), "{}", result(&h));
}

#[test]
fn share_off_stops_sharing_of_every_notes_folder() {
    let h = two();
    h.share(Some("work"));
    let other = tempfile::tempdir().unwrap();
    h.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        other.path().to_str().unwrap(),
    ]);
    assert_eq!(h.run(&["share", "off"]), "nothing is shared\n");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn a_yes_after_share_off_is_ignored_though_the_clock_went_back() {
    let h = two();
    let (gate, stub) = held_window(&h);
    let d = asking(&h, &stub, &[]);
    leave(&h, "work", SystemClock.now());
    until("the window", || !shown(&h).is_empty(), || d.stderr());
    let earlier = (SystemClock.now() - jiff::SignedDuration::from_mins(2)).to_string();
    h.run(&["--now", &earlier, "share", "off"]);
    fs::write(gate, "").unwrap();
    wait_result(&h, &d, "no");
    assert_eq!(shared_folder(&h), None);
}

#[cfg(unix)]
#[test]
fn the_window_counts_notes_saved_just_before_the_ask() {
    let h = two();
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    d.wait_for_passes(1);
    for n in 0..5 {
        h.put(&format!("work/new-{n}.md"), "quokka\n");
    }
    leave(&h, "work", SystemClock.now());
    wait_result(&h, &d, "no");
    let said = &shown(&h)[0];
    assert!(said.contains("6 notes in \"work\""), "{said}");
}

#[cfg(unix)]
#[test]
fn a_request_over_a_link_left_where_the_folder_was_opens_no_window() {
    let h = two();
    let root = h.vault.path().canonicalize().unwrap();
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    d.wait_for_passes(1);
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir(elsewhere.path().join("work")).unwrap();
    fs::remove_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), &root).unwrap();
    let request = json!({"vault": root, "folder": "work", "at": SystemClock.now(), "offs": 0});
    leave_raw(&h, &request.to_string());
    wait_result(&h, &d, "failed");
    assert!(result(&h).contains("is not there"), "{}", result(&h));
    assert_eq!(shown(&h), Vec::<String>::new());
}

/// The floor may be set after `brain share` checked for one, or anything may write the request.
#[cfg(unix)]
#[test]
fn a_request_for_a_floored_folder_opens_no_window() {
    let h = Home::with_floors();
    h.init();
    h.put("retainers/fees.md", "quokka fees\n");
    h.put("suppliers/roses.md", "quokka roses\n");
    h.run(&["index"]);
    let gate = [("BRAIN_FLOORS_ON", "1")];
    let d = asking(&h, &window(&h, "exit 0"), &gate);
    d.wait_for_passes(1);
    h.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    leave(&h, "retainers", SystemClock.now());
    wait_result(&h, &d, "failed: ");
    // Any caller may be told how the last window ended, so it names no folder and no floor.
    let kept = result(&h);
    assert!(
        kept.contains("never shared") && !kept.contains("retainers") && !kept.contains("floor"),
        "{kept}"
    );
    assert_eq!(shown(&h), Vec::<String>::new());
    assert_eq!(shared_folder(&h), None);
}

/// A folder that opens but does not list cannot say how it spells a name in it, so whether the
/// name is floored is unknown: what is there answers as what is not.
#[cfg(unix)]
#[test]
fn a_name_whose_spelling_the_disk_cannot_say_is_a_missing_one() {
    use std::os::unix::fs::PermissionsExt;
    let h = two();
    h.put("suppliers/rates/a.md", "quokka\n");
    h.put("suppliers/prices", "not a folder\n");
    let desk = h.vault.path().join("suppliers");
    std::os::unix::fs::symlink(desk.join("rates"), desk.join("alias")).unwrap();
    let mode = |m| fs::set_permissions(&desk, fs::Permissions::from_mode(m)).unwrap();
    mode(0o111);
    let told = |name: &str| {
        let out = h
            .brain()
            .args(["share", &format!("suppliers/{name}")])
            .output()
            .unwrap();
        String::from_utf8(out.stderr).unwrap().replace(name, "X")
    };
    let answers = ["rates", "prices", "alias", "gone"].map(told);
    mode(0o755);
    assert!(answers.iter().all(|a| *a == answers[3]), "{answers:?}");
}
