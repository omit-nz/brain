//! Past sessions: what is read, when, and that off, pause, a left out folder and the key check
//! hold. Every session here is invented, under the test's own home folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_platform::clock::{Clock, SystemClock};
use serde_json::{Value, json};

use super::Home;
use super::daemon::{Daemon, until};
use super::import::link_dir;

/// A minute, an hour, a day.
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

pub(crate) fn projects(h: &Home) -> PathBuf {
    h.user.path().join(".claude").join("projects")
}

pub(crate) fn ago(seconds: i64) -> jiff::Timestamp {
    SystemClock
        .now()
        .checked_sub(jiff::SignedDuration::from_secs(seconds))
        .unwrap()
}

/// A question and its answer as Claude Code records them, said `at`.
pub(crate) fn turn(
    session: &str,
    uuid: &str,
    cwd: &str,
    at: jiff::Timestamp,
    q: &str,
    a: &str,
) -> String {
    let record = |kind: &str, uuid: String, content: Value| {
        json!({
            "type": kind, "uuid": uuid, "sessionId": session, "timestamp": at.to_string(),
            "cwd": cwd, "isSidechain": false,
            "message": {"role": kind, "content": content}
        })
    };
    let asked = record("user", format!("{uuid}-q"), json!(q));
    let said = record(
        "assistant",
        format!("{uuid}-a"),
        json!([{"type": "text", "text": a}]),
    );
    format!("{asked}\n{said}\n")
}

/// How long ago `path` last changed, as the pass sees it.
fn settle(path: &Path, seconds: u64) {
    let at: SystemTime = SystemClock
        .now()
        .checked_sub(jiff::SignedDuration::from_secs(seconds as i64))
        .unwrap()
        .into();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// Writes `<projects>/<folder>/<name>.jsonl`, last changed an hour ago.
pub(crate) fn session(h: &Home, folder: &str, name: &str, text: &str) -> PathBuf {
    let path = projects(h).join(folder).join(format!("{name}.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    settle(&path, HOUR as u64);
    path
}

/// `/work/<name>` as this system writes a full path, so a folder named to a command is the one
/// a session records.
pub(crate) fn work(name: &str) -> String {
    match cfg!(windows) {
        true => format!(r"C:\work\{name}"),
        false => format!("/work/{name}"),
    }
}

/// Takes away, or gives back, the right to open `path`, where a system has one to take.
fn shut(path: &Path, closed: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if closed { 0o000 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = (path, closed);
}

fn glaze(session: &str, word: &str) -> String {
    turn(
        session,
        &format!("{session}-{word}"),
        "/work/kiln",
        ago(HOUR),
        &format!("where is the {word} glaze"),
        "on the top shelf",
    )
}

fn found(h: &Home, query: &str) -> String {
    h.run(&["transcripts", "search", query])
}

fn sessions_json(h: &Home) -> Value {
    h.json(&["status", "--json"])["sessions"].clone()
}

fn ready() -> Home {
    let h = Home::new();
    h.init();
    h.run(&["transcripts", "on"]);
    h
}

/// Every file under `root`, with its bytes and when it last changed.
fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let changed = fs::metadata(&path).unwrap().modified().unwrap();
                out.push((path.clone(), fs::read(&path).unwrap(), changed));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_pass_reads_no_session_until_switched_on() {
    let h = Home::new();
    h.init();
    let path = session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    // Off, no file is opened: one that could not be would be named.
    shut(&path, true);
    let said = h.run(&["transcripts", "run"]);
    assert!(!said.contains("s1.jsonl"), "{said}");
    shut(&path, false);
    assert!(!found(&h, "celadon").contains("top shelf"));
    assert_eq!(sessions_json(&h)["reading"], "off");
    let said = h.run(&["transcripts", "on"]);
    assert!(said.contains("best effort"), "{said}");
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("1 exchange"), "{said}");
    assert!(found(&h, "celadon").contains("top shelf"));
}

#[test]
fn a_session_is_read_once_it_is_quiet() {
    let h = ready();
    let path = session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    settle(&path, 9 * MINUTE as u64);
    h.run(&["transcripts", "run"]);
    assert!(!found(&h, "celadon").contains("top shelf"));
    settle(&path, 11 * MINUTE as u64);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
    // An answer appended later is there once the file is quiet again.
    let more = glaze("s1", "tenmoku");
    fs::write(&path, format!("{}{more}", glaze("s1", "celadon"))).unwrap();
    h.run(&["transcripts", "run"]);
    assert!(!found(&h, "tenmoku").contains("top shelf"));
    settle(&path, 11 * MINUTE as u64);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "tenmoku").contains("top shelf"));
    // A file last changed before the window is not opened, whatever it holds.
    let old = session(&h, "-work-kiln", "s2", &glaze("s2", "shino"));
    settle(&old, 91 * DAY as u64);
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("read 0 session files"), "{said}");
}

#[test]
fn a_linked_session_is_not_read() {
    let h = ready();
    let elsewhere = tempfile::tempdir().unwrap();
    let away = elsewhere.path().join("away");
    fs::create_dir_all(&away).unwrap();
    fs::write(away.join("s2.jsonl"), glaze("s2", "tenmoku")).unwrap();
    settle(&away.join("s2.jsonl"), HOUR as u64);
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    link_dir(&away, &projects(&h).join("-linked"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        away.join("s2.jsonl"),
        projects(&h).join("-work-kiln").join("s2.jsonl"),
    )
    .unwrap();
    // An hour on, so the link itself is as quiet as the file it names.
    let later = ago(-HOUR).to_string();
    let said = h.run(&["--now", &later, "transcripts", "run"]);
    assert!(said.contains("read 1 session file:"), "{said}");
    assert!(found(&h, "celadon").contains("top shelf"));
    assert!(!found(&h, "tenmoku").contains("top shelf"));
}

#[test]
fn a_nested_agent_file_is_read_only_once_ticked() {
    let h = ready();
    // A sidechain record in the session's own file waits for the tick too.
    let aside = glaze("s1", "shino").replace("\"isSidechain\":false", "\"isSidechain\":true");
    let main = format!("{}{aside}", glaze("s1", "celadon"));
    session(&h, "-work-kiln", "s1", &main);
    let nested = projects(&h).join("-work-kiln/s1/subagents/agent-1.jsonl");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fs::write(&nested, glaze("s1", "tenmoku")).unwrap();
    settle(&nested, HOUR as u64);
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("read 1 session file:"), "{said}");
    assert!(!found(&h, "tenmoku").contains("top shelf"));
    assert!(!found(&h, "shino").contains("top shelf"));
    let said = h.run(&["transcripts", "status"]);
    assert!(said.contains("1 agent file"), "{said}");
    h.run(&["transcripts", "agents", "on"]);
    h.run(&["transcripts", "run"]);
    let hits = found(&h, "tenmoku");
    assert!(
        hits.contains("tenmoku") && hits.contains("(agent)"),
        "{hits}"
    );
    assert!(found(&h, "shino").contains("(agent)"));
    h.run(&["transcripts", "agents", "off"]);
    assert!(!found(&h, "tenmoku").contains("top shelf"));
    assert!(found(&h, "celadon").contains("top shelf"));
}

#[test]
fn a_left_out_project_is_not_read() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let real = work.path().canonicalize().unwrap();
    let kiln = real.join("kiln");
    let worktree = kiln.join(".claude/worktrees/a");
    fs::create_dir_all(&worktree).unwrap();
    let said = turn(
        "s1",
        "u1",
        &worktree.display().to_string(),
        ago(HOUR),
        "where is the celadon glaze",
        "on the top shelf",
    );
    session(&h, "-kiln", "s1", &said);
    session(&h, "-loom", "s2", &glaze("s2", "tenmoku"));
    // Named by way of a link, it is still the folder the sessions name.
    let by_link = real.join("by-link");
    link_dir(&kiln, &by_link);
    h.run(&["transcripts", "skip", &by_link.display().to_string()]);
    h.run(&["transcripts", "run"]);
    assert!(!found(&h, "celadon").contains("top shelf"));
    assert!(found(&h, "tenmoku").contains("top shelf"));
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("left out"), "{status}");
    h.run(&["transcripts", "unskip", &by_link.display().to_string()]);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
}

#[test]
fn a_paused_pass_reads_nothing_and_still_prunes() {
    let h = ready();
    let old = turn(
        "s1",
        "u1",
        "/work/kiln",
        ago(30 * DAY),
        "where is the celadon glaze",
        "on the top shelf",
    );
    session(&h, "-work-kiln", "s1", &old);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
    h.run(&["transcripts", "pause"]);
    h.run(&["transcripts", "keep", "7"]);
    session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
    h.run(&["transcripts", "run"]);
    assert!(!found(&h, "celadon").contains("top shelf"), "not pruned");
    assert!(
        !found(&h, "tenmoku").contains("top shelf"),
        "read while paused"
    );
    assert_eq!(sessions_json(&h)["reading"], "paused");
    h.run(&["transcripts", "resume"]);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "tenmoku").contains("top shelf"));
}

#[test]
fn a_pass_changes_nothing_under_the_projects_folder() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let before = tree(&projects(&h));
    h.run(&["transcripts", "agents", "on"]);
    h.run(&["transcripts", "run"]);
    assert_eq!(tree(&projects(&h)), before);
}

#[test]
fn a_pass_adds_no_note_and_no_index_row() {
    let h = ready();
    h.run(&["index"]);
    let vault = tree(h.vault.path());
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    h.run(&["index"]);
    assert_eq!(h.json(&["status", "--json"])["notes"], 0);
    assert_eq!(tree(h.vault.path()), vault);
    assert!(!h.run(&["search", "celadon"]).contains("top shelf"));
}

#[cfg(unix)]
#[test]
fn one_unreadable_file_never_stops_the_pass() {
    use std::os::unix::fs::PermissionsExt;
    let h = ready();
    let shut = session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    // One still changing, which is not due and not counted.
    settle(&session(&h, "-work-kiln", "s3", &glaze("s3", "shino")), 0);
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&shut).is_ok() {
        return; // root reads it anyway
    }
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("s2.jsonl"), "{said}");
    // Neither is left to read, so nothing waits on them.
    assert!(said.contains("0 still to read"), "{said}");
    assert!(found(&h, "celadon").contains("top shelf"));
    // The daemon tries it at each pass and says so once.
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "100")]);
    until(
        "the failure said",
        || d.stderr().contains("s2.jsonl"),
        || d.stderr(),
    );
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(d.stderr().matches("s2.jsonl").count(), 1, "{}", d.stderr());
}

#[test]
fn a_key_is_never_in_the_store() {
    let h = ready();
    let key = "q7".repeat(6);
    for (name, word) in [("s1", "celadon"), ("s2", "tenmoku")] {
        let said = turn(
            name,
            name,
            "/work/kiln",
            ago(HOUR),
            &format!("the {word} login is password={key}"),
            "noted",
        );
        session(
            &h,
            "-work-kiln",
            name,
            &format!("{said}{}", glaze(name, word)),
        );
    }
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
    for file in ["transcripts.db", "transcripts.db-wal"] {
        let bytes = fs::read(h.home.path().join("data").join(file)).unwrap_or_default();
        assert!(
            !bytes.windows(key.len()).any(|w| w == key.as_bytes()),
            "{file} holds the key"
        );
    }
    assert_eq!(sessions_json(&h)["withheld"], 2);
}

#[test]
fn a_garbage_store_is_named_and_notes_still_answer() {
    let h = Home::new();
    h.init();
    fs::write(
        h.vault.path().join("kiln.md"),
        "the kiln log is by the door\n",
    )
    .unwrap();
    h.run(&["index"]);
    fs::create_dir_all(h.home.path().join("data")).unwrap();
    fs::write(
        h.home.path().join("data/transcripts.db"),
        "not a database".repeat(300),
    )
    .unwrap();
    let status = h.run(&["status"]);
    assert!(status.contains("brain transcripts reset"), "{status}");
    assert!(h.run(&["search", "kiln log"]).contains("kiln.md"));
    assert!(sessions_json(&h)["unreadable"].is_string());
    let said = h.run(&["transcripts", "reset"]);
    assert!(said.contains("off"), "{said}");
    assert_eq!(sessions_json(&h)["reading"], "off");
    // The old file is moved aside, not removed.
    let kept = fs::read_dir(h.home.path().join("data"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| fs::read(e.path()).is_ok_and(|b| b.starts_with(b"not a database")));
    assert!(kept);
}

#[test]
fn status_counts_sessions_and_what_was_left_out() {
    let h = ready();
    let key = "q7".repeat(6);
    let keyed = turn(
        "s2",
        "k",
        "/work/kiln",
        ago(HOUR),
        &format!("password={key}"),
        "ok",
    );
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    session(
        &h,
        "-work-kiln",
        "s2",
        &format!("{keyed}{}", glaze("s2", "tenmoku")),
    );
    h.run(&["transcripts", "run"]);
    session(&h, "-work-kiln", "s3", &glaze("s3", "shino"));
    let status = h.run(&["status"]);
    let line = "sessions: 2 exchanges from 2 sessions, 1 turn left out for what looks like a key \
                (a best-effort check); read while the daemon runs";
    assert!(status.contains(line), "{status}");
    assert!(status.contains("1 session file still to read"), "{status}");
    assert!(status.contains("outlive their session files"), "{status}");
    assert_eq!(
        sessions_json(&h),
        json!({"reading": "on", "exchanges": 2, "sessions": 2, "withheld": 1, "to_read": 1})
    );
    h.run(&["transcripts", "off"]);
    let status = h.run(&["status"]);
    assert!(status.contains("; off"), "{status}");
    assert_eq!(sessions_json(&h)["to_read"], 0);
}

#[test]
fn off_holds_while_a_daemon_runs() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "100")]);
    until(
        "the first session read",
        || sessions_json(&h)["exchanges"] == 1,
        || d.stderr(),
    );
    h.run(&["transcripts", "off"]);
    session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(sessions_json(&h)["exchanges"], 1, "{}", d.stderr());
}

#[test]
fn the_daemon_reads_sessions_in_batches_and_goes_on_indexing() {
    let h = ready();
    // Three files of five megabytes: one pass takes two, the next the third.
    let padding = "word ".repeat(1024 * 1024);
    for (i, name) in ["s1", "s2", "s3"].iter().enumerate() {
        let said = turn(
            name,
            name,
            "/work/kiln",
            ago(HOUR),
            &format!("question {i}"),
            &padding[..padding.len() - 100],
        );
        session(&h, "-work-kiln", name, &said);
    }
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "60000")]);
    until(
        "every session read",
        || sessions_json(&h)["exchanges"] == 3,
        || d.stderr(),
    );
    let batches = d
        .stderr()
        .lines()
        .filter(|l| l.starts_with("sessions: read"))
        .count();
    assert_eq!(batches, 2, "{}", d.stderr());
    fs::write(h.vault.path().join("kiln.md"), "the kiln log\n").unwrap();
    until(
        "the new note indexed",
        || h.json(&["status", "--json"])["notes"] == 1,
        || d.stderr(),
    );
}

/// `count` sessions over folders of long names, read into the store.
fn many(h: &Home, count: usize, folders: usize) -> Vec<(String, String)> {
    let mut made = Vec::new();
    for n in 0..count {
        let name = format!("0195f2e0-0000-7000-8000-{n:012}");
        let cwd = format!("/work/{}-{:02}", "long-folder-name".repeat(14), n % folders);
        let said = turn(&name, &name, &cwd, ago(HOUR), "the celadon glaze", "noted");
        session(h, "-work", &name, &said);
        made.push((name, cwd));
    }
    h.run(&["transcripts", "run"]);
    made
}

fn exchanges(h: &Home) -> u64 {
    sessions_json(h)["exchanges"].as_u64().unwrap()
}

fn today(offset: i64) -> String {
    ago(offset * DAY)
        .to_zoned(jiff::tz::TimeZone::system())
        .date()
        .to_string()
}

#[test]
fn a_delete_preview_stays_under_its_cap() {
    let h = ready();
    let made = many(&h, 200, 50);
    let range = [today(2), today(0)];
    let said = h.run(&[
        "transcripts",
        "delete",
        "--from",
        &range[0],
        "--to",
        &range[1],
    ]);
    assert!(said.chars().count() < 2_000, "{}", said.chars().count());
    assert!(said.contains("200 exchanges from 200 sessions"), "{said}");
    assert!(said.contains("and 40 more"), "{said}");
    assert!(said.contains("and 190 more"), "{said}");
    for stays in ["session files", "notes", "memories", "quotes"] {
        assert!(said.contains(stays), "{stays}: {said}");
    }
    let list = said
        .lines()
        .find_map(|l| l.strip_prefix("the full list: "))
        .unwrap_or_else(|| panic!("{said}"));
    let list = fs::read_to_string(list).unwrap();
    for (name, cwd) in made {
        assert!(list.contains(&name) && list.contains(&cwd), "{name}");
    }
}

#[test]
fn a_delete_without_apply_changes_nothing() {
    let h = ready();
    many(&h, 3, 1);
    for which in [
        vec![
            "--session".to_string(),
            "0195f2e0-0000-7000-8000-000000000001".into(),
        ],
        vec!["--from".into(), today(2), "--to".into(), today(0)],
    ] {
        let mut args = vec!["transcripts", "delete"];
        args.extend(which.iter().map(String::as_str));
        let said = h.run(&args);
        assert!(said.contains("nothing deleted"), "{said}");
        assert_eq!(exchanges(&h), 3);
    }
}

#[test]
fn a_delete_takes_a_session_or_days_under_a_folder() {
    let h = ready();
    let in_kiln = |name: &str, word: &str| {
        let q = format!("where is the {word} glaze");
        turn(name, name, &work("kiln"), ago(HOUR), &q, "on the top shelf")
    };
    session(&h, "-work-kiln", "s1", &in_kiln("s1", "celadon"));
    session(&h, "-work-kiln", "s2", &in_kiln("s2", "tenmoku"));
    let loom = turn(
        "s3",
        "u3",
        &work("loom"),
        ago(HOUR),
        "the shino glaze",
        "noted",
    );
    session(&h, "-work-loom", "s3", &loom);
    h.run(&["transcripts", "run"]);
    let said = h.run(&["transcripts", "delete", "--session", "s1", "--apply"]);
    assert!(said.contains("deleted 1 exchange from 1 session"), "{said}");
    assert!(!found(&h, "celadon").contains("top shelf"));
    assert_eq!(exchanges(&h), 2);
    let (from, to) = (today(2), today(0));
    h.run(&[
        "transcripts",
        "delete",
        "--from",
        &from,
        "--to",
        &to,
        "--folder",
        &work("kiln"),
        "--apply",
    ]);
    assert_eq!(exchanges(&h), 1);
    assert!(found(&h, "shino").contains("noted"));
}

#[test]
fn a_deleted_session_is_never_read_again() {
    let h = ready();
    // Deleted before any of it was read.
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "delete", "--session", "s1", "--apply"]);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
    // And what is said in it later, or copied to another file by a resume.
    let more = format!("{}{}", glaze("s1", "celadon"), glaze("s1", "tenmoku"));
    session(&h, "-work-kiln", "s1", &more);
    session(&h, "-work-kiln", "resumed", &more);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
}

#[test]
fn a_delete_holds_while_a_daemon_runs() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "100")]);
    until("the session read", || exchanges(&h) == 1, || d.stderr());
    h.run(&["transcripts", "delete", "--session", "s1", "--apply"]);
    let path = session(&h, "-work-kiln", "s1", &glaze("s1", "tenmoku"));
    settle(&path, HOUR as u64);
    session(&h, "-work-kiln", "s2", &glaze("s2", "shino"));
    until(
        "the other session read",
        || exchanges(&h) == 1,
        || d.stderr(),
    );
    assert!(!found(&h, "tenmoku").contains("top shelf"));
    assert!(found(&h, "shino").contains("top shelf"));
}

#[test]
fn a_delete_purges_the_calls_that_named_it() {
    let h = ready();
    h.run(&["index"]);
    let said = turn(
        "s1",
        "u1",
        "/work/kiln",
        ago(HOUR),
        "where is the celadon glaze kept",
        "The celadon glaze is kept on the top shelf of the kiln shed.",
    );
    session(&h, "-work-kiln", "s1", &said);
    h.run(&["transcripts", "run"]);
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let mut m = super::mcp::Mcp::start_with(&h, &[("ORT_DYLIB_PATH", &ort)]);
    let (text, _) = m.text(
        "search_my_brain",
        json!({"query": "where is the celadon glaze kept"}),
    );
    assert!(text.contains("<session "), "{text}");
    drop(m);
    let named = || -> i64 {
        rusqlite::Connection::open(h.home.path().join("data/traces.db"))
            .unwrap()
            .query_row(
                "SELECT count(*) FROM span_sources WHERE source = 'session:s1'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(named(), 1);
    h.run(&["transcripts", "delete", "--session", "s1", "--apply"]);
    assert_eq!(named(), 0);
}
