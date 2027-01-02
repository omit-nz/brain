//! `brain daemon` as a child process: what it indexes, what it ignores, and how the other writers
//! defer to it. Each test waits on `brain status` or the daemon's `pass N:` lines, and gives up
//! once `LIMIT` passes without what it waits for, or without progress towards it where it
//! watches any.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use brain_index::activity::Activity;
use brain_index::files;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::Lock;
#[cfg(unix)]
use brain_platform::ipc::{self, ConnectError};
use brain_report::{Door, Event};
use serde_json::{Value, json};

use super::Home;
use super::import::link_dir;
use super::mcp::Mcp;
use super::provider_import::chatgpt_zip;
use super::stage_a;

const LIMIT: Duration = Duration::from_secs(20);

/// A child that ends with whoever holds it, so a test that fails leaves no daemon watching.
pub(crate) struct Reaped(pub(crate) Child);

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
    /// Told of each line, and of the end.
    heard: Arc<Condvar>,
    /// Set once the whole of stderr has been read.
    ended: Arc<std::sync::atomic::AtomicBool>,
}

/// Where ll-core would stage a runtime it fetched. It makes the folder before it asks for anything.
pub(crate) fn ort_dir(h: &Home) -> PathBuf {
    h.home.path().join("fetched-runtime")
}

impl Daemon {
    pub(crate) fn start(h: &Home) -> Daemon {
        Daemon::start_with(h, &[])
    }

    /// A daemon that hears of a save from its watcher or not at all, within a test's wait.
    fn watching(h: &Home) -> Daemon {
        Daemon::watching_with(h, &[])
    }

    fn watching_with(h: &Home, env: &[(&str, &str)]) -> Daemon {
        let backstop = [("BRAIN_TEST_BACKSTOP_MS", "600000")];
        Daemon::start_with(h, &[&backstop, env].concat())
    }

    pub(crate) fn start_with(h: &Home, env: &[(&str, &str)]) -> Daemon {
        Daemon::spawn(h, &[], env)
    }

    /// `start_with`, with one variable the test harness sets left unset.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn start_without(h: &Home, unset: &str, env: &[(&str, &str)]) -> Daemon {
        Daemon::spawn_without(h, &[], env, Some(unset))
    }

    /// `brain --now <now> daemon`: a daemon whose clock stands at `now`.
    pub(crate) fn start_at(h: &Home, now: &str, env: &[(&str, &str)]) -> Daemon {
        Daemon::spawn(h, &["--now", now], env)
    }

    fn spawn(h: &Home, before: &[&str], env: &[(&str, &str)]) -> Daemon {
        Daemon::spawn_without(h, before, env, None)
    }

    fn spawn_without(
        h: &Home,
        before: &[&str],
        env: &[(&str, &str)],
        unset: Option<&str>,
    ) -> Daemon {
        crate::seed_models_for_runtime(h.home.path(), env);
        let mut cmd = crate::confined(&crate::built(), h.user.path());
        // With no runtime to load a model in, the test embedder and its word-overlap reranker
        // stand in, so no daemon test fetches the runtime or the model.
        if !env.iter().any(|(k, _)| *k == "ORT_DYLIB_PATH") {
            cmd.env("BRAIN_TEST_EMBEDDER", "1");
        }
        if let Some(unset) = unset {
            cmd.env_remove(unset);
        }
        let mut child = cmd
            .args(before)
            .arg("daemon")
            // A watch can be dead from the start, so a test that is not about the watcher
            // does not wait on it alone.
            .env("BRAIN_TEST_BACKSTOP_MS", "2000")
            .env("LL_ORT_DIR", ort_dir(h))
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
        let heard = Arc::new(Condvar::new());
        let tells = heard.clone();
        let pipe = child.stderr.take().unwrap();
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let at_end = ended.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let mut s = sink.lock().unwrap();
                s.push_str(&line);
                s.push('\n');
                tells.notify_all();
            }
            let _s = sink.lock().unwrap();
            at_end.store(true, std::sync::atomic::Ordering::SeqCst);
            tells.notify_all();
        });
        Daemon {
            child: Reaped(child),
            stderr,
            heard,
            ended,
        }
    }

    /// Waits for the line that makes `said` true of all it has printed, woken by each line. One
    /// that ends without it fails the test. What it says meanwhile is printed, for a test the
    /// runner ends.
    pub(crate) fn hears(&self, what: &str, said: impl Fn(&str) -> bool) {
        let mut printed = self.stderr.lock().unwrap();
        let mut shown = 0;
        while !said(&printed) {
            eprint!("{}", &printed[shown..]);
            shown = printed.len();
            let ended = self.ended.load(std::sync::atomic::Ordering::SeqCst);
            assert!(!ended, "the daemon ended without {what}:\n{printed}");
            printed = self.heard.wait(printed).unwrap();
        }
    }

    /// A watching daemon that says each report of its watcher, and each that woke its loop.
    fn reporting(h: &Home) -> Daemon {
        Daemon::start_with(
            h,
            &[
                ("BRAIN_TEST_BACKSTOP_MS", "600000"),
                ("BRAIN_TEST_SAY_REPORTS", "1"),
            ],
        )
    }

    /// The paths of each report that woke the loop, with the milliseconds from the debouncer
    /// having it to the loop acting on it.
    fn woken(&self) -> Vec<(u64, Vec<PathBuf>)> {
        self.stderr()
            .lines()
            .filter_map(|l| {
                let (ms, paths) = l.strip_prefix("woken after ")?.split_once(" ms by ")?;
                Some((
                    ms.parse().unwrap(),
                    paths.split(" | ").map(PathBuf::from).collect(),
                ))
            })
            .collect()
    }

    /// Waits for the loop to wake for a report of `name`, and gives how long it took.
    fn wait_for_wake(&self, name: &str) -> u64 {
        let found = || {
            self.woken()
                .into_iter()
                .find(|(_, paths)| paths.iter().any(|p| p.ends_with(name)))
        };
        until(
            &format!("a wake for {name}"),
            || found().is_some(),
            || self.stderr(),
        );
        found().unwrap().0
    }

    /// Waits for a report of `name`, and gives the milliseconds the debouncer held it. Reports
    /// come in the order the changes were made, so whatever was made before is in by then.
    fn wait_for_report(&self, name: &str) -> u64 {
        let held = || {
            self.stderr().lines().find_map(|l| {
                let (ms, path) = l.strip_prefix("reported after ")?.split_once(" ms: ")?;
                PathBuf::from(path)
                    .ends_with(name)
                    .then(|| ms.parse().unwrap())
            })
        };
        until(
            &format!("report of {name}"),
            || held().is_some(),
            || self.stderr(),
        );
        held().unwrap()
    }

    pub(crate) fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn passes(&self) -> usize {
        self.stderr()
            .lines()
            .filter(|l| l.starts_with("pass "))
            .count()
    }

    /// The passes once start-up is over, which is when no more come. macOS can report what was
    /// made just before the watch after the first pass, in as many batches as it likes, each one
    /// more pass.
    fn settled(&self) -> usize {
        settled_on(|| self.stderr())
    }

    /// Waits for a line, then lets routine passes go by. A pass that finds nothing says nothing,
    /// so what a test can show is that the lines it waited for were not said again: the wait is
    /// for the line, which a slow machine only delays, and the pause after it is for the passes.
    fn quiet_after(&self, line: &str) {
        until(
            &format!("\"{line}\""),
            || self.stderr().contains(line),
            || self.stderr(),
        );
        std::thread::sleep(Duration::from_secs(3));
    }

    pub(crate) fn wait_for_passes(&self, n: usize) {
        until(
            &format!("pass {n}"),
            || self.passes() >= n,
            || self.stderr(),
        );
    }

    pub(crate) fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Stops the daemon and gives all it wrote to stderr, read to the end.
    pub(crate) fn kill_for_log(&mut self) -> String {
        self.kill();
        until(
            "the end of stderr",
            || self.ended.load(std::sync::atomic::Ordering::SeqCst),
            || self.stderr(),
        );
        self.stderr()
    }
}

/// The passes a daemon's stderr holds once they stop coming.
fn settled_on(stderr: impl Fn() -> String) -> usize {
    let passes = || stderr().lines().filter(|l| l.starts_with("pass ")).count();
    until("pass 1", || passes() >= 1, &stderr);
    unchanged_for(Duration::from_secs(3), passes, &stderr)
}

pub(crate) fn until(what: &str, done: impl Fn() -> bool, log: impl Fn() -> String) {
    until_stalled(
        Duration::from_millis(100),
        what,
        done,
        || "not watched",
        log,
    );
}

/// `until`, for work that takes as long as the machine makes it: `LIMIT` runs from the last time
/// `progress` changed. Each change is printed, so a run nextest kills still shows how far it got.
fn until_stalled<P: PartialEq + std::fmt::Debug>(
    every: Duration,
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
        std::thread::sleep(every);
    }
}

/// What `read` says once it has said the same `quiet` apart, given up on after `LIMIT`.
fn unchanged_for(quiet: Duration, read: impl Fn() -> usize, log: impl Fn() -> String) -> usize {
    let deadline = Instant::now() + LIMIT;
    loop {
        let before = read();
        std::thread::sleep(quiet);
        if read() == before {
            return before;
        }
        assert!(Instant::now() < deadline, "{}", log());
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

/// Saves a note in one step, so no pass sees it half written.
fn put_whole(h: &Home, rel: &str, bytes: impl AsRef<[u8]>) {
    let staged = h.home.path().join("staged");
    fs::write(&staged, bytes).unwrap();
    fs::rename(staged, h.vault.path().join(rel)).unwrap();
}

/// Turns the note into bytes that are not text.
fn make_unreadable(h: &Home, rel: &str) {
    put_whole(h, rel, [0xff, 0xfe, 0x00]);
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

/// Whether the one hit for `words` is `path`, holding those words. A hit's path alone also
/// matches an older copy of the note that shares some of the words.
fn holds(h: &Home, path: &str, words: &str) -> bool {
    let hits: Value = h.json(&["search", "--json", "--limit", "1000", words]);
    match hits["hits"].as_array().unwrap().as_slice() {
        [hit] => hit["path"] == path && hit["snippet"].as_str().unwrap().contains(words),
        _ => false,
    }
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

/// A daemon test that fetched the ONNX Runtime waited on the network inside its own 20 s limit.
/// ll-core makes its runtime folder before it asks for anything, so the folder tells.
#[test]
fn a_daemon_started_by_a_test_fetches_nothing() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    assert!(
        !ort_dir(&h).exists(),
        "the daemon went for the ONNX Runtime:\n{}",
        d.stderr()
    );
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

/// Each thread that gives way says so, and whether the system lowered it, which only macOS does.
#[test]
fn the_reading_of_sessions_and_the_recheck_give_way() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_LOOKS", "1")]);
    let lowered = cfg!(target_os = "macos");
    for job in ["sessions", "recheck"] {
        let line = format!("looked: {job} gave way: {lowered}\n");
        until(&line, || d.stderr().contains(&line), || d.stderr());
    }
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
        floors: false,
    };
    fresh.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        h.vault.path().to_str().unwrap(),
    ]);
    fresh.run(&["index"]);
    assert_eq!(notes(&fresh), 500);
    let queries = ["burst", "editor saved"];
    until(
        "the folder's notes under their new names",
        || notes(&h) == 500 && found(&h, "editor saved") == vec!["y/n001.md"],
        || d.stderr(),
    );
    // A search with a daemon running is the daemon's; beside the index alone it is the same
    // words a fresh index gives.
    drop(d);
    for q in queries {
        assert_eq!(found(&h, q), found(&fresh, q), "{q}");
    }
    assert_eq!(found(&h, "editor saved"), vec!["y/n001.md"]);
}

#[test]
fn hidden_folders_do_not_wake_it() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "seeded"));
    // Made before the watch opens: inotify watches a later folder only once it has seen it made,
    // and can miss what is written in it meanwhile.
    h.put(".obsidian/seed", "workspace");
    let d = Daemon::reporting(&h);
    d.settled();
    for n in 0..50 {
        h.put(&format!(".obsidian/w{n}.md"), "workspace");
        fs::rename(
            h.vault.path().join(format!(".obsidian/w{n}.md")),
            h.vault.path().join(format!(".obsidian/r{n}.md")),
        )
        .unwrap();
    }
    // The visible note waits for the last hidden write to be reported, so that no report holds both.
    d.wait_for_report(".obsidian/r49.md");
    h.put("b.md", &note_with_id(2, "a visible note"));
    d.wait_for_wake("b.md");
    let hidden = |p: &PathBuf| p.components().any(|c| c.as_os_str() == ".obsidian");
    assert!(
        !d.woken().iter().any(|(_, paths)| paths.iter().all(hidden)),
        "{}",
        d.stderr()
    );
    wait_for_notes(&h, &d, 2);
}

/// A debounce longer than the latency target would hide every other saving, and so would a loop
/// slow to act on a report. From the debouncer having a report to the loop waking for it is the
/// daemon's own time, whatever the system took to deliver it, and the best of several saves lets a
/// busy machine slow some and fail none: a debounce or a wait of 500 ms fails all.
#[test]
fn a_save_is_heard_without_a_long_debounce() {
    let h = Home::new();
    h.init();
    let d = Daemon::reporting(&h);
    d.wait_for_passes(1);
    let quickest = (0..10)
        .map(|n| {
            let name = format!("n{n}.md");
            h.put(&name, "a save");
            let took = d.wait_for_wake(&name);
            wait_for_notes(&h, &d, n + 1);
            took
        })
        .min()
        .unwrap();
    assert!(quickest < 400, "{quickest} ms:\n{}", d.stderr());
}

/// Start-up is over when the passes stop, however many late reports each made one.
#[test]
fn start_up_is_over_when_the_passes_stop_however_many_there_were() {
    assert_eq!(
        settled_on(|| "pass 1\npass 2\npass 3\npass 4\npass 5\n".into()),
        5
    );
}

/// Editors that empty a note before writing it, or move it aside first, are read halfway by a
/// pass when the two steps are further apart than the debounce. The second step puts it right.
#[test]
fn a_note_saved_in_two_steps_ends_up_whole() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "first words"));
    let d = Daemon::watching(&h);
    d.settled();
    let apart = || std::thread::sleep(Duration::from_millis(200));
    h.put("a.md", "");
    apart();
    h.put("a.md", &note_with_id(1, "emptied then written"));
    until(
        "the written note",
        || holds(&h, "a.md", "emptied then written"),
        || d.stderr(),
    );
    fs::rename(h.vault.path().join("a.md"), h.vault.path().join("a.md~")).unwrap();
    apart();
    h.put("a.md", &note_with_id(1, "restored afterwards"));
    until(
        "the note written back",
        || holds(&h, "a.md", "restored afterwards"),
        || d.stderr(),
    );
    assert_eq!(notes(&h), 1);
}

/// A first miss is called gone by the next pass, which another file's save must not bring at
/// once: gone is not undone by the note coming back.
#[test]
fn a_note_put_back_just_after_a_miss_is_not_called_gone() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "kept words"));
    // A hold far longer than the test takes to put the note back, however slow the machine.
    let d = Daemon::watching_with(&h, &[("BRAIN_TEST_MISSED_HOLD_MS", "5000")]);
    d.settled();
    let before = d.passes();
    fs::rename(h.vault.path().join("a.md"), h.vault.path().join("a.md~")).unwrap();
    d.wait_for_passes(before + 1);
    h.put("b.md", &note_with_id(2, "another save"));
    std::thread::sleep(Duration::from_millis(200));
    fs::rename(h.vault.path().join("a.md~"), h.vault.path().join("a.md")).unwrap();
    until(
        "both notes",
        || found(&h, "kept words") == vec!["a.md"] && found(&h, "another save") == vec!["b.md"],
        || d.stderr(),
    );
    let gone: i64 = rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM history WHERE what = 'gone'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(gone, 0, "{}", d.stderr());
}

/// Each folder behind the link links twice to the next, so a walk that follows links has two
/// million folders to go through before the daemon's first pass, and one that does not has none.
#[test]
fn the_watcher_does_not_walk_a_linked_folder() {
    let h = Home::new();
    h.init();
    let elsewhere = tempfile::tempdir().unwrap();
    let folder = |n: usize| elsewhere.path().join(format!("d{n}"));
    for n in 0..=20 {
        fs::create_dir(folder(n)).unwrap();
    }
    for n in 0..20 {
        for name in ["a", "b"] {
            link_dir(&folder(n + 1), &folder(n).join(name));
        }
    }
    link_dir(&folder(0), &h.vault.path().join("linked"));
    let d = Daemon::reporting(&h);
    d.wait_for_passes(1);
    assert_eq!(notes(&h), 0);
    // macOS reports nothing from behind a link either way; the Linux run is what holds this.
    fs::write(folder(0).join("new.md"), "written through the link").unwrap();
    h.put("a.md", &note_with_id(1, "a note in the vault"));
    d.wait_for_report("a.md");
    assert!(!d.stderr().contains("new.md"), "{}", d.stderr());
    wait_for_notes(&h, &d, 1);
}

/// The login item an earlier release wrote for the brain under `theirs`, before and after a daemon
/// of `h` ran over it, with what a login item says now in place of the background.
#[cfg(target_os = "macos")]
fn login_item_after_a_daemon(h: &Home, theirs: Option<&std::path::Path>) -> [String; 3] {
    h.init();
    let agents = h.user.path().join("Library/LaunchAgents");
    fs::create_dir_all(&agents).unwrap();
    let item = agents.join("nz.omit.brain.plist");
    let raised = brain_platform::service::plist(
        std::path::Path::new("/x/brain"),
        std::path::Path::new("/x/daemon.log"),
        theirs,
    );
    let old = raised.replace("<string>Standard</string>", "<string>Background</string>");
    assert_ne!(old, raised);
    fs::write(&item, &old).unwrap();
    let d = Daemon::start(h);
    d.wait_for_passes(1);
    [old, fs::read_to_string(&item).unwrap(), raised]
}

/// `brain update` only restarts the daemon, so a login item an earlier release wrote would keep it
/// in the background, where a busy Mac barely lets it run.
#[cfg(target_os = "macos")]
#[test]
fn a_daemon_takes_its_login_item_out_of_the_background() {
    let h = Home::new();
    let [_, after, raised] = login_item_after_a_daemon(&h, Some(h.home.path()));
    assert_eq!(after, raised);
}

/// Every daemon a test starts runs under `BRAIN_HOME`, and this login item is the person's own.
#[cfg(target_os = "macos")]
#[test]
fn a_daemon_under_brain_home_leaves_anothers_login_item() {
    let [before, after, _] = login_item_after_a_daemon(&Home::new(), None);
    assert_eq!(after, before);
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
    // A pass can catch the file made and not yet written; the next one has it.
    until(
        "searchable without an id",
        || found(&h, "plain") == ["plain.md"],
        || d.stderr(),
    );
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

/// `a_second_daemon_waits_for_the_first`, with the first's shared memory still mapped when the
/// second takes over, as Windows can leave it for a moment after a kill.
#[test]
fn a_second_daemon_takes_over_while_the_firsts_shared_memory_is_mapped() {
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
    let mapped = [h.store_db(), h.index_db()].map(|db| {
        let mut name = db.into_os_string();
        name.push("-shm");
        let file = fs::File::options()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        // SAFETY: the bytes are never read or written through the mapping.
        unsafe { memmap2::MmapMut::map_mut(&file) }.unwrap()
    });
    first.kill();
    second.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "after the hand-over"));
    wait_for_notes(&h, &second, 1);
    drop(mapped);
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
    assert!(
        out.contains("brain's daemon will index what was written"),
        "{out}"
    );
    assert!(!out.contains("brain index"), "{out}");
    wait_for_notes(&h, &d, 2);
    fs::write(src.path().join("one.md"), "first source note, edited\n").unwrap();
    let again = import();
    assert!(again.contains("0 new, 1 updated"), "{again}");
    assert!(again.contains("0 conflicts"), "{again}");
}

/// The daemon holds the writer lock for as long as it runs, so the lock alone is no sign of another
/// command.
#[test]
fn a_provider_import_leaves_indexing_to_a_running_daemon() {
    let h = Home::new();
    h.init();
    let src = tempfile::tempdir().unwrap();
    let zip = chatgpt_zip(src.path());
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let out = h.run(&["import", "chatgpt", zip.to_str().unwrap()]);
    assert!(
        out.contains("brain's daemon will index what was written"),
        "{out}"
    );
    assert!(!out.contains("brain index"), "{out}");
    wait_for_notes(&h, &d, 1);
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
    // A routine pass that finds nothing says nothing.
    d.quiet_after("before the watcher reported");
    assert!(d.passes() <= 3, "{}", d.stderr());
}

/// A save made while a routine pass runs is found by that pass before its event is read, which
/// says nothing of the watcher.
#[test]
fn a_save_during_a_routine_pass_is_no_deaf_watch() {
    let h = Home::new();
    h.init();
    let gate = h.user.path().join("routine-gate");
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_ROUTINE_GATE", gate.to_str().unwrap()),
            ("BRAIN_TEST_BACKSTOP_MS", "500"),
            ("BRAIN_TEST_SAY_REPORTS", "1"),
        ],
    );
    d.wait_for_passes(1);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    until("the held routine pass", || waiting.exists(), || d.stderr());
    h.put("a.md", &note_with_id(1, "a note about pelicans"));
    // Released once the report is queued, so the pass that finds the note has it to judge by,
    // however long the system took to deliver it.
    d.wait_for_report("a.md");
    fs::remove_file(&waiting).unwrap();
    wait_for_notes(&h, &d, 1);
    // The line would come straight after the pass that indexed the note.
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !d.stderr().contains("watching the notes folder again"),
        "{}",
        d.stderr()
    );
}

/// An error of the watcher's own, waiting when a routine pass finds a save, is no word that the
/// watch hears. It is counted once, though the watch that sent it is closed.
#[test]
fn a_watch_error_does_not_stand_for_a_heard_save() {
    let h = Home::new();
    h.init();
    // One time for the daemon and for the count of the day, so no midnight comes between them.
    let now = "2026-11-25T03:00:00Z";
    let d = Daemon::start_at(
        &h,
        now,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_WATCH_ERROR", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "2000"),
        ],
    );
    d.wait_for_passes(1);
    // A pass that caught the note created and not yet written would be a miss of its own, with an
    // error of its own.
    put_whole(&h, "n.md", note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
    until(
        "the watch to be opened again",
        || d.stderr().contains("watching the notes folder again"),
        || d.stderr(),
    );
    // By then the turn that closed the watch is over.
    until(
        "the pass after the new watch",
        || d.passes() >= 3,
        || d.stderr(),
    );
    let usage = h.run(&["--now", now, "usage"]);
    let counted: Vec<_> = usage
        .lines()
        .filter(|l| l.contains("error_watch"))
        .collect();
    assert_eq!(counted.len(), 1, "{usage}");
    assert_eq!(counted[0].split_whitespace().last(), Some("1"), "{usage}");
}

/// A watch the system dropped (its event service restarted) reports nothing, and only the routine
/// pass finds saves: the first it finds opens the watch again, once, and a pass follows at once
/// that is no routine one, so it starts no second round.
#[test]
fn a_watch_that_reports_one_save_to_no_one_is_opened_again_once() {
    let h = Home::new();
    h.init();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "2000"),
        ],
    );
    d.wait_for_passes(1);
    // A pass that caught the note created and not yet written would open the watch again for it,
    // and once more, rightly, for the words that the new watch did not report either.
    put_whole(&h, "n.md", note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
    until(
        "the watch to be opened again",
        || d.stderr().contains("watching the notes folder again"),
        || d.stderr(),
    );
    // The pass that follows the new watch is not a routine one, so it prints though it finds
    // nothing: the first pass, the one that found the save, and that one.
    until(
        "the pass after the new watch",
        || d.passes() >= 3,
        || d.stderr(),
    );
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(
        d.stderr()
            .matches("watching the notes folder again")
            .count(),
        1,
        "{}",
        d.stderr()
    );
}

/// Once a watch has missed a save, the new one may be as deaf, so the next save is found in
/// seconds: well before the 60 s that is the soonest routine pass while no save was missed, and
/// here the usual one is ten minutes away. The bound is wide, since the wait grows with what a
/// pass costs. The line said at the miss names no note.
#[test]
fn a_save_after_a_missed_one_is_found_in_seconds() {
    let h = Home::new();
    h.init();
    fs::create_dir(h.vault.path().join("birds")).unwrap();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "600000"),
        ],
    );
    d.wait_for_passes(1);
    put_whole(&h, "birds/n.md", note_with_id(1, "a note about pelicans"));
    // A share request gets a pass at once, which finds the note no event reported. This one says
    // nothing, so it opens no window.
    let requests = h.home.path().join("data/requests");
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("share.json"), "{}").unwrap();
    let missed = || {
        d.stderr()
            .lines()
            .find(|l| l.contains("watching the notes folder again"))
            .map(str::to_owned)
    };
    until("the first miss", || missed().is_some(), || d.stderr());
    // The pass after the new watch, so the second save is left to a routine one.
    until("the pass after it", || d.passes() >= 3, || d.stderr());
    put_whole(&h, "m.md", note_with_id(2, "a note about herons"));
    let saved = Instant::now();
    while notes(&h) < 2 {
        assert!(
            saved.elapsed() < Duration::from_secs(50),
            "the second save was not found:\n{}",
            d.stderr()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let line = missed().unwrap();
    assert!(line.contains("0 in the root, 1 in a subfolder"), "{line}");
    assert!(line.contains("had received nothing in the"), "{line}");
    assert!(!line.contains("birds") && !line.contains(".md"), "{line}");
}

/// The pass that first indexes the notes finds them with no event, and no watch had been open
/// before it: that is no dead watch.
#[test]
fn the_first_pass_does_not_open_the_watch_again() {
    let h = Home::new();
    h.init();
    h.put("n.md", &note_with_id(1, "a note about pelicans"));
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_DEAF_WATCH", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "300"),
        ],
    );
    d.wait_for_passes(1);
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !d.stderr().contains("watching the notes folder again"),
        "{}",
        d.stderr()
    );
}

/// A watcher that cannot be made at all ends nothing: it is said once, and the passes by the clock
/// go on, each trying for a watch again.
#[test]
fn a_watch_that_cannot_be_opened_leaves_the_daemon_passing_by_the_clock() {
    let h = Home::new();
    h.init();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_NO_WATCHER", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "300"),
        ],
    );
    d.wait_for_passes(1);
    h.put("n.md", &note_with_id(1, "a note about pelicans"));
    wait_for_notes(&h, &d, 1);
    h.put("m.md", &note_with_id(2, "a note about herons"));
    wait_for_notes(&h, &d, 2);
    assert_eq!(
        d.stderr().matches("could not open a watch").count(),
        1,
        "{}",
        d.stderr()
    );
}

/// A watch that lives is left alone, however often a pass gets to a save first.
#[test]
fn a_live_watch_is_not_opened_again() {
    let h = Home::new();
    h.init();
    let d = Daemon::watching(&h);
    d.wait_for_passes(1);
    for n in 1..=4 {
        h.put(
            &format!("n{n}.md"),
            &note_with_id(n as usize, "a note about pelicans"),
        );
        wait_for_notes(&h, &d, n);
    }
    assert!(
        !d.stderr().contains("watching the notes folder again"),
        "{}",
        d.stderr()
    );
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
    d.quiet_after("embedding stopped");
    // Each late report `settled` waits out wakes a pass that rightly tries again, and prints.
    // A routine pass that finds nothing prints nothing, so it must add no failure either.
    d.settled();
    let stderr = d.stderr();
    let passes = stderr.lines().filter(|l| l.starts_with("pass ")).count();
    for failure in ["no trace was purged", "embedding stopped"] {
        let said = stderr.matches(failure).count();
        assert!((1..=passes).contains(&said), "{failure}:\n{stderr}");
    }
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
    // The first pass's own embed stops once, however long the turn before it takes.
    until("the first embed", || stopped() >= 1, || d.stderr());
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
    // No routine pass and no look for requests comes to turn the loop within the wait, so only
    // the embedding itself can.
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_BACKSTOP_MS", "600000"),
            ("BRAIN_TEST_REQUEST_EVERY_MS", "600000"),
        ],
    );
    until(
        "100 embedded",
        || count(&h.json(&["status", "--json"]), "embedded") == 100,
        || d.stderr(),
    );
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
    let status = h.json(&["status", "--json"]);
    assert_eq!(status["daemon"], true);
    assert_eq!(status["daemon_retrying"], false, "{status}");
    assert!(h.run(&["status"]).contains("daemon: running"));
}

/// A delete of the notes folder takes `.brain` like any file, at times before the notes, and the
/// daemon passes over what is left while the delete is under way. Writing the mark back then leaves
/// a folder that cannot be removed.
#[test]
fn a_delete_under_way_is_not_given_the_mark_back() {
    let h = Home::new();
    h.init();
    h.put("a.md", "quokka\n");
    h.run(&["index"]);
    let d = Daemon::watching(&h);
    d.wait_for_passes(1);
    let root = h.vault.path();
    // The delete, held open before its last step: the mark first, then everything else.
    fs::remove_file(root.join(".brain")).unwrap();
    for entry in fs::read_dir(root).unwrap() {
        let at = entry.unwrap().path();
        if at.is_dir() {
            fs::remove_dir_all(at).unwrap();
        } else {
            fs::remove_file(at).unwrap();
        }
    }
    until(
        "a pass over what the delete left",
        || d.stderr().contains(", 1 removed"),
        || d.stderr(),
    );
    fs::remove_dir(root).unwrap();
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
pub(crate) fn releases(signer: u8) -> (tempfile::TempDir, String) {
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
pub(crate) fn updating_daemon(
    h: &Home,
    exe: &std::path::Path,
    releases: &std::path::Path,
    hex: &str,
) -> Reaped {
    Reaped(updating(h, exe, releases, hex).spawn().unwrap())
}

fn updating(
    h: &Home,
    exe: &std::path::Path,
    releases: &std::path::Path,
    hex: &str,
) -> std::process::Command {
    let mut daemon = crate::confined(exe, h.user.path());
    daemon
        .args(["daemon", "--from-dir", releases.to_str().unwrap()])
        .env("BRAIN_HOME", h.home.path())
        .env("BRAIN_TEST_RELEASE_KEY", hex)
        .env("BRAIN_TEST_BACKSTOP_MS", "2000")
        .env("BRAIN_TEST_EMBEDDER", "1")
        .env("BRAIN_TEST_START_RETRY_MS", "100")
        // Holds nothing until a test writes it.
        .env("BRAIN_TEST_START_GATE", start_gate(h))
        .env("LL_ORT_DIR", ort_dir(h))
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .stderr(std::fs::File::create(h.home.path().join("daemon.err")).unwrap());
    daemon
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
pub(crate) fn stderr_with(h: &Home, line: &str) -> String {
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

/// Puts 9.9.9 in the install that `exe` is in, as `install.sh` does: two renames, and the release
/// before it deleted.
#[cfg(unix)]
fn install_by_hand(exe: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let current = exe.parent().unwrap();
    let stage = current.with_file_name(".brain-new");
    fs::create_dir_all(stage.join("brain")).unwrap();
    let new = stage.join("brain").join(brain::update::exe_name());
    fs::write(
        &new,
        "#!/bin/sh\necho \"brain 9.9.9 $*\" > \"$BRAIN_HOME/started\"\n",
    )
    .unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(current, stage.join("old")).unwrap();
    fs::rename(stage.join("brain"), current).unwrap();
    fs::remove_dir_all(stage).unwrap();
}

/// What the daemon says as it starts a release it did not install itself.
#[cfg(unix)]
const PUT_IN: &str = "another brain was installed; starting it";

/// Waits for the daemon `d` to install 9.9.9 from `releases` and become it, in the same process
/// and with the same arguments.
#[cfg(unix)]
pub(crate) fn assert_runs_9_9_9(h: &Home, d: Reaped, releases: &std::path::Path) {
    assert_becomes_9_9_9(h, d, releases, "installed brain 9.9.9; starting it");
}

/// Waits for the daemon `d` to become 9.9.9, `saying` so, in the same process and with the same
/// arguments.
#[cfg(unix)]
fn assert_becomes_9_9_9(h: &Home, mut d: Reaped, releases: &std::path::Path, saying: &str) {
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
    stderr_with(h, saying);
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

fn start_gate(h: &Home) -> PathBuf {
    h.home.path().join("start-gate")
}

/// Puts the home back as 0.14.1 left it and breaks a page of its `store.db`, which the upgrade
/// refuses. Gives the file and the bytes that mend it.
fn damaged_store(h: &Home) -> (PathBuf, Vec<u8>) {
    super::record::as_0_14_1(h);
    let store = stage_a::data(h).join(files::STORE);
    let whole = fs::read(&store).unwrap();
    let mut damaged = whole.clone();
    damaged[4096..8192].fill(0xab);
    fs::write(&store, damaged).unwrap();
    (store, whole)
}

/// Makes every start of an upgraded home fail with its record still there to read: an earlier
/// release wrote in the folder again, and a file is where the upgrade keeps its copies.
fn blocked_fold(h: &Home) -> PathBuf {
    let data = stage_a::data(h);
    let _ = fs::remove_file(data.join(files::HOURS));
    stage_a::hours(&data.join(files::HOURS));
    let archive = data.join(files::LEGACY_ARCHIVE);
    assert!(!archive.exists());
    fs::write(&archive, "").unwrap();
    archive
}

/// What the daemon says of a start that failed.
const NOT_STARTED: &str = "brain did not start, and tries again";

fn wait_not_started(d: &Daemon) {
    until(
        "the failed start",
        || d.stderr().contains(NOT_STARTED),
        || d.stderr(),
    );
}

fn said(h: &Home) -> String {
    fs::read_to_string(h.home.path().join("daemon.err")).unwrap()
}

/// Holds the daemon's next start at the gate, and lets the one held there go.
fn next_start(h: &Home) {
    let gate = start_gate(h);
    let waiting = gate.with_extension("waiting");
    // Only a start held before the gate is written is let go: one that comes to the gate after
    // renames it to `waiting`, which must stay.
    let held = waiting.exists();
    fs::write(&gate, "").unwrap();
    if held {
        fs::remove_file(&waiting).unwrap();
    }
    until(
        "the held start",
        || waiting.exists(),
        || fs::read_to_string(h.home.path().join("daemon.err")).unwrap_or_default(),
    );
}

/// Takes the writer's lock between two tries, and waits for the next to wait for it. What a test
/// changes before it lets go is changed between two tries.
fn hold_between_tries(h: &Home, d: &Daemon) -> Lock {
    let held = Lock::acquire(&stage_a::data(h).join(files::WRITER_LOCK)).unwrap();
    until(
        "the try that waits",
        || d.stderr().contains("waiting for another brain writer"),
        || d.stderr(),
    );
    held
}

/// Lets the start held at the gate go, with no other held.
fn let_start_go(h: &Home) {
    fs::remove_file(start_gate(h).with_extension("waiting")).unwrap();
}

#[test]
fn a_daemon_over_a_refused_folder_stays_up_and_starts_once_it_is_mended() {
    let h = Home::new();
    h.init();
    h.put("a.md", "the quince plan\n");
    h.run(&["index"]);
    let before = ids(&h);
    let (store, whole) = damaged_store(&h);
    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    // Each is one more try, so the daemon stayed up through the one before.
    next_start(&h);
    next_start(&h);
    assert!(
        d.stderr().contains("file-damaged in store.db"),
        "{}",
        d.stderr()
    );

    // Held, so no try reads the store while it is written.
    fs::write(store, whole).unwrap();
    let_start_go(&h);

    d.wait_for_passes(1);
    assert_eq!(ids(&h), before);
    assert_eq!(d.stderr().matches(NOT_STARTED).count(), 1, "{}", d.stderr());
}

/// The failed checks for a release that go with the tries change nothing either.
#[test]
fn a_refused_folder_is_byte_for_byte_the_same_after_every_try() {
    let (h, exe) = installed_home();
    h.put("a.md", "the quince plan\n");
    h.run(&["index"]);
    damaged_store(&h);
    let data = stage_a::data(&h);
    let notes = stage_a::held(h.vault.path());
    let logs = || {
        let names = fs::read_dir(&data).unwrap();
        let names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
        let mut logs: Vec<String> = names
            .filter(|n| n.ends_with("-wal") || n.ends_with("-shm") || n.ends_with("-journal"))
            .collect();
        logs.sort();
        logs
    };
    let before = (stage_a::held(&data), logs());
    let (_, hex) = releases(8);
    // No folder of releases is there, so nothing answers.
    let d = Reaped(
        updating(&h, &exe, &h.user.path().join("published"), &hex)
            .env("BRAIN_TEST_CHECK_RETRY_MS", "0")
            .spawn()
            .unwrap(),
    );

    for tries in 0..4 {
        // Held before its look, so the try before it is over.
        next_start(&h);
        let after = (stage_a::held(&data), logs());
        let names = |held: &[(PathBuf, Vec<u8>)]| -> Vec<PathBuf> {
            held.iter().map(|(path, _)| path.clone()).collect()
        };
        // What the daemon keeps of its own for status is no part of what the release left.
        let mut after = after;
        after
            .0
            .retain(|(path, _)| !path.ends_with(files::START_RETRY_WHY));
        assert_eq!(names(&after.0), names(&before.0), "after {tries} tries");
        assert!(after == before, "changed after {tries} tries");
    }

    drop(d);
    let err = said(&h);
    assert!(err.contains("file-damaged in store.db"), "{err}");
    assert!(err.matches("update failed").count() >= 3, "{err}");
    assert!(stage_a::held(h.vault.path()) == notes);
}

/// Between tries nobody holds the writer's lock, so `brain index` takes the start and says why it
/// fails, and the daemon keeps its own, by which `brain take-over` and a second daemon find it.
#[test]
fn a_daemon_whose_start_fails_lets_others_write_and_is_said_to_try_again() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let data = stage_a::data(&h);
    let mut d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "600000")]);
    wait_not_started(&d);

    let out = h.brain().arg("index").output().unwrap();
    let why = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success(), "{why}");
    // The reason the daemon gives too.
    let why = why.trim().trim_start_matches("brain: ");
    assert!(!why.is_empty() && d.stderr().contains(why), "{why}");
    assert!(Lock::is_held(&data.join(files::DAEMON_LOCK)));

    // With no record made yet, status still says the daemon is there, and tries again.
    let (setup, hours, notes) = (
        "setup-unreadable-2026-11-29.json",
        "hours.db.unreadable-1",
        "brain.db.unreadable-1",
    );
    for name in [setup, hours, notes] {
        fs::write(data.join(name), "{set aside").unwrap();
    }
    let status = h.run(&["status"]);
    assert!(status.contains("daemon: not started yet"), "{status}");
    assert!(status.contains("Why: "), "{status}");
    assert!(status.contains("file-damaged in store.db"), "{status}");
    assert!(!status.contains("brain start"), "{status}");
    for name in [setup, hours, notes] {
        assert!(status.contains(name), "{status}");
    }
    let status = h.json(&["status", "--json"]);
    assert_eq!(status["daemon"], false, "{status}");
    assert_eq!(status["daemon_retrying"], true, "{status}");
    let cause = status["daemon_why"].as_str().unwrap();
    assert!(cause.contains("file-damaged in store.db"), "{status}");
    assert_eq!(status["setup_unreadable"], json!([setup]), "{status}");
    assert_eq!(status["hours_unreadable"], json!([hours]), "{status}");
    assert_eq!(status["store_unreadable"], json!([notes]), "{status}");

    // Another command that holds the writer's lock between tries does not make it one that serves.
    let writer = Lock::acquire(&data.join(files::WRITER_LOCK)).unwrap();
    assert_retrying(&h);
    drop(writer);

    let second = Daemon::start(&h);
    until(
        "the wait line",
        || second.stderr().contains("waiting for another brain writer"),
        || second.stderr(),
    );
    // Nobody holds the writer's lock, so it waits for the first daemon's, and has its turn after it.
    assert!(!Lock::is_held(&data.join(files::WRITER_LOCK)));
    assert!(
        !second.stderr().contains(NOT_STARTED),
        "{}",
        second.stderr()
    );
    assert!(d.child.try_wait().unwrap().is_none(), "{}", d.stderr());
    drop(d);
    wait_not_started(&second);
}

/// A command with no record to read says what status does of a daemon whose start fails, between
/// its tries and during one: not to start it, and not that it is at work.
#[test]
fn a_command_says_the_daemon_has_not_started_between_tries_and_during_one() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let says = |args: &[&str], d: &Daemon| {
        let said = h.run(args);
        assert!(
            said.contains("daemon: not started yet; it tries again"),
            "{said}"
        );
        for other in [
            "brain start",
            "brain index",
            "in a moment",
            "keeps the index",
        ] {
            assert!(!said.contains(other), "{other}: {said}");
        }
        assert!(
            h.run(&["status"])
                .contains(said.trim_end().lines().last().unwrap())
        );
        assert!(d.stderr().contains(NOT_STARTED), "{}", d.stderr());
    };
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "600000")]);
    wait_not_started(&d);
    says(&["search", "x"], &d);
    drop(d);

    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    next_start(&h);
    says(&["search", "x"], &d);
    says(&["index"], &d);
    let (reply, _) = Mcp::start(&h).text("search_my_brain", json!({"query": "x"}));
    assert!(reply.contains("tries again by itself"), "{reply}");
}

/// Taking the writer's lock makes a file, which a full disk refuses: a failed try, not the end.
#[test]
fn a_daemon_that_cannot_take_the_writers_lock_between_tries_tries_again() {
    let h = Home::new();
    h.init();
    let (store, whole) = damaged_store(&h);
    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    // Held in a try, so the next is the one that finds no file can be made where a folder is.
    next_start(&h);
    let writer = stage_a::data(&h).join(files::WRITER_LOCK);
    fs::remove_file(&writer).unwrap();
    fs::create_dir(&writer).unwrap();
    let_start_go(&h);
    d.hears("the lock it could not take", |said| {
        said.contains("tries again: taking writer.lock")
    });
    assert_retrying(&h);

    fs::write(store, whole).unwrap();
    fs::remove_dir(&writer).unwrap();
    d.wait_for_passes(1);
}

/// The same at its first start.
#[test]
fn a_daemon_that_cannot_take_the_writers_lock_at_first_tries_again() {
    let h = Home::new();
    h.init();
    let writer = stage_a::data(&h).join(files::WRITER_LOCK);
    let _ = fs::remove_file(&writer);
    fs::create_dir(&writer).unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "100")]);
    d.hears("the lock it could not take", |said| {
        said.contains("tries again: taking writer.lock")
    });
    assert_retrying(&h);

    fs::remove_dir(&writer).unwrap();
    d.wait_for_passes(1);
}

/// Nothing runs until the notes folder is there, so a daemon that waits for one at its start does
/// not read as one that serves, whether or not it could take up the record.
#[test]
fn a_daemon_that_starts_while_its_folder_is_away_is_said_not_to_have_started() {
    for refused in [false, true] {
        let h = Home::new();
        h.init();
        if refused {
            damaged_store(&h);
        }
        fs::remove_dir_all(h.vault.path()).unwrap();
        let d = Daemon::start(&h);
        until(
            "the wait for the folder",
            || d.stderr().contains("no vault at"),
            || d.stderr(),
        );
        assert_eq!(
            d.stderr().contains("file-damaged in store.db"),
            refused,
            "{}",
            d.stderr()
        );
        assert_retrying(&h);
        let mut status = h.command();
        let out = status
            .current_dir(h.home.path())
            .args(["status", "--json"])
            .output()
            .unwrap();
        let status: Value = serde_json::from_slice(&out.stdout).unwrap();
        let why = status["daemon_why"].as_str().unwrap();
        assert!(why.contains("is not there"), "{why}");
        assert_eq!(why.contains("file-damaged in store.db"), refused, "{why}");
    }
}

/// With no config there is no start to make: a daemon that waits for setup is not one that fails.
#[test]
fn a_daemon_whose_config_goes_after_a_failed_start_waits_for_setup() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_GATE", gate.to_str().unwrap())]);
    until("the held start", || waiting.exists(), || d.stderr());
    fs::remove_dir_all(h.vault.path()).unwrap();
    fs::remove_file(h.home.path().join("config/config.toml")).unwrap();
    let_start_go(&h);

    until(
        "the wait for setup",
        || d.stderr().contains("waiting for setup"),
        || d.stderr(),
    );
    let held = |name| Lock::is_held(&stage_a::data(&h).join(name));
    assert!(held(files::DAEMON_LOCK), "{}", d.stderr());
    assert!(!held(files::START_RETRY_LOCK), "{}", d.stderr());
}

/// A daemon over a folder the upgrade refuses, its record still there to read, once its first start
/// has failed. It tries no other while a test runs.
pub(crate) fn between_tries(h: &Home) -> Daemon {
    blocked_fold(h);
    let d = Daemon::start_with(h, &[("BRAIN_TEST_START_RETRY_MS", "600000")]);
    wait_not_started(&d);
    d
}

/// Asserts that status says a daemon is there and has not started.
fn assert_retrying(h: &Home) {
    // Not run in the notes folder, which may be away.
    let status = |args: &[&str]| {
        let mut status = h.command();
        let out = status.current_dir(h.home.path()).args(args).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let said = status(&["status"]);
    assert!(said.contains("daemon: not started yet"), "{said}");
    let said: Value = serde_json::from_str(&status(&["status", "--json"])).unwrap();
    assert_eq!(said["daemon"], false, "{said}");
    assert_eq!(said["daemon_retrying"], true, "{said}");
}

/// A try holds the writer's lock, as a daemon that serves does, and is still one of a failed start.
/// Once one goes through the daemon is said to run.
#[test]
fn a_daemon_is_said_to_try_again_during_a_try_and_not_once_it_has_started() {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    let obstacle = blocked_fold(&h);
    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    until("the held try", || waiting.exists(), || d.stderr());
    let writer = stage_a::data(&h).join(files::WRITER_LOCK);
    assert!(Lock::is_held(&writer));
    assert_retrying(&h);

    fs::remove_file(obstacle).unwrap();
    let_start_go(&h);
    d.wait_for_passes(1);

    let status = h.json(&["status", "--json"]);
    assert_eq!(status["daemon"], true, "{status}");
    assert_eq!(status["daemon_retrying"], false, "{status}");
    assert_eq!(status["daemon_why"], Value::Null, "{status}");
    assert!(!stage_a::data(&h).join(files::START_RETRY_WHY).exists());
}

/// Where the file that says a start fails cannot be made, as on a full disk, the daemon goes on,
/// says so once, and reads as running: the one thing it cannot tell others.
#[test]
fn a_daemon_that_cannot_hold_its_retry_lock_goes_on_and_says_so_once() {
    let h = Home::new();
    h.init();
    let (store, whole) = damaged_store(&h);
    // No file can be made where a folder is.
    fs::create_dir(stage_a::data(&h).join(files::START_RETRY_LOCK)).unwrap();
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    until("the held start", || waiting.exists(), || d.stderr());
    for _ in 0..3 {
        next_start(&h);
    }

    let err = d.stderr();
    assert_eq!(err.matches("could not be held").count(), 1, "{err}");
    assert_eq!(err.matches(NOT_STARTED).count(), 1, "{err}");
    fs::write(store, whole).unwrap();
    let_start_go(&h);
    d.wait_for_passes(1);
}

/// A yes to a daemon between tries starts nothing, and is not told that it runs.
#[test]
fn turning_on_a_daemon_between_tries_says_it_has_not_started() {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    let _d = between_tries(&h);

    let (reply, err) = Mcp::start(&h).text("turn_updating_on", json!({"agreed": true}));

    assert!(!err, "{reply}");
    assert!(reply.contains("tries again by itself"), "{reply}");
    assert!(!reply.contains("already running"), "{reply}");
}

/// A daemon that holds its own lock alone is no failed start: one that has yet to take the
/// writer's, and one of a release that knows nothing of `start-retry.lock`.
#[test]
fn a_daemon_with_its_own_lock_alone_is_not_said_to_try_again() {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    let lock = stage_a::data(&h).join(files::DAEMON_LOCK);
    let _daemon = Lock::acquire(&lock).unwrap();

    let status = h.json(&["status", "--json"]);

    assert_eq!(status["daemon"], true, "{status}");
    assert_eq!(status["daemon_retrying"], false, "{status}");
}

/// An upgraded folder's record is read while the daemon's start fails: what is read of it says the
/// daemon has not started, and no reply offers to turn it on.
#[test]
fn a_daemon_between_tries_is_said_over_a_record_there_to_read() {
    let h = Home::new();
    h.init();
    h.put("a.md", &note_with_id(1, "mailbox"));
    h.run(&["index"]);
    blocked_fold(&h);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "600000")]);
    wait_not_started(&d);

    let status = h.json(&["status", "--json"]);
    assert_eq!(status["notes"], 1, "{status}");
    assert_eq!(status["daemon"], false, "{status}");
    assert_eq!(status["daemon_retrying"], true, "{status}");
    let why = status["daemon_why"].as_str().unwrap();
    assert!(!why.is_empty() && d.stderr().contains(why), "{why}");
    let line = format!("daemon: not started yet; it tries again by itself. Why: {why}");
    let status = h.run(&["status"]);
    assert!(status.lines().any(|l| l == line), "{status}");

    let mut m = Mcp::start(&h);
    let (reply, _) = m.text("search_my_brain", json!({"query": "mailbox"}));
    assert!(reply.contains("tries again by itself"), "{reply}");
    assert!(!reply.contains("turn_updating_on"), "{reply}");
    assert!(!reply.contains("in a terminal"), "{reply}");
    // The person may have to act, and the AI is given no path of theirs.
    assert!(
        reply.contains("may need the person to put something right"),
        "{reply}"
    );
    assert!(!reply.contains(h.home.path().to_str().unwrap()), "{reply}");
    drop(m);

    // The shape status takes over another vault's index says it too.
    let other = tempfile::tempdir().unwrap();
    name_vault(&h, other.path());
    let status = h.run(&["status"]);
    assert!(status.contains("daemon: not started yet"), "{status}");
    let status = h.json(&["status", "--json"]);
    assert!(status["index"].is_string(), "{status}");
    assert_eq!(status["daemon_retrying"], true, "{status}");
    assert_eq!(status["daemon_why"], why, "{status}");
}

/// Where the cause cannot be kept, as on a full disk, status names the command that gives it.
#[test]
fn a_cause_that_cannot_be_kept_is_given_by_the_command_status_names() {
    let h = Home::new();
    h.init();
    h.run(&["index"]);
    // No file is put over a folder.
    fs::create_dir(stage_a::data(&h).join(files::START_RETRY_WHY)).unwrap();
    let d = between_tries(&h);

    let status = h.run(&["status"]);
    assert!(status.contains("and `brain index` says why"), "{status}");
    let out = h.brain().arg("index").output().unwrap();
    let why = String::from_utf8(out.stderr).unwrap();
    let why = why.trim().trim_start_matches("brain: ");
    assert!(!why.is_empty() && d.stderr().contains(why), "{why}");
}

/// The file that says a start fails is there from the start, as a full disk could not take it
/// later, and is held by nobody until one does.
#[test]
fn the_daemon_makes_its_retry_lock_before_any_start_and_does_not_hold_it() {
    let h = Home::new();
    let d = Daemon::start(&h);
    d.hears("the wait for setup", |said| {
        said.contains("waiting for setup")
    });
    let lock = stage_a::data(&h).join(files::START_RETRY_LOCK);
    assert!(lock.is_file());
    assert!(!Lock::is_held(&lock));
}

/// A daemon waiting for setup makes no record, so nothing is promised of one.
#[test]
fn hours_beside_a_daemon_waiting_for_setup_asks_for_setup() {
    let h = Home::new();
    let d = Daemon::start(&h);
    d.hears("the wait for setup", |said| {
        said.contains("waiting for setup")
    });
    let said = h.run(&["hours"]);
    assert!(said.contains("run `brain setup`"), "{said}");
    assert!(!said.contains("in a moment"), "{said}");
}

/// Has the config name the notes folder `vault`, as a hand edit does.
fn name_vault(h: &Home, vault: &std::path::Path) {
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let changed: String = config
        .lines()
        .map(|l| match l.starts_with("vault = ") {
            true => format!("vault = {:?}\n", vault.to_str().unwrap()),
            false => format!("{l}\n"),
        })
        .collect();
    assert_ne!(changed, config, "{config}");
    fs::write(&path, changed).unwrap();
}

/// A daemon making its first record is at work: no reader takes it for one that failed.
#[test]
fn a_daemon_making_its_record_reads_as_running() {
    let h = Home::new();
    h.init();
    super::record::as_0_14_1(&h);
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_GATE", gate.to_str().unwrap())]);
    until("the held start", || waiting.exists(), || d.stderr());

    let status = h.json(&["status", "--json"]);

    assert_eq!(status["daemon"], true, "{status}");
    assert_eq!(status["daemon_retrying"], false, "{status}");
    // `index` is an index brain cannot use, as of another notes folder.
    assert!(status["record"].is_string(), "{status}");
    assert!(status.get("index").is_none(), "{status}");
    fs::remove_file(&waiting).unwrap();
}

/// The chat reader starts before the vault does, needs no record of the notes, and is one process:
/// it is started once and reads on through the tries and the start that goes through.
#[cfg(unix)]
#[test]
fn one_chat_reader_runs_through_every_try_of_a_start() {
    use std::os::unix::fs::PermissionsExt;
    let (h, exe) = installed_home();
    let (store, whole) = damaged_store(&h);
    let runs = h.user.path().join("reader-runs");
    let reader = exe.with_file_name("brain-whatsapp");
    fs::write(
        &reader,
        format!(
            "#!/bin/sh\necho up >>'{0}'\nwhile read line; do :; done\necho gone >>'{0}'\n",
            runs.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&reader, fs::Permissions::from_mode(0o755)).unwrap();
    brain_chats::Store::open(&stage_a::data(&h))
        .unwrap()
        .ask(Some(brain_chats::Request::Pair))
        .unwrap();
    let (dir, hex) = releases(8);
    let _d = updating_daemon(&h, &exe, dir.path(), &hex);
    let ran = || fs::read_to_string(&runs).unwrap_or_default();
    until("the reader", || !ran().is_empty(), || said(&h));

    for _ in 0..4 {
        next_start(&h);
    }
    fs::write(store, whole).unwrap();
    let_start_go(&h);
    stderr_with(&h, "pass 1:");

    assert!(said(&h).contains(NOT_STARTED), "{}", said(&h));
    assert_eq!(ran(), "up\n", "{}", said(&h));
}

#[cfg(unix)]
#[test]
fn a_daemon_whose_start_fails_still_updates() {
    let (h, exe) = installed_home();
    damaged_store(&h);
    let (dir, hex) = releases(7);
    let d = updating_daemon(&h, &exe, dir.path(), &hex);
    assert_runs_9_9_9(&h, d, dir.path());
    // It updated from the failed start, before any pass ran.
    let err = said(&h);
    assert!(err.contains(NOT_STARTED), "{err}");
    assert!(!err.contains("pass 1:"), "{err}");
}

#[test]
fn a_failing_start_is_said_once_for_each_cause_and_a_failed_check_uses_up_no_day() {
    let (h, exe) = installed_home();
    let (store, whole) = damaged_store(&h);
    let (_, hex) = releases(8);
    // No folder of releases is there, so nothing answers.
    let d = updating_daemon(&h, &exe, &h.user.path().join("published"), &hex);
    stderr_with(&h, "update failed");
    // Each hold is one more start, so by the fourth three have failed since the check.
    for _ in 0..4 {
        next_start(&h);
    }
    let err = said(&h);
    assert_eq!(err.matches(NOT_STARTED).count(), 1, "{err}");
    assert_eq!(err.matches("update failed").count(), 1, "{err}");

    // Another cause is said, and the first is not said again once it is back.
    let damaged = fs::read(&store).unwrap();
    fs::write(&store, "not a database ".repeat(400)).unwrap();
    next_start(&h);
    fs::write(&store, damaged).unwrap();
    next_start(&h);
    next_start(&h);
    let err = said(&h);
    assert_eq!(
        err.matches("not-a-database in store.db").count(),
        1,
        "{err}"
    );
    assert_eq!(err.matches(NOT_STARTED).count(), 2, "{err}");

    // The check that failed used up no day, and the one made after this start does.
    fs::write(store, whole).unwrap();
    let_start_go(&h);
    until(
        "the check after the start",
        || said(&h).matches("update failed").count() == 2,
        || said(&h),
    );
    wake_pass(&h, 2);
    let err = said(&h);
    drop(d);
    assert_eq!(err.matches("update failed").count(), 2, "{err}");
}

/// A daemon started at login before the network is up has nothing else to do but ask again.
#[cfg(unix)]
#[test]
fn a_check_that_failed_is_made_again_while_the_start_fails() {
    let (h, exe) = installed_home();
    damaged_store(&h);
    let (dir, hex) = releases(7);
    let published = h.user.path().join("published");
    let d = Reaped(
        updating(&h, &exe, &published, &hex)
            .env("BRAIN_TEST_CHECK_RETRY_MS", "200")
            .spawn()
            .unwrap(),
    );
    stderr_with(&h, "update failed");
    fs::rename(dir.path(), &published).unwrap();
    assert_runs_9_9_9(&h, d, &published);
}

/// A release that cannot be installed would be downloaded to fail again, so it waits the day.
#[test]
fn a_release_that_could_not_be_installed_waits_the_day_while_the_start_fails() {
    let (h, exe) = installed_home();
    let (store, whole) = damaged_store(&h);
    let (dir, hex) = releases(8);
    let d = Reaped(
        updating(&h, &exe, dir.path(), &hex)
            // A check nothing answered would be made again at every try.
            .env("BRAIN_TEST_CHECK_RETRY_MS", "0")
            .spawn()
            .unwrap(),
    );
    stderr_with(&h, "update failed");
    for _ in 0..4 {
        next_start(&h);
    }
    // Nor does the start that goes through fetch it again the same day.
    fs::write(store, whole).unwrap();
    let_start_go(&h);
    stderr_with(&h, "pass 1:");
    wake_pass(&h, 2);
    drop(d);
    let err = said(&h);
    assert_eq!(err.matches("update failed").count(), 1, "{err}");
    assert_eq!(err.matches("Downloading").count(), 1, "{err}");
}

/// Off macOS nothing restarts the daemon for a release installed by hand, and the one it runs may
/// be the one that cannot start.
#[cfg(unix)]
#[test]
fn a_release_installed_by_hand_between_two_tries_is_run() {
    let (h, exe) = installed_home();
    damaged_store(&h);
    let (_, hex) = releases(7);
    // No folder of releases is there, so the daemon installs none itself.
    let none = h.user.path().join("published");
    let d = updating_daemon(&h, &exe, &none, &hex);
    stderr_with(&h, NOT_STARTED);
    next_start(&h);
    install_by_hand(&exe);
    let_start_go(&h);
    assert_becomes_9_9_9(&h, d, &none, PUT_IN);
}

#[cfg(unix)]
#[test]
fn a_release_installed_by_hand_while_the_folder_is_away_is_run() {
    let (h, exe) = installed_home();
    fs::remove_dir_all(h.vault.path()).unwrap();
    let (_, hex) = releases(7);
    let none = h.user.path().join("published");
    let d = updating_daemon(&h, &exe, &none, &hex);
    stderr_with(&h, "update failed");
    install_by_hand(&exe);
    assert_becomes_9_9_9(&h, d, &none, PUT_IN);
}

/// Linux names the binary of a replaced install as deleted, so a daemon that looked for itself in
/// the install at each check would never update again.
#[cfg(unix)]
#[test]
fn a_daemon_whose_install_was_replaced_still_updates() {
    let (h, exe) = installed_home();
    let (_, hex) = releases(7);
    let none = h.user.path().join("published");
    fs::write(start_gate(&h), "").unwrap();
    let d = updating_daemon(&h, &exe, &none, &hex);
    let waiting = start_gate(&h).with_extension("waiting");
    until("the held start", || waiting.exists(), || said(&h));
    install_by_hand(&exe);
    let_start_go(&h);
    // This start goes through, and the check after its first pass finds the release.
    assert_becomes_9_9_9(&h, d, &none, PUT_IN);
    let err = said(&h);
    assert!(err.contains("pass 1:"), "{err}");
    assert!(!err.contains("never updates itself"), "{err}");
}

#[test]
fn a_check_that_answered_waits_the_day_while_the_start_fails() {
    let (h, exe) = installed_home();
    let (store, whole) = damaged_store(&h);
    let published = tempfile::tempdir().unwrap();
    let publish = |version| {
        super::update::archive(published.path(), version, &[super::update::key(7)]);
    };
    publish(env!("CARGO_PKG_VERSION"));
    let (_, hex) = releases(7);
    let mut d = Reaped(
        updating(&h, &exe, published.path(), &hex)
            // A check that failed would be made again at every try.
            .env("BRAIN_TEST_CHECK_RETRY_MS", "0")
            .spawn()
            .unwrap(),
    );
    next_start(&h);
    next_start(&h);
    publish("9.9.9");
    next_start(&h);
    next_start(&h);
    fs::write(store, whole).unwrap();
    let_start_go(&h);
    stderr_with(&h, "pass 1:");
    wake_pass(&h, 2);
    let alive = d.try_wait().unwrap().is_none();
    let err = said(&h);
    assert!(alive, "{err}");
    assert!(!err.contains("Downloading"), "{err}");
    // The check answered, and was a check of the install: none failed, and none was skipped.
    assert!(err.contains(NOT_STARTED), "{err}");
    assert!(!err.contains("update failed"), "{err}");
    assert!(!err.contains("never updates itself"), "{err}");
}

/// A start may copy every record file, so one that fails is not tried again at once.
#[test]
fn a_failed_start_waits_before_it_is_tried_again() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "1000"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    next_start(&h);

    // From before the held start fails until after the next has come.
    let held = Instant::now();
    next_start(&h);

    let waited = held.elapsed();
    assert!(waited >= Duration::from_secs(1), "{waited:?}");
}

/// A vault named while a failed start waits is looked for before the old one is started again.
#[test]
fn a_daemon_waiting_to_start_again_starts_over_on_a_vault_named_meanwhile() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let gate = start_gate(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "100"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    wait_not_started(&d);
    let held = hold_between_tries(&h, &d);
    let other = tempfile::tempdir().unwrap();
    name_vault(&h, other.path());
    fs::write(&gate, "").unwrap();
    drop(held);

    until(
        "the next start",
        || gate.with_extension("waiting").exists(),
        || d.stderr(),
    );
    d.hears("the other vault", |said| {
        said.contains("the vault has changed")
    });
}

#[test]
fn a_daemon_retrying_a_failed_start_waits_for_a_folder_that_goes_away() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let mut d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "100")]);
    wait_not_started(&d);
    let held = hold_between_tries(&h, &d);
    fs::remove_dir_all(h.vault.path()).unwrap();
    drop(held);

    until(
        "the wait for the folder",
        || d.stderr().contains("no vault at"),
        || d.stderr(),
    );
    assert!(d.child.try_wait().unwrap().is_none(), "{}", d.stderr());
    assert_retrying(&h);
}

/// A folder that went while the start ran is waited for at once, not called a failed start.
#[test]
fn a_start_that_fails_over_a_folder_that_has_gone_waits_for_it() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "600000"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    until("the held start", || waiting.exists(), || d.stderr());
    fs::remove_dir_all(h.vault.path()).unwrap();
    fs::remove_file(&waiting).unwrap();

    until(
        "the wait for the folder",
        || d.stderr().contains("no vault at"),
        || d.stderr(),
    );
    assert!(!d.stderr().contains(NOT_STARTED), "{}", d.stderr());
    assert_retrying(&h);
}

/// The wait for a folder that is away looks for a release too, and again where a check failed.
#[cfg(unix)]
#[test]
fn a_daemon_waiting_for_its_folder_still_updates() {
    let (h, exe) = installed_home();
    fs::remove_dir_all(h.vault.path()).unwrap();
    let (dir, hex) = releases(7);
    let published = h.user.path().join("published");
    let d = Reaped(
        updating(&h, &exe, &published, &hex)
            .env("BRAIN_TEST_CHECK_RETRY_MS", "200")
            .spawn()
            .unwrap(),
    );
    stderr_with(&h, "update failed");
    fs::rename(dir.path(), &published).unwrap();
    assert_runs_9_9_9(&h, d, &published);
    let err = said(&h);
    assert!(err.contains("no vault at"), "{err}");
    assert!(!err.contains(NOT_STARTED), "{err}");
}

/// A vault named while a start runs that then fails is turned to at once.
#[test]
fn a_vault_named_during_a_start_that_fails_is_started_over_on() {
    let h = Home::new();
    h.init();
    damaged_store(&h);
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_START_RETRY_MS", "600000"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    let waiting = gate.with_extension("waiting");
    until("the held start", || waiting.exists(), || d.stderr());
    let other = tempfile::tempdir().unwrap();
    name_vault(&h, other.path());

    next_start(&h);

    d.hears("the other vault", |said| {
        said.contains("the vault has changed")
    });
    let err = d.stderr();
    assert!(!err.contains(NOT_STARTED), "{err}");
}

/// Whether anything answers at the model host's socket in the home's data folder.
#[cfg(unix)]
fn dial(h: &Home) -> Result<ipc::Stream, ConnectError> {
    let wait = Duration::from_secs(1);
    ipc::connect(&stage_a::data(h), ipc::INFER, wait, wait)
}

/// A daemon killed leaves its socket behind, and one refusing beside a held lock reads as a daemon
/// too busy to answer. It goes once the daemon has its own lock, not once it has started.
#[cfg(unix)]
#[test]
fn a_daemon_that_cannot_start_takes_away_a_dead_daemons_socket() {
    let h = Home::new();
    h.init();
    let first = Daemon::start(&h);
    until("a served socket", || dial(&h).is_ok(), || first.stderr());
    drop(first);
    let left = dial(&h);
    assert!(matches!(left, Err(ConnectError::Refused)), "no socket left");
    damaged_store(&h);

    let d = Daemon::start(&h);
    wait_not_started(&d);

    assert!(matches!(dial(&h), Err(ConnectError::NotFound)));
}

/// The socket of a daemon that runs is its own: one started beside it leaves it.
#[cfg(unix)]
#[test]
fn a_second_daemon_leaves_the_firsts_model_socket() {
    let h = Home::new();
    h.init();
    let first = Daemon::start(&h);
    until("a served socket", || dial(&h).is_ok(), || first.stderr());

    let second = Daemon::start(&h);
    until(
        "the wait line",
        || second.stderr().contains("waiting for another brain writer"),
        || second.stderr(),
    );

    assert!(dial(&h).is_ok(), "{}", second.stderr());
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
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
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
    let activity = rusqlite::Connection::open(h.home.path().join("data/brain.db")).unwrap();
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
    Activity::open(&h.home.path().join("data"))
        .unwrap()
        .log_gap(SystemClock.now(), Door::Cli, "zeppelin hangar", None)
        .unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    until_stalled(
        Duration::from_millis(100),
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
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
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
    let verdicts = data.join(brain_index::files::CACHE);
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
        "INSERT INTO reflex_verdicts(reflex, version, backend, point, at, input_text, fired, confidence, reason, acted, latency_ms)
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
                && count(&verdicts, "SELECT count(*) FROM reflex_verdicts") == 0
        },
        || d.stderr(),
    );
}

#[test]
fn daemon_sweeps_stale_antigravity_push_files_on_startup() {
    let h = Home::new();
    h.init();
    let push = h.home.path().join("data/push");
    fs::create_dir_all(&push).unwrap();
    let file = |name: &str, days: u64| {
        let path = push.join(name);
        fs::write(&path, "").unwrap();
        let at =
            std::time::SystemTime::from(SystemClock.now()) - Duration::from_secs(days * 86_400);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    };
    let staged = "stale-conv.post-write.0123456789abcdef0123456789abcdef";
    file("stale-conv.live", 8);
    file(staged, 8);
    file("fresh-conv.live", 0);
    let d = Daemon::start(&h);
    until(
        "swept the stale conversation",
        || !push.join("stale-conv.live").exists() && !push.join(staged).exists(),
        || d.stderr(),
    );
    assert!(push.join("fresh-conv.live").exists());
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
        "---\nid: 0195f2e0-0000-7000-8000-000000000001\nowner: riley\nreview: 2020-01-01\n---\nbody\n",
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
            "---\nid: 0195f2e0-0000-7000-8000-000000000001\nowner: riley\nreview: 2020-01-01\n";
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
        "riley",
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

/// The line setup and init say of a running brain: what an install starts or restarts, else
/// one run by hand, else how to run one. Exactly one, from one place.
const RUNNING: &str = "A brain is already running";
const RUN_ONE: &str = "run `brain daemon`";

/// A daemon run by hand that setup or init cannot restart goes on running the code it started
/// with, and is said to run once.
#[test]
fn setup_again_beside_a_daemon_run_by_hand_says_it_runs_once() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    for init in [false, true] {
        let said = set_up_by_hand(&h, init);
        assert_eq!(said.matches(RUNNING).count(), 1, "{said}");
        assert!(!said.contains(RUN_ONE), "{said}");
        assert!(!said.contains("restart"), "{said}");
    }
}

/// A daemon whose start fails is there and is not said to run.
#[test]
fn setup_again_beside_a_daemon_that_has_not_started_says_so_once() {
    let h = Home::new();
    h.init();
    let _daemon = [files::DAEMON_LOCK, files::START_RETRY_LOCK]
        .map(|name| Lock::acquire(&stage_a::data(&h).join(name)).unwrap());
    for init in [false, true] {
        let said = set_up_by_hand(&h, init);
        assert_eq!(said.matches("has not started yet").count(), 1, "{said}");
        assert!(!said.contains(RUNNING), "{said}");
        assert!(!said.contains(RUN_ONE), "{said}");
    }
}

/// With none running, setup again says once how to run one, and nothing of a running brain.
#[test]
fn setup_again_with_no_daemon_says_how_to_run_one() {
    let h = Home::new();
    h.init();
    for init in [false, true] {
        let said = set_up_by_hand(&h, init);
        assert_eq!(said.matches(RUN_ONE).count(), 1, "{said}");
        assert!(!said.contains(RUNNING), "{said}");
        assert!(!said.contains("restart"), "{said}");
    }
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
pub(crate) fn trash(h: &Home) -> PathBuf {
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

fn rows(h: &Home, sql: &str) -> Vec<String> {
    let store = rusqlite::Connection::open(h.store_db()).unwrap();
    let mut st = store.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn ids(h: &Home) -> Vec<String> {
    rows(h, "SELECT id || ' ' || path FROM notes ORDER BY path")
}

#[cfg(unix)]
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

/// Waits for the daemon to follow its folder to `to` and pass over it there.
#[cfg(unix)]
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
    // Once the daemon holds the models a search is judged by them, and a judged search keeps its
    // best thirty.
    let hits = found(&h, "pelican");
    assert!(hits.len() >= 30, "{hits:?}");
    assert!(hits.iter().all(|p| p.starts_with("note")), "{hits:?}");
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
    assert!(!d.stderr().contains("unread asks failed"), "{}", d.stderr());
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
    d.hears("the other vault", |said| {
        said.contains("the vault has changed")
    });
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

/// Moves the notes folder to another and leaves a link where it was, as a cloud client does.
#[cfg(unix)]
fn move_behind_a_link(root: &std::path::Path) -> PathBuf {
    let to = root.join("cloud/notes");
    fs::create_dir(root.join("cloud")).unwrap();
    fs::rename(root.join("old"), &to).unwrap();
    std::os::unix::fs::symlink(&to, root.join("old")).unwrap();
    to
}

/// Waits for the daemon to look for its moved folder, which the wait for one that is away does and
/// a start does not. It is followed on macOS alone; elsewhere the link left is then refused.
#[cfg(unix)]
fn wait_looked_for(d: &Daemon) {
    let looked = if cfg!(target_os = "macos") {
        "brain followed it"
    } else {
        "no vault at"
    };
    until(
        "the look for the folder, or the daemon gone",
        || d.stderr().contains(looked) || d.stderr().contains("is a link"),
        || d.stderr(),
    );
    assert!(d.stderr().contains(looked), "{}", d.stderr());
}

/// A folder moved while a start fails, a link left where it was, is looked for as one moved before
/// the daemon started is, at once: it is not called a failed start and left to the next try.
#[cfg(unix)]
#[test]
fn a_folder_moved_while_a_start_fails_is_followed() {
    let (h, root) = movable();
    h.run(&["index"]);
    let obstacle = blocked_fold(&h);
    let gate = start_gate(&h);
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(
        &h,
        &[
            // A failed start left to the next try outlasts the test.
            ("BRAIN_TEST_START_RETRY_MS", "600000"),
            ("BRAIN_TEST_START_GATE", gate.to_str().unwrap()),
        ],
    );
    until("the held start", || waiting.exists(), || d.stderr());
    let to = move_behind_a_link(&root);
    // The start in the new place is held until nothing fails it.
    fs::write(&gate, "").unwrap();
    fs::remove_file(&waiting).unwrap();

    wait_looked_for(&d);
    if cfg!(target_os = "macos") {
        until("the start there", || waiting.exists(), || d.stderr());
        fs::remove_file(obstacle).unwrap();
        fs::remove_file(&waiting).unwrap();
        wait_followed(&h, &d, &to);
    }
    assert!(!d.stderr().contains(NOT_STARTED), "{}", d.stderr());
}

/// The same as the first start opens the folder: the link is looked behind once, and where brain
/// cannot follow it the daemon still ends with the reason.
#[cfg(unix)]
#[test]
fn a_folder_moved_as_the_daemon_opens_it_is_followed() {
    let (h, root) = movable();
    h.run(&["index"]);
    let gate = h.home.path().join("open-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_OPEN_GATE", gate.to_str().unwrap())]);
    until("the held open", || waiting.exists(), || d.stderr());
    let to = move_behind_a_link(&root);
    fs::remove_file(&waiting).unwrap();

    wait_looked_for(&d);
    if cfg!(target_os = "macos") {
        wait_followed(&h, &d, &to);
    } else {
        let ended = || d.ended.load(std::sync::atomic::Ordering::SeqCst);
        until("the daemon's end", ended, || d.stderr());
        assert!(d.stderr().contains("is a link"), "{}", d.stderr());
    }
}

/// The same between two tries: the folder is looked for before the start is tried again.
#[cfg(unix)]
#[test]
fn a_folder_moved_between_tries_is_followed() {
    let (h, root) = movable();
    h.run(&["index"]);
    let obstacle = blocked_fold(&h);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_START_RETRY_MS", "100")]);
    wait_not_started(&d);
    let held = hold_between_tries(&h, &d);
    let to = move_behind_a_link(&root);
    drop(held);

    wait_looked_for(&d);
    if cfg!(target_os = "macos") {
        fs::remove_file(obstacle).unwrap();
        wait_followed(&h, &d, &to);
    }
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
    // What status says on stderr names a mark it could not write.
    let out = h.brain().arg("status").output().unwrap();
    let (said, told) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{told}");
    assert_eq!(
        said.matches("looks like your vault moved").count(),
        1,
        "{said}\n{told}"
    );
    // Two retries later, each failing the same way, it is not said again.
    std::thread::sleep(Duration::from_secs(14));
    let again = h.run(&["status"]);
    assert!(
        !again.contains("looks like your vault moved"),
        "{again}\nthe first status said on stderr: {told}"
    );
}

/// The daemon's first turn makes the day's copy of the store straight after the pass that failed,
/// holding the store's write throughout, and here it is held there while `status` marks the doubt
/// it printed. A session start made meanwhile gives up its own mark after its short wait. Status
/// waits, so the next one does not say the doubt again.
#[test]
fn a_doubt_status_marks_while_the_daemon_copies_the_store_is_not_said_again() {
    let (h, root) = movable();
    h.run(&["index"]);
    unmarked_copy_named_by_the_config(&h, &root);
    let copying = h.user.path().join("copy-gate");
    fs::write(&copying, "").unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_COPY_GATE", copying.to_str().unwrap())]);
    let copy_held = copying.with_extension("waiting");
    // The line is said before the copy, but a thread of the harness reads it off the pipe.
    until(
        "the copy after the failed pass",
        || copy_held.exists() && d.stderr().contains("looks like your vault moved"),
        || d.stderr(),
    );
    // The copy holds the store's write: another writer is refused at once.
    let other = rusqlite::Connection::open(h.store_db()).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    let refused = other
        .execute_batch("BEGIN IMMEDIATE")
        .expect_err("the daemon is held at the copy with no write held");
    assert_eq!(
        refused.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "{refused}"
    );
    drop(other);
    let (status, mark_held) = status_held_at_mark(&h, &[]);
    // A session start gives up its mark of the same notice once its short wait is over. It runs
    // before status marks, so however long it takes is not part of status's wait.
    let session = doubt_session_start(&h, &root);
    assert!(session.contains("looks like your vault moved"), "{session}");
    fs::remove_file(&mark_held).unwrap();
    // Status now marks while the copy still holds the store, for longer than a session start's
    // 100 ms and far less than status's own wait.
    let probe = rusqlite::Connection::open(h.store_db()).unwrap();
    probe.busy_timeout(Duration::from_millis(300)).unwrap();
    let still = probe
        .execute_batch("BEGIN IMMEDIATE")
        .expect_err("the copy let go of the store");
    assert_eq!(
        still.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "{still}"
    );
    drop(probe);
    fs::remove_file(&copy_held).unwrap();
    let (exit, said, told) = ended(status);
    assert!(exit.success(), "{told}");
    assert!(said.contains("looks like your vault moved"), "{said}");
    let again = h.run(&["status"]);
    assert!(
        !again.contains("looks like your vault moved"),
        "{again}\nthe first status said on stderr: {told}"
    );
    // The mark the session start gave up was not written, and status's is not the session's.
    let next = doubt_session_start(&h, &root);
    assert!(next.contains("looks like your vault moved"), "{next}");
}

/// A store another writer holds past the wait of the first mark leaves every notice status
/// printed to be said again, and status waits once, not once for each. Status's wait is cut to
/// 300 ms here, so the test does not sit out the five seconds it waits for real.
#[test]
fn status_gives_up_its_marks_at_the_first_one_the_store_refuses() {
    let (h, _) = movable();
    h.run(&["index"]);
    let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
    store
        .raise(brain_index::store::MOVED, "your vault moved to the copy")
        .unwrap();
    store
        .raise(
            brain_index::store::DOUBT,
            "the copy looks like your vault moved",
        )
        .unwrap();
    drop(store);
    let (status, mark_held) = status_held_at_mark(&h, &[("BRAIN_TEST_STATUS_WAIT_MS", "300")]);
    let held = rusqlite::Connection::open(h.store_db()).unwrap();
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let marking_from = Instant::now();
    fs::remove_file(&mark_held).unwrap();
    let (exit, said, told) = ended(status);
    let marked_in = marking_from.elapsed();
    held.execute_batch("COMMIT").unwrap();
    assert!(exit.success(), "{told}");
    // Well under the five seconds it waits for real, and one wait, not one for each notice.
    assert!(marked_in < Duration::from_secs(3), "{marked_in:?}");
    assert!(said.contains("your vault moved to the copy"), "{said}");
    assert!(said.contains("looks like your vault moved"), "{said}");
    let refused = told.lines().filter(|l| l.contains("database is locked"));
    assert_eq!(refused.count(), 1, "{told}");
    let again = h.run(&["status"]);
    assert!(again.contains("your vault moved to the copy"), "{again}");
    assert!(again.contains("looks like your vault moved"), "{again}");
}

/// A pass that fails the same way again is held while it reads the folder, and `status` is run
/// twice meanwhile: the first marks the notice said, so the second does not say it.
#[test]
fn a_doubt_said_by_status_while_a_pass_reads_the_folder_is_not_said_again() {
    let (h, root) = movable();
    h.run(&["index"]);
    unmarked_copy_named_by_the_config(&h, &root);
    let gate = h.user.path().join("overlap-gate");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_OVERLAP_GATE", gate.to_str().unwrap())]);
    until(
        "the failed pass",
        || d.stderr().contains("looks like your vault moved"),
        || d.stderr(),
    );
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    until(
        "the retry held reading the folder",
        || waiting.exists(),
        || d.stderr(),
    );
    let said = h.run(&["status"]);
    assert_eq!(
        said.matches("looks like your vault moved").count(),
        1,
        "{said}"
    );
    let again = h.run(&["status"]);
    fs::remove_file(&waiting).unwrap();
    assert!(!again.contains("looks like your vault moved"), "{again}");
}

/// `brain status`, held before it marks what it printed until the file returned is removed. It is
/// at that mark when this returns.
fn status_held_at_mark(h: &Home, env: &[(&str, &str)]) -> (Reaped, PathBuf) {
    let marking = h.user.path().join("mark-gate");
    fs::write(&marking, "").unwrap();
    let mut status = h
        .command()
        .arg("status")
        .env("BRAIN_TEST_STATUS_MARK_GATE", &marking)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map(Reaped)
        .unwrap();
    let waiting = marking.with_extension("waiting");
    let started = Instant::now();
    while !waiting.exists() {
        if status.try_wait().unwrap().is_some() {
            panic!("status ended before its mark: {:?}", ended(status));
        }
        if started.elapsed() >= LIMIT {
            let _ = status.kill();
            panic!("status never reached its mark: {:?}", ended(status));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    (status, waiting)
}

/// How `child` ended, with what it printed to stdout and to stderr.
fn ended(mut child: Reaped) -> (ExitStatus, String, String) {
    // Both pipes at once: a child that fills one while the other is read never ends.
    let stderr = child.stderr.take().unwrap();
    let told = std::thread::spawn(move || lossy(stderr));
    let said = lossy(child.stdout.take().unwrap());
    (child.wait().unwrap(), said, told.join().unwrap())
}

/// All of `pipe`, whatever bytes a path in it holds.
fn lossy(mut pipe: impl Read) -> String {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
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
    run(ago(4), &["unread-asks", "tick"]);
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
        d.stderr().matches("unread asks: 1 posted").count(),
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
    let _held = Lock::acquire(&data.join("slips.lock")).unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_SLIPS_EVERY_MS", "100")]);
    d.wait_for_passes(1);
    std::thread::sleep(Duration::from_secs(1));
    let before = cpu_seconds(d.child.id());
    std::thread::sleep(Duration::from_secs(3));
    let used = cpu_seconds(d.child.id()) - before;
    assert!(used < 1.0, "{used} CPU seconds in 3: {}", d.stderr());
}

// Views before setup: the host and the control endpoint start once, before the daemon's notes.

/// What the daemon's control endpoint says of its views, or nothing while it does not answer.
fn ask_views(h: &Home) -> Option<brain::web::Views> {
    use brain_platform::ipc;
    let wait = Duration::from_secs(5);
    let data = h.home.path().join("data");
    let mut stream = ipc::connect(&data, ipc::CONTROL, wait, wait).ok()?;
    ipc::write_frame(&mut stream, br#"{"views":null}"#).ok()?;
    brain::web::read_answer(&ipc::read_frame(&mut stream).ok()?)
}

/// Once they are started: a daemon says that it waits for setup, or its first pass, only after.
pub(crate) fn views_of(h: &Home, d: &Daemon) -> brain::web::Views {
    d.hears("a line after its views", |said| {
        said.lines()
            .any(|l| l.starts_with("waiting for setup") || l.starts_with("pass "))
    });
    ask_views(h).unwrap_or_else(|| panic!("no answer: {}", d.stderr()))
}

pub(crate) fn port_of(h: &Home, d: &Daemon) -> u16 {
    match views_of(h, d) {
        brain::web::Views::On(port) => port,
        off => panic!("{off:?}: {}", d.stderr()),
    }
}

/// The whole answer to a `GET` of `path`.
pub(crate) fn fetch(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

fn waits_for_setup(d: &Daemon) {
    until(
        "the wait line",
        || d.stderr().contains("waiting for setup"),
        || d.stderr(),
    );
}

#[test]
fn the_daemon_serves_views_before_setup() {
    let h = Home::new();
    let d = Daemon::start(&h);
    let page = fetch(port_of(&h, &d), "/status");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("brain is running on this computer"), "{page}");
    assert!(!h.home.path().join("config/config.toml").exists());
    waits_for_setup(&d);
}

#[test]
fn the_daemon_opens_the_notes_once_setup_writes_the_config() {
    let h = Home::new();
    let d = Daemon::start(&h);
    waits_for_setup(&d);
    let writer = h
        .home
        .path()
        .join("data")
        .join(brain_index::files::WRITER_LOCK);
    assert!(
        !Lock::is_held(&writer),
        "a waiting daemon holds the writer's lock"
    );
    h.put("a.md", &note_with_id(1, "indexed by init"));
    h.init();
    h.put("b.md", &note_with_id(2, "indexed by the daemon"));
    wait_for_notes(&h, &d, 2);
}

#[test]
fn the_host_outlives_a_change_of_notes_folder() {
    let h = Home::new();
    h.init();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    let port = port_of(&h, &d);
    let other = tempfile::tempdir().unwrap();
    h.init_at(other.path());
    until(
        "a pass after the start over",
        || {
            let said = d.stderr();
            let after = said.split_once("the vault has changed");
            after.is_some_and(|(_, after)| after.lines().any(|l| l.starts_with("pass ")))
        },
        || d.stderr(),
    );
    assert_eq!(port_of(&h, &d), port);
    assert!(fetch(port, "/status").starts_with("HTTP/1.1 200"));
}

/// Private before the daemon waits for `daemon.lock`, so before anything is written in it.
#[cfg(unix)]
#[test]
fn the_daemon_makes_the_data_folder_private_before_setup() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    let data = h.home.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o755)).unwrap();
    let held = Lock::acquire(&data.join(brain_index::files::DAEMON_LOCK)).unwrap();
    let d = Daemon::start(&h);
    until(
        "the wait line",
        || d.stderr().contains("waiting for another brain writer"),
        || d.stderr(),
    );
    let mode = fs::metadata(&data).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "{}", d.stderr());
    drop(held);
    views_of(&h, &d);
}

/// `brain setup` or `brain init` as a person runs it in a terminal, from this build.
fn set_up_by_hand(h: &Home, init: bool) -> String {
    let vault = h.vault.path().to_str().unwrap();
    let args: &[&str] = if init {
        &["init", "--me", "riley", "--vault", vault]
    } else {
        &[
            "setup", "--auto", "--usage", "off", "--me", "riley", "--vault", vault,
        ]
    };
    h.run(args)
}

/// Where setup cannot start the daemon, it says one runs, which goes on and takes the config.
#[test]
fn setup_beside_a_running_daemon_says_so() {
    for init in [false, true] {
        let h = Home::new();
        let mut d = Daemon::start(&h);
        waits_for_setup(&d);
        let said = set_up_by_hand(&h, init);
        assert_eq!(said.matches(RUNNING).count(), 1, "{said}");
        assert!(!said.contains(RUN_ONE), "{said}");
        assert!(!said.contains("restart"), "{said}");
        assert!(d.child.try_wait().unwrap().is_none(), "{}", d.stderr());
        d.wait_for_passes(1);
    }
}

/// From the install, setup starts the agent always: a daemon in a terminal leaves no login item.
#[cfg(target_os = "macos")]
#[test]
fn setup_beside_a_terminal_daemon_still_makes_the_login_item() {
    for init in [false, true] {
        let h = Home::new();
        let current = h.home.path().join("data/bin/brain-current");
        fs::create_dir_all(current.join("lib")).unwrap();
        let exe = current.join(brain::update::exe_name());
        fs::copy(crate::built(), &exe).unwrap();
        let d = Daemon::start(&h);
        waits_for_setup(&d);
        let vault = h.vault.path().to_str().unwrap();
        let args: &[&str] = if init {
            &["init", "--me", "riley", "--vault", vault]
        } else {
            &[
                "setup", "--auto", "--usage", "off", "--me", "riley", "--vault", vault,
            ]
        };
        let stub = super::service::Stub::new();
        let out = crate::confined(&exe, h.user.path())
            .args(args)
            .env("BRAIN_HOME", h.home.path())
            .env("BRAIN_LAUNCHCTL", stub.path())
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let calls = stub.calls();
        assert!(
            calls.iter().any(|c| c.starts_with("bootstrap ")),
            "{args:?}: {calls:?}"
        );
        // One line on the daemon: the start, and nothing after it of a brain not restarted.
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(said.matches("starts at every login").count(), 1, "{said}");
        assert!(
            !said.contains(RUNNING) && !said.contains("restart"),
            "{said}"
        );
    }
}

/// A second daemon waits for `daemon.lock` before it binds anything, so the endpoint stays the
/// first one's until that one ends.
#[test]
fn a_second_daemon_leaves_the_firsts_views_alone() {
    let h = Home::new();
    let mut first = Daemon::start(&h);
    let port = port_of(&h, &first);
    let opened = control(&h, r#"{"open":"status"}"#);
    let file = PathBuf::from(opened["file"].as_str().unwrap());
    let second = Daemon::start(&h);
    until(
        "the wait line",
        || second.stderr().contains("waiting for another brain writer"),
        || second.stderr(),
    );
    assert_eq!(port_of(&h, &first), port);
    assert!(
        file.exists(),
        "a waiting daemon took the first's launch file"
    );
    first.kill();
    // Its views come next, and the system may give them the first's port.
    until(
        "the first's launch file to go",
        || !file.exists(),
        || second.stderr(),
    );
    let page = fetch(port_of(&h, &second), "/status");
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
}

/// A control endpoint that cannot bind is logged, and the daemon goes on to its notes.
#[cfg(unix)]
#[test]
fn the_daemon_runs_on_when_the_control_endpoint_cannot_bind() {
    let h = Home::new();
    h.init();
    let taken = h.home.path().join("data/control.sock");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("kept"), "").unwrap();
    let d = Daemon::start(&h);
    d.wait_for_passes(1);
    assert!(
        d.stderr().contains("the control endpoint did not start"),
        "{}",
        d.stderr()
    );
}

/// An unreadable config is no missing one: the daemon says why and ends, as it did before setup
/// could be waited for.
#[test]
fn a_daemon_over_a_config_it_cannot_read_says_so_and_ends() {
    let h = Home::new();
    h.init();
    fs::write(h.home.path().join("config/config.toml"), "not [toml").unwrap();
    let mut d = Daemon::start(&h);
    let ended = d.child.wait().unwrap();
    assert!(!ended.success());
    d.hears("the reason", |said| said.contains("config.toml"));
    assert!(!d.stderr().contains("waiting for setup"), "{}", d.stderr());
}

#[test]
fn the_daemon_runs_on_when_the_web_host_cannot_bind() {
    let h = Home::new();
    h.init();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_NO_LISTEN", "1")]);
    d.wait_for_passes(1);
    h.put("a.md", &note_with_id(1, "indexed with views off"));
    wait_for_notes(&h, &d, 1);
    assert!(
        d.stderr()
            .contains("views are off: the web host could not listen"),
        "{}",
        d.stderr()
    );
}

/// The loopback TCP ports process `pid` listens on, read from `/proc`.
#[cfg(target_os = "linux")]
fn listening(pid: u32) -> Vec<u16> {
    let sockets: std::collections::HashSet<String> = fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .filter_map(|e| fs::read_link(e.ok()?.path()).ok())
        .filter_map(|l| {
            let l = l.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?;
            Some(l.to_string())
        })
        .collect();
    fs::read_to_string(format!("/proc/{pid}/net/tcp"))
        .unwrap()
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (address, port) = f.get(1)?.split_once(':')?;
            let listens = f.get(3) == Some(&"0A") && sockets.contains(*f.get(9)?);
            (listens && address == "0100007F").then(|| u16::from_str_radix(port, 16).ok())?
        })
        .collect()
}

/// With no control endpoint nobody can learn the web host's port, so it does not listen on.
#[cfg(target_os = "linux")]
#[test]
fn with_no_control_endpoint_the_web_host_is_stopped_too() {
    // What the test reads is there: a daemon with its endpoint listens on the port it names.
    let h = Home::new();
    let d = Daemon::start(&h);
    let port = port_of(&h, &d);
    assert!(listening(d.child.id()).contains(&port));

    let h = Home::new();
    // A folder where the control socket goes, which a bind cannot replace.
    fs::create_dir_all(h.home.path().join("data/control.sock/kept")).unwrap();
    let mut d = Daemon::start(&h);
    until(
        "the endpoint's failure said",
        || d.stderr().contains("the control endpoint did not start"),
        || d.stderr(),
    );
    assert!(
        d.stderr().contains("the web host is stopped too"),
        "{}",
        d.stderr()
    );
    assert_eq!(listening(d.child.id()), Vec::<u16>::new(), "{}", d.stderr());
    assert!(
        d.child.try_wait().is_ok_and(|e| e.is_none()),
        "the daemon ended"
    );
}

#[test]
fn brain_status_says_why_views_are_off() {
    let h = Home::new();
    h.init();
    assert!(!h.run(&["status"]).contains("views:"));
    // A daemon whose views are on says nothing of them; `brain open` opens them.
    let healthy = Daemon::start(&h);
    healthy.wait_for_passes(1);
    views_of(&h, &healthy);
    let said = h.run(&["status"]);
    assert!(said.contains("daemon: running"), "{said}");
    assert!(!said.contains("views:"), "{said}");
    drop(healthy);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_NO_LISTEN", "1")]);
    d.wait_for_passes(1);
    views_of(&h, &d);
    let said = h.run(&["status"]);
    assert!(
        said.contains("views: off, the web host could not listen: a test asked for no listener"),
        "{said}"
    );
}

// Sessions with a real daemon.

/// What the daemon's control endpoint answers `message`.
fn control(h: &Home, message: &str) -> Value {
    use brain_platform::ipc;
    let wait = Duration::from_secs(5);
    let data = h.home.path().join("data");
    let mut stream = ipc::connect(&data, ipc::CONTROL, wait, wait).unwrap();
    ipc::write_frame(&mut stream, message.as_bytes()).unwrap();
    serde_json::from_slice(&ipc::read_frame(&mut stream).unwrap()).unwrap()
}

/// The whole answer to a `POST` of `body` to `path`.
pub(crate) fn post_to(port: u16, path: &str, extra: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n{extra}\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
}

#[test]
fn a_session_ends_when_the_daemon_stops() {
    let h = Home::new();
    let mut first = Daemon::start(&h);
    let port = port_of(&h, &first);
    let opened = control(&h, r#"{"open":"status"}"#);
    let page = fs::read_to_string(opened["file"].as_str().unwrap()).unwrap();
    let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
    let answer = post_to(port, "/session", "", code);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let session: Value = serde_json::from_str(answer.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let (token, proof) = (
        session["token"].as_str().unwrap(),
        session["proof"].as_str().unwrap(),
    );
    let bearer = format!("Authorization: Bearer {token}\r\n");
    assert!(post_to(port, "/alive", &bearer, "").starts_with("HTTP/1.1 200"));
    let log = first.kill_for_log();
    for secret in [code, token, proof] {
        assert!(!log.contains(secret), "a secret reached the log: {log}");
    }
    let second = Daemon::start(&h);
    let port = port_of(&h, &second);
    assert!(post_to(port, "/alive", &bearer, "").starts_with("HTTP/1.1 401"));
}

#[test]
fn a_daemon_start_removes_old_launch_files_and_nothing_else() {
    let h = Home::new();
    let web = h.home.path().join("data/web");
    fs::create_dir_all(&web).unwrap();
    let hex = "0123456789abcdef0123456789abcdef";
    let old = web.join(format!("open-{hex}.html"));
    let kept = [
        format!("open-{hex}.txt"),
        "open-0123.html".to_string(),
        // Other digits than the old file's, so a disk that ignores case holds both.
        format!("open-{}.html", "A".repeat(32)),
        "notes.html".to_string(),
    ];
    for name in [&old.file_name().unwrap().to_string_lossy().into_owned()]
        .into_iter()
        .chain(&kept)
    {
        fs::write(web.join(name), "a page").unwrap();
    }
    let folder = web.join(format!("open-{}.html", "1".repeat(32)));
    fs::create_dir(&folder).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("open-target.html");
    fs::write(&target, "not brain's").unwrap();
    #[cfg(unix)]
    let link = {
        let link = web.join(format!("open-{}.html", "2".repeat(32)));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        link
    };
    let d = Daemon::start(&h);
    views_of(&h, &d);
    assert!(!old.exists(), "{}", d.stderr());
    for name in &kept {
        assert!(web.join(name).exists(), "{name}");
    }
    assert!(folder.is_dir());
    assert!(target.exists());
    #[cfg(unix)]
    assert!(
        fs::symlink_metadata(&link).is_ok(),
        "a link was followed or taken"
    );
}
