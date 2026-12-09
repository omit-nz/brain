//! `brain daemon` as a child process: what it indexes, what it ignores, and how the other writers
//! defer to it. Each test waits on `brain status` or the daemon's `pass N:` lines, and gives up
//! once `LIMIT` passes without what it waits for, or without progress towards it where it
//! watches any.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brain_index::activity::Activity;
use brain_platform::clock::{Clock, SystemClock};
use brain_report::{Door, Event};
use serde_json::{Value, json};

use super::Home;
use super::import::link_dir;
use super::mcp::Mcp;

const LIMIT: Duration = Duration::from_secs(20);

/// A child that ends with whoever holds it, so a test that fails leaves no daemon watching.
struct Reaped(Child);

impl std::ops::Deref for Reaped {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Reaped {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A running `brain daemon`, killed when dropped, with everything it printed to stderr.
pub(crate) struct Daemon {
    child: Reaped,
    stderr: Arc<Mutex<String>>,
}

impl Daemon {
    fn start(h: &Home) -> Daemon {
        Daemon::start_with(h, &[])
    }

    /// A daemon that hears of a save from its watcher or not at all, within a test's wait.
    fn watching(h: &Home) -> Daemon {
        Daemon::start_with(h, &[("BRAIN_TEST_BACKSTOP_MS", "600000")])
    }

    pub(crate) fn start_with(h: &Home, env: &[(&str, &str)]) -> Daemon {
        let mut child = crate::confined(&crate::built(), h.user.path())
            .arg("daemon")
            // A watch can be dead from the start, so a test that is not about the watcher
            // does not wait on it alone.
            .env("BRAIN_TEST_BACKSTOP_MS", "2000")
            .env_remove("ORT_DYLIB_PATH")
            .envs(env.iter().copied())
            .env("BRAIN_HOME", h.home.path())
            .env_remove("LL_MODELS_DIR")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = Arc::new(Mutex::new(String::new()));
        let sink = stderr.clone();
        let pipe = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let mut s = sink.lock().unwrap();
                s.push_str(&line);
                s.push('\n');
            }
        });
        Daemon {
            child: Reaped(child),
            stderr,
        }
    }

    pub(crate) fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    pub(crate) fn passes(&self) -> usize {
        self.stderr()
            .lines()
            .filter(|l| l.starts_with("pass "))
            .count()
    }

    /// The passes once start-up is over. A file made just before the watch may be reported after
    /// the first pass, which makes one more and no others.
    fn settled(&self) -> usize {
        self.wait_for_passes(1);
        std::thread::sleep(Duration::from_secs(3));
        let passes = self.passes();
        assert!(passes <= 2, "{}", self.stderr());
        passes
    }

    pub(crate) fn wait_for_passes(&self, n: usize) {
        until(
            &format!("pass {n}"),
            || self.passes() >= n,
            || self.stderr(),
        );
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn until(what: &str, done: impl Fn() -> bool, log: impl Fn() -> String) {
    until_stalled(what, done, || "not watched", log);
}

/// `until`, for work that takes as long as the machine makes it: `LIMIT` runs from the last time
/// `progress` changed. Each change is printed, so a run nextest kills still shows how far it got.
fn until_stalled<P: PartialEq + std::fmt::Debug>(
    what: &str,
    done: impl Fn() -> bool,
    progress: impl Fn() -> P,
    log: impl Fn() -> String,
) {
    let mut seen = progress();
    let mut deadline = Instant::now() + LIMIT;
    while !done() {
        let now = progress();
        if now != seen {
            eprintln!("{what}: progress {now:?}");
            seen = now;
            deadline = Instant::now() + LIMIT;
        }
        assert!(
            Instant::now() < deadline,
            "no {what} within {LIMIT:?}, last progress {seen:?}:\n{}",
            log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub(crate) fn count(status: &Value, key: &str) -> u64 {
    status[key]
        .as_u64()
        .unwrap_or_else(|| panic!("{key} missing: {status}"))
}

pub(crate) fn notes(h: &Home) -> u64 {
    count(&h.json(&["status", "--json"]), "notes")
}

fn wait_for_notes(h: &Home, d: &Daemon, n: u64) {
    until(&format!("{n} notes"), || notes(h) == n, || d.stderr());
}

fn note_with_id(n: usize, body: &str) -> String {
    format!("---\nid: 0195f2e0-0000-7000-8000-{n:012x}\n---\n{body}\n")
}

/// Turns the note into bytes that are not text, in one step, so no pass sees it half written.
fn make_unreadable(h: &Home, rel: &str) {
    let bad = h.home.path().join("unreadable");
    std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
    std::fs::rename(bad, h.vault.path().join(rel)).unwrap();
}

/// Paths of a search's hits, sorted.
fn found(h: &Home, query: &str) -> Vec<String> {
    let hits: Value = h.json(&["search", "--json", "--limit", "1000", query]);
    let mut paths: Vec<String> = hits["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap().to_string())
        .collect();
    paths.sort();
    paths
}

#[test]
fn the_daemon_indexes_a_new_note() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
    assert_eq!(found(&h, "pelicans"), vec!["a.md"]);
}

/// Each recheck searches every open gap, so saves do not trigger one each: the first pass that
/// changed notes does, then nothing until an hour has gone.
#[test]
fn recheck_runs_at_most_hourly() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    for n in 0..20 {
        h.put(&format!("s{n}.md"), &note_with_id(n, "a save"));
        std::thread::sleep(Duration::from_millis(600));
    }
    wait_for_notes(&h, &d, 20);
    let rechecks = d
        .stderr()
        .lines()
        .filter(|l| l.starts_with("recheck"))
        .count();
    assert!(d.passes() > 2, "{}", d.stderr());
    assert_eq!(rechecks, 1, "{}", d.stderr());
}

#[test]
fn the_daemon_catches_up_after_a_burst_an_atomic_save_and_a_folder_rename() {
    let h = Home::new();
    h.init();
    let d = Daemon::watching(&h);
    d.wait_for_passes(1);
    for n in 0..500 {
        h.put(&format!("x/n{n:03}.md"), &note_with_id(n, "burst note"));
    }
    h.put("x/n001.md.tmp", &note_with_id(1, "an editor saved this"));
    fs::rename(
        h.vault.path().join("x/n001.md.tmp"),
        h.vault.path().join("x/n001.md"),
    )
    .unwrap();
    until(
        "the burst and the save",
        || notes(&h) == 500 && found(&h, "editor saved") == vec!["x/n001.md"],
        || d.stderr(),
    );
    // Once the burst's last events are spent, only the folder's own rename can wake the daemon.
    std::thread::sleep(Duration::from_secs(2));
    let before = d.passes();
    fs::rename(h.vault.path().join("x"), h.vault.path().join("y")).unwrap();
    d.wait_for_passes(before + 1);
    let fresh = Home {
        home: tempfile::tempdir().unwrap(),
        vault: tempfile::tempdir().unwrap(),
        user: tempfile::tempdir().unwrap(),
    };
    fresh.run(&[
        "init",
        "--me",
        "robin",
        "--vault",
        h.vault.path().to_str().unwrap(),
    ]);
    fresh.run(&["index"]);
    assert_eq!(notes(&fresh), 500);
    let queries = ["burst", "editor saved"];
    until(
        "the index a fresh `brain index` builds",
        || notes(&h) == 500 && queries.iter().all(|q| found(&h, q) == found(&fresh, q)),
        || d.stderr(),
    );
    assert_eq!(found(&h, "editor saved"), vec!["y/n001.md"]);
}

#[test]
fn hidden_folders_do_not_wake_it() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "seeded"));
    let d = Daemon::watching(&h);
    let settled = d.settled();
    for n in 0..50 {
        h.put(&format!(".obsidian/w{n}.md"), "workspace");
        fs::rename(
            h.vault.path().join(format!(".obsidian/w{n}.md")),
            h.vault.path().join(format!(".obsidian/r{n}.md")),
        )
        .unwrap();
    }
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(d.passes(), settled, "{}", d.stderr());
    h.put("b.md", &note_with_id(2, "a visible note"));
    d.wait_for_passes(settled + 1);
}

#[test]
fn the_watcher_does_not_walk_a_linked_folder() {
    let h = Home::new();
    h.init();
    let elsewhere = tempfile::tempdir().unwrap();
    for n in 0..5000 {
        fs::write(elsewhere.path().join(format!("f{n}.md")), "elsewhere").unwrap();
    }
    link_dir(elsewhere.path(), &h.vault.path().join("linked"));
    let started = Instant::now();
    let d = Daemon::watching(&h);
    d.wait_for_passes(1);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "start-up took {:?}",
        started.elapsed()
    );
    assert_eq!(notes(&h), 0);
    // macOS reports nothing from behind a link either way; the Linux run is what holds this.
    let settled = d.settled();
    fs::write(elsewhere.path().join("new.md"), "written through the link").unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(d.passes(), settled, "{}", d.stderr());
    h.put("a.md", &note_with_id(1, "a note in the vault"));
    d.wait_for_passes(settled + 1);
}

#[test]
fn the_daemon_writes_no_id_into_a_note() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let plain = "a note with no id\n";
    h.put("plain.md", plain);
    d.wait_for_passes(2);
    assert_eq!(found(&h, "plain"), ["plain.md"], "searchable without an id");
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(
        fs::read_to_string(h.vault.path().join("plain.md")).unwrap(),
        plain
    );
    wait_for_notes(&h, &d, 1);
}

#[test]
fn a_second_daemon_waits_for_the_first() {
    let h = Home::new();
    h.init();
    let mut first = Daemon::start(&h);
    first.wait_for_passes(1);
    let second = Daemon::start(&h);
    until(
        "the wait line",
        || second.stderr().contains("waiting for another brain writer"),
        || second.stderr(),
    );
    assert_eq!(second.passes(), 0);
    first.kill();
    second.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "after the hand-over"));
    wait_for_notes(&h, &second, 1);
}

#[test]
fn a_killed_daemon_leaves_no_lock_behind() {
    let h = Home::new();
    h.init();
    for n in 0..2000 {
        h.put(&format!("n{n:04}.md"), &note_with_id(n, "one of many"));
    }
    // The debug build's abort hook ends the process mid-index, as `kill -9` would.
    let mut first = Daemon::start_with(&h, &[("BRAIN_TEST_ABORT_AFTER_NOTES", "1000")]);
    let status = first.child.wait().unwrap();
    assert!(!status.success(), "{}", first.stderr());
    assert_eq!(first.passes(), 0);
    let second = Daemon::start(&h);
    second.wait_for_passes(1);
    assert!(!second.stderr().contains("waiting"), "{}", second.stderr());
    wait_for_notes(&h, &second, 2000);
}

#[test]
fn index_defers_to_a_running_daemon() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let out = h.run(&["index"]);
    assert!(
        out.contains("brain's daemon keeps the index up to date"),
        "{out}"
    );
    assert!(out.contains("or another brain command"), "{out}");
}

#[test]
fn a_status_probe_never_reads_as_a_daemon() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "probed"));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..50 {
                    h.run(&["status"]);
                }
            });
        }
        // One after another: two index runs at once rightly defer to each other.
        for _ in 0..20 {
            let out = h.run(&["index"]);
            assert!(!out.contains("daemon"), "{out}");
        }
    });
}

#[test]
fn import_leaves_indexing_to_a_running_daemon() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    fs::write(src.path().join("one.md"), "first source note\n").unwrap();
    fs::write(
        src.path().join("two.md"),
        note_with_id(2, "second source note"),
    )
    .unwrap();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let import = || {
        h.run(&[
            "import",
            "learning-loop",
            "--from",
            src.path().to_str().unwrap(),
        ])
    };
    let out = import();
    assert!(out.contains("brain's daemon will index them"), "{out}");
    wait_for_notes(&h, &d, 2);
    fs::write(src.path().join("one.md"), "first source note, edited\n").unwrap();
    let again = import();
    assert!(again.contains("0 new, 1 updated"), "{again}");
    assert!(again.contains("0 conflicts"), "{again}");
}

/// A folder of notes moved in from outside the vault: Windows reports only the folder's arrival.
#[test]
fn a_folder_of_notes_moved_in_is_indexed() {
    let h = Home::new();
    h.init();
    let d = Daemon::watching(&h);
    d.wait_for_passes(1);
    let outside = h.vault.path().with_extension("outside");
    fs::create_dir_all(&outside).unwrap();
    for n in 0..3 {
        fs::write(
            outside.join(format!("m{n}.md")),
            note_with_id(n, "moved in"),
        )
        .unwrap();
    }
    fs::rename(&outside, h.vault.path().join("moved")).unwrap();
    wait_for_notes(&h, &d, 3);
}

/// A watch can be dead from the moment it starts (macOS says the history is replayed, then
/// sends nothing), so a save is found by the routine pass too, which comes in about a minute.
#[test]
fn a_save_the_watch_never_reports_is_indexed_by_the_routine_pass() {
    let h = Home::new();
    h.init();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "500"),
        ],
    );
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
    until(
        "the watcher's silence to be said",
        || d.stderr().contains("before the watcher reported"),
        || d.stderr(),
    );
    // A routine pass that finds nothing says nothing.
    std::thread::sleep(Duration::from_secs(3));
    assert!(d.passes() <= 3, "{}", d.stderr());
}

/// Routine passes come sooner than the old one did; what each pass tries again does not.
#[test]
fn a_routine_pass_that_finds_nothing_repeats_no_failure() {
    let h = Home::new();
    h.init();
    std::fs::write(h.home.path().join("data/follow-archive.json"), "not json").unwrap();
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_BACKSTOP_MS", "500"),
            ("BRAIN_TEST_EMBEDDER", "fails"),
        ],
    );
    d.wait_for_passes(1);
    std::thread::sleep(Duration::from_secs(3));
    let said = d.stderr().matches("no trace was purged").count();
    assert!((1..=2).contains(&said), "{}", d.stderr());
    let stopped = d.stderr().matches("embedding stopped").count();
    // A save reported late wakes one pass more, as `settled` says.
    assert!((1..=2).contains(&stopped), "{}", d.stderr());
}

/// A note that stops being readable counts as nothing found, and is owed a purge all the same.
#[test]
fn a_routine_pass_purges_what_it_newly_owes_without_waiting() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    std::fs::write(h.home.path().join("data/follow-archive.json"), "not json").unwrap();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "500"),
        ],
    );
    d.wait_for_passes(1);
    h.share_all();
    let asked = || d.stderr().matches("no trace was purged").count();
    std::thread::sleep(Duration::from_secs(2));
    let before = asked();
    make_unreadable(&h, "a.md");
    until("the owed purge", || asked() > before, || d.stderr());
    // It fails, so it is still owed, and is not asked again on every pass.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(asked(), before + 1, "{}", d.stderr());
}

#[test]
fn a_purge_that_was_done_asks_for_nothing_again() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    h.put("b.md", &note_with_id(2, "a note about herons"));
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "500"),
            ("BRAIN_TEST_EMBEDDER", "fails"),
        ],
    );
    d.wait_for_passes(1);
    h.share_all();
    let stopped = || d.stderr().matches("embedding stopped").count();
    std::thread::sleep(Duration::from_secs(2));
    let before = stopped();
    make_unreadable(&h, "a.md");
    until("the owed purge", || stopped() > before, || d.stderr());
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(stopped(), before + 1, "{}", d.stderr());
}

/// However long passes make the routine wait, one comes when the retries fall due.
#[test]
fn a_pass_comes_when_the_retries_fall_due() {
    let h = Home::new();
    h.init();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "600000"),
            ("BRAIN_TEST_RETRIES_EVERY_MS", "2000"),
        ],
    );
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
}

/// The daemon embeds a batch a turn and keeps turning while notes are pending, without waiting
/// for the next pass.
#[test]
fn the_daemon_embeds_every_pending_note_a_batch_at_a_time() {
    let h = Home::new();
    h.init();
    for n in 0..100 {
        h.put(&format!("n{n:03}.md"), &note_with_id(n, "to embed"));
    }
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    until(
        "100 embedded",
        || count(&h.json(&["status", "--json"]), "embedded") == 100,
        || d.stderr(),
    );
    assert_eq!(d.passes(), 1, "{}", d.stderr());
}

/// The vault moved away and back (an unmounted disk, a rename undone): the index outlives the
/// absence, and a note saved after the return is indexed. macOS and Linux report the root going
/// and the pass fails and is retried with the watch set up again; Windows reports nothing, and
/// its watch follows the folder.
#[test]
fn the_daemon_follows_its_vault_away_and_back() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "before"));
    let d = Daemon::watching(&h);
    wait_for_notes(&h, &d, 1);
    let away = trash(&h).join("away");
    fs::rename(h.vault.path(), &away).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    fs::rename(&away, h.vault.path()).unwrap();
    assert_eq!(notes(&h), 1, "the index outlived the vault's absence");
    h.put("b.md", &note_with_id(2, "after"));
    wait_for_notes(&h, &d, 2);
}

#[test]
fn status_says_whether_the_daemon_runs() {
    let h = Home::new();
    h.init();
    assert_eq!(h.json(&["status", "--json"])["daemon"], false);
    assert!(h.run(&["status"]).contains("daemon: not running"));
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    assert_eq!(h.json(&["status", "--json"])["daemon"], true);
    assert!(h.run(&["status"]).contains("daemon: running"));
}

// The daemon's own updates. Each home's install holds a copy of this build, so a daemon run from
// there is the install; the releases are signed locally and trusted through BRAIN_TEST_RELEASE_KEY.

/// A home whose `brain-current` holds a copy of this build; returns the copy's path.
fn installed_home() -> (Home, std::path::PathBuf) {
    let h = Home::new();
    h.init();
    let current = h.home.path().join("data/bin/brain-current");
    std::fs::create_dir_all(current.join("lib")).unwrap();
    let exe = current.join(brain::update::exe_name());
    std::fs::copy(crate::built(), &exe).unwrap();
    (h, exe)
}

/// A release folder with 9.9.9 signed by `signer`, and the hex of the key the daemon trusts. The
/// release's brain writes the arguments it was started with to `started` in the brain home.
fn releases(signer: u8) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    super::update::archive_holding(
        dir.path(),
        "9.9.9",
        &[super::update::key(signer)],
        "#!/bin/sh\necho \"brain 9.9.9 $*\" > \"$BRAIN_HOME/started\"\n",
    );
    let trusted = super::update::public(&super::update::key(7));
    (dir, trusted.iter().map(|b| format!("{b:02x}")).collect())
}

/// `exe daemon --from-dir releases`, its stderr in the home's `daemon.err`.
fn updating_daemon(
    h: &Home,
    exe: &std::path::Path,
    releases: &std::path::Path,
    hex: &str,
) -> Reaped {
    let child = crate::confined(exe, h.user.path())
        .args(["daemon", "--from-dir", releases.to_str().unwrap()])
        .env("BRAIN_HOME", h.home.path())
        .env("BRAIN_TEST_RELEASE_KEY", hex)
        .env("BRAIN_TEST_BACKSTOP_MS", "2000")
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .stderr(std::fs::File::create(h.home.path().join("daemon.err")).unwrap())
        .spawn()
        .unwrap();
    Reaped(child)
}

/// A test that panics drops its daemon without reaching its own kill.
#[cfg(unix)]
#[test]
fn a_dropped_updating_daemon_is_ended() {
    let (h, _) = installed_home();
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &crate::built(), dir.path(), &hex);
    let pid = d.id().to_string();
    drop(d);
    let alive = std::process::Command::new("kill")
        .args(["-0", &pid])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!alive.success(), "daemon {pid} outlived its test");
}

/// Waits up to 60 s for `line` in the daemon's stderr, and returns all of it.
fn stderr_with(h: &Home, line: &str) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let err = std::fs::read_to_string(h.home.path().join("daemon.err")).unwrap_or_default();
        if err.contains(line) {
            return err;
        }
        assert!(std::time::Instant::now() < deadline, "no {line:?} in {err}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// Replacing the folder a running binary lives in is a Unix move. The daemon starts the release it
// installed in its own place, so a daemon run in a terminal keeps running as one under launchd does.
#[cfg(unix)]
#[test]
fn the_daemon_installs_a_newer_release_and_runs_it_in_its_place() {
    let (h, exe) = installed_home();
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &exe, dir.path(), &hex);
    assert_runs_9_9_9(&h, d, dir.path());
}

/// Waits for the daemon `d` to install 9.9.9 from `releases` and become it, in the same process
/// and with the same arguments.
#[cfg(unix)]
fn assert_runs_9_9_9(h: &Home, mut d: Reaped, releases: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        if let Some(s) = d.try_wait().unwrap() {
            break s;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the daemon never exited"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    stderr_with(h, "installed brain 9.9.9; starting it");
    assert!(status.success(), "{status}");
    assert_eq!(
        std::fs::read_to_string(h.home.path().join("started")).unwrap(),
        format!("brain 9.9.9 daemon --from-dir {}\n", releases.display())
    );
}

#[test]
fn the_daemon_refuses_an_unsigned_release_and_keeps_running() {
    let (h, exe) = installed_home();
    let before = std::fs::read(&exe).unwrap();
    let (dir, hex) = releases(8);
    let mut d = updating_daemon(&h, &exe, dir.path(), &hex);
    let err = stderr_with(&h, "update failed");
    assert!(err.to_lowercase().contains("signature"), "{err}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let alive = d.try_wait().unwrap().is_none();
    drop(d);
    assert!(alive, "the daemon keeps running the old version");
    assert!(
        std::fs::read(&exe).unwrap() == before,
        "the install is unchanged"
    );
}

#[test]
fn a_daemon_outside_the_install_never_updates() {
    let (h, exe) = installed_home();
    let before = std::fs::read(&exe).unwrap();
    let (dir, hex) = releases(7);
    let mut d = updating_daemon(&h, &crate::built(), dir.path(), &hex);
    stderr_with(&h, "not run from its install, so it never updates itself");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let alive = d.try_wait().unwrap().is_none();
    drop(d);
    assert!(alive);
    assert!(std::fs::read(&exe).unwrap() == before);
}

/// Saves a note and waits for the pass it wakes, `pass N:` in the daemon's stderr.
fn wake_pass(h: &Home, n: u32) {
    h.put(&format!("wake-{n}.md"), "a save that wakes a pass\n");
    stderr_with(h, &format!("pass {n}:"));
}

#[test]
fn a_failed_update_is_counted_and_tried_once_a_day_not_once_a_pass() {
    let (h, exe) = installed_home();
    let (dir, hex) = releases(8);
    let d = updating_daemon(&h, &exe, dir.path(), &hex);
    stderr_with(&h, "update failed");
    wake_pass(&h, 2);
    wake_pass(&h, 3);
    let err = std::fs::read_to_string(h.home.path().join("daemon.err")).unwrap();
    drop(d);
    assert_eq!(err.matches("update failed").count(), 1, "{err}");
    let usage = h.run(&["usage"]);
    assert!(
        usage
            .lines()
            .any(|l| l.split_whitespace().collect::<Vec<_>>() == ["error_update", "-", "1"]),
        "{usage}"
    );
}

#[test]
fn a_daemon_outside_the_install_says_so_once() {
    let (h, _) = installed_home();
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &crate::built(), dir.path(), &hex);
    stderr_with(&h, "never updates itself");
    wake_pass(&h, 2);
    let err = std::fs::read_to_string(h.home.path().join("daemon.err")).unwrap();
    drop(d);
    assert_eq!(err.matches("never updates itself").count(), 1, "{err}");
}

#[cfg(unix)]
#[test]
fn a_daemon_started_through_a_link_into_the_install_still_updates() {
    let (h, exe) = installed_home();
    let link_dir = tempfile::tempdir().unwrap();
    let link = link_dir.path().join("brain");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &link, dir.path(), &hex);
    assert_runs_9_9_9(&h, d, dir.path());
}

/// A vault on a disk not yet mounted at login: the daemon waits for it rather than exiting into
/// a supervisor's restart loop.
#[test]
fn a_daemon_started_before_its_vault_waits_for_it() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "waited"));
    let away = trash(&h).join("away");
    fs::rename(h.vault.path(), &away).unwrap();
    let mut d = Daemon::start(&h);
    until(
        "the waiting line",
        || d.stderr().contains("waiting for it"),
        || d.stderr(),
    );
    assert!(d.child.try_wait().unwrap().is_none(), "{}", d.stderr());
    fs::rename(&away, h.vault.path()).unwrap();
    wait_for_notes(&h, &d, 1);
    assert_eq!(
        d.stderr().matches("waiting for it").count(),
        1,
        "{}",
        d.stderr()
    );
}

/// A recheck searches every open gap, which takes minutes on a big vault with many gaps. The
/// daemon does it on a thread of its own, so a note saved meanwhile is indexed without waiting.
#[test]
fn a_save_during_a_gap_recheck_is_indexed_without_waiting_for_it() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    let activity = Activity::open(&h.home.path().join("data/activity.db")).unwrap();
    for n in 0..60 {
        let query = format!("zeppelin hangar {n}");
        activity
            .log_gap(SystemClock.now(), Door::Cli, &query, None)
            .unwrap();
    }
    // 60 gaps a second each: far longer than the wait below.
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_RECHECK_PAUSE_MS", "1000")]);
    d.wait_for_passes(1);
    h.put("b.md", &note_with_id(2, "a note about herons"));
    wait_for_notes(&h, &d, 2);
    assert!(!d.stderr().contains("recheck"), "{}", d.stderr());
}

#[test]
fn the_daemon_fills_a_gap_a_note_answers() {
    let h = Home::new();
    h.init();
    h.run(&["search", "pelicans"]);
    h.run(&["search", "zeppelins"]);
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    until(
        "a finished recheck",
        || d.stderr().contains("recheck: 1 gaps filled"),
        || d.stderr(),
    );
    let open = &h.json(&["gaps", "--json"])["open"];
    assert_eq!(open.as_array().unwrap().len(), 1, "{open}");
    assert_eq!(open[0]["query"], "zeppelins", "{open}");
}

const TOAST: &str = "French toast: bread soaked in eggs and milk, a breakfast in France.";
const PACKING: &str = "Packing for France: passport, plug adapter and a phrasebook.";
const PARIS: &str = "Paris is the capital and largest city of France.";

/// A daemon with one open gap that rechecks after every change, with the cross-encoder.
fn reranking_rechecks(h: &Home) -> Daemon {
    let ort = std::env::var("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    h.init();
    h.run(&["search", "what is the capital of France"]);
    let d = Daemon::start_with(
        h,
        &[
            ("ORT_DYLIB_PATH", &ort),
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_RECHECK_EVERY_MS", "0"),
        ],
    );
    d.wait_for_passes(1);
    d
}

/// Saves the note in one step, so no pass reads half of it, and returns what the recheck that
/// follows says.
fn recheck_after_saving(h: &Home, d: &Daemon, rel: &str, text: String) -> String {
    let rechecks = || {
        let log = d.stderr();
        let lines = log.lines().filter(|l| l.starts_with("recheck"));
        lines.map(str::to_string).collect::<Vec<_>>()
    };
    let before = rechecks().len();
    let draft = h.home.path().join("draft");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, h.vault.path().join(rel)).unwrap();
    until(
        "the next recheck",
        || rechecks().len() > before,
        || d.stderr(),
    );
    rechecks()[before].clone()
}

/// The daemon remembers what the cross-encoder scored from one recheck to the next: only a pair
/// of question and note text the last recheck did not ask for goes to the model.
#[test]
fn a_recheck_scores_only_what_the_last_one_did_not() {
    let h = Home::new();
    let d = reranking_rechecks(&h);
    let save = |rel, text| recheck_after_saving(&h, &d, rel, text);

    let said = save("a.md", note_with_id(1, TOAST));
    assert_eq!(said, "recheck: 0 gaps filled, 1 pairs scored");
    // The note changed and its words did not.
    let marked = note_with_id(1, TOAST).replacen("---\n", "---\ncolour: red\n", 1);
    let said = save("a.md", marked);
    assert_eq!(said, "recheck: 0 gaps filled, 0 pairs scored");
    let said = save("a.md", note_with_id(1, PACKING));
    assert_eq!(said, "recheck: 0 gaps filled, 1 pairs scored");
    // The recheck before did not ask for these words, so they were forgotten.
    let said = save("a.md", note_with_id(1, TOAST));
    assert_eq!(said, "recheck: 0 gaps filled, 1 pairs scored");
    let said = save("b.md", note_with_id(2, PARIS));
    assert_eq!(said, "recheck: 1 gaps filled, 1 pairs scored");
}

/// A recheck that fails each time at the same gap still lets old scores go.
#[test]
fn failed_rechecks_forget_what_they_no_longer_ask_for() {
    let h = Home::new();
    let d = reranking_rechecks(&h);
    let save = |rel, text| recheck_after_saving(&h, &d, rel, text);
    let activity = rusqlite::Connection::open(h.home.path().join("data/activity.db")).unwrap();
    activity
        .execute_batch(
            "CREATE TRIGGER stuck BEFORE UPDATE ON gaps BEGIN SELECT RAISE(ABORT, 'stuck'); END",
        )
        .unwrap();

    // The answer is there, so each recheck scores the notes and then cannot fill the gap.
    for (rel, text) in [
        ("b.md", note_with_id(2, PARIS)),
        ("a.md", note_with_id(1, TOAST)),
        ("a.md", note_with_id(1, PACKING)),
    ] {
        let said = save(rel, text);
        assert!(said.starts_with("recheck failed: stuck"), "{said}");
    }
    activity.execute_batch("DROP TRIGGER stuck").unwrap();
    // The last recheck did not ask for these words; the answer's score is still held.
    let said = save("a.md", note_with_id(1, TOAST));
    assert_eq!(said, "recheck: 1 gaps filled, 1 pairs scored");
}

/// A gap is judged once the notes that might answer it have their vectors, so the recheck waits
/// for the embedding queue.
#[test]
fn a_gap_recheck_waits_for_the_pending_embeddings() {
    // Many batches, so a recheck that did not wait is seen while notes still lack vectors.
    const NOTES: usize = 2000;
    let h = Home::new();
    h.init();
    for n in 0..NOTES {
        h.put(&format!("n{n:04}.md"), &note_with_id(n, "to embed"));
    }
    Activity::open(&h.home.path().join("data/activity.db"))
        .unwrap()
        .log_gap(SystemClock.now(), Door::Cli, "zeppelin hangar", None)
        .unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    until_stalled(
        "a recheck",
        || d.stderr().contains("recheck"),
        || {
            let status = h.json(&["status", "--json"]);
            let read = |key| count(&status, key);
            format!("{} notes, {} embedded", read("notes"), read("embedded"))
        },
        || d.stderr(),
    );
    let status = h.json(&["status", "--json"]);
    assert_eq!(count(&status, "embedded"), NOTES as u64);
}

/// A recheck's counts go to the day the person is living, as every other count does: a day that
/// is not theirs may already have been sent.
#[test]
fn a_gap_a_recheck_fills_is_counted_on_the_local_day() {
    // A zone whose date differs from UTC's at this hour.
    let hour = SystemClock.now().to_zoned(jiff::tz::TimeZone::UTC).hour();
    let zone = if hour < 11 {
        "Etc/GMT+12"
    } else {
        "Etc/GMT-14"
    };
    let h = Home::new();
    h.init();
    h.run(&["search", "pelicans"]);
    let d = Daemon::start_with(&h, &[("TZ", zone)]);
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    until(
        "a finished recheck",
        || d.stderr().contains("recheck: 1 gaps filled"),
        || d.stderr(),
    );
    let local = SystemClock
        .now()
        .to_zoned(jiff::tz::TimeZone::get(zone).unwrap())
        .date();
    let activity = Activity::open(&h.home.path().join("data/activity.db")).unwrap();
    let filled: u64 = activity
        .day(local)
        .unwrap()
        .iter()
        .filter(|(e, _, _)| *e == Event::GapFilled)
        .map(|(_, _, n)| n)
        .sum();
    assert_eq!(filled, 1, "{zone} {local}");
}

#[test]
fn the_daemon_prunes_traces_and_verdicts() {
    let h = Home::new();
    h.init();
    h.brain()
        .args(["hook", "prompt"])
        .write_stdin("{}")
        .assert()
        .success();
    let data = h.home.path().join("data");
    let verdicts = data.join(brain_reflex::VERDICTS);
    brain_reflex::Verdicts::open(&verdicts).unwrap();
    let old = |db: &std::path::Path, sql: &str| {
        rusqlite::Connection::open(db)
            .unwrap()
            .execute_batch(sql)
            .unwrap()
    };
    old(
        &data.join(brain_reflex::TRACES),
        "UPDATE runs SET started_ns = 0",
    );
    old(
        &verdicts,
        "INSERT INTO verdicts(reflex, version, backend, point, at, input_text, fired, confidence, reason, acted, latency_ms)
         VALUES ('r', 1, 'rule', 'prompt', 0, '', 0, 0, '', 0, 0)",
    );
    let count = |db: &std::path::Path, sql: &str| -> i64 {
        rusqlite::Connection::open(db)
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    };
    let d = Daemon::start(&h);
    until(
        "pruned traces and verdicts",
        || {
            count(
                &data.join(brain_reflex::TRACES),
                "SELECT count(*) FROM runs",
            ) == 0
                && count(&verdicts, "SELECT count(*) FROM verdicts") == 0
        },
        || d.stderr(),
    );
}

#[test]
fn a_daemon_start_rewrites_the_installed_plugin() {
    let h = Home::new();
    h.init();
    let manifest = h
        .home
        .path()
        .join("data/claude-plugin/brain/.claude-plugin/plugin.json");
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::write(&manifest, r#"{"name":"brain","version":"0.0.0"}"#).unwrap();
    let installed = h
        .home
        .path()
        .join("data/bin/brain-current")
        .join(brain::update::exe_name());
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(&installed, "").unwrap();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let text = fs::read_to_string(&manifest).unwrap();
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
}

#[test]
fn a_daemon_start_writes_no_plugin_where_none_was() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    assert!(!h.home.path().join("data/claude-plugin").exists());
}

#[test]
fn a_removed_note_leaves_the_traces_while_the_daemon_runs() {
    let h = Home::new();
    h.init();
    h.put(
        "due.md",
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\nowner: robin\nreview: 2020-01-01\n---\nbody\n",
    );
    let d = Daemon::start(&h);
    wait_for_notes(&h, &d, 1);
    h.brain()
        .args(["hook", "session-start"])
        .write_stdin("{}")
        .assert()
        .success();
    let db = h.home.path().join("data").join(brain_reflex::TRACES);
    let held = || -> i64 {
        rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT count(*) FROM span_sources WHERE source LIKE 'note:%'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(held(), 1);
    fs::remove_file(h.vault.path().join("due.md")).unwrap();
    until("the note purged", || held() == 0, || d.stderr());
}

/// The traces of a note the session brief showed, counted by note.
fn traced(h: &Home) -> i64 {
    let db = h.home.path().join("data").join(brain_reflex::TRACES);
    rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM span_sources WHERE source LIKE 'note:%'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn session_start(h: &Home) {
    h.brain()
        .args(["hook", "session-start"])
        .write_stdin("{}")
        .assert()
        .success();
}

/// A purge is done once: a note made private loses its traces, and made shared again, the traces
/// it makes then stay through the passes after; so do a note's that went and came back.
#[test]
fn a_purge_is_done_once_and_later_traces_stay() {
    for (leave, back) in [("private", "shared"), ("gone", "back")] {
        let h = Home::new();
        h.init();
        let due =
            "---\nid: 0195f2e0-0000-7000-8000-000000000001\nowner: robin\nreview: 2020-01-01\n";
        let shared = format!("{due}---\nbody\n");
        h.put("due.md", &shared);
        let d = Daemon::start(&h);
        wait_for_notes(&h, &d, 1);
        h.share_all();
        session_start(&h);
        assert_eq!(traced(&h), 1, "{leave}");
        if leave == "private" {
            h.put("due.md", &format!("{due}visibility: private\n---\nbody\n"));
        } else {
            fs::remove_file(h.vault.path().join("due.md")).unwrap();
        }
        until("the note purged", || traced(&h) == 0, || d.stderr());
        h.put("due.md", &shared);
        until(
            &format!("the note {back}"),
            || found(&h, "body") == ["due.md"],
            || d.stderr(),
        );
        session_start(&h);
        assert_eq!(traced(&h), 1, "{back}");
        // Two more passes, each a chance to purge it again.
        let passes = d.passes();
        h.put("other.md", "another note\n");
        d.wait_for_passes(passes + 1);
        h.put("other.md", "another note, edited\n");
        d.wait_for_passes(passes + 2);
        assert_eq!(traced(&h), 1, "{back}: its traces stay");
    }
}

#[test]
fn the_daemon_picks_up_a_changed_and_a_deleted_memory() {
    let h = Home::new();
    h.init();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    let write = |name: &str, text: &str| {
        fs::write(
            memory.join(format!("{name}.md")),
            format!("---\nname: {name}\ndescription: {text}\n---\n"),
        )
        .unwrap();
    };
    write("plan", "the heron plan is unpublished");
    write("other", "something else");
    h.run(&["memory", "follow", projects.path().to_str().unwrap()]);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "300")]);
    let plan = "working-memory/-proj/plan.md".to_string();
    until(
        "the first copy",
        || found(&h, "heron") == [plan.clone()],
        || d.stderr(),
    );
    write("plan", "the egret plan is published");
    until(
        "the change",
        || found(&h, "egret") == [plan.clone()],
        || d.stderr(),
    );
    fs::remove_file(memory.join("plan.md")).unwrap();
    until(
        "the deletion",
        || found(&h, "egret").is_empty(),
        || d.stderr(),
    );
}

#[test]
fn a_running_daemon_follows_a_new_vault() {
    let h = Home::new();
    h.init();
    h.put("old.md", &note_with_id(1, "a note about herons"));
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "300")]);
    wait_for_notes(&h, &d, 1);
    let next = tempfile::tempdir().unwrap();
    h.run(&[
        "init",
        "--me",
        "robin",
        "--vault",
        next.path().to_str().unwrap(),
    ]);
    fs::write(
        next.path().join("new.md"),
        note_with_id(2, "a note about egrets"),
    )
    .unwrap();
    until(
        "the new vault indexed",
        || {
            let out = h
                .brain()
                .args(["search", "--json", "egrets"])
                .output()
                .unwrap();
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("new.md")
        },
        || d.stderr(),
    );
    assert_eq!(found(&h, "herons"), Vec::<String>::new());
}

/// A project's memory folder under a followed folder, followed.
fn followed_memory(h: &Home, names: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory");
    fs::create_dir_all(&memory).unwrap();
    for name in names {
        fs::write(memory.join(format!("{name}.md")), format!("{name} first\n")).unwrap();
    }
    h.run(&["memory", "follow", projects.path().to_str().unwrap()]);
    (projects, memory)
}

#[test]
fn a_memory_pass_writes_no_id_into_a_note_saved_moments_ago() {
    let h = Home::new();
    h.init();
    let (_projects, memory) = followed_memory(&h, &["plan"]);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    d.wait_for_passes(1);
    let typed = "a note still being typed\n";
    h.put("typing.md", typed);
    fs::write(memory.join("plan.md"), "the egret plan\n").unwrap();
    until(
        "the changed memory",
        || !found(&h, "egret").is_empty(),
        || d.stderr(),
    );
    assert_eq!(
        fs::read_to_string(h.vault.path().join("typing.md")).unwrap(),
        typed
    );
}

#[test]
fn the_daemon_names_a_copy_it_kept_when_its_source_went() {
    let h = Home::new();
    h.init();
    let (_projects, memory) = followed_memory(&h, &["plan", "other"]);
    h.put("working-memory/-proj/plan.md", "my own words\n");
    fs::remove_file(memory.join("plan.md")).unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    until(
        "the kept copy named",
        || d.stderr().contains("working-memory/-proj/plan.md"),
        || d.stderr(),
    );
}

/// A daemon setup cannot restart, as one run by hand, goes on running the code it started with.
#[test]
fn setup_says_to_restart_a_daemon_it_did_not() {
    let h = Home::new();
    h.init();
    let line = "was not restarted";
    let said = h.run(&["setup", "--auto"]);
    assert!(!said.contains(line), "{said}");
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let said = h.run(&["setup", "--auto"]);
    assert!(said.contains(line), "{said}");
}

/// Following becomes a default of setup, never of an update: nothing but a setup run starts it.
#[test]
fn an_update_alone_follows_nothing() {
    let h = Home::new();
    h.init_without_setup();
    let memory = h.user.path().join(".claude/projects/p/memory");
    fs::create_dir_all(&memory).unwrap();
    fs::write(memory.join("a.md"), "a memory\n").unwrap();
    let config = h.home.path().join("config/config.toml");
    let before = fs::read_to_string(&config).unwrap();
    h.run(&["index"]);
    h.brain()
        .args(["hook", "session-start"])
        .write_stdin("{}")
        .assert()
        .success();
    Mcp::start(&h).text("search_my_brain", json!({"query": "memory"}));
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    d.wait_for_passes(1);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(fs::read_to_string(&config).unwrap(), before);
    let copies = h.vault.path().join("working-memory");
    assert!(!copies.exists() || fs::read_dir(copies).unwrap().next().is_none());
}

// A notes folder that moved while brain runs, or while it did not.

/// A Trash of the home's own, which brain never follows a folder into.
fn trash(h: &Home) -> PathBuf {
    let trash = h.user.path().join(".Trash");
    fs::create_dir_all(&trash).unwrap();
    trash
}

/// brain set up over `old` inside a folder of its own, so it can be renamed there, holding fifty
/// notes.
fn movable() -> (Home, PathBuf) {
    let h = Home::new();
    let root = h.vault.path().canonicalize().unwrap();
    h.init_at(&root.join("old"));
    h.set_up();
    for n in 0..50 {
        let text = format!("pelican note number {n}\n");
        fs::write(root.join("old").join(format!("note{n}.md")), text).unwrap();
    }
    (h, root)
}

/// The notes folder the config names.
fn configured(h: &Home) -> PathBuf {
    let text = fs::read_to_string(h.home.path().join("config/config.toml")).unwrap();
    let line = text.lines().find(|l| l.starts_with("vault = ")).unwrap();
    PathBuf::from(line["vault = ".len()..].trim_matches(['"', '\'']))
}

#[cfg(target_os = "macos")]
fn rows(h: &Home, sql: &str) -> Vec<String> {
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = store.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[cfg(target_os = "macos")]
fn ids(h: &Home) -> Vec<String> {
    rows(h, "SELECT id || ' ' || path FROM notes ORDER BY path")
}

#[cfg(target_os = "macos")]
fn vault_paths(h: &Home) -> Vec<String> {
    rows(h, "SELECT path FROM vaults")
}

/// A running daemon over `old`, with all fifty notes in.
fn watching(h: &Home) -> Daemon {
    let d = Daemon::start(h);
    d.wait_for_passes(1);
    wait_for_notes(h, &d, 50);
    d
}

#[cfg(target_os = "macos")]
/// Waits for the daemon to follow its folder to `to` and pass over it there.
fn wait_followed(h: &Home, d: &Daemon, to: &std::path::Path) {
    until(
        "a pass on the folder where it went",
        || {
            let said = d.stderr();
            said.split_once("brain followed it")
                .is_some_and(|(_, after)| after.contains("\npass "))
        },
        || d.stderr(),
    );
    assert_eq!(configured(h), to);
    assert_eq!(vault_paths(h), [to.to_str().unwrap()]);
}

fn said_waiting(d: &Daemon) {
    until(
        "the waiting line",
        || d.stderr().contains("waiting for it"),
        || d.stderr(),
    );
    // More looks, each a chance to follow it after all or to say it again.
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        d.stderr().matches("waiting for it").count(),
        1,
        "{}",
        d.stderr()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_renamed_folder_is_followed_with_no_rebuild() {
    let (h, root) = movable();
    let d = watching(&h);
    let before = ids(&h);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    wait_followed(&h, &d, &root.join("new"));
    let said = d.stderr();
    let after = said.split_once("brain followed it").unwrap().1;
    let pass = after.lines().find(|l| l.starts_with("pass ")).unwrap();
    assert!(
        pass.ends_with("0 added, 0 changed, 0 moved, 0 removed, 0 skipped"),
        "{said}"
    );
    assert_eq!(ids(&h), before);
    assert_eq!(found(&h, "pelican").len(), 50);
}

#[cfg(target_os = "macos")]
#[test]
fn a_moved_folder_marks_nothing_gone_before_it_is_found() {
    let (h, root) = movable();
    let d = watching(&h);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    wait_followed(&h, &d, &root.join("new"));
    let gone = rows(
        &h,
        "SELECT path FROM notes WHERE missed = 1 OR gone_at IS NOT NULL OR here = 0",
    );
    assert_eq!(gone, Vec::<String>::new());
}

#[test]
fn a_folder_moved_into_the_trash_is_not_followed() {
    let (h, root) = movable();
    let d = watching(&h);
    fs::rename(root.join("old"), trash(&h).join("x")).unwrap();
    said_waiting(&d);
    assert_eq!(configured(&h), root.join("old"));
    // Past two retries: a folder that is away is waited for, not passed over and failed.
    std::thread::sleep(Duration::from_secs(10));
    assert!(!d.stderr().contains("failed"), "{}", d.stderr());
    #[cfg(target_os = "macos")]
    assert!(d.stderr().contains("is in the Trash"), "{}", d.stderr());
    // Back, and gone again: it is said again.
    let good = || {
        d.stderr()
            .lines()
            .filter(|l| l.starts_with("pass ") && !l.contains("failed"))
            .count()
    };
    let seen = good();
    fs::rename(trash(&h).join("x"), root.join("old")).unwrap();
    until("a pass on it back", || good() > seen, || d.stderr());
    fs::rename(root.join("old"), trash(&h).join("x")).unwrap();
    until(
        "the waiting line again",
        || d.stderr().matches("waiting for it").count() == 2,
        || d.stderr(),
    );
}

#[test]
fn a_slip_tick_while_the_folder_is_away_is_no_failure() {
    let (h, root) = movable();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SLIPS_EVERY_MS", "100")]);
    d.wait_for_passes(1);
    fs::rename(root.join("old"), trash(&h).join("x")).unwrap();
    said_waiting(&d);
    assert!(!d.stderr().contains("slips failed"), "{}", d.stderr());
}

#[test]
fn a_daemon_waiting_for_its_folder_takes_a_new_one() {
    let (h, root) = movable();
    h.run(&["index"]);
    fs::remove_dir_all(root.join("old")).unwrap();
    let d = Daemon::start(&h);
    said_waiting(&d);
    h.init_at(&root.join("other"));
    fs::write(root.join("other/new.md"), "a note about egrets\n").unwrap();
    until(
        "the new vault indexed",
        || {
            let out = h
                .brain()
                .args(["search", "--json", "egrets"])
                .output()
                .unwrap();
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains("new.md")
        },
        || d.stderr(),
    );
}

#[test]
fn a_daemon_with_no_record_yet_waits_for_its_folder() {
    let (h, root) = movable();
    fs::remove_file(h.store_db()).unwrap();
    fs::remove_dir_all(root.join("old")).unwrap();
    let d = Daemon::start(&h);
    said_waiting(&d);
}

/// What macOS answers for a folder that left its volume is what it answers for a deleted one.
#[test]
fn a_folder_moved_to_another_volume_says_what_to_do() {
    let (h, root) = movable();
    h.run(&["index"]);
    fs::remove_dir_all(root.join("old")).unwrap();
    let d = Daemon::start(&h);
    said_waiting(&d);
    assert!(
        d.stderr().contains("run `brain init` in the new place"),
        "{}",
        d.stderr()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_whose_mark_names_another_vault_is_not_followed() {
    let (h, root) = movable();
    h.run(&["index"]);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let other = brain_note::mark::Mark {
        id: uuid::Uuid::now_v7(),
        made: false,
    };
    brain_note::mark::write(&root.join("new"), &other).unwrap();
    let d = Daemon::start(&h);
    until(
        "the refusal",
        || d.stderr().contains("names another vault"),
        || d.stderr(),
    );
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(
        d.stderr().matches("names another vault").count(),
        1,
        "{}",
        d.stderr()
    );
    assert_eq!(configured(&h), root.join("old"));
    assert_eq!(vault_paths(&h), [root.join("old").to_str().unwrap()]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_renamed_folder_with_no_mark_is_followed_and_rebound() {
    let (h, root) = movable();
    let d = watching(&h);
    let before = ids(&h);
    fs::remove_file(root.join("old/.brain")).unwrap();
    fs::rename(root.join("old"), root.join("new")).unwrap();
    wait_followed(&h, &d, &root.join("new"));
    assert_eq!(ids(&h), before);
    until(
        "the mark written back",
        || root.join("new/.brain").is_file(),
        || d.stderr(),
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_move_is_said_once() {
    let (h, root) = movable();
    let d = watching(&h);
    for (from, to) in [("old", "new"), ("new", "newer")] {
        let seen = d.stderr().len();
        fs::rename(root.join(from), root.join(to)).unwrap();
        until(
            "a pass on the folder where it went",
            || {
                d.stderr()[seen..]
                    .split_once("brain followed it")
                    .is_some_and(|(_, after)| after.contains("\npass "))
            },
            || d.stderr(),
        );
        let notice = format!(
            "your notes folder moved from {:?} to {:?}; brain followed it",
            root.join(from),
            root.join(to)
        );
        let first = h.run(&["status"]);
        assert!(first.contains(&notice), "{first}");
        assert!(!h.run(&["status"]).contains("brain followed it"));
        let session = || {
            let out = h
                .brain()
                .args(["hook", "session-start"])
                .write_stdin("{}")
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let first = session();
        assert!(first.contains("brain followed it"), "{first}");
        assert!(!session().contains("brain followed it"));
        let printed = d.stderr()[seen..].matches("brain followed it").count();
        assert_eq!(printed, 1, "{}", d.stderr());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_renamed_while_the_daemon_was_stopped_is_followed_at_start() {
    let (h, root) = movable();
    h.run(&["index"]);
    let before = ids(&h);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let d = Daemon::start(&h);
    wait_followed(&h, &d, &root.join("new"));
    assert_eq!(ids(&h), before);
}

#[cfg(target_os = "macos")]
#[test]
fn a_crash_between_rebind_and_config_is_followed_again() {
    let (h, root) = movable();
    h.run(&["index"]);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
    let id = store.vault_id(&root.join("old")).unwrap().unwrap();
    store.move_vault(&id, &root.join("new")).unwrap();
    drop(store);
    let d = Daemon::start(&h);
    wait_followed(&h, &d, &root.join("new"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_failed_config_update_is_not_fatal() {
    use std::os::unix::fs::PermissionsExt;
    let (h, root) = movable();
    let mut d = watching(&h);
    let config = h.home.path().join("config");
    let mode = |m| fs::set_permissions(&config, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let failed = "could not write the new folder to its config";
    until("the failure", || d.stderr().contains(failed), || d.stderr());
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(d.stderr().matches(failed).count(), 1, "{}", d.stderr());
    assert!(d.child.try_wait().unwrap().is_none(), "{}", d.stderr());
    assert_eq!(configured(&h), root.join("old"));
    mode(0o700);
    wait_followed(&h, &d, &root.join("new"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_moved_with_a_link_left_behind_is_followed() {
    let (h, root) = movable();
    let d = watching(&h);
    let before = ids(&h);
    fs::create_dir(root.join("cloud")).unwrap();
    fs::rename(root.join("old"), root.join("cloud/notes")).unwrap();
    std::os::unix::fs::symlink(root.join("cloud/notes"), root.join("old")).unwrap();
    wait_followed(&h, &d, &root.join("cloud/notes"));
    assert_eq!(ids(&h), before);
    let identity = rows(&h, "SELECT ifnull(fs_identity, '') FROM vaults");
    assert!(identity[0].starts_with("m:"), "{identity:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_renamed_while_the_daemon_starts_is_followed_and_not_made_again() {
    let (h, root) = movable();
    h.run(&["index"]);
    let before = ids(&h);
    fs::remove_file(root.join("old/.brain")).unwrap();
    let gate = h.user.path().join("start-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_GATE", gate.to_str().unwrap())]);
    until("the held start", || waiting.exists(), || d.stderr());
    fs::rename(root.join("old"), root.join("new")).unwrap();
    fs::remove_file(&waiting).unwrap();
    wait_followed(&h, &d, &root.join("new"));
    assert!(!root.join("old").exists(), "{}", d.stderr());
    assert_eq!(ids(&h), before);
}

#[cfg(target_os = "macos")]
#[test]
fn a_daemon_started_over_the_link_its_folder_left_follows_it() {
    let (h, root) = movable();
    h.run(&["index"]);
    let before = ids(&h);
    fs::create_dir(root.join("cloud")).unwrap();
    fs::rename(root.join("old"), root.join("cloud/notes")).unwrap();
    std::os::unix::fs::symlink(root.join("cloud/notes"), root.join("old")).unwrap();
    let d = Daemon::start(&h);
    wait_followed(&h, &d, &root.join("cloud/notes"));
    assert_eq!(ids(&h), before);
}

#[test]
fn a_daemon_started_over_a_link_it_cannot_follow_says_so_and_exits() {
    let (h, root) = movable();
    h.run(&["index"]);
    fs::remove_dir_all(root.join("old")).unwrap();
    fs::create_dir(root.join("elsewhere")).unwrap();
    link_dir(&root.join("elsewhere"), &root.join("old"));
    let mut d = Daemon::start(&h);
    let deadline = Instant::now() + LIMIT;
    let status = loop {
        if let Some(status) = d.child.try_wait().unwrap() {
            break status;
        }
        let said = d.stderr();
        let tail: String = said.chars().take(2000).collect();
        assert!(Instant::now() < deadline, "still running:\n{tail}");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!status.success());
    until(
        "the refusal",
        || d.stderr().contains("is a link"),
        || d.stderr(),
    );
}

/// A copy of the notes with no mark, which a hand-edited config names after the recorded folder is
/// gone: the pass cannot tell it from the vault moved, and only a person can say.
fn unmarked_copy_named_by_the_config(h: &Home, root: &std::path::Path) {
    fs::create_dir(root.join("copy")).unwrap();
    for entry in fs::read_dir(root.join("old")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != ".brain" && entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), root.join("copy").join(entry.file_name())).unwrap();
        }
    }
    fs::remove_dir_all(root.join("old")).unwrap();
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let old = root.join("old").to_str().unwrap().to_string();
    assert!(text.contains(&old), "{text}");
    fs::write(
        &config,
        text.replace(&old, root.join("copy").to_str().unwrap()),
    )
    .unwrap();
}

#[test]
fn a_pass_that_cannot_tell_the_folder_is_the_vault_is_said_by_status_once() {
    let (h, root) = movable();
    h.run(&["index"]);
    unmarked_copy_named_by_the_config(&h, &root);
    let d = Daemon::start(&h);
    until(
        "the failed pass",
        || d.stderr().contains("looks like your vault moved"),
        || d.stderr(),
    );
    let said = h.run(&["status"]);
    assert_eq!(
        said.matches("looks like your vault moved").count(),
        1,
        "{said}"
    );
    // Two retries later, each failing the same way, it is not said again.
    std::thread::sleep(Duration::from_secs(14));
    assert!(!h.run(&["status"]).contains("looks like your vault moved"));
}

/// What a session is given at its start, with its folder at `cwd`.
fn doubt_session_start(h: &Home, cwd: &std::path::Path) -> String {
    let payload =
        json!({ "session_id": "s-1", "cwd": cwd, "transcript_path": cwd.join("t.jsonl") });
    let out = h
        .brain()
        .args(["hook", "session-start"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_pass_that_cannot_tell_the_folder_is_the_vault_is_said_to_the_next_session_once() {
    let (h, root) = movable();
    h.run(&["index"]);
    unmarked_copy_named_by_the_config(&h, &root);
    let d = Daemon::start(&h);
    until(
        "the failed pass",
        || d.stderr().contains("looks like your vault moved"),
        || d.stderr(),
    );
    let said = doubt_session_start(&h, &root);
    assert!(said.contains("looks like your vault moved"), "{said}");
    assert!(!doubt_session_start(&h, &root).contains("looks like your vault moved"));
}

#[test]
fn a_doubt_left_by_an_earlier_daemon_is_taken_back_by_the_first_pass_that_goes_through() {
    let (h, _) = movable();
    h.run(&["index"]);
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .raise(
            brain_index::store::DOUBT,
            "the copy looks like your vault moved",
        )
        .unwrap();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let said = h.run(&["status"]);
    assert!(!said.contains("looks like your vault moved"), "{said}");
}

#[test]
fn a_doubt_a_later_pass_settles_is_not_said_after() {
    let (h, root) = movable();
    h.run(&["index"]);
    unmarked_copy_named_by_the_config(&h, &root);
    let d = Daemon::start(&h);
    until(
        "the failed pass",
        || d.stderr().contains("looks like your vault moved"),
        || d.stderr(),
    );
    // The recorded folder is there again, so the copy is a vault of its own and a pass goes through.
    fs::create_dir(root.join("old")).unwrap();
    until(
        "a pass that went through",
        || d.stderr().contains("\npass ") && d.stderr().contains(" added"),
        || d.stderr(),
    );
    assert!(
        !h.run(&["status"]).contains("looks like your vault moved"),
        "{}",
        d.stderr()
    );
}

/// The daemon raises an ask nobody was shown on its own clock, with no session asking it to.
#[test]
fn the_daemon_raises_a_slip_on_its_own() {
    let h = Home::new();
    h.init();
    let ago =
        |hours: i64| (SystemClock.now() - jiff::SignedDuration::from_hours(hours)).to_string();
    let run = |now: String, args: &[&str]| {
        let mut all = vec!["--now", now.as_str()];
        all.extend_from_slice(args);
        h.run(&all)
    };
    run(ago(4), &["slips", "tick"]);
    run(
        ago(4),
        &["room", "post", "--room", "lane-ana", "--as", "ana", "up"],
    );
    run(
        ago(4),
        &["room", "new", "--room", "lane-ana", "--as", "ana"],
    );
    let posted = run(
        ago(3),
        &[
            "room",
            "post",
            "--room",
            "lane-bo",
            "--as",
            "bo",
            "For ana: the export is in.",
        ],
    );
    assert!(posted.contains("copied to lane-ana"), "{posted}");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SLIPS_EVERY_MS", "200")]);
    let slips = || {
        fs::read_dir(h.vault.path().join("rooms/lane-bo"))
            .unwrap()
            .map(|e| e.unwrap().path())
            // The daemon's temporary files come and go while it writes.
            .filter(|p| !p.file_name().unwrap().to_string_lossy().starts_with('.'))
            .filter(|p| fs::read_to_string(p).unwrap().contains("slip_of: "))
            .count()
    };
    until("a slip", || slips() == 1, || d.stderr());
    // Ticks go on every 200 ms, and raise it once.
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(slips(), 1, "{}", d.stderr());
    assert_eq!(
        d.stderr().matches("slips: 1 posted").count(),
        1,
        "{}",
        d.stderr()
    );
}

/// CPU seconds `pid` has used, as `ps` prints them (`1:02.50` on macOS, `00:01:02` on Linux).
#[cfg(unix)]
fn cpu_seconds(pid: u32) -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .split(':')
        .fold(0.0, |total, part| {
            total * 60.0 + part.parse::<f64>().unwrap()
        })
}

/// A tick that runs past the next is waited on, not spun for: the loop sleeps until something
/// else is due.
#[cfg(unix)]
#[test]
fn a_tick_held_up_costs_the_daemon_no_cpu() {
    let h = Home::new();
    h.init();
    let data = h.home.path().join("data");
    let _held = brain_platform::fs::Lock::acquire(&data.join("slips.lock")).unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SLIPS_EVERY_MS", "100")]);
    d.wait_for_passes(1);
    std::thread::sleep(Duration::from_secs(1));
    let before = cpu_seconds(d.child.id());
    std::thread::sleep(Duration::from_secs(3));
    let used = cpu_seconds(d.child.id()) - before;
    assert!(used < 1.0, "{used} CPU seconds in 3: {}", d.stderr());
}

/// Stuck work in the daemon: it sleeps to the earliest `stuck_at`, takes what the watcher hears
/// and, at start, what was written while it was down.
mod stuck {
    use std::fs;

    use brain_index::activity::{Activity, Stuck, WorkRow};
    use brain_platform::clock::{Clock, SystemClock};
    use jiff::SignedDuration;

    use super::{Daemon, until};
    use crate::Home;

    fn home() -> Home {
        let h = Home::new();
        h.init();
        h
    }

    fn store(h: &Home) -> Activity {
        Activity::open(&h.home.path().join("data/activity.db")).unwrap()
    }

    fn stalls(h: &Home) -> Vec<Stuck> {
        store(h).open_stuck().unwrap()
    }

    fn work(h: &Home, key: &str) -> Option<WorkRow> {
        store(h).work(key).unwrap()
    }

    fn put(h: &Home, line: &str) {
        h.brain()
            .args(["stuck", "put"])
            .write_stdin(line)
            .assert()
            .success();
    }

    /// pr:1, past its date `secs` from now, in whole seconds, as the store keeps milliseconds.
    fn dated(h: &Home, secs: i64) -> jiff::Timestamp {
        let by = (SystemClock.now() + SignedDuration::from_secs(secs))
            .round(jiff::Unit::Second)
            .unwrap();
        put(
            h,
            &format!(r#"{{"key":"pr:1","source":"gh","open":true,"next":"owner","by":"{by}"}}"#),
        );
        by
    }

    #[test]
    fn the_daemon_wakes_at_the_earliest_stuck_at() {
        let h = home();
        let by = dated(&h, 10);
        // Every other term sleeps for minutes, so only the earliest `stuck_at` wakes it in time.
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_BACKSTOP_MS", "600000"),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "600000"),
            ],
        );
        d.wait_for_passes(1);
        // The start run has gone by, so the stall that comes is the wake's.
        assert!(SystemClock.now() < by, "the daemon took past by to start");
        assert!(stalls(&h).is_empty());
        until("a stall", || stalls(&h).len() == 1, || d.stderr());
        let s = &stalls(&h)[0];
        assert_eq!(s.reason, "PastDate");
        assert!(s.at >= by, "raised at {} before {by}", s.at);
    }

    #[test]
    fn a_restart_raises_on_time_from_the_store() {
        let h = home();
        let by = dated(&h, 10);
        let mut d = Daemon::watching(&h);
        d.wait_for_passes(1);
        d.kill();
        assert!(stalls(&h).is_empty());
        let d = Daemon::watching(&h);
        until("a stall", || stalls(&h).len() == 1, || d.stderr());
        assert!(stalls(&h)[0].at >= by);
    }

    #[test]
    fn the_daemon_takes_needs_written_while_it_was_down() {
        let h = home();
        let dir = h.vault.path().join("needs");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("call.md"),
            "---\ntitle: a call\nsaid: 2026-12-01\nreview: 2099-12-04\nstatus: open\n---\nbody\n",
        )
        .unwrap();
        let d = Daemon::watching(&h);
        until(
            "the need taken",
            || work(&h, "need:call").is_some_and(|w| w.open),
            || d.stderr(),
        );
    }

    /// Waits until the watcher is live. The backstop is far off, so a note made after the first
    /// pass and indexed was reported by the watcher; a post made before that could be missed.
    fn armed(h: &Home, d: &Daemon) {
        d.wait_for_passes(1);
        let before = crate::daemon::notes(h);
        fs::write(h.vault.path().join("armed.md"), "armed\n").unwrap();
        until(
            "the watcher live",
            || crate::daemon::notes(h) == before + 1,
            || d.stderr(),
        );
    }

    #[test]
    fn a_room_post_reaches_stuck_through_the_watcher() {
        let h = home();
        put(
            &h,
            r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","names":["#1"]}"##,
        );
        let d = Daemon::watching(&h);
        armed(&h, &d);
        taking_1(&h, SystemClock.now());
        owned_by_ana(&h, &d);
    }

    /// The daemon's statements, and each term of its wait, that name stuck work and reckon a time
    /// of their own: a period, an instant or a sum.
    fn stuck_periods(src: &str) -> Vec<&str> {
        src.split(';')
            .flat_map(|s| s.split(".min("))
            .filter(|t| t.to_lowercase().contains("stuck"))
            .filter(|t| {
                ["Duration::from_", "Instant", "elapsed", " + "]
                    .iter()
                    .any(|p| t.contains(p))
            })
            .collect()
    }

    #[test]
    fn the_daemon_has_no_stuck_period() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/daemon.rs");
        let src = fs::read_to_string(path).unwrap();
        assert_eq!(stuck_periods(&src), Vec::<&str>::new());
        // A period in the wait's stuck term, and one added to the earliest a run gives back.
        for (from, to) in [
            (
                ".unwrap_or(Duration::MAX),\n                })",
                ".unwrap_or(Duration::from_secs(60)),\n                })",
            ),
            (
                "Some(Ok(Ok(earliest))) => (earliest, None),",
                "Some(Ok(Ok(earliest))) => (earliest.or(Some(clock.now() + stuck_retry)), None),",
            ),
        ] {
            assert_eq!(src.matches(from).count(), 1, "{from}");
            assert_eq!(stuck_periods(&src.replace(from, to)).len(), 1, "{to}");
        }
    }

    #[test]
    fn a_stuck_run_held_up_is_never_run_twice_at_once() {
        let h = home();
        let by = dated(&h, 12);
        let d = Daemon::watching(&h);
        armed(&h, &d);
        // The run due at by waits on the store's lock, and fails when the wait runs out.
        let held = rusqlite::Connection::open(h.home.path().join("data/activity.db")).unwrap();
        held.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(SystemClock.now() < by, "the daemon took past by to start");
        let failed = || d.stderr().matches("stuck failed").count();
        // From by the run waits on the lock (5 s); saves wake the loop meanwhile, and none of
        // them starts a second run beside it.
        std::thread::sleep(by.duration_since(SystemClock.now()).unsigned_abs());
        for n in 0..3 {
            fs::write(h.vault.path().join(format!("n{n}.md")), "a note\n").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        super::until_stalled(
            "the run failed",
            || failed() >= 1,
            || d.stderr().len(),
            || d.stderr(),
        );
        // A second run would have waited on the lock beside the first and failed within seconds.
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert_eq!(failed(), 1, "{}", d.stderr());
        drop(held);
    }

    #[test]
    fn a_stall_post_that_failed_is_tried_again() {
        let h = home();
        let config = h.home.path().join("config/config.toml");
        let text = fs::read_to_string(&config).unwrap();
        let slips = |room: &str| format!("{text}\n[rooms]\nslips = \"{room}\"\n");
        fs::write(&config, slips("broken")).unwrap();
        // The slips room's folder is a file, so the first post cannot be written.
        let broken = h.vault.path().join("rooms/broken");
        fs::create_dir_all(broken.parent().unwrap()).unwrap();
        fs::write(&broken, "not a room").unwrap();
        let day_ago = (SystemClock.now() - SignedDuration::from_hours(24)).to_string();
        h.brain()
            .args(["--now", &day_ago, "stuck", "put"])
            .write_stdin(
                r#"{"key":"pr:1","source":"gh","open":true,"next":"owner","owner":"session:ana"}"#,
            )
            .assert()
            .success();
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_BACKSTOP_MS", "600000"),
                ("BRAIN_TEST_SLIPS_EVERY_MS", "1000"),
            ],
        );
        until(
            "the post failed",
            || d.stderr().contains("not posted"),
            || d.stderr(),
        );
        // The config is outside the vault, so nothing but the retry runs stuck work again.
        fs::write(&config, slips("slips-inbox")).unwrap();
        let room = h.vault.path().join("rooms/slips-inbox");
        until(
            "the stall posted",
            || {
                fs::read_dir(&room).is_ok_and(|e| {
                    e.flatten().any(|f| {
                        fs::read_to_string(f.path()).is_ok_and(|t| t.contains("stuck_of: "))
                    })
                })
            },
            || d.stderr(),
        );
    }

    fn taking_1(h: &Home, at: jiff::Timestamp) {
        let file = format!("{}-a.md", at.strftime("%Y%m%dT%H%M%SZ"));
        let dir = h.vault.path().join("rooms/r");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(file),
            format!(
                "---\nid: 0193a5b0-0000-7000-8000-000000000001\nauthor: ana\nposted: {at}\ntitle: taking #1\nvisibility: private\n---\ntaking #1\n"
            ),
        )
        .unwrap();
    }

    fn owned_by_ana(h: &Home, d: &Daemon) {
        until(
            "pr:1 owned",
            || work(h, "pr:1").and_then(|w| w.owner).as_deref() == Some("session:ana"),
            || d.stderr(),
        );
    }

    #[test]
    fn a_room_post_written_before_a_put_while_down_reaches_stuck() {
        let h = home();
        put(
            &h,
            r##"{"key":"pr:1","source":"gh","open":true,"next":"owner","names":["#1"]}"##,
        );
        taking_1(&h, SystemClock.now() - SignedDuration::from_secs(60));
        // A put after the post, as a hook makes while the daemon is down, moves no post bound.
        put(
            &h,
            r#"{"key":"pr:2","source":"gh","open":true,"next":"owner"}"#,
        );
        let d = Daemon::watching(&h);
        owned_by_ana(&h, &d);
        assert!(stalls(&h).iter().all(|s| s.anchor != "pr:1"));
    }

    #[test]
    fn a_failed_stuck_run_takes_its_paths_again() {
        let h = home();
        let d = Daemon::start_with(
            &h,
            &[
                ("BRAIN_TEST_BACKSTOP_MS", "600000"),
                ("BRAIN_TEST_SLIPS_EVERY_MS", "1000"),
            ],
        );
        d.wait_for_passes(1);
        // The loop goes on with a broken config, and the stuck run fails on it.
        let config = h.home.path().join("config/config.toml");
        let kept = fs::read_to_string(&config).unwrap();
        fs::write(&config, "not = [toml").unwrap();
        let dir = h.vault.path().join("needs");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("call.md"),
            "---\ntitle: a call\nsaid: 2026-12-01\nreview: 2099-12-04\nstatus: open\n---\nbody\n",
        )
        .unwrap();
        until(
            "the run failed",
            || d.stderr().contains("stuck failed"),
            || d.stderr(),
        );
        fs::write(&config, kept).unwrap();
        until(
            "the need taken",
            || work(&h, "need:call").is_some_and(|w| w.open),
            || d.stderr(),
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_needs_folder_that_cannot_be_read_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let h = home();
        let dir = h.vault.path().join("needs");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        let d = Daemon::watching(&h);
        until(
            "the needs folder named",
            || d.stderr().contains("stuck: needs not read"),
            || d.stderr(),
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
}
