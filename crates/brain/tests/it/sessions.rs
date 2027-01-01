//! Past sessions: what is read, when, and that off, pause, a left out folder and the key check
//! hold. Every session here is invented, under the test's own home folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_index::sessions::project_name;
use brain_platform::clock::{Clock, SystemClock};
use serde_json::{Value, json};

use super::Home;
use super::daemon::{Daemon, count, notes, until};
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

/// Writes `<projects>/<folder>/<name>.jsonl`, last changed an hour ago. It is written beside its
/// place under a name no pass reads, and moved there whole: a daemon's pass that read it half
/// written would hold that copy as changed just now, and so not read it again for five minutes.
/// The move is the product's own replace, which waits out a pass holding the old file open on
/// Windows.
pub(crate) fn session(h: &Home, folder: &str, name: &str, text: &str) -> PathBuf {
    let path = projects(h).join(folder).join(format!("{name}.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let part = path.with_extension("part");
    fs::write(&part, text).unwrap();
    settle(&part, HOUR as u64);
    brain_platform::fs::replace_file(&part, &path).unwrap();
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

/// The copy of the fences beside the words is written again by every pass, so one a write could
/// not reach is not left behind.
#[test]
fn a_pass_writes_the_fence_copy_again() {
    let h = ready();
    let kiln = work("kiln");
    h.run(&["transcripts", "skip", &kiln]);
    let cache =
        rusqlite::Connection::open(h.home.path().join("data").join(brain_index::files::CACHE))
            .unwrap();
    let skips = || -> i64 {
        cache
            .query_row("SELECT count(*) FROM fence_session_skips", [], |r| r.get(0))
            .unwrap()
    };
    let held = skips();
    assert!(held > 0);
    cache
        .execute("DELETE FROM fence_session_skips", [])
        .unwrap();
    h.run(&["transcripts", "run"]);
    assert_eq!(skips(), held);
}

#[test]
fn a_session_is_read_while_it_is_worked_in() {
    let h = ready();
    // Read at once, though it changed a minute ago and is still being written.
    let live = session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    settle(&live, MINUTE as u64);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
    // What it adds waits while the copy held is newer than five minutes.
    let more = glaze("s1", "tenmoku");
    fs::write(&live, format!("{}{more}", glaze("s1", "celadon"))).unwrap();
    h.run(&["transcripts", "run"]);
    assert!(!found(&h, "tenmoku").contains("top shelf"));
    // Read from a copy six minutes old, what it adds is read at the next pass.
    let held = session(&h, "-work-kiln", "s3", &glaze("s3", "raku"));
    settle(&held, 6 * MINUTE as u64);
    h.run(&["transcripts", "run"]);
    let more = glaze("s3", "oribe");
    fs::write(&held, format!("{}{more}", glaze("s3", "raku"))).unwrap();
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "oribe").contains("top shelf"));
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
    let said = h.run(&["transcripts", "agents", "on"]);
    assert!(said.contains("every session file is read again"), "{said}");
    h.run(&["transcripts", "run"]);
    let hits = found(&h, "tenmoku");
    assert!(
        hits.contains("tenmoku") && hits.contains("(agent)"),
        "{hits}"
    );
    assert!(found(&h, "shino").contains("(agent)"));
    let said = h.run(&["transcripts", "agents", "off"]);
    assert!(said.contains("2 exchanges dropped."), "{said}");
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

/// One made-up key in every position a session can carry it. The bytes on disk are what is
/// read, so a later cut, join or drop of session text is held to this too: give it a row.
#[test]
fn a_key_is_never_in_the_store() {
    let key = "q7".repeat(6);
    let at = ago(HOUR);
    let asked = |name: &str, q: &str, a: &str| turn(name, name, "/work/kiln", at, q, a);
    let named = |kind: &str, field: &str, name: &str, title: String| {
        let record = json!({"type": kind, field: title, "sessionId": name});
        format!("{record}\n")
    };
    let rows: [(&str, String); 7] = [
        (
            "a turn",
            asked("s0", &format!("the login is password={key}"), "noted"),
        ),
        (
            "a name and its value a blank line apart",
            asked("s1", &format!("the login is password:\n\n{key}"), "noted"),
        ),
        (
            "split over two records",
            asked("s2", "the login is password:", &key),
        ),
        (
            "a withheld reply, then another repeating the value alone",
            {
                let withheld = asked("s3", "the kiln login", &format!("password:\n\n{key}"));
                let more = turn(
                    "s3",
                    "s3b",
                    "/work/kiln",
                    at,
                    "-",
                    &format!("so it is {key}"),
                );
                format!("{withheld}{}\n", more.lines().nth(1).unwrap())
            },
        ),
        (
            "a question its title would join into one line",
            asked(
                "s4",
                &format!("password:\n\n\n{key}\nfor the kiln"),
                "noted",
            ),
        ),
        (
            "a title the person gave, over lines",
            named(
                "custom-title",
                "customTitle",
                "s5",
                format!("password:\n{key}"),
            ),
        ),
        (
            "a title the model gave, over blank lines",
            named("ai-title", "aiTitle", "s6", format!("password:\n\n{key}")),
        ),
    ];
    let h = ready();
    for (i, (_, text)) in rows.iter().enumerate() {
        let name = format!("s{i}");
        let kept = glaze(&name, &format!("celadon{i}"));
        session(&h, "-work-kiln", &name, &format!("{text}{kept}"));
    }
    h.run(&["transcripts", "run"]);
    for (i, (row, _)) in rows.iter().enumerate() {
        let word = format!("celadon{i}");
        assert!(found(&h, &word).contains("top shelf"), "{row}: not read");
    }
    for file in ["cache.db", "cache.db-wal", "brain.db", "brain.db-wal"] {
        let bytes = fs::read(h.home.path().join("data").join(file)).unwrap_or_default();
        assert!(
            !bytes.windows(key.len()).any(|w| w == key.as_bytes()),
            "{file} holds the key"
        );
    }
}

/// The words are a cache: one that cannot be read is made again by the next writer start, and
/// the switch, which is not in it, holds.
#[test]
fn a_garbage_cache_is_made_again_and_the_switch_holds() {
    let h = ready();
    fs::write(
        h.vault.path().join("kiln.md"),
        "the kiln log is by the door\n",
    )
    .unwrap();
    let data = h.home.path().join("data");
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("cache.db{end}")));
    }
    fs::write(data.join("cache.db"), "not a database".repeat(300)).unwrap();
    h.run(&["index"]);
    assert_eq!(sessions_json(&h)["reading"], "on");
    assert!(h.run(&["search", "kiln log"]).contains("kiln.md"));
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
        || exchanges(&h) == 1,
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
    // A batch is stored before its line is printed and captured, so the last line is waited for.
    until(
        "the last batch said",
        || d.stderr().lines().any(|l| l.ends_with(", 0 still to read")),
        || d.stderr(),
    );
    let batches = d
        .stderr()
        .lines()
        .filter(|l| l.starts_with("sessions: read"))
        .count();
    assert_eq!(batches, 2, "{}", d.stderr());
    assert_eq!(exchanges(&h), 3, "{}", d.stderr());
    fs::write(h.vault.path().join("kiln.md"), "the kiln log\n").unwrap();
    until("the new note indexed", || notes(&h) == 1, || d.stderr());
}

/// What a reading says as it begins.
const READING: &str = "looked: sessions gave way";

/// A daemon whose first session reading is held at a gate, and that says each turn of its loop and
/// each look for requests, ten a second.
struct Held {
    d: Daemon,
    gate: PathBuf,
    /// There while a reading is held.
    waiting: PathBuf,
}

impl Held {
    fn start(h: &Home, every_ms: &str, env: &[(&str, &str)]) -> Held {
        let gate = h.user.path().join("sessions-gate");
        fs::write(&gate, "").unwrap();
        let waiting = gate.with_extension("waiting");
        let own = [
            ("BRAIN_TEST_SESSIONS_EVERY_MS", every_ms),
            ("BRAIN_TEST_SESSIONS_GATE", gate.to_str().unwrap()),
            ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
            ("BRAIN_TEST_LOOKS", "1"),
        ];
        let d = Daemon::start_with(h, &[&own, env].concat());
        let held = Held { d, gate, waiting };
        held.wait_for_reading(1);
        held
    }

    fn stderr(&self) -> String {
        self.d.stderr()
    }

    fn said(&self, what: &str) -> usize {
        self.stderr().matches(what).count()
    }

    fn let_go(&self) {
        fs::remove_file(&self.waiting).unwrap();
    }

    /// Waits until the `n`th reading is held. Each says a line as it begins, so all that was said
    /// before it is in too.
    fn wait_for_reading(&self, n: usize) {
        until(
            &format!("reading {n} held"),
            || self.said(READING) >= n && self.waiting.exists(),
            || self.stderr(),
        );
    }

    /// Lets the held reading go and holds the next one. Gives the time between the two.
    fn next(&self) -> Duration {
        fs::write(&self.gate, "").unwrap();
        let n = self.said(READING) + 1;
        let let_go = std::time::Instant::now();
        self.let_go();
        self.wait_for_reading(n);
        let_go.elapsed()
    }
}

/// The processor time `d` has used.
#[cfg(target_os = "macos")]
fn cpu_time(d: &Daemon) -> Duration {
    let out = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &d.id().to_string()])
        .output()
        .unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    let seconds = said.trim().split(':').fold(0.0, |total, part| {
        total * 60.0 + part.parse::<f64>().unwrap()
    });
    Duration::from_secs_f64(seconds)
}

#[test]
fn a_new_note_is_found_while_a_session_reading_is_held() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let held = Held::start(&h, "100", &[]);
    fs::write(h.vault.path().join("kiln.md"), "the kiln log\n").unwrap();
    until("the new note indexed", || notes(&h) == 1, || held.stderr());
    assert!(held.waiting.exists(), "{}", held.stderr());
    held.let_go();
    until(
        "the held session read",
        || exchanges(&h) == 1,
        || held.stderr(),
    );
    session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
    until("the next reading", || exchanges(&h) == 2, || held.stderr());
}

#[test]
fn one_session_reading_runs_at_a_time_and_the_next_waits_from_its_end() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let held = Held::start(&h, "3000", &[]);
    held.d.wait_for_passes(1);
    #[cfg(target_os = "macos")]
    let before = cpu_time(&held.d);
    // The held reading outlasts the whole wait between two: looks come no sooner than 100 ms apart.
    let (looks, turns) = ("looked: poll", "looked: turn");
    let from = (held.said(looks), held.said(turns));
    until(
        "three seconds of looks",
        || held.said(looks) > from.0 + 31,
        || held.stderr(),
    );
    // Waiting for it spins no loop.
    let stderr = held.stderr();
    let since = |what: &str, from: usize| stderr.matches(what).count() - from;
    let (looked, turned) = (since(looks, from.0), since(turns, from.1));
    assert!(
        turned <= 2 * looked + 20,
        "{turned} turns, {looked} looks\n{stderr}"
    );
    #[cfg(target_os = "macos")]
    {
        let spent = cpu_time(&held.d) - before;
        assert!(spent < Duration::from_secs(1), "{spent:?}\n{stderr}");
    }
    // No second reading began beside it.
    assert_eq!(exchanges(&h), 0, "{}", held.stderr());
    let apart = held.next();
    assert!(
        apart >= Duration::from_secs(3),
        "{apart:?}\n{}",
        held.stderr()
    );
    // The one before read its session: one that failed has not ended well.
    assert_eq!(exchanges(&h), 1, "{}", held.stderr());
}

/// What `serve` began it waits for before it starts over or restarts on a new version, or a
/// second reading would run beside it.
#[test]
fn a_daemon_starting_over_waits_for_its_session_reading() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let held = Held::start(&h, "100", &[]);
    let next = tempfile::tempdir().unwrap();
    h.init_at(next.path());
    fs::write(next.path().join("kiln.md"), "the kiln log\n").unwrap();
    let after = || {
        let said = held.stderr();
        let over = said.split_once("starting over");
        over.map(|(_, after)| after.to_string()).unwrap_or_default()
    };
    // It waits, or it is at work on the new vault already.
    let turn = "looked: turn";
    until(
        "the daemon at a stand, or going on",
        || after().contains("looked: waiting for the sessions") || after().contains(turn),
        || held.stderr(),
    );
    assert!(!after().contains(turn), "{}", held.stderr());
    held.let_go();
    // Not `notes`: the status of an index still being rebuilt is no JSON.
    let indexed = || {
        let out = h.brain().args(["status", "--json"]).output().unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout).is_ok_and(|s| s["notes"] == 1)
    };
    until(
        "the new vault indexed",
        || after().contains(turn) && indexed(),
        || held.stderr(),
    );
    // The reading had ended before the first turn over the new vault.
    let after = after();
    let read = after.find("sessions: read 1 session file");
    assert!(read.is_some() && read < after.find(turn), "{after}");
}

#[test]
fn a_session_reading_that_stops_part_way_is_tried_again_later() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    let broken = h.user.path().join("sessions-broken");
    fs::write(&broken, "").unwrap();
    let env = [("BRAIN_TEST_SESSIONS_PANIC", broken.to_str().unwrap())];
    let held = Held::start(&h, "3000", &env);
    // Counted from before it stops, so a slow computer only makes it longer.
    let apart = held.next();
    let stopped = held.said("a session reading a test stops part-way");
    assert_eq!(stopped, 1, "{}", held.stderr());
    assert!(
        apart >= Duration::from_secs(3),
        "{apart:?}\n{}",
        held.stderr()
    );
    fs::remove_file(&broken).unwrap();
    held.let_go();
    until("the next reading", || exchanges(&h) == 1, || held.stderr());
}

#[test]
fn a_session_reading_that_stops_part_way_is_said_and_forgets_nothing_said() {
    let h = ready();
    put(
        &antigravity_home(&h).join("conversation_summaries.db"),
        "not a database, though it is named as one and long enough to be opened",
    );
    conversation(&h, "a1", &filled(ANTIGRAVITY, "a1", "/work/kiln"));
    let broken = h.user.path().join("sessions-broken");
    let env = [("BRAIN_TEST_SESSIONS_PANIC", broken.to_str().unwrap())];
    let held = Held::start(&h, "100", &env);
    let failure = "sessions: could not read";
    held.next();
    assert_eq!(held.said(failure), 1, "{}", held.stderr());
    fs::write(&broken, "").unwrap();
    held.next();
    held.next();
    let stopped = held.said("a session reading a test stops part-way");
    assert_eq!(stopped, 2, "{}", held.stderr());
    fs::remove_file(&broken).unwrap();
    held.next();
    assert_eq!(held.said(failure), 1, "{}", held.stderr());
    let line = "sessions: the reading stopped part-way\n";
    assert_eq!(held.said(line), 1, "{}", held.stderr());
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
    count(&sessions_json(h), "exchanges")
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
fn a_delete_names_the_kept_store_it_cannot_read_and_takes_nothing() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    let name = "transcripts-set-aside-2026-11-20.db";
    let kept = h.home.path().join("data").join(name);
    fs::write(&kept, "junk").unwrap();
    let delete = ["transcripts", "delete", "--session", "s1", "--apply"];
    let out = h.brain().args(delete).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("nothing was deleted"), "{said}");
    let named = fs::canonicalize(&kept).unwrap();
    assert!(said.contains(name), "{said}");
    assert!(said.contains(kept.to_str().unwrap()) || said.contains(named.to_str().unwrap()));
    assert!(said.contains("may still hold the words"), "{said}");
    assert!(said.contains("Remove that file"), "{said}");
    assert!(!said.contains("scrubbing"), "{said}");
    assert!(found(&h, "celadon").contains("top shelf"));

    fs::remove_file(&kept).unwrap();
    assert!(h.run(&delete).contains("deleted 1 exchange"));
    assert!(!found(&h, "celadon").contains("top shelf"));
}

/// A store set aside holding `s1`, moved to where an upgrade keeps one, in the rollback mode its
/// copies are made in.
#[cfg(unix)]
struct Kept {
    folder: PathBuf,
    file: PathBuf,
}

#[cfg(unix)]
impl Kept {
    /// `None` when run as root, which no folder keeps from making a file.
    fn new(h: &Home) -> Option<Kept> {
        session(h, "-work-kiln", "s1", &glaze("s1", "celadon"));
        h.run(&["transcripts", "run"]);
        h.run(&["transcripts", "reset"]);
        let data = h.home.path().join("data");
        let aside = fs::read_dir(&data)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("transcripts-set-aside-") && name.ends_with(".db")
            })
            .unwrap();
        let folder = data.join("legacy-pre-brain-db");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("transcripts.db.1");
        fs::rename(aside, &file).unwrap();
        let kept = Kept { folder, file };
        rusqlite::Connection::open(&kept.file)
            .unwrap()
            .query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))
            .unwrap();
        assert_eq!(kept.held(), 1);
        kept.allow(false);
        let probe = fs::write(kept.folder.join("probe"), "");
        if probe.is_ok() {
            println!("skipped: run as root, so every folder takes a new file");
            kept.allow(true);
            return None;
        }
        kept.allow(true);
        Some(kept)
    }

    /// Whether its folder takes a new file, which a scrub needs for its journal.
    fn allow(&self, writes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if writes { 0o700 } else { 0o500 };
        fs::set_permissions(&self.folder, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Whether the file itself can be written. A writer's start makes the folder owner-only
    /// again, so this is what stops the scrub of a command that starts one.
    fn allow_file(&self, writes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if writes { 0o600 } else { 0o400 };
        fs::set_permissions(&self.file, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn held(&self) -> i64 {
        let sql = "SELECT count(*) FROM session_exchanges";
        let conn = rusqlite::Connection::open(&self.file).unwrap();
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// What `brain <args>` says while it fails for want of this store's scrub.
    fn fails(&self, h: &Home, args: &[&str]) -> String {
        self.allow(false);
        let out = h.brain().args(args).output().unwrap();
        self.allow(true);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success(), "{args:?} {said}");
        assert!(said.contains("may still hold the words"), "{said}");
        assert!(
            said.contains("legacy-pre-brain-db/transcripts.db.1"),
            "{said}"
        );
        assert!(said.contains("readable and writable"), "{said}");
        assert!(said.contains("tries again at its next pass"), "{said}");
        said
    }
}

/// The rest of the delete is done, and the command still fails: a kept file has the words. It
/// says what it took, of a store only it held.
#[cfg(unix)]
#[test]
fn a_delete_that_cannot_scrub_a_kept_file_fails_and_says_which() {
    let h = ready();
    let Some(kept) = Kept::new(&h) else { return };
    let data = h.home.path().join("data");
    let pushed = data.join("push/s1.live");
    fs::create_dir_all(pushed.parent().unwrap()).unwrap();
    fs::write(&pushed, "").unwrap();
    fs::remove_file(projects(&h).join("-work-kiln/s1.jsonl")).unwrap();
    let preview = h.run(&["transcripts", "delete", "--session", "s1"]);
    assert!(preview.contains("1 exchange from 1 session"), "{preview}");

    let said = kept.fails(&h, &["transcripts", "delete", "--session", "s1", "--apply"]);

    let done = "the delete of 1 exchange from 1 session is not finished";
    assert!(said.contains(done), "{said}");
    assert!(!said.contains("nothing stored has that id"), "{said}");
    assert!(!pushed.exists(), "the session's files were left");
    assert_eq!(kept.held(), 1);
    h.run(&["transcripts", "run"]);
    assert_eq!(kept.held(), 0);
}

/// Leaving a folder out and unticking what agents said drop words too.
#[cfg(unix)]
#[test]
fn a_skip_or_an_unticking_that_cannot_scrub_a_kept_file_fails_and_says_which() {
    let h = ready();
    let Some(kept) = Kept::new(&h) else { return };

    let said = kept.fails(&h, &["transcripts", "skip", &work("kiln")]);
    assert!(said.contains("left out from now on"), "{said}");
    let said = kept.fails(&h, &["transcripts", "agents", "off"]);
    assert!(
        said.contains("what agents said is no longer read"),
        "{said}"
    );
    assert_eq!(kept.held(), 1);

    // Setup goes on to its other choices, and says it.
    kept.allow_file(false);
    let kiln = work("kiln");
    let out = super::setup::setup(&h, &["--me", "Ann Example", "--leave-out", &kiln], "");
    kept.allow_file(true);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("may still hold the words"), "{said}");
    assert_eq!(kept.held(), 1);

    // Ticking what agents said comes after, and does not unsay it.
    kept.allow_file(false);
    let args = [
        "--me",
        "Ann Example",
        "--leave-out",
        &kiln,
        "--agent-sessions",
        "on",
    ];
    let out = super::setup::setup(&h, &args, "");
    kept.allow_file(true);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("may still hold the words"), "{said}");
}

/// A command that drops nothing does not fail, and still says what a kept file holds.
#[cfg(unix)]
#[test]
fn a_command_that_drops_nothing_says_a_kept_file_could_not_be_scrubbed() {
    let h = ready();
    let Some(kept) = Kept::new(&h) else { return };
    kept.fails(&h, &["transcripts", "skip", &work("kiln")]);
    let kiln = work("kiln");

    for args in [
        &["transcripts", "pause"][..],
        &["transcripts", "resume"],
        &["transcripts", "status"],
        &["transcripts", "unskip", &kiln],
    ] {
        // A skip is what there is to scrub for, and unskip takes the last one away.
        if args[1] != "unskip" {
            kept.allow(false);
        }
        let out = h.brain().args(args).output().unwrap();
        kept.allow(true);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?} {said}");
        let owed = usize::from(args[1] != "unskip");
        assert_eq!(said.matches("tries again").count(), owed, "{args:?} {said}");
    }
}

/// A deleted session with its delete done, and then a kept store no scrub can read.
fn damaged_after_a_delete(h: &Home) {
    session(h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    delete_s1(h);
    let folder = h.home.path().join("data/legacy-pre-brain-db");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("transcripts.db.1"), "junk").unwrap();
}

/// What was said after the delete is buried by the next pass, which scrubs again.
#[test]
fn a_pass_says_what_its_burying_could_not_scrub() {
    let h = ready();
    damaged_after_a_delete(&h);
    let more = format!("{}{}", glaze("s1", "celadon"), glaze("s1", "tenmoku"));
    session(&h, "-work-kiln", "s1", &more);

    let out = h.brain().args(["transcripts", "run"]).output().unwrap();

    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert_eq!(said.matches("tries again").count(), 1, "{said}");
}

#[test]
fn a_reset_says_a_kept_file_could_not_be_scrubbed() {
    let h = ready();
    damaged_after_a_delete(&h);

    let out = h.brain().args(["transcripts", "reset"]).output().unwrap();

    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("may still hold the words"), "{said}");
}

/// What can never hold a session's words is not waited on, by the scrub or the purge after it.
#[cfg(unix)]
#[test]
fn a_delete_is_done_beside_another_record_that_cannot_be_opened() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    let folder = h.home.path().join("data/legacy-pre-brain-db");
    fs::create_dir_all(&folder).unwrap();
    let other = folder.join("hours.db.1");
    fs::write(&other, "x").unwrap();
    shut(&other, true);
    if fs::read(&other).is_ok() {
        println!("skipped: run as root, so every file opens");
        return;
    }

    let said = delete_s1(&h);

    shut(&other, false);
    assert!(said.contains("deleted 1 exchange"), "{said}");
}

/// A path is said with its control characters gone, and once.
#[cfg(unix)]
#[test]
fn a_scrub_failure_is_said_once_with_no_control_character_of_a_path() {
    let h = ready();
    let Some(kept) = Kept::new(&h) else { return };
    let odd = kept.folder.join("a\u{1b}[31mb");
    fs::create_dir(&odd).unwrap();
    fs::rename(&kept.file, odd.join("transcripts.db.1")).unwrap();
    let kept = Kept {
        file: odd.join("transcripts.db.1"),
        folder: odd,
    };

    kept.allow(false);
    let args = ["transcripts", "skip", &work("kiln")];
    let out = h.brain().args(args).output().unwrap();
    // A pass has nobody to hand it to, so it says it itself.
    let pass = h.brain().args(["transcripts", "run"]).output().unwrap();
    kept.allow(true);

    assert!(!out.status.success());
    for out in [out, pass] {
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!said.contains('\u{1b}'), "{said:?}");
        assert_eq!(said.matches("scrubbing ").count(), 1, "{said}");
    }
}

#[test]
fn a_delete_whose_purge_fails_does_the_rest_and_fails() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    let traces = h.home.path().join("data/traces.db");
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", traces.display()));
    }
    fs::create_dir(&traces).unwrap();
    let pushed = h.home.path().join("data/push/s1.live");
    fs::create_dir_all(pushed.parent().unwrap()).unwrap();
    fs::write(&pushed, "").unwrap();

    let args = ["transcripts", "delete", "--session", "s1", "--apply"];
    let out = h.brain().args(args).output().unwrap();

    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("deleted 1 exchange from 1 session"), "{said}");
    assert!(said.contains("could not be purged"), "{said}");
    assert!(!pushed.exists(), "the session's files were left");
}

/// A purge that fails never says the delete was done while a kept file holds the words.
#[cfg(unix)]
#[test]
fn a_delete_that_can_neither_scrub_nor_purge_is_not_called_deleted() {
    let h = ready();
    let Some(kept) = Kept::new(&h) else { return };
    let traces = h.home.path().join("data/traces.db");
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", traces.display()));
    }
    fs::create_dir(&traces).unwrap();
    let pushed = h.home.path().join("data/push/s1.live");
    fs::create_dir_all(pushed.parent().unwrap()).unwrap();
    fs::write(&pushed, "").unwrap();

    kept.allow(false);
    let args = ["transcripts", "delete", "--session", "s1", "--apply"];
    let out = h.brain().args(args).output().unwrap();
    kept.allow(true);

    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("could not be purged"), "{said}");
    let done = "the delete of 1 exchange from 1 session is not finished";
    assert!(said.contains(done), "{said}");
    assert!(!said.contains("deleted, but"), "{said}");
    assert!(!pushed.exists(), "the session's files were left");
}

#[test]
fn a_deleted_session_is_never_read_again() {
    let h = ready();
    // Deleted before any of it was read.
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "delete", "--session", "s1", "--apply"]);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
    // And what is said in it later.
    let more = format!("{}{}", glaze("s1", "celadon"), glaze("s1", "tenmoku"));
    session(&h, "-work-kiln", "s1", &more);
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

/// Puts a folder where the traces are, so that nothing can be purged from them, or puts them
/// back.
fn block_purge(h: &Home, blocked: bool) {
    let data = h.home.path().join("data");
    let aside = h.home.path().join("traces-aside");
    fs::create_dir_all(&aside).unwrap();
    if !blocked {
        fs::remove_dir(data.join("traces.db")).unwrap();
    }
    let (from, to) = match blocked {
        true => (&data, &aside),
        false => (&aside, &data),
    };
    for end in ["", "-wal", "-shm"] {
        let name = format!("traces.db{end}");
        if from.join(&name).exists() {
            fs::rename(from.join(&name), to.join(&name)).unwrap();
        }
    }
    if blocked {
        fs::create_dir(data.join("traces.db")).unwrap();
    }
}

/// How many recorded calls name `s1`.
fn calls_of_s1(h: &Home) -> i64 {
    rusqlite::Connection::open(h.home.path().join("data/traces.db"))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM span_sources WHERE source = 'session:s1'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

/// A call answered from `s1`, then `delete`, which takes `s1` and cannot purge the call. The
/// traces are left blocked, and the purge owed.
fn owing(h: &Home, delete: &[&str]) {
    h.run(&["index"]);
    let said = turn(
        "s1",
        "u1",
        "/work/kiln",
        ago(HOUR),
        "where is the celadon glaze kept",
        "The celadon glaze is kept on the top shelf of the kiln shed.",
    );
    session(h, "-work-kiln", "s1", &said);
    h.run(&["transcripts", "run"]);
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let mut m = super::mcp::Mcp::start_with(h, &[("ORT_DYLIB_PATH", &ort)]);
    m.text(
        "search_my_brain",
        json!({"query": "where is the celadon glaze kept"}),
    );
    drop(m);
    assert_eq!(calls_of_s1(h), 1);
    block_purge(h, true);
    let out = h.brain().args(delete).output().unwrap();
    assert!(!out.status.success());
}

/// A purge that failed is owed until it is done: by the delete run again, though it now takes
/// nothing, or by the next pass.
#[test]
fn a_purge_that_failed_is_done_by_what_runs_next() {
    let (from, to) = (today(1), today(0));
    let days: &[&str] = &[
        "transcripts",
        "delete",
        "--from",
        &from,
        "--to",
        &to,
        "--apply",
    ];
    for again in [days, &["transcripts", "run"]] {
        let h = ready();
        owing(&h, days);
        // The session may still be running, and its hooks have written for it again.
        let pushed = h.home.path().join("data/push/s1.live");
        fs::create_dir_all(pushed.parent().unwrap()).unwrap();
        fs::write(&pushed, "").unwrap();
        let still = h.run(&["transcripts", "run"]);
        assert!(pushed.exists(), "a pass cleared a running session's files");
        assert_eq!(still.matches("could not be purged").count(), 1, "{still}");
        block_purge(&h, false);
        assert_eq!(calls_of_s1(&h), 1);

        h.run(again);

        assert_eq!(calls_of_s1(&h), 0, "{again:?}");
        // Paid, so nothing is tried again.
        block_purge(&h, true);
        let after = h.run(&["transcripts", "run"]);
        assert!(!after.contains("could not be purged"), "{again:?} {after}");
    }
}

/// A delete that takes nothing, for a kept file it cannot read, still pays what an earlier one
/// owes, and says so when it cannot.
#[test]
fn a_refused_delete_still_does_the_purge_that_is_owed() {
    let h = ready();
    let delete = ["transcripts", "delete", "--session", "s1", "--apply"];
    owing(&h, &delete);
    let kept = h
        .home
        .path()
        .join("data/transcripts-set-aside-2026-01-01.db");
    fs::write(kept, "junk").unwrap();
    let refused = || {
        let out = h.brain().args(delete).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success(), "{said}");
        assert!(said.contains("nothing was deleted"), "{said}");
        said
    };

    let said = refused();
    assert!(said.contains("could not be purged"), "{said}");
    block_purge(&h, false);
    let said = refused();

    assert!(!said.contains("could not be purged"), "{said}");
    assert_eq!(calls_of_s1(&h), 0);
}

/// The daemon says a purge it cannot do once, not at every pass.
#[test]
fn the_daemon_says_a_purge_it_cannot_do_once() {
    let h = ready();
    owing(&h, &["transcripts", "delete", "--session", "s1", "--apply"]);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "100")]);
    // Each session is read by a pass of its own, so two passes at least have tried the purge.
    for (read, name) in [(1, "s2"), (2, "s3")] {
        session(&h, "-work-kiln", name, &glaze(name, "shino"));
        until("the session read", || exchanges(&h) == read, || d.stderr());
    }

    let said = d.stderr();

    assert_eq!(said.matches("could not be purged").count(), 1, "{said}");
}

/// A session asking brain is not shown what it said itself, and is shown another session's work.
#[test]
fn a_session_searching_is_shown_others_and_never_itself() {
    let h = ready();
    h.run(&["index"]);
    for s in ["s1", "s2"] {
        let said = turn(
            s,
            &format!("{s}-u1"),
            "/work/kiln",
            ago(HOUR),
            "where is the celadon glaze kept",
            &format!("In session {s}: the celadon glaze is on the top shelf of the kiln shed."),
        );
        session(&h, "-work-kiln", s, &said);
    }
    h.run(&["transcripts", "run"]);
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    let mut m = super::mcp::Mcp::start_with(
        &h,
        &[("ORT_DYLIB_PATH", &ort), ("CLAUDE_CODE_SESSION_ID", "s1")],
    );
    let (text, _) = m.text(
        "search_my_brain",
        json!({"query": "where is the celadon glaze kept"}),
    );
    assert!(text.contains("In session s2"), "{text}");
    assert!(!text.contains("In session s1"), "{text}");
}

/// One question about `word` and its answer, as session `session` records it. The records are
/// named after `word`, so a copy under another session id holds the same ones.
fn copy_of(session: &str, word: &str, cwd: &str) -> String {
    let q = format!("where is the {word} glaze");
    turn(session, word, cwd, ago(HOUR), &q, "on the top shelf")
}

fn delete_s1(h: &Home) -> String {
    h.run(&["transcripts", "delete", "--session", "s1", "--apply"])
}

#[test]
fn deleting_a_session_removes_its_push_live_follows_and_staged_post_write_files() {
    let h = ready();
    let push = h.home.path().join("data/push");
    fs::create_dir_all(&push).unwrap();
    let staged = "conv-del.post-write.0123456789abcdef0123456789abcdef";
    for name in ["conv-del.live", "conv-del.json", staged, "conv-keep.live"] {
        fs::write(push.join(name), "").unwrap();
    }
    h.run(&["transcripts", "delete", "--session", "conv-del", "--apply"]);
    for gone in ["conv-del.live", "conv-del.json", staged] {
        assert!(!push.join(gone).exists(), "{gone}");
    }
    assert!(push.join("conv-keep.live").exists());
}

/// Claude Code copies a resumed or forked session's records into a new file under a new session
/// id. A delete holds against that copy, whatever had been read of the session by then.
#[test]
fn a_delete_holds_against_a_copy_under_a_new_session_id() {
    // Deleted while still live, so none of it had been read.
    let h = ready();
    let live = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    settle(&live, 0);
    delete_s1(&h);
    session(
        &h,
        "-work-kiln",
        "s9",
        &copy_of("s9", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0, "unread");

    // Said after the session was last read.
    let h = ready();
    let path = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    let both = |s: &str| {
        let more = copy_of(s, "tenmoku", "/work/kiln");
        format!("{}{more}", copy_of(s, "celadon", "/work/kiln"))
    };
    fs::write(&path, both("s1")).unwrap();
    delete_s1(&h);
    session(&h, "-work-kiln", "s9", &both("s9"));
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0, "the unread end");

    // The copy was read first: the delete takes it too.
    let h = ready();
    let live = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    settle(&live, 0);
    session(
        &h,
        "-work-kiln",
        "s9",
        &copy_of("s9", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 1);
    let said = delete_s1(&h);
    assert!(said.contains("deleted 1 exchange"), "{said}");
    assert!(said.contains("shares its history"), "{said}");
    assert_eq!(exchanges(&h), 0, "read first");

    // Said after the delete, and then copied. The copy is newer, so it is read first.
    let h = ready();
    let path = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    delete_s1(&h);
    fs::write(&path, both("s1")).unwrap();
    settle(&path, 0);
    session(&h, "-work-kiln", "s9", &both("s9"));
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0, "appended after");
}

/// A copy carries the folder it was resumed in, so a delete of days under a folder takes the
/// records themselves.
#[test]
fn a_delete_of_days_under_a_folder_holds_against_a_copy_elsewhere() {
    let h = ready();
    let live = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", &work("kiln")),
    );
    settle(&live, 0);
    let (from, to) = (today(2), today(0));
    let folder = work("kiln");
    h.run(&[
        "transcripts",
        "delete",
        "--from",
        &from,
        "--to",
        &to,
        "--folder",
        &folder,
        "--apply",
    ]);
    session(
        &h,
        "-work-loom",
        "s9",
        &copy_of("s9", "celadon", &work("loom")),
    );
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
}

#[test]
fn a_delete_says_what_it_could_not_cover() {
    let h = ready();
    let said = h.run(&["transcripts", "delete", "--session", "nothing", "--apply"]);
    assert!(said.contains("no session file"), "{said}");
    // A session whose file is gone can still have a copy that was never read.
    let path = session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    fs::remove_file(&path).unwrap();
    let said = delete_s1(&h);
    assert!(said.contains("copy"), "{said}");
    #[cfg(unix)]
    {
        let path = session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
        shut(&path, true);
        if fs::read(&path).is_err() {
            let said = h.run(&["transcripts", "delete", "--session", "s2", "--apply"]);
            assert!(
                said.contains("could not read") && said.contains("s2.jsonl"),
                "{said}"
            );
        }
        shut(&path, false);
    }
}

fn store_holds(h: &Home, needle: &str) -> bool {
    ["cache.db", "cache.db-wal", "brain.db", "brain.db-wal"]
        .iter()
        .any(|file| {
            let bytes = fs::read(h.home.path().join("data").join(file)).unwrap_or_default();
            bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
        })
}

/// A session is titled from its first question. Deleted or aged out, that question goes with the
/// title, and a later read of the same file does not bring it back.
#[test]
fn a_title_never_outlives_the_words_it_was_made_from() {
    let asked = |uuid: &str, at: i64, q: &str| turn("s1", uuid, "/work/kiln", ago(at), q, "noted");
    let made = json!({"type": "ai-title", "aiTitle": "About the plover", "sessionId": "s1"});
    for ai in ["", &format!("{made}\n")] {
        let h = ready();
        let first = asked("u1", 3 * DAY, "my first question names plover quietly");
        let second = asked("u2", HOUR, "where is the glaze");
        let path = session(&h, "-work-kiln", "s1", &format!("{first}{ai}{second}"));
        h.run(&["transcripts", "run"]);
        assert!(found(&h, "glaze").contains("plover"));
        let day = today(3);
        h.run(&[
            "transcripts",
            "delete",
            "--from",
            &day,
            "--to",
            &day,
            "--apply",
        ]);
        assert!(!found(&h, "glaze").contains("plover"), "{ai}");
        assert!(!store_holds(&h, "plover"), "{ai}");
        let third = asked("u3", HOUR, "and the kiln");
        fs::write(&path, format!("{first}{ai}{second}{third}")).unwrap();
        settle(&path, HOUR as u64);
        h.run(&["transcripts", "run"]);
        assert!(!found(&h, "glaze").contains("plover"), "read again {ai}");
        assert!(!store_holds(&h, "plover"), "read again {ai}");
    }
    let h = ready();
    let first = asked("u1", 30 * DAY, "an old question about the wombat burrow");
    let second = asked("u2", HOUR, "where is the glaze");
    session(&h, "-work-kiln", "s1", &format!("{first}{second}"));
    h.run(&["transcripts", "run"]);
    h.run(&["transcripts", "keep", "7"]);
    h.run(&["transcripts", "run"]);
    let hits = found(&h, "glaze");
    assert!(hits.contains("glaze") && !hits.contains("wombat"), "{hits}");
    assert!(!store_holds(&h, "wombat"));
}

/// Holds a read of the store open, so its log cannot be emptied.
pub(crate) fn reader(h: &Home) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(h.home.path().join("data/cache.db")).unwrap();
    conn.execute_batch("BEGIN").unwrap();
    conn.query_row("SELECT count(*) FROM session_exchanges", [], |r| {
        r.get::<_, i64>(0)
    })
    .unwrap();
    conn
}

#[test]
fn every_removal_a_person_asks_for_says_when_the_log_was_kept() {
    let h = ready();
    session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", &work("kiln")),
    );
    let aside = copy_of("s2", "shino", &work("loom"));
    let aside = aside.replace("\"isSidechain\":false", "\"isSidechain\":true");
    session(&h, "-work-loom", "s2", &aside);
    h.run(&["transcripts", "agents", "on"]);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 2);
    let held = reader(&h);
    let said = h.run(&["transcripts", "skip", &work("kiln")]);
    assert!(said.contains("1 exchange dropped."), "{said}");
    assert!(said.contains("may stay in its log"), "{said}");
    drop(held);
    let held = reader(&h);
    let said = h.run(&["transcripts", "agents", "off"]);
    assert!(said.contains("may stay in its log"), "{said}");
    drop(held);
}

#[test]
fn a_delete_leaves_no_list_of_what_it_took() {
    let h = ready();
    many(&h, 1, 1);
    let id = "0195f2e0-0000-7000-8000-000000000000";
    h.run(&["transcripts", "delete", "--session", id]);
    let list = h.home.path().join("data/transcripts-delete-preview.txt");
    assert!(fs::read_to_string(&list).unwrap().contains(id));
    h.run(&["transcripts", "delete", "--session", id, "--apply"]);
    assert_eq!(fs::read_to_string(&list).unwrap_or_default(), "");
}

#[test]
fn a_store_from_a_newer_brain_is_never_set_aside() {
    let h = ready();
    let store = h.home.path().join("data/brain.db");
    rusqlite::Connection::open(&store)
        .unwrap()
        .execute(
            "INSERT INTO schema_migrations(namespace, id, applied_at)
             VALUES ('sessions', '9999_newer', '2026-12-11T00:00:00Z')",
            [],
        )
        .unwrap();
    let status = h.run(&["status"]);
    assert!(status.contains("update brain"), "{status}");
    assert!(!status.contains("transcripts reset"), "{status}");
    let out = h.brain().args(["transcripts", "reset"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("update brain"));
    assert!(store.exists());
}

/// A reset starts an empty store, and what was deleted or left out stays so.
#[test]
fn a_reset_keeps_what_was_deleted_and_left_out() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    session(
        &h,
        "-work-loom",
        "s2",
        &copy_of("s2", "tenmoku", &work("loom")),
    );
    h.run(&["transcripts", "run"]);
    delete_s1(&h);
    h.run(&["transcripts", "skip", &work("loom")]);
    let said = h.run(&["transcripts", "reset"]);
    assert!(said.contains("stays deleted"), "{said}");
    h.run(&["transcripts", "on"]);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("left out"), "{status}");
}

/// Windows matches a folder whatever its case; the folders a session records have the case they
/// have on disk.
#[cfg(windows)]
#[test]
fn a_folder_typed_in_another_case_is_still_left_out() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let real = work.path().canonicalize().unwrap().display().to_string();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    let kiln = format!(r"{real}\Kiln");
    fs::create_dir_all(&kiln).unwrap();
    session(&h, "-kiln", "s1", &copy_of("s1", "celadon", &kiln));
    h.run(&["transcripts", "skip", &format!(r"{real}\kILN")]);
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
}

/// The ids of what is said after a delete are taken while reading is off too: the file may be
/// gone by the time it is on again.
#[test]
fn a_deleted_session_is_followed_while_reading_is_off() {
    let h = ready();
    let path = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    delete_s1(&h);
    h.run(&["transcripts", "off"]);
    fs::write(&path, copy_of("s1", "tenmoku", "/work/kiln")).unwrap();
    h.run(&["transcripts", "run"]);
    fs::remove_file(&path).unwrap();
    h.run(&["transcripts", "on"]);
    session(
        &h,
        "-work-kiln",
        "s9",
        &copy_of("s9", "tenmoku", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 0);
}

/// Deleting a resumed copy takes the history it copied, from the original too, and says so before
/// anything is applied.
#[test]
fn a_delete_of_a_copy_says_it_reaches_the_original() {
    let h = ready();
    session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    session(
        &h,
        "-work-kiln",
        "s9",
        &copy_of("s9", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    let said = h.run(&["transcripts", "delete", "--session", "s9"]);
    assert!(
        said.contains("from 2 sessions") && said.contains("s1"),
        "{said}"
    );
    assert!(said.contains("shares its history"), "{said}");

    // The original not yet read: its history still goes, so that is still said.
    let h = ready();
    let live = session(
        &h,
        "-work-kiln",
        "s1",
        &copy_of("s1", "celadon", "/work/kiln"),
    );
    settle(&live, 0);
    session(
        &h,
        "-work-kiln",
        "s9",
        &copy_of("s9", "celadon", "/work/kiln"),
    );
    h.run(&["transcripts", "run"]);
    let said = h.run(&["transcripts", "delete", "--session", "s9"]);
    assert!(said.contains("shares its history"), "{said}");
}

/// A day not yet over cannot be taken for good in advance: nothing said on it would ever be read.
#[test]
fn a_delete_takes_no_day_to_come() {
    let h = ready();
    let (from, to) = (today(1), today(-1));
    let out = h
        .brain()
        .args([
            "transcripts",
            "delete",
            "--from",
            &from,
            "--to",
            &to,
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("later than today"));
    session(&h, "-work-kiln", "s1", &glaze("s1", "celadon"));
    h.run(&["transcripts", "run"]);
    assert_eq!(exchanges(&h), 1);
}

#[test]
fn a_delete_of_today_says_nothing_later_today_is_read() {
    let h = ready();
    let said = h.run(&[
        "transcripts",
        "delete",
        "--from",
        &today(0),
        "--to",
        &today(0),
    ]);
    assert!(said.contains("later today"), "{said}");
    let said = h.run(&[
        "transcripts",
        "delete",
        "--from",
        &today(2),
        "--to",
        &today(1),
    ]);
    assert!(!said.contains("later today"), "{said}");
}

/// A no-copy promise rests on this: brain reads one folder of sessions, whatever the variable that
/// moves Claude Code's own says.
#[test]
fn a_session_kept_under_another_config_folder_is_never_read() {
    let h = ready();
    let other = h.user.path().join(".claude-other");
    let folder = other.join("projects/-work-kiln");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("s1.jsonl"), glaze("s1", "celadon")).unwrap();
    session(&h, "-work-kiln", "s2", &glaze("s2", "tenmoku"));
    h.brain()
        .args(["transcripts", "run"])
        .env("CLAUDE_CONFIG_DIR", &other)
        .assert()
        .success();
    assert!(!found(&h, "celadon").contains("top shelf"));
    assert!(found(&h, "tenmoku").contains("top shelf"));
}

/// What `skip` says, from a home whose memory is followed.
fn skipped(h: &Home, folder: &Path) -> String {
    h.run(&["transcripts", "skip", folder.to_str().unwrap()])
}

const MEMORY_TOO: &str = "its auto-memory is left out too";

#[test]
fn skip_says_the_memory_goes_too() {
    let h = ready();
    fs::create_dir_all(projects(&h)).unwrap();
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    let work = tempfile::tempdir().unwrap();
    let real = work.path().canonicalize().unwrap();
    let said = skipped(&h, &real);
    assert!(said.contains(MEMORY_TOO), "{said}");
    // Windows may name the notes folder by another spelling than the one the test made.
    let name = h.vault.path().file_name().unwrap();
    let archive = Path::new(name).join("_archive").join("working-memory");
    assert!(said.contains(archive.to_str().unwrap()), "{said}");
    // A folder in no repository has its own memory.
    assert!(!said.contains("repository"), "{said}");
    let status = h.run(&["transcripts", "status"]);
    let line = format!("left out: {}", real.display());
    assert!(status.lines().any(|l| l == line), "{status}");
}

#[test]
fn skip_help_names_auto_memory() {
    let said = Home::new().run(&["transcripts", "skip", "--help"]);
    assert!(said.contains("auto-memory"), "{said}");
}

#[test]
fn skip_with_no_notes_folder_still_says_memory_is_left_out() {
    let h = Home::new();
    let work = tempfile::tempdir().unwrap();
    h.init();
    let unfollowed = skipped(&h, work.path());
    fs::write(h.home.path().join("config/config.toml"), "not [ toml").unwrap();
    let unreadable = skipped(&h, work.path());
    for said in [unfollowed, unreadable] {
        assert!(said.contains(MEMORY_TOO), "{said}");
        assert!(!said.contains("_archive"), "{said}");
    }
}

#[test]
fn skipping_a_folder_inside_a_repository_says_its_memory_stays() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().canonicalize().unwrap().join("kiln");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join("glazes")).unwrap();
    let project = project_name(&repo);
    let memory = projects(&h).join(&project).join("memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(memory.join("one.md"), "---\nname: one\n---\n").unwrap();
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    let said = skipped(&h, &repo.join("glazes"));
    // Windows prints the folder without the prefix `repo` carries.
    let tail = Path::new(work.path().file_name().unwrap()).join("kiln");
    let stays = format!("{}, so that memory stays", tail.display());
    assert!(said.contains(&stays), "{said}");
    assert!(!said.contains(MEMORY_TOO), "{said}");
    h.run(&["memory", "run"]);
    let copy = h.vault.path().join("working-memory").join(&project);
    assert!(copy.join("one.md").is_file());
}

#[test]
fn skipping_a_folder_of_a_left_out_repository_says_its_memory_goes() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().canonicalize().unwrap().join("kiln");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join("glazes")).unwrap();
    skipped(&h, &repo);
    let said = skipped(&h, &repo.join("glazes"));
    assert!(said.contains(MEMORY_TOO), "{said}");
    assert!(!said.contains("stays;"), "{said}");
}

#[test]
fn skip_with_a_missing_notes_folder_names_no_archive() {
    let h = ready();
    fs::create_dir_all(projects(&h)).unwrap();
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    // The config names a notes folder that is not there, as when its drive is not mounted.
    let config = h.home.path().join("config/config.toml");
    let gone: String = fs::read_to_string(&config)
        .unwrap()
        .lines()
        .map(|line| match line.starts_with("vault =") {
            true => "vault = \"/not/there\"\n".to_string(),
            false => format!("{line}\n"),
        })
        .collect();
    fs::write(&config, gone).unwrap();
    let work = tempfile::tempdir().unwrap();
    let said = skipped(&h, work.path());
    assert!(said.contains(MEMORY_TOO), "{said}");
    assert!(!said.contains("_archive"), "{said}");
}

/// A wide match is seen where the person leaves a folder out, not only at a pass.
#[test]
fn skip_names_the_other_projects_it_takes_in() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let kiln = work.path().canonicalize().unwrap().join("kiln");
    fs::create_dir_all(&kiln).unwrap();
    let own = project_name(&kiln);
    for project in [own.clone(), format!("{own}-shed"), "-loom".to_string()] {
        let memory = projects(&h).join(project).join("memory");
        fs::create_dir_all(memory).unwrap();
    }
    h.run(&["memory", "follow", projects(&h).to_str().unwrap()]);
    let said = skipped(&h, &kiln);
    let line = format!("also left out: the memory of {own}-shed.");
    assert!(said.lines().any(|l| l == line), "{said}");
}

/// A followed folder holding a memory for each project named.
fn memories(h: &Home, names: &[&str]) {
    for name in names {
        fs::create_dir_all(projects(h).join(name).join("memory")).unwrap();
    }
    h.run(&["memory", "follow", projects(h).to_str().unwrap()]);
}

fn takes_in(said: &str, names: &str) -> bool {
    let line = format!("also left out: the memory of {names}.");
    said.lines().any(|l| l == line)
}

#[cfg(unix)]
#[test]
fn skipping_a_linked_folder_names_what_its_typed_spelling_takes_in() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let root = work.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("real/kiln")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("lnk")).unwrap();
    let shed = format!("{}-shed", project_name(&root.join("lnk/kiln")));
    memories(&h, &[&shed]);
    let said = skipped(&h, &root.join("lnk/kiln"));
    assert!(takes_in(&said, &shed), "{said}");
}

#[test]
fn skipping_a_folder_inside_a_repository_names_what_it_takes_in() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().canonicalize().unwrap().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join("kiln")).unwrap();
    // The folder's own project, if it has one, is not the repository's memory that stays.
    let own = project_name(&repo.join("kiln"));
    let nested = format!("{own}-lib");
    memories(&h, &[&project_name(&repo), &own, &nested]);
    let said = skipped(&h, &repo.join("kiln"));
    assert!(said.contains("that memory stays"), "{said}");
    assert!(takes_in(&said, &format!("{own}, {nested}")), "{said}");
}

#[cfg(unix)]
#[test]
fn skipping_a_folder_names_a_project_whose_memory_is_a_link_into_it() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let kiln = work.path().canonicalize().unwrap().join("kiln");
    fs::create_dir_all(&kiln).unwrap();
    let own = projects(&h).join(project_name(&kiln)).join("memory");
    fs::create_dir_all(&own).unwrap();
    fs::create_dir_all(projects(&h).join("-loom")).unwrap();
    std::os::unix::fs::symlink(&own, projects(&h).join("-loom/memory")).unwrap();
    memories(&h, &[]);
    let said = skipped(&h, &kiln);
    assert!(takes_in(&said, "-loom"), "{said}");
}

/// Past what Claude Code keeps of a name, the folder's own project cannot be told from another
/// that shares it, so each is named.
#[test]
fn skipping_a_very_long_folder_names_every_project_sharing_its_name() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let repo = work.path().canonicalize().unwrap().join("k".repeat(210));
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join("glazes")).unwrap();
    let kept = project_name(&repo);
    let (own, sibling) = (format!("{kept}-1a2b3c"), format!("{kept}-9z8y7x"));
    memories(&h, &[&own, &sibling]);
    let said = skipped(&h, &repo);
    assert!(takes_in(&said, &format!("{own}, {sibling}")), "{said}");
    let said = skipped(&h, &repo.join("glazes"));
    assert!(said.contains(MEMORY_TOO), "{said}");
    assert!(!said.contains("stays;"), "{said}");
}

/// One linked memory file is archived by the pass, so the reply names it.
#[cfg(unix)]
#[test]
fn skipping_a_folder_names_a_memory_file_that_is_a_link_into_it() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let kiln = work.path().canonicalize().unwrap().join("kiln");
    fs::create_dir_all(&kiln).unwrap();
    let own = projects(&h).join(project_name(&kiln)).join("memory");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("one.md"), "one\n").unwrap();
    let loom = projects(&h).join("-loom/memory");
    fs::create_dir_all(&loom).unwrap();
    fs::write(loom.join("two.md"), "two\n").unwrap();
    std::os::unix::fs::symlink(own.join("one.md"), loom.join("one.md")).unwrap();
    memories(&h, &[]);
    let said = skipped(&h, &kiln);
    assert!(takes_in(&said, "-loom/one.md"), "{said}");
}

const CODEX: &str = include_str!("../fixtures/sessions/codex-rollout.jsonl");
const ANTIGRAVITY: &str = include_str!("../fixtures/sessions/antigravity-transcript.jsonl");

/// A fixture of session `id` in `cwd`, said an hour ago. The key is built here, so none sits in
/// the source.
fn filled(fixture: &str, id: &str, cwd: &str) -> String {
    let escaped = |s: &str| {
        let quoted = Value::from(s).to_string();
        quoted[1..quoted.len() - 1].to_string()
    };
    fixture
        // Inside a string that is itself JSON, as Antigravity writes a tool's argument.
        .replace("\\\"__CWD__", &format!("\\\"{}", escaped(&escaped(cwd))))
        .replace("__CWD__", &escaped(cwd))
        .replace("__ID__", id)
        .replace("__AT__", &ago(HOUR).to_string())
        .replace("__KEY__", &"q7".repeat(6))
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    settle(path, HOUR as u64);
}

/// A Codex rollout of session `id`.
fn rollout(h: &Home, id: &str, cwd: &str) -> PathBuf {
    let path = h
        .user
        .path()
        .join(format!(".codex/sessions/2026/12/11/rollout-{id}.jsonl"));
    put(&path, &filled(CODEX, id, cwd));
    path
}

fn antigravity_home(h: &Home) -> PathBuf {
    h.user.path().join(".gemini/antigravity-cli")
}

/// An Antigravity conversation `id` holding `text`.
fn conversation(h: &Home, id: &str, text: &str) -> PathBuf {
    let path = antigravity_home(h)
        .join("brain")
        .join(id)
        .join(".system_generated/logs/transcript.jsonl");
    put(&path, text);
    path
}

/// Antigravity's own record of where each conversation works.
fn summaries(h: &Home, rows: &[(&str, &Path)]) {
    fs::create_dir_all(antigravity_home(h)).unwrap();
    let db =
        rusqlite::Connection::open(antigravity_home(h).join("conversation_summaries.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,
             workspace_uris TEXT NOT NULL)",
    )
    .unwrap();
    for (id, folder) in rows {
        let uri = reqwest::Url::from_file_path(folder).unwrap().to_string();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2)",
            [*id, &json!([uri]).to_string()],
        )
        .unwrap();
    }
}

#[test]
fn codex_and_antigravity_sessions_are_read_as_claude_codes_are() {
    let h = ready();
    session(&h, "-work-kiln", "s1", &glaze("s1", "shino"));
    rollout(&h, "c1", "/work/kiln");
    conversation(&h, "a1", &filled(ANTIGRAVITY, "a1", "/work/kiln"));
    // A second file beside the transcript, which holds the same words unshortened.
    put(
        &antigravity_home(&h).join("brain/a1/.system_generated/logs/transcript_full.jsonl"),
        &filled(ANTIGRAVITY, "a1", "/work/kiln"),
    );
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("read 3 session files:"), "{said}");
    assert!(said.contains("2 turns left out"), "{said}");
    let celadon = found(&h, "celadon");
    assert!(
        celadon.contains("top shelf") && celadon.contains("c1  /work/kiln"),
        "{celadon}"
    );
    let tenmoku = found(&h, "tenmoku");
    assert!(
        tenmoku.contains("bottom shelf") && tenmoku.contains("a1  "),
        "{tenmoku}"
    );
    assert!(found(&h, "shino").contains("top shelf"));
    // Neither what a tool was given or gave back, nor what was injected, is stored.
    for word in [
        "tool",
        "thought",
        "sandbox",
        "house",
        "environment_context",
        "noon",
        "system",
    ] {
        let hits = found(&h, word);
        assert!(hits.contains("nothing said"), "{word}: {hits}");
    }
    let status = h.run(&["transcripts", "status"]);
    assert!(
        status.contains(".codex") && status.contains("antigravity-cli"),
        "{status}"
    );
}

#[test]
fn a_left_out_folder_holds_for_codex_and_antigravity() {
    let h = ready();
    let work = tempfile::tempdir().unwrap();
    let real = work.path().canonicalize().unwrap();
    let kiln = real.join("kiln");
    fs::create_dir_all(&kiln).unwrap();
    // As a session records it: without the prefix Windows resolves to.
    let cwd = kiln.display().to_string().replace(r"\\?\", "");
    rollout(&h, "c1", &cwd);
    // Antigravity's own record says it works in the kiln, though the first file it opened is
    // elsewhere.
    let recorded = Path::new(&cwd);
    summaries(&h, &[("a1", recorded)]);
    conversation(&h, "a1", &filled(ANTIGRAVITY, "a1", "/elsewhere"));
    h.run(&["transcripts", "skip", &cwd]);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("nothing said"));
    assert!(found(&h, "tenmoku").contains("nothing said"));
    h.run(&["transcripts", "unskip", &cwd]);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("top shelf"));
    assert!(found(&h, "tenmoku").contains("bottom shelf"));
}

/// Where Antigravity's record cannot be read, no folder is guessed past a left out one.
#[test]
fn an_antigravity_record_that_cannot_be_read_holds_its_conversations_back() {
    let h = ready();
    put(
        &antigravity_home(&h).join("conversation_summaries.db"),
        "not a database, though it is named as one and long enough to be opened",
    );
    conversation(&h, "a1", &filled(ANTIGRAVITY, "a1", "/work/kiln"));
    let said = h.run(&["transcripts", "run"]);
    assert!(said.contains("could not read"), "{said}");
    assert!(found(&h, "tenmoku").contains("nothing said"));
}

#[test]
fn a_deleted_codex_or_antigravity_session_stays_deleted() {
    let h = ready();
    let first = rollout(&h, "c1", "/work/kiln");
    conversation(&h, "a1", &filled(ANTIGRAVITY, "a1", "/work/kiln"));
    h.run(&["transcripts", "run"]);
    for id in ["c1", "a1"] {
        let said = h.run(&["transcripts", "delete", "--session", id, "--apply"]);
        assert!(said.contains("2 exchanges from 1 session"), "{said}");
    }
    assert!(found(&h, "celadon").contains("nothing said"));
    assert!(found(&h, "tenmoku").contains("nothing said"));
    // A resumed copy: the same records in a new rollout, under an id of its own.
    let copy = first.with_file_name("rollout-c2.jsonl");
    let text = fs::read_to_string(&first)
        .unwrap()
        .replace("\"id\":\"c1\"", "\"id\":\"c2\"");
    put(&copy, &text);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("nothing said"));
}

/// A conversation another agent started, and a Codex subagent's rollout, are what agents said.
#[test]
fn what_codex_and_antigravity_agents_said_waits_for_the_tick() {
    let h = ready();
    let path = rollout(&h, "c1", "/work/kiln");
    let spawned = fs::read_to_string(&path)
        .unwrap()
        .replace("\"source\":\"cli\"", "\"source\":{\"subagent\":\"review\"}");
    put(&path, &spawned);
    let briefed = json!({
        "step_index": 0, "source": "SYSTEM", "type": "SYSTEM_MESSAGE",
        "created_at": ago(HOUR).to_string(), "content": "you are a subagent"
    });
    let text = filled(ANTIGRAVITY, "a1", "/work/kiln");
    let (_, replies) = text.split_once('\n').unwrap();
    conversation(&h, "a1", &format!("{briefed}\n{replies}"));
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("nothing said"));
    assert!(found(&h, "bottom").contains("nothing said"));
    h.run(&["transcripts", "agents", "on"]);
    h.run(&["transcripts", "run"]);
    assert!(found(&h, "celadon").contains("(agent)"));
    assert!(found(&h, "bottom").contains("(agent)"));
}
