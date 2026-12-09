//! Sources run by the daemon: each a shell script the test writes, added to the store as the
//! person's yes would add it, and run on the daemon's own clock.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain_index::activity::{Activity, Reported};
use brain_index::items::{self, Outcome, read_run, trace_id};
use brain_index::store::{self, Store};
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use super::Home;
use super::daemon::{Daemon, until};
use super::mcp::{Mcp, every_value};
#[cfg(target_os = "macos")]
use super::share::{shown, window};

/// For a daemon a test holds a reader against: it waits half a second for a lock and not five, so
/// a pass that tries several forgets of the log the reader keeps takes seconds, however far a slow
/// runner stretches its sleeps.
const SHORT_BUSY: (&str, &str) = ("BRAIN_TEST_BUSY_MS", "500");

/// A brain with a folder for its sources' scripts and the logs they keep.
struct Sources {
    h: Home,
    dir: tempfile::TempDir,
}

impl Sources {
    fn new() -> Sources {
        let h = Home::new();
        h.init();
        Sources {
            h,
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn data(&self) -> PathBuf {
        self.h.home.path().join("data")
    }

    fn log(&self, name: &str) -> PathBuf {
        self.dir.path().join(format!("{name}.log"))
    }

    fn logged(&self, name: &str) -> String {
        fs::read_to_string(self.log(name)).unwrap_or_default()
    }

    /// Writes the script `name` in one step, so a run never reads it half written. `LOG` in
    /// `body` is its log.
    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        let log = self.log(name);
        let text = format!(
            "#!/bin/sh\n{}\n",
            body.replace("LOG", &format!("'{}'", log.display()))
        );
        let written = self.dir.path().join(format!("{name}.new"));
        fs::write(&written, text).unwrap();
        fs::set_permissions(&written, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&written, &path).unwrap();
        path
    }

    /// The source `name` running the script `body` every `every` minutes.
    fn add(&self, name: &str, body: &str, every: u32) -> i64 {
        let script = self.script(name, body);
        self.add_command(name, &[script.to_str().unwrap()], every)
    }

    fn add_command(&self, name: &str, command: &[&str], every: u32) -> i64 {
        let command: Vec<String> = command.iter().map(|w| w.to_string()).collect();
        Store::open(&self.data())
            .unwrap()
            .add_feed(name, &command, every, false, SystemClock.now())
            .unwrap()
    }

    fn store(&self) -> Connection {
        Connection::open(self.h.store_db()).unwrap()
    }

    /// The column `column` of the source `name`.
    fn feed<T: rusqlite::types::FromSql>(&self, name: &str, column: &str) -> T {
        self.store()
            .query_row(
                &format!("SELECT {column} FROM feeds WHERE name = ?1"),
                [name],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn items(&self) -> i64 {
        self.store()
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
            .unwrap()
    }

    /// The sources notice as the store holds it, said or not.
    fn notice(&self) -> Option<String> {
        self.store()
            .query_row(
                "SELECT value FROM meta WHERE key = 'notice.sources'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap()
    }

    /// What a session is given at its start.
    fn brief(&self) -> String {
        let cwd = self.h.vault.path();
        let payload =
            json!({ "session_id": "s-1", "cwd": cwd, "transcript_path": cwd.join("t.jsonl") });
        let out = self
            .h
            .brain()
            .args(["hook", "session-start"])
            .write_stdin(payload.to_string())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn daemon(&self, env: &[(&str, &str)]) -> Daemon {
        Daemon::start_with(&self.h, env)
    }

    /// A daemon that answers each window as `then` does, and looks for requests often, with `env`
    /// besides.
    #[cfg(target_os = "macos")]
    fn asking(&self, then: &str, env: &[(&str, &str)]) -> Daemon {
        let window = window(&self.h, then);
        let mut all = vec![
            ("BRAIN_TEST_DIALOG", window.as_str()),
            ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
            ("BRAIN_TEST_MINUTE_MS", "20"),
        ];
        all.extend_from_slice(env);
        let d = self.daemon(&all);
        d.wait_for_passes(1);
        d
    }

    /// Takes `records` into the source `feed` as a run of it does, with a cursor past the held one.
    fn take(&self, feed: i64, records: &[Value]) {
        let store = Store::open(&self.data()).unwrap();
        let held: Option<String> = self.feed_by_id(feed, "cursor");
        let cursor = format!("{}+", held.clone().unwrap_or_default());
        let mut out: String = records.iter().map(|r| format!("{r}\n")).collect();
        out += &format!("{}\n", json!({ "cursor": cursor }));
        let run = read_run(&out, &store.item_key().unwrap());
        let now = SystemClock.now();
        let taken = items::take(&store, feed, held.as_deref(), Ok(run), "9.9.9", now).unwrap();
        assert!(matches!(taken, Some(Outcome::Taken(_))), "{taken:?}");
    }

    fn feed_by_id<T: rusqlite::types::FromSql>(&self, feed: i64, column: &str) -> T {
        self.store()
            .query_row(
                &format!("SELECT {column} FROM feeds WHERE id = ?1"),
                [feed],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// How many items the source `feed` holds.
    fn items_of(&self, feed: i64) -> i64 {
        self.store()
            .query_row("SELECT count(*) FROM items WHERE feed = ?1", [feed], |r| {
                r.get(0)
            })
            .unwrap()
    }
}

/// A record line as a source prints it.
fn record(id: &str, at: &str) -> String {
    format!("echo '{}'", json!({"id": id, "rev": 1, "at": at}))
}

fn cursor(c: &str) -> String {
    format!("echo '{}'", json!({ "cursor": c }))
}

/// A script line that waits for the test to make `go`, so the run outlasts every wait the test
/// makes before it; at most 300 s, so a failed test leaves nothing running.
fn wait_for(go: &Path) -> String {
    format!(
        "for _ in $(seq 3000); do [ -e '{}' ] && break; sleep 0.1; done",
        go.display()
    )
}

/// A source that writes its working folder to `<pid>.cwd` and then its pid to `pid` in one step,
/// then sleeps as that pid outlasting every wait a test makes.
fn sleeps_with_pid(pid: &Path) -> String {
    format!(
        "pwd > '{}.cwd'\necho $$ > '{0}.new'\nmv '{0}.new' '{0}'\nexec sleep 300",
        pid.display()
    )
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// Waits for the daemon to say a line starting `source <name>: <said>`.
fn said(d: &Daemon, name: &str, said: &str) {
    let line = format!("source {name}: {said}");
    until(&line, || d.stderr().contains(&line), || d.stderr());
}

#[test]
fn a_run_takes_its_records_and_the_next_run_gets_the_cursor() {
    let s = Sources::new();
    s.add(
        "notes",
        &[
            "echo \"$BRAIN_SOURCE_CURSOR\" >> LOG".to_string(),
            record("a", "2026-12-01T09:00:00Z"),
            record("b", "2026-12-02T09:00:00Z"),
            record("c", "2026-12-03T09:00:00Z"),
            cursor("c1"),
        ]
        .join("\n"),
        5,
    );
    // Nothing else wakes the loop within the test, so the second run comes on the source's due
    // time alone.
    let d = s.daemon(&[
        ("BRAIN_TEST_MINUTE_MS", "200"),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "600000"),
        ("BRAIN_TEST_BACKSTOP_MS", "600000"),
    ]);
    said(&d, "notes", "3 taken, 0 unchanged, 0 refused");
    said(&d, "notes", "0 taken, 3 unchanged, 0 refused");
    let logged = s.logged("notes");
    assert_eq!(logged.lines().take(2).collect::<Vec<_>>(), ["", "c1"]);
    assert_eq!(
        s.feed::<Option<String>>("notes", "cursor").as_deref(),
        Some("c1")
    );
    let at: Vec<(String, String)> = s
        .store()
        .prepare("SELECT source_id, at FROM items ORDER BY source_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let want = [
        ("a", "2026-12-01T09:00:00Z"),
        ("b", "2026-12-02T09:00:00Z"),
        ("c", "2026-12-03T09:00:00Z"),
    ]
    .map(|(id, at)| (id.to_string(), at.to_string()));
    assert_eq!(at, want);
}

#[test]
fn a_source_gets_only_home_path_and_cursor() {
    let s = Sources::new();
    s.add("env", &format!("env > LOG\n{}", cursor("c")), 15);
    let d = s.daemon(&[]);
    said(&d, "env", "0 taken");
    let logged = s.logged("env");
    let home = s.h.home.path().to_str().unwrap();
    for line in logged.lines() {
        assert!(!line.starts_with("BRAIN_HOME="), "{logged}");
        assert!(!line.contains(home), "{logged}");
    }
    assert!(
        logged
            .lines()
            .any(|l| l == format!("HOME={}", s.h.user.path().display())),
        "{logged}"
    );
    let mut names: Vec<&str> = logged
        .lines()
        .filter_map(|l| l.split('=').next())
        .filter(|n| !["PWD", "SHLVL", "_"].contains(n))
        .collect();
    names.sort();
    assert_eq!(names, ["BRAIN_SOURCE_CURSOR", "HOME", "PATH"]);
}

#[test]
fn standard_error_is_never_stored() {
    let s = Sources::new();
    s.add(
        "loud",
        &format!(
            "echo SECRET-ERR-TEXT >&2\n{}\nexit 1",
            record("a", "2026-12-01T09:00:00Z")
        ),
        15,
    );
    let d = s.daemon(&[]);
    said(&d, "loud", "failed, exit code 1");
    let store = s.store();
    let tables: Vec<String> = store
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for table in tables {
        let columns: Vec<String> = store
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for column in columns {
            let held: i64 = store
                .query_row(
                    &format!(
                        "SELECT count(*) FROM \"{table}\"
                         WHERE CAST(\"{column}\" AS TEXT) LIKE '%SECRET-ERR-TEXT%'"
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(held, 0, "{table}.{column}");
        }
    }
    assert!(!d.stderr().contains("SECRET-ERR-TEXT"), "{}", d.stderr());
}

#[test]
fn three_failures_are_named_once_in_the_brief_and_status() {
    let s = Sources::new();
    s.add("flaky", "exit 3", 5);
    let d = s.daemon(&[("BRAIN_TEST_MINUTE_MS", "20")]);
    until(
        "three failures",
        || s.feed::<i64>("flaky", "failed_runs") >= 3,
        || d.stderr(),
    );
    until("the notice", || s.notice().is_some(), || d.stderr());
    assert_eq!(s.brief().matches("exit code 3").count(), 1);
    assert!(!s.brief().contains("exit code 3"));
    assert!(s.h.run(&["status"]).contains("exit code 3"));
    s.script("flaky", &cursor("c"));
    until("a good run", || s.notice().is_none(), || d.stderr());
}

#[test]
fn a_crash_after_two_records_takes_nothing() {
    let s = Sources::new();
    s.add(
        "crash",
        &[
            record("a", "2026-12-01T09:00:00Z"),
            record("b", "2026-12-02T09:00:00Z"),
            "exit 1".to_string(),
        ]
        .join("\n"),
        15,
    );
    s.store()
        .execute("UPDATE feeds SET cursor = 'c0' WHERE name = 'crash'", [])
        .unwrap();
    let d = s.daemon(&[]);
    said(&d, "crash", "failed, exit code 1");
    assert_eq!(s.items(), 0);
    assert_eq!(
        s.feed::<Option<String>>("crash", "cursor").as_deref(),
        Some("c0")
    );
}

#[test]
fn a_failing_source_runs_once_per_every() {
    let s = Sources::new();
    s.add("failing", "echo run >> LOG\nexit 1", 5);
    // macOS checks a new program the first time it runs, which would delay the first start
    // alone.
    std::process::Command::new(s.dir.path().join("failing"))
        .status()
        .unwrap();
    fs::remove_file(s.log("failing")).unwrap();
    // Due every 5 s; the loop turns every 100 ms, so a source due again early would run again
    // well within the first 4.5 s.
    let d = s.daemon(&[
        ("BRAIN_TEST_MINUTE_MS", "1000"),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
    ]);
    let tried = || s.feed::<Option<String>>("failing", "last_tried");
    until("the first run", || tried().is_some(), || d.stderr());
    // Timed from the daemon's own stamp of the first start.
    let first: jiff::Timestamp = tried().unwrap().parse().unwrap();
    let at = |ms: i64| first + jiff::SignedDuration::from_millis(ms);
    let runs = || s.logged("failing").lines().count();
    // A time already past is no wait.
    std::thread::sleep(
        Duration::try_from(at(4500).duration_since(SystemClock.now())).unwrap_or_default(),
    );
    assert_eq!(runs(), 1, "{}", d.stderr());
    while runs() < 2 && SystemClock.now() < at(12_000) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(runs() >= 2, "{}", d.stderr());
}

#[test]
fn a_held_source_runs_again_after_an_update() {
    let s = Sources::new();
    s.add(
        "newer",
        &format!(
            "echo '{}'\n{}",
            json!({"id": "a", "rev": 1, "at": null, "colour": "red"}),
            cursor("c")
        ),
        15,
    );
    let d = s.daemon(&[("BRAIN_TEST_VERSION", "0.0.1")]);
    until(
        "the hold",
        || s.feed::<Option<String>>("newer", "held_newer").as_deref() == Some("0.0.1"),
        || d.stderr(),
    );
    until("the notice", || s.notice().is_some(), || d.stderr());
    let brief = s.brief();
    assert_eq!(brief.matches("needs a brain update").count(), 1, "{brief}");
    assert!(brief.contains("newer"), "{brief}");
    drop(d);
    s.script(
        "newer",
        &format!("{}\n{}", record("a", "2026-12-01T09:00:00Z"), cursor("c")),
    );
    // Due again within the test, as it is after an update a while after the hold.
    let d = s.daemon(&[
        ("BRAIN_TEST_VERSION", "0.0.2"),
        ("BRAIN_TEST_MINUTE_MS", "20"),
    ]);
    said(&d, "newer", "1 taken, 0 unchanged, 0 refused");
    assert_eq!(s.feed::<Option<String>>("newer", "held_newer"), None);
    until("the withdrawal", || s.notice().is_none(), || d.stderr());
}

#[test]
fn a_flood_is_taken_and_said_once() {
    let s = Sources::new();
    let flood = brain_index::items::FLOOD + 1;
    s.add(
        "flooder",
        &format!(
            "awk 'BEGIN {{ for (i = 0; i < {flood}; i++) \
             printf \"{{\\\"id\\\":\\\"r%d\\\",\\\"rev\\\":1,\\\"at\\\":null}}\\n\", i }}'\n{}",
            cursor("c")
        ),
        15,
    );
    let d = s.daemon(&[]);
    said(&d, "flooder", &format!("{flood} taken"));
    until("the notice", || s.notice().is_some(), || d.stderr());
    assert_eq!(s.brief().matches("flooder").count(), 1);
    assert!(!s.brief().contains("flooder"));
}

#[test]
fn a_save_during_a_long_run_is_indexed() {
    let s = Sources::new();
    let go = s.dir.path().join("go");
    s.add(
        "slow",
        &format!(
            "echo start >> LOG\n{}\necho end >> LOG\n{}",
            wait_for(&go),
            cursor("c")
        ),
        15,
    );
    let d = s.daemon(&[]);
    until(
        "the run",
        || s.logged("slow").contains("start"),
        || d.stderr(),
    );
    std::thread::sleep(Duration::from_secs(1));
    s.h.put("pelican.md", "pelicans nest by the lake\n");
    let found = || {
        let hits = s.h.json(&["search", "--json", "pelicans"]);
        !hits["hits"].as_array().unwrap().is_empty()
    };
    until("the saved note", found, || d.stderr());
    assert!(!s.logged("slow").contains("end"), "{}", d.stderr());
    fs::write(&go, "").unwrap();
    said(&d, "slow", "0 taken");
}

#[test]
fn a_restored_store_holds_its_sources() {
    let s = Sources::new();
    s.add("kept", &format!("echo ran >> LOG\n{}", cursor("c")), 5);
    let today = SystemClock.today();
    store::copy_today(&s.data(), today).unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", s.h.store_db().display()));
    }
    assert!(matches!(
        store::restore(&s.data(), today).unwrap(),
        store::Restored::FromCopy(_)
    ));
    assert_eq!(s.feed::<i64>("kept", "held_restored"), 1);
    // The loop turns every 100 ms and the source is due each second.
    let d = s.daemon(&[
        ("BRAIN_TEST_MINUTE_MS", "200"),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
    ]);
    until("the notice", || s.notice().is_some(), || d.stderr());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(s.logged("kept"), "", "{}", d.stderr());
    let brief = s.brief();
    assert_eq!(brief.matches("waits for a new yes").count(), 1, "{brief}");
    assert!(brief.contains("kept"), "{brief}");
    assert!(!s.brief().contains("waits for a new yes"));
}

#[test]
fn a_run_the_store_cannot_keep_counts_as_failed() {
    let s = Sources::new();
    s.add(
        "unkept",
        &format!("{}\n{}", record("a", "2026-12-01T09:00:00Z"), cursor("c")),
        5,
    );
    s.store()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON items
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
        )
        .unwrap();
    let d = s.daemon(&[("BRAIN_TEST_MINUTE_MS", "20")]);
    said(&d, "unkept", "failed, brain could not keep its run");
    until(
        "three failures",
        || s.feed::<i64>("unkept", "failed_runs") >= 3,
        || d.stderr(),
    );
    assert_eq!(s.items(), 0);
    assert_eq!(s.feed::<Option<String>>("unkept", "cursor"), None);
    until("the notice", || s.notice().is_some(), || d.stderr());
    let status = s.h.run(&["status"]);
    assert!(status.contains("brain could not keep its run"), "{status}");
}

#[test]
fn each_way_a_run_ends_is_kept() {
    let s = Sources::new();
    let ends = [
        ("exits", "exit 3", "exit code 3"),
        ("killed", "kill -9 $$", "killed by a signal"),
        ("slow", "sleep 300", "timed out"),
        ("loud", "head -c 70000000 /dev/zero", "too much output"),
        (
            "binary",
            "printf '\\377\\n{\"cursor\":\"c\"}\\n'",
            "output that is not text",
        ),
    ];
    for (name, body, _) in ends {
        s.add(name, body, 15);
    }
    let missing = s.dir.path().join("no-such-program");
    s.add_command("missing", &[missing.to_str().unwrap()], 15);
    // Long enough for 64 MiB through a pipe under load, and "slow" said well inside `said`.
    let d = s.daemon(&[("BRAIN_TEST_SOURCE_LIMIT_MS", "10000")]);
    let all = ends
        .iter()
        .map(|&(name, _, end)| (name, end))
        .chain([("missing", "could not start")]);
    let missing_said = "source missing: could not start: No such file or directory";
    until(
        missing_said,
        || d.stderr().contains(missing_said),
        || d.stderr(),
    );
    for (name, end) in all {
        said(&d, name, &format!("failed, {end}"));
        assert_eq!(
            s.feed::<Option<String>>(name, "last_end").as_deref(),
            Some(end),
            "{name}"
        );
    }
}

#[test]
fn a_run_whose_source_changed_is_not_taken() {
    let s = Sources::new();
    let go = s.dir.path().join("go");
    s.add(
        "moving",
        &format!(
            "echo start >> LOG\n{}\n{}\n{}",
            wait_for(&go),
            record("a", "2026-12-01T09:00:00Z"),
            cursor("c")
        ),
        15,
    );
    let d = s.daemon(&[]);
    until(
        "the run",
        || s.logged("moving").contains("start"),
        || d.stderr(),
    );
    s.store()
        .execute(
            "UPDATE feeds SET cursor = 'moved' WHERE name = 'moving'",
            [],
        )
        .unwrap();
    fs::write(&go, "").unwrap();
    said(&d, "moving", "not taken, the source changed while it ran");
    assert_eq!(s.items(), 0);
    assert_eq!(
        s.feed::<Option<String>>("moving", "cursor").as_deref(),
        Some("moved")
    );
}

#[test]
fn a_store_that_refuses_the_runner_is_said_once() {
    let s = Sources::new();
    s.add("refused", "exit 0", 5);
    s.store()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE UPDATE OF last_tried ON feeds
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
        )
        .unwrap();
    let d = s.daemon(&[("BRAIN_TEST_REQUEST_EVERY_MS", "100")]);
    let lines = || {
        d.stderr()
            .lines()
            .filter(|l| l.starts_with("sources: "))
            .count()
    };
    until("the refusal", || lines() >= 1, || d.stderr());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(lines(), 1, "{}", d.stderr());
}

#[test]
fn a_running_source_is_not_started_again() {
    let s = Sources::new();
    let go = s.dir.path().join("go");
    s.add("long", &format!("echo start >> LOG\n{}", wait_for(&go)), 5);
    // Due every second and looked at every 100 ms, while the run goes on until the test ends it.
    let d = s.daemon(&[
        ("BRAIN_TEST_MINUTE_MS", "200"),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "100"),
    ]);
    until(
        "the run",
        || s.logged("long").contains("start"),
        || d.stderr(),
    );
    // Three times its every from the daemon's own stamp of the start.
    let tried: jiff::Timestamp = s.feed::<String>("long", "last_tried").parse().unwrap();
    let after = tried + jiff::SignedDuration::from_secs(3);
    std::thread::sleep(
        Duration::try_from(after.duration_since(SystemClock.now())).unwrap_or_default(),
    );
    assert_eq!(s.logged("long").lines().count(), 1, "{}", d.stderr());
    fs::write(&go, "").unwrap();
    said(&d, "long", "failed, no cursor line");
}

#[test]
fn a_run_that_panics_is_counted_and_runs_again() {
    let s = Sources::new();
    s.add("panics", &format!("echo run >> LOG\n{}", cursor("c")), 5);
    let d = s.daemon(&[
        ("BRAIN_TEST_RUN_PANICS", "1"),
        ("BRAIN_TEST_MINUTE_MS", "20"),
    ]);
    until(
        "two counted runs",
        || s.feed::<i64>("panics", "failed_runs") >= 2,
        || d.stderr(),
    );
    assert_eq!(
        s.feed::<Option<String>>("panics", "last_end").as_deref(),
        Some("brain could not keep its run")
    );
    assert!(s.logged("panics").lines().count() >= 2);
}

#[test]
fn a_source_running_when_the_daemon_starts_over_is_killed() {
    let s = Sources::new();
    let pid = s.dir.path().join("pid");
    s.add("sleeper", &sleeps_with_pid(&pid), 15);
    let d = s.daemon(&[]);
    until("the run", || pid.exists(), || d.stderr());
    let pid = fs::read_to_string(&pid).unwrap();
    assert!(alive(&pid));
    let next = tempfile::tempdir().unwrap();
    s.h.run(&[
        "init",
        "--me",
        "robin",
        "--vault",
        next.path().to_str().unwrap(),
    ]);
    until(
        "the start over",
        || d.stderr().contains("starting over"),
        || d.stderr(),
    );
    until("the source killed", || !alive(&pid), || d.stderr());
}

/// Sends the daemon SIGTERM, as `brain stop` does through launchd, and waits for it to end by
/// that signal, as launchd expects of a stopped program.
fn stop(d: &mut Daemon) {
    let daemon = d.pid().to_string();
    assert!(
        std::process::Command::new("kill")
            .args(["-TERM", &daemon])
            .status()
            .unwrap()
            .success()
    );
    let stopped = Instant::now();
    let ended = loop {
        if let Some(ended) = d.ended() {
            break ended;
        }
        assert!(
            stopped.elapsed() < Duration::from_secs(20),
            "{}",
            d.stderr()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&ended),
        Some(15),
        "{}",
        d.stderr()
    );
}

#[test]
fn a_stop_ends_every_running_source() {
    let s = Sources::new();
    let pid = s.dir.path().join("pid");
    s.add("sleeper", &sleeps_with_pid(&pid), 15);
    let mut d = s.daemon(&[]);
    until("the run", || pid.exists(), || d.stderr());
    let folder = PathBuf::from(
        fs::read_to_string(pid.with_extension("cwd"))
            .unwrap()
            .trim_end(),
    );
    assert!(folder.is_dir(), "{}", folder.display());
    let pid = fs::read_to_string(&pid).unwrap();
    assert!(alive(&pid));
    // Two saves, each a pass of its own, so a whole turn of the loop goes by with the source
    // running before the stop.
    for note in ["first.md", "second.md"] {
        let passes = d.passes();
        s.h.put(note, "pelicans nest by the lake\n");
        until("the pass", || d.passes() > passes, || d.stderr());
    }
    stop(&mut d);
    assert!(d.stderr().contains("asked to stop"), "{}", d.stderr());
    assert!(!alive(&pid), "{}", d.stderr());
    assert!(!folder.exists(), "{} is left behind", folder.display());
}

#[test]
fn a_stop_with_no_source_running_ends_at_once() {
    let s = Sources::new();
    s.add("once", &cursor("1"), 15);
    let gate = s.dir.path().join("gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let mut d = s.daemon(&[("BRAIN_TEST_SHARE_GATE", gate.to_str().unwrap())]);
    said(&d, "once", "0 taken, 0 unchanged, 0 refused");
    // A share request holds the loop at the gate, shut for the rest of the test, as a long pass
    // would hold it.
    let requests = s.data().join("requests");
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("share.json"), "{}").unwrap();
    until("the held loop", || waiting.exists(), || d.stderr());
    stop(&mut d);
    assert!(waiting.exists());
}

/// `brain source check` of the script `body`, in a brain that was never set up.
fn check(body: &str, env: &[(&str, &str)]) -> (Sources, std::process::Output) {
    let s = Sources {
        h: Home::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let script = s.script("source", body);
    let out =
        s.h.brain()
            .args(["source", "check", script.to_str().unwrap()])
            .envs(env.iter().copied())
            .output()
            .unwrap();
    (s, out)
}

#[test]
fn source_check_prints_standard_error_and_writes_nothing() {
    let (s, out) = check(
        &[
            record("a", "2026-12-01T09:00:00Z"),
            format!(
                "echo '{}'",
                json!({"id": "b", "rev": 1, "at": null, "link": "http://example.com/b"})
            ),
            cursor("9"),
            "echo oops >&2".to_string(),
        ]
        .join("\n"),
        &[],
    );
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("line 2:"), "{stdout}");
    assert!(stdout.contains("cursor 9"), "{stdout}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("oops"), "{stderr}");
    // The home `Home::brain` gives brain as BRAIN_HOME.
    assert!(!s.data().exists());
}

/// The report of a check that ran, its exit asserted: 0 only for a run brain would take.
fn reported(out: &std::process::Output, taken: bool) -> String {
    assert_eq!(out.status.success(), taken, "{out:?}");
    if !taken {
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "brain: this run would not be taken\n"
        );
    }
    String::from_utf8(out.stdout.clone()).unwrap()
}

#[test]
fn source_check_reports_each_line_the_cursor_and_how_the_run_ended() {
    let lines = [
        json!({"id": "err-1", "rev": 1, "at": "2026-12-01T09:00:00Z",
               "about": [{"app": "shop"}, {"release": "1.4.2"}],
               "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H",
                             "dims": {}}]}),
        json!({"id": "err-2", "rev": 1, "at": null, "about": [{"app": "shop"}]}),
        json!({"id": "err-3", "rev": 1, "at": null, "link": "http://example.com/3"}),
        json!({"id": "err-4", "rev": 1, "at": null, "colour": "red"}),
    ];
    let body: Vec<String> = lines
        .iter()
        .map(|l| format!("echo '{l}'"))
        .chain([cursor("c1")])
        .collect();
    let (_, out) = check(&body.join("\n"), &[]);
    // Held for a brain update by its newer line.
    assert_eq!(
        reported(&out, false),
        "record err-1: at 2026-12-01T09:00:00Z, 2 keys, 1 measure\n\
         record err-2: at null, 1 key, 0 measures\n\
         line 3: link is not an https address\n\
         line 4: what this brain does not know, field colour\n\
         cursor c1\n\
         ended: exit code 0\n\
         nothing was written\n"
    );
}

#[test]
fn source_check_says_how_a_run_that_cannot_be_taken_ended() {
    let a = record("a", "2026-12-01T09:00:00Z");
    let (_, out) = check(&a, &[]);
    assert_eq!(
        reported(&out, false),
        "record a: at 2026-12-01T09:00:00Z, 0 keys, 0 measures\n\
         ended: no cursor line\n\
         nothing was written\n"
    );
    let (_, out) = check(&format!("{a}\n{}\nexit 3", cursor("c1")), &[]);
    assert_eq!(
        reported(&out, false),
        "ended: exit code 3\nnothing was written\n"
    );
}

#[test]
fn source_check_runs_for_the_daemons_time_limit() {
    // A run that ends well 25 times the limit later, so only the limit can end it.
    let body = format!("sleep 5\n{}", cursor("c"));
    let (_, out) = check(&body, &[("BRAIN_TEST_SOURCE_LIMIT_MS", "200")]);
    assert_eq!(
        reported(&out, false),
        "ended: timed out\nnothing was written\n"
    );
}

#[test]
fn source_check_gives_the_source_its_arguments_and_what_the_daemon_gives_it() {
    let s = Sources {
        h: Home::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let script = s.script(
        "env",
        &format!("env > LOG\necho \"$@\" >> LOG\n{}", cursor("c")),
    );
    let out =
        s.h.brain()
            .args([
                "source",
                "check",
                script.to_str().unwrap(),
                "--replay",
                "-x",
            ])
            .output()
            .unwrap();
    reported(&out, true);
    let logged = s.logged("env");
    let mut lines: Vec<&str> = logged
        .lines()
        .filter(|l| !["PWD=", "SHLVL=", "_="].iter().any(|n| l.starts_with(n)))
        .filter(|l| !l.starts_with("PATH="))
        .collect();
    lines.sort();
    let home = format!("HOME={}", s.h.user.path().display());
    assert_eq!(
        lines,
        ["--replay -x", "BRAIN_SOURCE_CURSOR=", home.as_str()]
    );
}

#[test]
fn source_check_of_a_program_that_cannot_start_fails() {
    let h = Home::new();
    let missing = h.user.path().join("no-such-program");
    let out = h
        .brain()
        .args(["source", "check", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "brain: could not start: No such file or directory (os error 2)\n"
    );
}

#[test]
fn source_check_interrupted_ends_its_source() {
    use std::os::unix::process::ExitStatusExt;
    let s = Sources {
        h: Home::new(),
        dir: tempfile::tempdir().unwrap(),
    };
    let pid = s.dir.path().join("pid");
    let script = s.script("sleeper", &sleeps_with_pid(&pid));
    let mut brain =
        s.h.command()
            .args(["source", "check", script.to_str().unwrap()])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
    until("the run", || pid.exists(), String::new);
    let pid = fs::read_to_string(&pid).unwrap();
    assert!(
        std::process::Command::new("kill")
            .args(["-INT", &brain.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let interrupted = Instant::now();
    let ended = loop {
        if let Some(ended) = brain.try_wait().unwrap() {
            break Some(ended);
        }
        if interrupted.elapsed() >= Duration::from_secs(20) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let left = alive(&pid);
    // However it failed, nothing the test started runs on.
    if ended.is_none() {
        let _ = brain.kill();
        let _ = brain.wait();
    }
    if left {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", pid.trim()])
            .status();
    }
    let ended = ended.expect("brain did not end after the interrupt");
    assert!(!left, "the source outlived the check");
    // Ended by the interrupt itself, as a shell expects of an interrupted program.
    assert_eq!(ended.signal(), Some(2));
}

/// Leaves a request to add a source, as `source_add` leaves one.
pub(crate) fn leave_source_request(h: &Home) {
    leave_source_request_at(h, SystemClock.now());
}

fn leave_source_request_at(h: &Home, at: jiff::Timestamp) {
    let add = json!({"kind": "add", "name": "errors", "command": ["/bin/true"],
                     "personal": false, "every_mins": 15});
    leave_ask(h, at, add);
}

/// Leaves a source request of `ask`, as the source tools leave one.
fn leave_ask(h: &Home, at: jiff::Timestamp, ask: Value) {
    let requests = h.home.path().join("data/requests");
    fs::create_dir_all(&requests).unwrap();
    let ask = json!({"at": at, "ask": ask});
    let written = requests.join("source.new");
    fs::write(&written, ask.to_string()).unwrap();
    fs::rename(written, requests.join("source.json")).unwrap();
}

/// A source that runs every 100 ms of a daemon started with `BRAIN_TEST_MINUTE_MS=20`, so each
/// of its runs said is a turn of the daemon's loop.
pub(crate) fn ticking(h: &Home) {
    Store::open(&h.home.path().join("data"))
        .unwrap()
        .add_feed("tick", &["/bin/true".into()], 5, false, SystemClock.now())
        .unwrap();
}

/// Waits for the ticking source to run `n` more times.
pub(crate) fn turns(d: &Daemon, n: usize) {
    let ran = || d.stderr().matches("source tick: ").count();
    let from = ran();
    until("more turns", || ran() >= from + n, || d.stderr());
}

#[test]
fn a_share_window_waits_for_a_source_window() {
    use super::clients::window::{held, shown};
    let s = Sources::new();
    ticking(&s.h);
    leave_source_request(&s.h);
    let (stub, release) = held(&s.h, 1);
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
        ("BRAIN_TEST_MINUTE_MS", "20"),
    ]);
    until(
        "the source window",
        || shown(&s.h).len() == 1,
        || d.stderr(),
    );
    let passes = d.passes();
    super::share::leave_whole(&s.h);
    turns(&d, 5);
    assert_eq!(shown(&s.h).len(), 1, "the share window opened beside it");
    // A request waiting for another window gets its pass once it can be asked about, not before.
    assert_eq!(d.passes(), passes, "{}", d.stderr());
    fs::write(&release, "").unwrap();
    until("the share window", || shown(&s.h).len() == 2, || d.stderr());
    fs::write(&release, "").unwrap();
    assert!(
        !s.h.home.path().join("overlap").exists(),
        "two windows were open at once"
    );
}

#[test]
fn a_failed_purge_makes_nothing_personal() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    let record = json!({"id": "rec-1", "rev": 1, "at": "2026-12-07T09:00:00Z",
                        "title": "Title of rec-1"});
    s.take(feed, &[record]);
    miss(&s, &trace_id("errors", "rec-1"));
    Connection::open(s.data().join("activity.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE DELETE ON misses
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
        )
        .unwrap();
    let (said, error) = Mcp::start(&s.h).text("source_personal", json!({"name": "errors"}));
    assert!(error, "{said}");
    assert!(said.contains("refused by the test"), "{said}");
    assert!(!s.feed_by_id::<bool>(feed, "personal"));
    let held: (String, String) = s
        .store()
        .query_row("SELECT source_id, title FROM items", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(held, ("rec-1".into(), "Title of rec-1".into()));
}

#[test]
fn a_source_window_waits_for_a_share_window() {
    use super::clients::window::{shown, stub};
    let s = Sources::new();
    super::share::leave_whole(&s.h);
    leave_source_request(&s.h);
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub(&s.h, 1, 2)),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ]);
    until(
        "both windows shown",
        || shown(&s.h).len() == 2,
        || d.stderr(),
    );
    assert!(
        !s.h.home.path().join("overlap").exists(),
        "two windows were open at once"
    );
}

#[test]
fn each_source_request_gets_its_window() {
    use super::clients::window::{shown, stub};
    let s = Sources::new();
    leave_source_request(&s.h);
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub(&s.h, 1, 0)),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ]);
    let not_now = || d.stderr().matches("source window: not now").count();
    until(
        "the first window answered",
        || not_now() == 1,
        || d.stderr(),
    );
    leave_source_request(&s.h);
    until(
        "the second window answered",
        || not_now() == 2,
        || d.stderr(),
    );
    assert_eq!(shown(&s.h).len(), 2);
    assert!(
        !d.stderr().contains("source window: failed"),
        "{}",
        d.stderr()
    );
}

#[test]
fn a_stale_source_request_opens_no_window_and_is_said() {
    use super::clients::window::{shown, stub};
    let s = Sources::new();
    leave_source_request_at(
        &s.h,
        SystemClock.now() - jiff::SignedDuration::from_mins(20),
    );
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub(&s.h, 0, 0)),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ]);
    let said = "source window: failed: a source request from ";
    until(said, || d.stderr().contains(said), || d.stderr());
    assert!(shown(&s.h).is_empty());
    let (reply, _) = Mcp::start(&s.h).text("source_personal", json!({"name": "errors"}));
    assert!(
        reply.starts_with("the last source window: failed: a source request from "),
        "{reply}"
    );
    assert!(reply.contains("was too old to ask about"), "{reply}");
}

#[test]
fn what_a_source_window_came_to_is_said_when_it_cannot_be_kept() {
    use super::clients::window::stub;
    let s = Sources::new();
    s.store()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON meta WHEN NEW.key = 'source.result'
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
        )
        .unwrap();
    leave_source_request(&s.h);
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub(&s.h, 1, 0)),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ]);
    let said = "refused by the test";
    until(said, || d.stderr().contains(said), || d.stderr());
    let line = d
        .stderr()
        .lines()
        .find(|l| l.contains(said))
        .unwrap()
        .to_string();
    assert!(line.starts_with("source window: "), "{line}");
}

/// Waits for the daemon to say what a source window came to.
#[cfg(target_os = "macos")]
fn window_came_to(d: &Daemon, outcome: &str) {
    let line = format!("source window: {outcome}");
    until(&line, || d.stderr().contains(&line), || d.stderr());
}

#[cfg(target_os = "macos")]
#[test]
fn source_add_opens_a_window_and_adds_nothing_on_no() {
    let s = Sources::new();
    let script = s.script("errors", &format!("echo ran >> LOG\n{}", cursor("c1")));
    let d = s.asking("exit 1", &[]);
    let mut m = Mcp::start(&s.h);
    let command = json!([script, "--since", "1 hour"]);
    let args = json!({"name": "errors", "command": command, "personal": false});
    let (said, error) = m.text("source_add", args);
    assert!(!error, "{said}");
    assert_eq!(
        said,
        "brain is asking you in a window on your screen; nothing is read until you say yes"
    );
    window_came_to(&d, "not now");
    let shown = shown(&s.h).join("\n");
    let words = [
        format!("{} --since '1 hour'", script.display()),
        "every 15 minutes".into(),
        "stays private to you".into(),
        "Keychain or a password manager".into(),
    ];
    for words in words {
        assert!(shown.contains(&words), "{words}: {shown}");
    }
    assert!(shown.starts_with("run|Add this source?|"), "{shown}");
    assert!(shown.ends_with("|Add"), "{shown}");
    assert_eq!(
        s.store()
            .query_row("SELECT count(*) FROM feeds", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(s.logged("errors"), "");
    // What the window came to is said once, at the start of the next source reply.
    let (said, _) = m.text("source_personal", json!({"name": "errors"}));
    assert!(
        said.starts_with("the last source window: not now\n"),
        "{said}"
    );
    let (said, _) = m.text("source_personal", json!({"name": "errors"}));
    assert!(!said.contains("the last source window"), "{said}");
}

#[cfg(target_os = "macos")]
#[test]
fn source_add_on_yes_runs_the_source() {
    let s = Sources::new();
    let script = s.script("errors", &format!("echo ran >> LOG\n{}", cursor("c1")));
    let d = s.asking("exit 0", &[]);
    let mut m = Mcp::start(&s.h);
    let args = json!({"name": "errors", "command": [script], "personal": true});
    let (reply, error) = m.text("source_add", args);
    assert!(!error, "{reply}");
    window_came_to(&d, "added errors");
    said(&d, "errors", "0 taken, 0 unchanged, 0 refused");
    assert_eq!(s.logged("errors").lines().next(), Some("ran"));
    assert!(s.feed::<bool>("errors", "personal"));
    assert_eq!(s.feed::<u32>("errors", "every_mins"), 15);
    let (reply, error) = m.text("source_personal", json!({"name": "errors"}));
    assert!(!error, "{reply}");
    assert_eq!(
        reply,
        "the last source window: added errors\nerrors is already personal"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_new_yes_lifts_a_restore_hold() {
    let s = Sources::new();
    let script = s.script("kept", &format!("echo ran >> LOG\n{}", cursor("c")));
    let feed = s.add_command("kept", &[script.to_str().unwrap()], 5);
    s.store()
        .execute("UPDATE feeds SET held_restored = 1", [])
        .unwrap();
    let d = s.asking("exit 0", &[]);
    let (reply, error) =
        Mcp::start(&s.h).text("source_add", json!({"name": "kept", "personal": false}));
    assert!(!error, "{reply}");
    window_came_to(&d, "added kept");
    said(&d, "kept", "0 taken, 0 unchanged, 0 refused");
    assert!(!s.feed_by_id::<bool>(feed, "held_restored"));
    let shown = shown(&s.h).join("\n");
    let held = format!("{}", script.display());
    assert!(
        shown.contains(&held) && shown.contains("every 5 minutes"),
        "{shown}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_second_request_waits_for_the_first() {
    let s = Sources::new();
    // Held as a running daemon holds it, with no loop to take the request.
    let _daemon =
        brain_platform::fs::Lock::acquire(&s.data().join(brain_index::files::DAEMON_LOCK)).unwrap();
    let mut m = Mcp::start(&s.h);
    let first = json!({"name": "errors", "command": ["/bin/true"], "personal": false});
    let (said, error) = m.text("source_add", first);
    assert!(!error, "{said}");
    let file = s.data().join("requests/source.json");
    let request = fs::read(&file).unwrap();
    let asked: Value = serde_json::from_slice(&request).unwrap();
    assert_eq!(
        asked["ask"],
        json!({"kind": "add", "name": "errors", "command": ["/bin/true"], "personal": false,
               "every_mins": 15})
    );
    let second = json!({"name": "other", "command": ["/bin/false"], "personal": true});
    let (said, error) = m.text("source_add", second);
    assert!(error, "{said}");
    assert!(
        said.contains("a source window is already waiting"),
        "{said}"
    );
    assert_eq!(fs::read(&file).unwrap(), request);
}

/// Leaves a trace of a call whose reply named `source`, as a `measures` call names an item.
fn trace(s: &Sources, source: &str) {
    use brain_reflex::trace::{Call, Kind, Reply, Run};
    let traces = brain_reflex::trace::Store::open(&s.data().join(brain_reflex::TRACES)).unwrap();
    let mut run = Run::record(&traces, "mcp");
    let request = json!({});
    let sources = [source];
    let mut call = Call::new(Kind::Tool, "measures", &request);
    call.sources = &sources;
    run.call(call, || Ok(Reply::new(json!({})))).unwrap();
    run.finish().unwrap();
}

fn activity(s: &Sources) -> Activity {
    Activity::open(&s.data().join("activity.db")).unwrap()
}

/// Leaves a miss whose source is `source`, as an agent copies an item's id from its fence.
fn miss(s: &Sources, source: &str) {
    let miss = Reported {
        kind: "missing",
        query: "what failed",
        expected: "the error",
        truth: "it timed out",
        source,
        shown: None,
    };
    activity(s)
        .report_miss(SystemClock.now(), brain_report::Door::ClaudeCode, &miss)
        .unwrap();
}

/// The source of each miss brain keeps.
fn missed(s: &Sources) -> Vec<String> {
    let misses = activity(s).misses().unwrap();
    misses.into_iter().map(|m| m.source).collect()
}

fn traced(s: &Sources, source: &str) -> i64 {
    Connection::open(s.data().join(brain_reflex::TRACES))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM span_sources WHERE source = ?1",
            [source],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn source_personal_clears_what_is_held() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    let record = |id: &str, rev: i64| {
        json!({"id": id, "rev": rev, "at": "2026-12-07T09:00:00Z", "title": format!("Title of {id}"),
               "gist": format!("gist of {id}"), "link": format!("https://errors.example.com/{id}")})
    };
    s.take(feed, &[record("rec-1", 1), record("rec-2", 1)]);
    let traced_id = trace_id("errors", "rec-1");
    trace(&s, &traced_id);
    miss(&s, &traced_id);
    let mut m = Mcp::start(&s.h);
    let (said, error) = m.text("source_personal", json!({"name": "errors"}));
    assert!(!error, "{said}");
    assert!(said.starts_with("errors is personal now"), "{said}");
    let held = every_value(&s.h.store_db());
    for plain in [
        "rec-1",
        "rec-2",
        "Title of",
        "gist of",
        "errors.example.com",
    ] {
        assert!(!held.contains(plain), "{plain}");
    }
    assert_eq!(traced(&s, &traced_id), 0);
    assert_eq!(missed(&s), [""; 0]);
    s.take(feed, &[record("rec-1", 2)]);
    assert_eq!(s.items_of(feed), 2);
    let (said, _) = m.text("source_personal", json!({"name": "errors"}));
    assert_eq!(said, "errors is already personal");
    s.take(feed, &[record("rec-1", 3)]);
    assert_eq!(s.items_of(feed), 2);
    let personal = Store::open(&s.data())
        .unwrap()
        .add_feed("orders", &["/bin/true".into()], 15, true, SystemClock.now())
        .unwrap();
    s.take(personal, &[record("order-1", 1)]);
    let (said, _) = m.text("source_personal", json!({"name": "orders"}));
    assert_eq!(said, "orders is already personal");
    s.take(personal, &[record("order-1", 2)]);
    assert_eq!(s.items_of(personal), 1);
}

/// The purges removed sources still owe.
fn owed(s: &Sources) -> Vec<String> {
    let store = s.store();
    let mut st = store
        .prepare("SELECT source FROM item_purges ORDER BY source")
        .unwrap();
    let owed = st.query_map([], |r| r.get(0)).unwrap();
    owed.map(Result::unwrap).collect()
}

#[cfg(target_os = "macos")]
#[test]
fn source_remove_after_yes_leaves_no_row() {
    let s = Sources::new();
    let record = |id: &str| {
        json!({"id": id, "rev": 1, "at": "2026-12-07T09:00:00Z", "title": format!("Title of {id}"),
               "about": [{"company": "example.com"}],
               "measures": [{"name": "errors", "value": 3, "unit": "count", "window": "PT1H",
                             "dims": {}}]})
    };
    let feed = s.add_command("errors", &["/bin/true"], 60);
    s.take(feed, &[record("a"), record("b")]);
    let other = s.add_command("other", &["/bin/true"], 60);
    s.take(other, &[record("a")]);
    let (gone, kept) = (trace_id("errors", "a"), trace_id("other", "a"));
    for source in [&gone, &kept] {
        trace(&s, source);
        miss(&s, source);
    }
    let d = s.asking("exit 0", &[]);
    let mut m = Mcp::start(&s.h);
    let (said, error) = m.text("source_remove", json!({"name": "errors"}));
    assert!(!error, "{said}");
    assert_eq!(
        said,
        "brain is asking you in a window on your screen; nothing is removed until you say yes"
    );
    window_came_to(&d, "removed errors");
    assert_eq!(
        shown(&s.h),
        [
            "run|Remove this source?|brain will stop running errors and delete the 2 items it read \
          from it.|Remove"
        ]
    );
    for table in ["feeds", "items", "item_keys", "item_measures"] {
        let left: i64 = s
            .store()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1, "{table}");
    }
    assert_eq!(s.feed::<i64>("other", "id"), other);
    until(
        "the purges",
        || traced(&s, &gone) == 0 && missed(&s) == [kept.clone()] && owed(&s).is_empty(),
        || d.stderr(),
    );
    assert_eq!(traced(&s, &kept), 1);
    let (said, error) = m.text("source_remove", json!({"name": "errors"}));
    assert!(error, "{said}");
    assert_eq!(
        said,
        "the last source window: removed errors\nbrain has no source by that name"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_run_for_a_removed_source_takes_nothing() {
    let s = Sources::new();
    let go = s.dir.path().join("go");
    s.add(
        "moving",
        &format!(
            "echo start >> LOG\n{}\n{}\n{}",
            wait_for(&go),
            record("a", "2026-12-01T09:00:00Z"),
            cursor("c")
        ),
        15,
    );
    let d = s.asking("exit 0", &[]);
    until(
        "the run",
        || s.logged("moving").contains("start"),
        || d.stderr(),
    );
    let (reply, error) = Mcp::start(&s.h).text("source_remove", json!({"name": "moving"}));
    assert!(!error, "{reply}");
    window_came_to(&d, "removed moving");
    fs::write(&go, "").unwrap();
    said(&d, "moving", "not taken, the source changed while it ran");
    assert_eq!(s.items(), 0);
}

#[test]
fn removing_rollouts_is_refused() {
    let s = Sources::new();
    // As slice 2's migration makes it, with no command.
    s.add_command("rollouts", &[], 15);
    let (said, error) = Mcp::start(&s.h).text("source_remove", json!({"name": "rollouts"}));
    assert!(error, "{said}");
    assert!(said.contains("and not rollouts"), "{said}");
    assert!(!s.data().join("requests/source.json").exists());
    assert_eq!(s.feed::<String>("rollouts", "command"), "[]");
}

#[test]
fn removing_a_source_brain_does_not_hold_is_refused() {
    let s = Sources::new();
    let (said, error) = Mcp::start(&s.h).text("source_remove", json!({"name": "errors"}));
    assert!(error, "{said}");
    assert_eq!(said, "brain has no source by that name");
    assert!(!s.data().join("requests/source.json").exists());
}

#[test]
fn a_purge_that_fails_is_owed_until_it_is_done() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    s.take(feed, &[json!({"id": "a", "rev": 1, "at": null})]);
    let gone = trace_id("errors", "a");
    trace(&s, &gone);
    miss(&s, &gone);
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    let refuse = |db: &str, table: &str| {
        let refused = format!("{table} refused by the test");
        Connection::open(s.data().join(db))
            .unwrap()
            .execute_batch(&format!(
                "CREATE TRIGGER refuse BEFORE DELETE ON {table}
                 BEGIN SELECT RAISE(ABORT, '{refused}'); END;"
            ))
            .unwrap();
        refused
    };
    let allow = |db: &str| {
        Connection::open(s.data().join(db))
            .unwrap()
            .execute_batch("DROP TRIGGER refuse")
            .unwrap();
    };
    let traces_refused = refuse(brain_reflex::TRACES, "runs");
    let misses_refused = refuse("activity.db", "misses");
    let d = s.daemon(&[]);
    let refused = |said: &str| until(said, || d.stderr().contains(said), || d.stderr());
    refused(&traces_refused);
    assert_eq!(owed(&s), [trace_id("errors", ""), gone.clone()]);
    assert_eq!((traced(&s, &gone), missed(&s)), (1, vec![gone.clone()]));
    allow(brain_reflex::TRACES);
    refused(&misses_refused);
    assert_eq!(owed(&s), [trace_id("errors", "")]);
    assert_eq!((traced(&s, &gone), missed(&s)), (0, vec![gone.clone()]));
    allow("activity.db");
    until(
        "the purges",
        || owed(&s).is_empty() && missed(&s).is_empty(),
        || d.stderr(),
    );
}

#[test]
fn a_request_to_remove_a_source_brain_no_longer_holds_opens_no_window() {
    use super::clients::window::{shown, stub};
    let s = Sources::new();
    leave_ask(
        &s.h,
        SystemClock.now(),
        json!({"kind": "remove", "name": "errors"}),
    );
    let d = s.daemon(&[
        ("BRAIN_TEST_DIALOG", &stub(&s.h, 0, 0)),
        ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
    ]);
    let said = "source window: failed: brain has no source by that name";
    until(said, || d.stderr().contains(said), || d.stderr());
    assert!(shown(&s.h).is_empty());
}

#[test]
fn a_pass_with_nothing_owed_opens_no_activity() {
    let s = Sources::new();
    // An activity store no one can open: had a pass opened it, the pass would say so.
    fs::create_dir_all(s.data().join("activity.db")).unwrap();
    let d = s.daemon(&[]);
    d.wait_for_passes(1);
    assert!(
        !d.stderr()
            .contains("what removed and personal sources held"),
        "{}",
        d.stderr()
    );
}

/// Reports a miss quoting an id of `errors` brain never held, so only the source's prefix names
/// it.
fn quote_unheld(activity: &Activity) {
    let quoted = Reported {
        kind: "missing",
        query: "what failed",
        expected: "the error",
        truth: "see item:errors:zzz",
        source: "x",
        shown: None,
    };
    activity
        .report_miss(SystemClock.now(), brain_report::Door::ClaudeCode, &quoted)
        .unwrap();
}

#[test]
fn a_miss_quoting_any_id_of_a_removed_source_is_purged() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    s.take(feed, &[json!({"id": "a", "rev": 1, "at": null})]);
    quote_unheld(&activity(&s));
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    let d = s.daemon(&[]);
    until(
        "the purges",
        || owed(&s).is_empty() && missed(&s).is_empty(),
        || d.stderr(),
    );
}

#[test]
fn adding_a_name_still_owed_a_purge_waits() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    let args = json!({"name": "errors", "command": ["/bin/true"], "personal": false});
    let (said, error) = Mcp::start(&s.h).text("source_add", args);
    assert!(error, "{said}");
    assert_eq!(
        said,
        "brain is still clearing the last errors; try again shortly"
    );
    assert!(!s.data().join("requests/source.json").exists());
}

/// A source's run is ended once the person says yes to removing it, long before its time limit:
/// the source sleeps past every wait here.
#[cfg(target_os = "macos")]
#[test]
fn a_removed_source_is_stopped_at_once() {
    let s = Sources::new();
    let pid = s.dir.path().join("pid");
    s.add("slow", &sleeps_with_pid(&pid), 15);
    let d = s.asking("exit 0", &[]);
    until("the run", || pid.exists(), || d.stderr());
    let pid = fs::read_to_string(&pid).unwrap();
    let (reply, error) = Mcp::start(&s.h).text("source_remove", json!({"name": "slow"}));
    assert!(!error, "{reply}");
    window_came_to(&d, "removed slow");
    until("the run stopped", || !alive(&pid), || d.stderr());
    said(&d, "slow", "not taken, the source changed while it ran");
}

#[test]
fn a_purge_behind_a_reader_stays_owed() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    s.take(feed, &[json!({"id": "a", "rev": 1, "at": null})]);
    let held = activity(&s);
    quote_unheld(&held);
    let reader = Connection::open(s.data().join("activity.db")).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM misses")
        .unwrap();
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    let d = s.daemon(&[SHORT_BUSY]);
    let kept = "a reader kept the log";
    until(kept, || d.stderr().contains(kept), || d.timeline());
    assert_eq!(owed(&s), [trace_id("errors", "")]);
    reader.execute_batch("COMMIT").unwrap();
    until("the purges", || owed(&s).is_empty(), || d.timeline());
    assert!(!on_disk(&s, "activity.db").contains("item:errors:zzz"));
}

/// What the database `file` keeps on disk, its log included.
fn on_disk(s: &Sources, file: &str) -> String {
    let mut on_disk = Vec::new();
    for entry in fs::read_dir(s.data()).unwrap() {
        let path = entry.unwrap().path();
        if path.to_string_lossy().contains(file) {
            on_disk.extend(fs::read(path).unwrap());
        }
    }
    String::from_utf8_lossy(&on_disk).into_owned()
}

#[test]
fn a_removed_sources_misses_leave_no_copy_in_the_wal() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    s.take(feed, &[json!({"id": "a", "rev": 1, "at": null})]);
    // Held open as a server holds it, so no other connection closing empties the log.
    let held = activity(&s);
    quote_unheld(&held);
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    let d = s.daemon(&[]);
    until(
        "the purges",
        || owed(&s).is_empty() && missed(&s).is_empty(),
        || d.stderr(),
    );
    assert!(!on_disk(&s, "activity.db").contains("item:errors:zzz"));
}

/// A reader holding the store when the person says yes leaves the removal done, and what it
/// deleted leaves the store's log at the first pass after the reader lets go.
#[cfg(target_os = "macos")]
#[test]
fn a_removal_behind_a_reader_says_removed_and_owes_the_forget() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 60);
    s.take(
        feed,
        &[json!({"id": "a", "rev": 1, "at": null, "title": "Title of a"})],
    );
    let d = s.asking("exit 0", &[SHORT_BUSY]);
    let reader = s.store();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items")
        .unwrap();
    let (said, error) = Mcp::start(&s.h).text("source_remove", json!({"name": "errors"}));
    assert!(!error, "{said}");
    let line = "source window: ";
    until(line, || d.stderr().contains(line), || d.timeline());
    assert!(
        d.stderr().contains("source window: removed errors"),
        "{}",
        d.stderr()
    );
    let kept = "a reader kept the log";
    until(kept, || d.stderr().contains(kept), || d.timeline());
    assert_eq!(owed(&s), [trace_id("errors", "")]);
    reader.execute_batch("COMMIT").unwrap();
    until("the purges", || owed(&s).is_empty(), || d.timeline());
    assert!(!on_disk(&s, brain_index::files::STORE).contains("Title of a"));
}

/// Whether making a source personal still owes a forget of the store's log.
fn forget_owed(s: &Sources) -> bool {
    s.store()
        .query_row(
            "SELECT count(*) FROM meta WHERE key = 'log.forget_owed'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

/// A reader holding the store leaves a source made personal, and its old words leave the store's
/// log at the first pass after the reader lets go.
#[test]
fn a_source_made_personal_behind_a_reader_owes_the_forget() {
    let s = Sources::new();
    let feed = s.add_command("orders", &["/bin/true"], 60);
    // Open from before the words are written, so no other connection closing empties the log.
    let reader = s.store();
    s.take(
        feed,
        &[json!({"id": "order-7", "rev": 1, "at": null, "title": "Order 7"})],
    );
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items")
        .unwrap();
    let (said, error) = Mcp::start(&s.h).text("source_personal", json!({"name": "orders"}));
    assert!(!error, "{said}");
    assert!(said.starts_with("orders is personal now"), "{said}");
    assert!(forget_owed(&s));
    let d = s.daemon(&[SHORT_BUSY]);
    let kept = "a reader kept the log";
    until(kept, || d.stderr().contains(kept), || d.timeline());
    assert!(forget_owed(&s));
    reader.execute_batch("COMMIT").unwrap();
    until("the forget", || !forget_owed(&s), || d.timeline());
    assert!(!on_disk(&s, brain_index::files::STORE).contains("Order 7"));
}

/// A pass that owes no forget leaves the store's log alone, so a reader holding it is no failure.
#[test]
fn a_pass_owing_no_forget_waits_on_no_reader() {
    let s = Sources::new();
    let reader = s.store();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM feeds")
        .unwrap();
    // Written after the reader's snapshot, so the log cannot be emptied while it is held.
    s.add_command("errors", &["/bin/true"], 60);
    let d = s.daemon(&[]);
    d.wait_for_passes(1);
    assert!(
        !d.stderr().contains("a reader kept the log"),
        "{}",
        d.stderr()
    );
}

/// A reader keeping the store's log delays its own forgets and no other store's purge: the trace
/// of a removed source's item goes in the pass that says the log was kept.
#[test]
fn a_busy_store_log_does_not_hold_back_the_trace_purge() {
    let s = Sources::new();
    let record =
        |id: &str| json!({"id": id, "rev": 1, "at": null, "title": format!("Title of {id}")});
    let errors = s.add_command("errors", &["/bin/true"], 60);
    let orders = s.add_command("orders", &["/bin/true"], 60);
    // Open from before the words are written, so no other connection closing empties the log.
    let reader = s.store();
    s.take(errors, &[record("a")]);
    s.take(orders, &[record("order-7")]);
    let gone = trace_id("errors", "a");
    trace(&s, &gone);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items")
        .unwrap();
    // Personal behind the reader, so its forget is owed, and a removal whose purges are owed.
    let store = Store::open(&s.data()).unwrap();
    assert!(store.make_personal(orders).unwrap());
    store.remove_feed(errors).unwrap();
    assert!(forget_owed(&s));
    assert_eq!(traced(&s, &gone), 1);
    let d = s.daemon(&[SHORT_BUSY]);
    // The line `purge_items` says once it has purged and the reader kept the log.
    let kept = "what removed and personal sources held is cleared next pass";
    until(kept, || d.stderr().contains(kept), || d.timeline());
    assert_eq!(traced(&s, &gone), 0);
    reader.execute_batch("COMMIT").unwrap();
    until(
        "the purges and the forget",
        || owed(&s).is_empty() && !forget_owed(&s),
        || d.timeline(),
    );
}

/// A purge that fails does not hold back the forget a personal source is owed.
#[test]
fn a_failing_purge_does_not_hold_back_the_forget() {
    let s = Sources::new();
    let feed = s.add_command("errors", &["/bin/true"], 15);
    s.take(feed, &[json!({"id": "a", "rev": 1, "at": null})]);
    let gone = trace_id("errors", "a");
    trace(&s, &gone);
    Store::open(&s.data()).unwrap().remove_feed(feed).unwrap();
    s.store()
        .execute(
            "INSERT INTO meta(key, value) VALUES ('log.forget_owed', '')",
            [],
        )
        .unwrap();
    let refused = "runs refused by the test";
    Connection::open(s.data().join(brain_reflex::TRACES))
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE DELETE ON runs
             BEGIN SELECT RAISE(ABORT, '{refused}'); END;"
        ))
        .unwrap();
    let d = s.daemon(&[]);
    until(refused, || d.stderr().contains(refused), || d.stderr());
    until("the forget", || !forget_owed(&s), || d.stderr());
    assert_eq!(traced(&s, &gone), 1);
}

#[test]
fn brain_index_takes_one_run_of_each_due_source() {
    let s = Sources::new();
    let body = |id: &str| {
        format!(
            "echo ran >> LOG\n{}\n{}",
            record(id, "2026-12-01T09:00:00Z"),
            cursor("c1")
        )
    };
    s.add("notes", &body("a"), 5);
    s.add("held", &body("h"), 5);
    s.store()
        .execute("UPDATE feeds SET held_restored = 1 WHERE name = 'held'", [])
        .unwrap();
    let said = s.h.run(&["index"]);
    assert!(said.contains("1 source run"), "{said}");
    assert_eq!(s.logged("notes"), "ran\n");
    assert_eq!(s.logged("held"), "");
    assert_eq!(s.items(), 1);
    assert_eq!(
        s.feed::<Option<String>>("notes", "cursor").as_deref(),
        Some("c1")
    );
}

#[test]
fn brain_index_leaves_a_source_not_yet_due_alone() {
    let s = Sources::new();
    s.add("notes", &format!("echo ran >> LOG\n{}", cursor("c1")), 5);
    s.h.run(&["index"]);
    let said = s.h.run(&["index"]);
    assert!(said.lines().all(|l| !l.ends_with(" run")), "{said}");
    assert_eq!(s.logged("notes"), "ran\n");
}

/// Interrupts `brain`, as Ctrl-C does.
fn interrupt(brain: &std::process::Child) {
    assert!(
        std::process::Command::new("kill")
            .args(["-INT", &brain.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
}

/// How `brain` ended, `None` if it did not within 20 s, when it is killed.
fn ended_within_20s(brain: &mut std::process::Child) -> Option<std::process::ExitStatus> {
    let waited = Instant::now();
    loop {
        if let Some(ended) = brain.try_wait().unwrap() {
            return Some(ended);
        }
        if waited.elapsed() >= Duration::from_secs(20) {
            let _ = brain.kill();
            let _ = brain.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn brain_index_interrupted_ends_its_source_and_takes_nothing() {
    use std::os::unix::process::ExitStatusExt;
    let s = Sources::new();
    let pid = s.dir.path().join("pid");
    // Named to run first.
    s.add("a-sleeper", &sleeps_with_pid(&pid), 5);
    s.add("b-next", &format!("echo ran >> LOG\n{}", cursor("c1")), 5);
    let mut brain =
        s.h.command()
            .arg("index")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
    until("the run", || pid.exists(), String::new);
    let pid = fs::read_to_string(&pid).unwrap();
    interrupt(&brain);
    let ended = ended_within_20s(&mut brain);
    let left = alive(&pid);
    // However it failed, nothing the test started runs on.
    if left {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", pid.trim()])
            .status();
    }
    let ended = ended.expect("brain did not end after the interrupt");
    assert!(!left, "the source outlived the index");
    assert_eq!(ended.signal(), Some(2));
    assert_eq!(s.logged("b-next"), "");
    assert_eq!(s.feed::<i64>("a-sleeper", "failed_runs"), 0);
}

#[test]
fn brain_index_interrupted_between_feeds_starts_nothing() {
    use std::os::unix::process::ExitStatusExt;
    let s = Sources::new();
    let started = s.dir.path().join("started");
    let locked = s.dir.path().join("locked");
    let done = s.dir.path().join("done");
    s.add(
        "a-first",
        &format!(
            "touch '{}'\n{}\n{}\n{}\ntouch '{}'",
            started.display(),
            wait_for(&locked),
            record("a", "2026-12-01T09:00:00Z"),
            cursor("c1"),
            done.display()
        ),
        5,
    );
    s.add("b-next", &format!("echo ran >> LOG\n{}", cursor("c1")), 5);
    let mut brain =
        s.h.command()
            .arg("index")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
    until("the first run", || started.exists(), String::new);
    // Its run ends at once, and taking it waits on the store until the lock is let go.
    let lock = s.store();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    fs::write(&locked, "").unwrap();
    until("the first run's end", || done.exists(), String::new);
    // Only its exit and the read of its output are left before the take waits on the lock, which
    // is thousands of times shorter than this and under the 5 s the store waits for a lock.
    std::thread::sleep(Duration::from_secs(2));
    interrupt(&brain);
    lock.execute_batch("COMMIT").unwrap();
    let ended = ended_within_20s(&mut brain).expect("brain did not end after the interrupt");
    assert_eq!(ended.signal(), Some(2));
    assert_eq!(s.items(), 1);
    assert_eq!(s.logged("b-next"), "");
    assert_eq!(s.feed::<Option<String>>("b-next", "last_tried"), None);
}

#[test]
fn brain_index_counts_a_run_that_panics_and_goes_on() {
    let s = Sources::new();
    s.add("a-first", &format!("echo ran >> LOG\n{}", cursor("c1")), 5);
    s.add("b-next", &format!("echo ran >> LOG\n{}", cursor("c1")), 5);
    let out =
        s.h.command()
            .arg("index")
            .env("BRAIN_TEST_RUN_PANICS", "1")
            .output()
            .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("2 sources run"));
    for name in ["a-first", "b-next"] {
        assert_eq!(s.feed::<i64>(name, "failed_runs"), 1, "{name}");
        assert_eq!(
            s.feed::<Option<String>>(name, "last_end").as_deref(),
            Some("brain could not keep its run")
        );
        assert_eq!(s.logged(name), "ran\n");
    }
}
