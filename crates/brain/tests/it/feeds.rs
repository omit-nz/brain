//! Sources run by the daemon: each a shell script the test writes, added to the store as the
//! person's yes would add it, and run on the daemon's own clock.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain_index::store::{self, Store};
use brain_platform::clock::{Clock, SystemClock};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

use super::Home;
use super::daemon::{Daemon, until};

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
    s.add(
        "sleeper",
        &format!(
            "echo $$ > '{}.new'\nmv '{0}.new' '{0}'\nexec sleep 300",
            pid.display()
        ),
        15,
    );
    let d = s.daemon(&[]);
    until("the run", || pid.exists(), || d.stderr());
    let pid = fs::read_to_string(&pid).unwrap();
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    assert!(alive());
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
    until("the source killed", || !alive(), || d.stderr());
}

#[test]
fn a_stop_ends_every_running_source() {
    let s = Sources::new();
    let pid = s.dir.path().join("pid");
    s.add(
        "sleeper",
        &format!(
            "echo $$ > '{}.new'\nmv '{0}.new' '{0}'\nexec sleep 300",
            pid.display()
        ),
        15,
    );
    let mut d = s.daemon(&[]);
    until("the run", || pid.exists(), || d.stderr());
    let pid = fs::read_to_string(&pid).unwrap();
    let alive = |pid: &str| {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    assert!(alive(&pid));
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
    // Ended by the stop itself, as launchd expects of a stopped program.
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&ended),
        Some(15),
        "{}",
        d.stderr()
    );
    assert!(d.stderr().contains("asked to stop"), "{}", d.stderr());
    assert!(!alive(&pid), "{}", d.stderr());
}
