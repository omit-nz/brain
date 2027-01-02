//! `brain daemon`: the index's one writer. Once there is a config it holds the writer lock, also
//! while it waits for a notes folder that is away; before setup, and between the tries of a start
//! that fails, it does not. From a start that failed, or that waits for a notes folder that is
//! away, until one goes through it holds `start-retry.lock`. It watches the vault and brings the
//! index up to date after any change that can matter, so a saved note is searchable seconds later.
//! `brain index` and `brain import` defer to it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use brain::update;
use brain::web::{self, Views};
use brain_index::activity::Activity;
use brain_index::coreml;
use brain_index::infer::{InferHost, Limits};
use brain_index::records::WriteError;
use brain_index::rerank::{self, LocalReranker, Reranker, Swappable, WordOverlap};
use brain_index::store::{DOUBT, MOVED, Store, Updating};
use brain_index::upgrade::ExtraFold;
use brain_index::vaults::Doubted;
use brain_index::{Index, Reindexed, Scores, embed};
use brain_note::{Vault, mark, posted_at};
use brain_platform::clock::Clock;
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    DirId, FileStamp, Lock, Privacy, TEMP_PREFIX, ensure_private_file, is_folder, remove,
    write_atomic_unsynced,
};
use brain_platform::ipc;
use brain_platform::process;
use brain_report::Event;
use brain_work::Work;
use brain_work::clears::{RoomPost, RoomPosts, sweep};
use brain_work::open::show;
use ll_core::embed::EmbeddingProvider;
use notify::event::ModifyKind;
use notify::{EventKind, EventKindMask, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, NoCache};

use crate::config::Config;
use crate::held_watch::FedWatch;
use crate::import::wait_at_gate;
use crate::import::{self, Archive, Followed, Written};
use crate::memory_trim::Trimmer;
use crate::names_seen;
use crate::out::terminal;
use crate::sessions;
use crate::setup::resolved;
use crate::share;
use crate::{gaps, hours_bridge, hours_cmd, plugin, room, scheduled, slips, usage};

/// A routine full pass comes this long after the last at the latest, for whatever the watcher
/// missed. A watch can be dead from the moment it starts, so it comes sooner where a pass is
/// cheap (`backstop`), and no sooner than `BACKSTOP_FLOOR`, or than `RETRY` for a `BACKSTOP` after
/// a watch was found deaf (`Ear`).
const BACKSTOP: Duration = Duration::from_secs(600);
const BACKSTOP_FLOOR: Duration = Duration::from_secs(60);
const IDLE_PER_PASS: u32 = 50;
/// When a pass failed, or missed a note it will call gone on the next, the next pass comes this
/// soon. While a watch was lately deaf, no routine pass comes sooner.
const RETRY: Duration = Duration::from_secs(6);
/// A start that failed is tried again this often. It may copy every record file first, so not as
/// often as a pass.
const START_RETRY: Duration = Duration::from_secs(60);
/// A check for a release that nothing answered, while no start goes through, is made again this
/// often: there is nothing else the daemon can do, and one made before the network is up asks
/// nobody. A release that could not be installed waits the day: fetched again, it would fail again.
const CHECK_RETRY: Duration = Duration::from_secs(3600);
/// How long the watcher holds an event, so what one save does in a burst (a temporary file, a
/// rename) is one pass. It counts from the first event and never waits for quiet: a longer one
/// only delays every save. What a pass catches halfway, the event of the next step puts right.
const DEBOUNCE: Duration = Duration::from_millis(50);
/// How long the watcher has to report a save a pass found first, before it is judged deaf. It
/// holds a save for `DEBOUNCE`, so a shorter wait would judge one that hears.
const JUDGED_AFTER: Duration = Duration::from_millis(200);
const _: () = assert!(JUDGED_AFTER.as_millis() > DEBOUNCE.as_millis());
/// After a pass first misses a note, or fails, the next one, which would call it gone and purge
/// it, waits this long: a sync or an editor putting it back must not lose to another file's save.
const MISSED_HOLD: Duration = Duration::from_secs(1);
const EMBED_BATCH: usize = 32;
const RECHECK_EVERY: Duration = Duration::from_secs(3600);
const SEND_EVERY: Duration = Duration::from_secs(3600);
const FOLLOW_EVERY: Duration = Duration::from_secs(60);
const SESSIONS_EVERY: Duration = Duration::from_secs(60);
const REQUESTS_EVERY: Duration = Duration::from_secs(1);
/// Between two batches of a backlog, so a long first read leaves the computer some of itself.
const BATCH_APART: Duration = Duration::from_secs(1);
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);
const BRIDGE_EVERY: Duration = Duration::from_secs(3600);
/// How often held room posts are looked at, and the rooms where a node's answer is waited for.
const SCHEDULED_EVERY: Duration = Duration::from_secs(30);

pub fn writer_lock(dirs: &Dirs) -> PathBuf {
    dirs.data.join(brain_index::files::WRITER_LOCK)
}

/// Whether a daemon is there, serving or not. Any writer holds `writer.lock`; only a daemon holds
/// this one. What is promised of the daemon's work asks `look`.
pub fn running(dirs: &Dirs) -> bool {
    Lock::is_held(&dirs.data.join(brain_index::files::DAEMON_LOCK))
}

/// What a daemon is to whoever would leave it work.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Daemon {
    /// None runs.
    Stopped,
    /// One runs and has not started: a start failed, or the notes folder is away. It does nothing
    /// it is left until a start goes through: during a try, between two, and while it waits.
    Retrying,
    /// One runs, and no start of it has failed since the last that went through. A release that
    /// does not hold `START_RETRY_LOCK` always reads so, as does a daemon that could not make it.
    Serving,
}

/// What the daemon is now, from one look. Whoever answers by it looks once and matches that: a
/// daemon can start between two.
pub fn look(dirs: &Dirs) -> Daemon {
    if !running(dirs) {
        Daemon::Stopped
    } else if Lock::is_held(&dirs.data.join(brain_index::files::START_RETRY_LOCK)) {
        Daemon::Retrying
    } else {
        Daemon::Serving
    }
}

/// What a person is told of a daemon whose start fails.
pub const NOT_YET: &str = "brain has not started yet and tries again by itself";

/// Why the daemon has not started, as it last said it. Asked only of one seen `Retrying`: the file
/// of a daemon that was killed stays until the next start.
pub fn why_not_started(dirs: &Dirs) -> Option<String> {
    std::fs::read_to_string(dirs.data.join(brain_index::files::START_RETRY_WHY)).ok()
}

/// Why nothing can be left at a terminal for a daemon `seen` not to serve.
pub fn not_serving(seen: Daemon, stopped: &str) -> String {
    if seen == Daemon::Retrying {
        return format!("{NOT_YET}; `brain status` says why, and when it runs, then ask again");
    }
    stopped.into()
}

/// What a reader says while brain has no record of the notes to answer from: a writer holding
/// `writer.lock` is making it, or none is and `idle` says what then of the daemon `seen`.
pub fn updating(dirs: &Dirs, seen: Daemon, idle: impl FnOnce(Daemon) -> String) -> String {
    if writer_at_work(dirs, seen) {
        return "brain is updating its record of your notes; ask again in a moment".into();
    }
    idle(seen)
}

/// Whether the daemon `seen` or another command is there to write. One that serves may have yet to
/// take `writer.lock`, and one whose start fails holds it during a try and writes nothing.
pub fn writer_at_work(dirs: &Dirs, seen: Daemon) -> bool {
    match seen {
        Daemon::Serving => true,
        Daemon::Retrying => false,
        Daemon::Stopped => Lock::is_held(&writer_lock(dirs)),
    }
}

/// What an import or a pull says of its new notes when another process holds the writer lock. A
/// daemon takes its own lock before it waits for the writer's, so one still starting counts as
/// running. So does one that waits for setup: every caller has read a config, which that daemon
/// finds at its next look, and its first pass takes in all that is there. One whose start fails
/// has no pass until a start goes through.
pub fn who_indexes(dirs: &Dirs) -> String {
    match look(dirs) {
        Daemon::Serving => "brain's daemon will index what was written".into(),
        Daemon::Retrying => format!("{NOT_YET}; it will index what was written once it has"),
        Daemon::Stopped => {
            "with no daemon running, run `brain index` once the other brain command finishes".into()
        }
    }
}

/// The line a pass prints, and `brain index` too.
pub fn summary(r: &Reindexed) -> String {
    format!(
        "{} added, {} changed, {} moved, {} removed, {} skipped",
        r.added,
        r.changed,
        r.moved,
        r.removed,
        r.skipped.len()
    )
}

/// How often a daemon waiting for setup looks for a config.
const CONFIG_EVERY: Duration = Duration::from_secs(2);
/// Every read and write on the control endpoint, the client's and the daemon's; for the daemon,
/// one client's whole message and answer.
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
/// The largest control message the daemon reads. A longer one is refused from its length.
const CONTROL_MAX: usize = 4 * 1024;

/// What the daemon says of its views over the control endpoint: `None` with no daemon, or one
/// older than the endpoint.
pub fn views(dirs: &Dirs) -> Option<Views> {
    let mut stream =
        ipc::connect(&dirs.data, ipc::CONTROL, CONTROL_TIMEOUT, CONTROL_TIMEOUT).ok()?;
    ipc::write_frame(&mut stream, br#"{"views":null}"#).ok()?;
    web::read_answer(&ipc::read_frame(&mut stream).ok()?)
}

/// The milliseconds a test set `var` to, in a debug build only; release builds never read it.
pub fn test_ms(var: &str) -> Option<Duration> {
    let asked = cfg!(debug_assertions)
        .then(|| std::env::var(var).ok())
        .flatten();
    asked
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
}

/// How often a followed memory folder is looked at.
fn follow_every() -> Duration {
    test_ms("BRAIN_TEST_FOLLOW_EVERY_MS").unwrap_or(FOLLOW_EVERY)
}

/// How often past sessions are looked at once none is waiting.
fn sessions_every() -> Duration {
    test_ms("BRAIN_TEST_SESSIONS_EVERY_MS").unwrap_or(SESSIONS_EVERY)
}

/// How often a share request, or the answer of its window, is looked for.
fn requests_every() -> Duration {
    test_ms("BRAIN_TEST_REQUEST_EVERY_MS").unwrap_or(REQUESTS_EVERY)
}

/// The window open about a share request.
struct Asking {
    vault: String,
    folder: String,
    /// How often sharing had been turned off when it was asked for.
    offs: u64,
    answer: Receiver<io::Result<Answer>>,
}

/// Tells a test what the daemon has just done, so that it waits for that and not for a time. It is
/// one write: `tests/it/loop_work.rs` reads the marks `turn`, `pass` and `memory` out of the
/// loop's system calls, 16 bytes of each.
pub(crate) fn told(what: &str) {
    if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_LOOKS").is_some() {
        let _ = io::stderr().write_all(format!("looked: {what}\n").as_bytes());
    }
}

/// Puts this thread, which does `job`, behind the work a person waits on.
fn give_way(job: &str) {
    let lowered = process::give_way();
    told(&format!("{job} gave way: {lowered}"));
}

/// One look at the share requests, which never waits: the open window's answer, or else the next
/// request's window. What came of either is kept for the person to be told.
fn share_turn(
    dirs: &Dirs,
    vault: &Vault,
    idx: &Index,
    now: jiff::Timestamp,
    open: &mut Option<Asking>,
) {
    let outcome = match open.take() {
        Some(asking) => match asking.answer.try_recv() {
            Err(TryRecvError::Empty) => {
                *open = Some(asking);
                return;
            }
            got => match got
                .context("the window's thread stopped")
                .and_then(|answer| answered(dirs, &asking, answer?, now))
                .transpose()
            {
                Some(outcome) => outcome,
                None => return,
            },
        },
        None => match open_window(dirs, vault, idx, now) {
            Ok(window) => {
                *open = window;
                return;
            }
            Err(e) => Err(e),
        },
    };
    keep(dirs, outcome, now);
}

/// Keeps what came of a request for the person to be told, with no window waiting any more.
fn keep(dirs: &Dirs, outcome: anyhow::Result<&str>, now: jiff::Timestamp) {
    let held = outcome
        .as_ref()
        .map_or_else(share::failed, |o| o.to_string());
    // One commit: a stop between the two would be told next serve as a window left unanswered.
    let result = share::result(&held, now);
    let kept = Store::open(&dirs.data).and_then(|s| s.set_metas(&share::closed(&result)));
    // Kept before it is said, so whoever reads the line finds it.
    for e in [kept.err(), outcome.err()].into_iter().flatten() {
        eprintln!("{}", terminal(&format!("share: {e:#}")));
    }
}

/// Says that a window open when an earlier serve ended was never answered: its request is gone,
/// and nothing reads what it answers now.
fn say_unanswered(dirs: &Dirs, now: jiff::Timestamp) {
    // A request kept taken is said lost when it is taken, and that is the one thing to say.
    if share::taken(dirs) {
        return;
    }
    match Store::open(&dirs.data).and_then(|s| s.meta(share::OPEN)) {
        Ok(Some(open)) if !open.is_empty() => keep(
            dirs,
            Err(anyhow::anyhow!("it was left unanswered; ask again")),
            now,
        ),
        Ok(_) => {}
        Err(e) => eprintln!("{}", terminal(&format!("share: {e:#}"))),
    }
}

/// The window for the waiting request, on a thread of its own, once it is on record as open.
fn open_window(
    dirs: &Dirs,
    vault: &Vault,
    idx: &Index,
    now: jiff::Timestamp,
) -> anyhow::Result<Option<Asking>> {
    let Some(request) = share::take(dirs, now)? else {
        return Ok(None);
    };
    let opened = on_record(dirs, vault, idx, request);
    // The request stays taken until the window is on record, so a stop between is said next serve.
    wait_at_gate("BRAIN_TEST_SHARE_OPEN_GATE");
    let cleared = share::done(dirs);
    let opened = match opened {
        Ok(opened) => opened,
        Err(e) => {
            if let Err(c) = cleared {
                eprintln!("{}", terminal(&format!("share: {c:#}")));
            }
            return Err(e);
        }
    };
    cleared?;
    let Opened {
        vault,
        folder,
        offs,
        window: (title, text, yes),
    } = opened;
    let (tx, answer) = mpsc::channel();
    std::thread::spawn(move || {
        let (text, yes) = (&text, yes);
        let _ = tx.send(dialog::ask(&Ask::Confirm { title, text, yes }));
    });
    Ok(Some(Asking {
        vault,
        folder,
        offs,
        answer,
    }))
}

/// A window put on record as open: what it is for and what it asks.
struct Opened {
    vault: String,
    folder: String,
    offs: u64,
    window: (&'static str, String, &'static str),
}

/// Puts the window for `request` on record as open. The folder is resolved again here, since
/// anything may have written the request or moved the folder.
fn on_record(
    dirs: &Dirs,
    vault: &Vault,
    idx: &Index,
    request: share::Request,
) -> anyhow::Result<Opened> {
    ensure!(
        request.vault == vault.root,
        "a share request left for another notes folder was dropped; ask again"
    );
    let store = Store::open(&dirs.data)?;
    let id = store
        .vault_id(&vault.root)?
        .context("brain has no record of this vault")?;
    let folder = share::resolve(vault, &store.save_folder(&id)?, &request.folder)?;
    let window = share::window(idx.shared_count(&folder)?, &folder);
    store.set_meta(share::OPEN, "yes")?;
    Ok(Opened {
        vault: id,
        folder,
        offs: request.offs,
        window,
    })
}

/// Acts on a window's answer: the one place a folder becomes shared. A yes is kept in the commit
/// that grants it, so it is `None`: nothing is left to keep.
fn answered(
    dirs: &Dirs,
    asking: &Asking,
    answer: Answer,
    now: jiff::Timestamp,
) -> anyhow::Result<Option<&'static str>> {
    let result = share::result("yes", now);
    if answer == Answer::No
        || !Store::open(&dirs.data)?.grant_share(
            &asking.vault,
            &asking.folder,
            asking.offs,
            &share::closed(&result),
        )?
    {
        return Ok(Some("no"));
    }
    let said = format!(
        "share: sharing {:?}, as the window was answered",
        asking.folder
    );
    eprintln!("{}", terminal(&said));
    Ok(None)
}

/// The lines said so far, each once. The loop and the reading of sessions share it, so a reading
/// that stops part-way loses none.
#[derive(Clone, Default)]
struct SaidOnce(Arc<Mutex<HashSet<String>>>);

impl SaidOnce {
    fn say(&self, line: String) {
        self.say_as(line.clone(), &line);
    }

    /// Says `line` unless one was said as `what`.
    fn say_as(&self, what: String, line: &str) {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if said.insert(what) {
            eprintln!("{}", terminal(line));
        }
    }
}

/// `line` with the part of each temporary file's name that is new each time left out, so one cause
/// reads the same at every try.
fn cause(line: &str) -> String {
    let mut parts = line.split(TEMP_PREFIX);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(TEMP_PREFIX);
        out.push_str(part.trim_start_matches(|c: char| c.is_ascii_alphanumeric()));
    }
    out
}

/// Where this daemon's next release comes from.
struct Releases<'a> {
    /// A folder of releases, as `--from-dir` names one; else GitHub.
    from_dir: Option<&'a Path>,
    /// The install this process runs, as it was when it started; `None` where it runs from
    /// anywhere else, which nothing replaces.
    started: Option<(PathBuf, FileStamp)>,
}

impl Releases<'_> {
    /// What to say of another release put in the install since this process started, as `brain
    /// update` and `install.sh` do: off macOS nothing else has the daemon run it.
    fn put_in(&self) -> Option<String> {
        update::replaced(self.started.as_ref()?)?;
        Some("another brain was installed".into())
    }
}

/// What the daemon keeps of a start that fails or waits, until one goes through, and when it next
/// looks for a release meanwhile.
struct Failing {
    /// `START_RETRY_LOCK`, held from the first start that did not go through: what `look` tells it
    /// by.
    lock: Option<Lock>,
    /// The cause last written for `brain status`, and whether it is there to read.
    why: Option<String>,
    said: SaidOnce,
    next_check: Instant,
    /// When a check was last answered: it is that day's, once a start goes through too.
    answered: Option<Instant>,
}

impl Failing {
    fn new() -> Failing {
        Failing {
            lock: None,
            why: None,
            said: SaidOnce::default(),
            next_check: Instant::now(),
            answered: None,
        }
    }

    /// Keeps why no start goes through, before the lock that has it read, and once for each cause.
    /// Where it cannot be written, as on a full disk, no older cause is left to stand for it.
    fn keep_why(&mut self, dirs: &Dirs, why: &str) {
        let same = cause(why);
        if self.why.as_ref() == Some(&same) {
            return;
        }
        let name = Path::new(brain_index::files::START_RETRY_WHY);
        let kept = write_atomic_unsynced(&dirs.data, name, why.as_bytes(), Privacy::Private);
        self.why = kept.is_ok().then_some(same);
        if kept.is_err() {
            let _ = remove(&dirs.data.join(name));
        }
    }

    /// A start failed for `why`, or waits for its folder. Where the lock cannot be taken, as on a
    /// full disk, the daemon goes on and reads as one that serves, and the next such start tries for
    /// it again.
    fn failed(&mut self, dirs: &Dirs, why: &str) {
        self.keep_why(dirs, why);
        if self.lock.is_some() {
            return;
        }
        let path = dirs.data.join(brain_index::files::START_RETRY_LOCK);
        let held = match Lock::try_acquire(&path) {
            Ok(Some(lock)) => {
                self.lock = Some(lock);
                return;
            }
            Ok(None) => "another process holds it".into(),
            Err(e) => e.to_string(),
        };
        self.said.say_as(
            brain_index::files::START_RETRY_LOCK.into(),
            &format!(
                "`brain status` will say brain is running though it has not started: {} could not be held: {held}",
                path.display()
            ),
        );
    }

    /// A start went through, or there is none to make.
    fn over(&mut self, dirs: &Dirs) {
        self.lock = None;
        self.why = None;
        let _ = remove(&dirs.data.join(brain_index::files::START_RETRY_WHY));
        self.said = SaidOnce::default();
    }

    /// Says why a start failed, once for each cause, and waits for the next try, or gives what to
    /// say of a release installed meanwhile.
    fn wait(
        &mut self,
        dirs: &Dirs,
        clock: &dyn Clock,
        releases: &Releases,
        why: &anyhow::Error,
    ) -> Option<String> {
        let line = format!("brain did not start, and tries again: {why:#}");
        self.said.say_as(cause(&line), &line);
        let installed = self.update(dirs, clock, releases);
        if installed.is_none() {
            std::thread::sleep(test_ms("BRAIN_TEST_START_RETRY_MS").unwrap_or(START_RETRY));
        }
        installed
    }

    /// The writer's lock, which every try takes first, or what to say of a release installed before
    /// it could be taken. Taking it makes a file, so a folder that refuses one, as on a full disk, is
    /// a start that failed.
    fn writer(
        &mut self,
        dirs: &Dirs,
        clock: &dyn Clock,
        releases: &Releases,
    ) -> Result<Lock, String> {
        loop {
            let taken = wait_for(&writer_lock(dirs));
            // After the wait, in which another writer may have been the release that mends the start.
            if let Some(said) = releases.put_in() {
                return Err(said);
            }
            let why = match taken {
                Ok(lock) => return Ok(lock),
                Err(e) => e.context("taking writer.lock"),
            };
            self.failed(dirs, &format!("{why:#}"));
            if let Some(said) = self.wait(dirs, clock, releases, &why) {
                return Err(said);
            }
        }
    }

    /// What to say of a release installed meanwhile, looked for at once, then once a day, and every
    /// `CHECK_RETRY` while nothing answers.
    fn update(&mut self, dirs: &Dirs, clock: &dyn Clock, releases: &Releases) -> Option<String> {
        if Instant::now() < self.next_check {
            return None;
        }
        let installed = update_self(dirs, clock, releases);
        let answered = match &installed {
            Ok(_) => true,
            Err(e) => e.is::<update::NotInstalled>(),
        };
        let wait = if answered {
            self.answered = Some(Instant::now());
            UPDATE_EVERY
        } else {
            test_ms("BRAIN_TEST_CHECK_RETRY_MS").unwrap_or(CHECK_RETRY)
        };
        self.next_check = Instant::now() + wait;
        installed.ok().flatten()
    }
}

/// One batch of past sessions, and how long to wait for the next. Each failure is said once,
/// and none stops anything else.
fn read_sessions(dirs: &Dirs, clock: &dyn Clock, said: &SaidOnce) -> Duration {
    // A test holds one reading here, or stops it part-way.
    wait_at_gate("BRAIN_TEST_SESSIONS_GATE");
    let stop = std::env::var_os("BRAIN_TEST_SESSIONS_PANIC").filter(|_| cfg!(debug_assertions));
    if stop.is_some_and(|file| Path::new(&file).exists()) {
        panic!("a session reading a test stops part-way");
    }
    let passed = sessions::sources()
        .and_then(|sources| sessions::pass(dirs, &sources, clock.now(), sessions::BATCH_BYTES));
    let (news, failures, left) = match &passed {
        Ok(p) => (p.news(), p.failures().collect(), p.left),
        Err(e) => (None, vec![format!("{e:#}")], 0),
    };
    if let Some(news) = news {
        eprintln!("{}", terminal(&news));
    }
    for failure in failures {
        said.say(format!("sessions: {failure}"));
    }
    if left > 0 {
        BATCH_APART
    } else {
        sessions_every()
    }
}

/// `read_sessions` beside the daemon's loop: listing the session files can take a busy computer
/// many seconds, and every save would wait for it. What it gives back is when the next is due,
/// counted from its end.
fn sessions_beside(dirs: &Dirs, clock: Arc<dyn Clock>, said: SaidOnce) -> JoinHandle<Instant> {
    let dirs = dirs.clone();
    std::thread::spawn(move || {
        give_way("sessions");
        let wait = read_sessions(&dirs, &*clock, &said);
        Instant::now() + wait
    })
}

/// The reading of sessions beside the loop. `serve` waits for it as it returns: started over,
/// or run as a new version, it would read beside this one.
#[derive(Default)]
struct Beside(Option<JoinHandle<Instant>>);

impl Drop for Beside {
    fn drop(&mut self) {
        if let Some(read) = self.0.take() {
            told("waiting for the sessions");
            // What stopped it part-way it has said itself.
            let _ = read.join();
        }
    }
}

/// How long after a pass the routine one comes: `IDLE_PER_PASS` times what a pass costs, taken as
/// the cheaper of the last two, so one slow reread of many notes does not stretch the wait, and
/// no sooner than `floor`.
fn backstop(took: Duration, before: Duration, floor: Duration) -> Duration {
    took.min(before)
        .saturating_mul(IDLE_PER_PASS)
        .clamp(floor, BACKSTOP)
}

/// What the open watch has reported, and when one was last found deaf. The watch opened after a
/// deaf one may be as deaf, so until one hears, or a `BACKSTOP` has gone by, passes come sooner.
struct Ear {
    opened: Instant,
    last: Option<LastReport>,
    deaf: Option<Instant>,
}

struct LastReport {
    at: Instant,
    events: usize,
    /// Each kind once. Empty when what came was an error of the watcher's own.
    kinds: Vec<EventKind>,
}

impl Ear {
    fn new(now: Instant) -> Ear {
        Ear {
            opened: now,
            last: None,
            deaf: None,
        }
    }

    /// Whether `watch` was open already. If not it is opened, and has reported nothing yet.
    fn ensure<W, T, E: Display>(
        &mut self,
        watch: &mut FedWatch<W, T>,
        open: impl FnOnce(mpsc::Sender<T>) -> Result<W, E>,
        now: Instant,
    ) -> bool {
        let mut tried = false;
        let up = watch
            .ensure(|tx| {
                tried = true;
                open(tx)
            })
            .is_some();
        if up && tried {
            self.opened = now;
            self.last = None;
        }
        up && !tried
    }

    /// Whether `result` asks for a pass. An error asks for one, and so does a notice to look again
    /// (`need_rescan`), but neither is word that the watch hears: the notice says reports were
    /// lost.
    fn take_in(&mut self, root: &Path, result: &DebounceEventResult, now: Instant) -> bool {
        let mut kinds = Vec::new();
        for event in result.iter().flatten() {
            if !kinds.contains(&event.kind) {
                kinds.push(event.kind);
            }
        }
        // When the last of them came, not when the loop got to it. An error says no time.
        let came = result.iter().flatten().map(|event| event.time).max();
        self.last = Some(LastReport {
            at: came.unwrap_or(now),
            events: result.as_ref().map_or_else(Vec::len, Vec::len),
            kinds,
        });
        let floors = brain_note::floor::floors_enabled();
        let mut reports = result.iter().flatten().filter(|event| !event.need_rescan());
        if reports.any(|event| event_matters(floors, root, event)) {
            self.deaf = None;
        }
        matters_with(floors, root, result)
    }

    fn was_deaf_lately(&self, now: Instant) -> bool {
        self.deaf
            .is_some_and(|at| now.saturating_duration_since(at) < BACKSTOP)
    }

    /// How long the routine pass waits: `usual` if a test set it, or by what a pass costs, and
    /// sooner than that while a watch was lately deaf.
    fn wait(
        &self,
        usual: Option<Duration>,
        took: Duration,
        before: Duration,
        now: Instant,
    ) -> Duration {
        let usual = usual.unwrap_or_else(|| backstop(took, before, BACKSTOP_FLOOR));
        if self.was_deaf_lately(now) {
            usual.min(backstop(took, before, RETRY))
        } else {
            usual
        }
    }

    /// The watch is deaf: it reported nothing of what `r` found, only `events`. Gives what to say
    /// of it, with no name, path or word of a note, for a log a person may pass on.
    fn miss(
        &mut self,
        root: &Path,
        events: &[DebounceEventResult],
        r: &Reindexed,
        now: Instant,
    ) -> String {
        for event in events {
            self.take_in(root, event, now);
        }
        self.deaf = Some(now);
        let since = |at| now.saturating_duration_since(at).as_secs();
        let last = match &self.last {
            None => format!(
                "had received nothing in the {} s since it was opened",
                since(self.opened)
            ),
            Some(last) => {
                let kinds: Vec<_> = last.kinds.iter().map(|k| format!("{k:?}")).collect();
                let kinds = if kinds.is_empty() {
                    "an error".to_owned()
                } else {
                    kinds.join(", ")
                };
                format!(
                    "last received a report {} s before (events: {}, kinds: {kinds})",
                    since(last.at),
                    last.events
                )
            }
        };
        format!(
            "the watcher reported nothing of the changes just found (notes added, changed, moved or removed: {} in the root, {} in a subfolder) and {last}; watching the notes folder again",
            r.in_root, r.in_folders
        )
    }
}

/// Whether a debug build is to hear nothing from its watcher, as a dead one does.
fn deaf_watch() -> bool {
    cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some()
}

/// The namespaces of `brain.db` that brain's other crates keep, for the holder of `writer.lock`.
fn record_namespaces() -> [ExtraFold<'static>; 3] {
    let namespace = |migrations, legacy| ExtraFold {
        migrations,
        carry_on_rebuild: None,
        legacy,
    };
    [
        namespace(
            brain_hours::BRAIN_HOURS_MIGRATIONS,
            Some(brain_hours::LEGACY),
        ),
        namespace(brain_money::BRAIN_MONEY_MIGRATIONS, None),
        namespace(brain_work::BRAIN_WORK_MIGRATIONS, None),
    ]
}

/// The record alone, for the holder of `writer.lock` before the person has said which folder is
/// theirs, or while that folder is away: what an earlier release recorded, taken up with no notes
/// folder read.
pub fn writer_record(dirs: &Dirs, now: jiff::Timestamp) -> anyhow::Result<()> {
    brain_index::upgrade::record_with(&dirs.data, now, &record_namespaces())
}

/// The index, for the holder of `writer.lock`: the store and the index are made, or upgraded from
/// an older release's, before it opens.
pub fn writer_index(dirs: &Dirs, vault: &Vault, now: jiff::Timestamp) -> anyhow::Result<Index> {
    let verdicts: &brain_index::upgrade::Carry = &brain_reflex::carry;
    if let Some(u) = brain_index::upgrade::ready_with(
        &dirs.data,
        vault,
        now,
        &record_namespaces(),
        &[ExtraFold {
            migrations: brain_reflex::CACHE_VERDICTS_MIGRATIONS,
            carry_on_rebuild: Some(verdicts),
            legacy: Some(brain_reflex::LEGACY),
        }],
    )? {
        eprintln!(
            "brain upgraded its record of your notes: {} notes, {} ids kept, {} vectors kept",
            u.records, u.ids_kept, u.vectors_kept
        );
    }
    Index::open(&dirs.data)
}

/// `Index::reindex`, held back while `missed` is recent. Events wait in the channel meanwhile.
fn pass(
    idx: &mut Index,
    vault: &Vault,
    clock: &dyn Clock,
    missed: &mut Option<Instant>,
) -> anyhow::Result<Reindexed> {
    if let Some(at) = *missed {
        let hold = test_ms("BRAIN_TEST_MISSED_HOLD_MS").unwrap_or(MISSED_HOLD);
        std::thread::sleep(hold.saturating_sub(at.elapsed()));
    }
    told("pass");
    let done = idx.reindex(vault, clock.now());
    *missed = holds_the_next(&done).then(Instant::now);
    done
}

/// A failed pass may have committed a first miss before it failed, so it holds as a miss does.
fn holds_the_next(done: &anyhow::Result<Reindexed>) -> bool {
    !done.as_ref().is_ok_and(|r| r.removed == 0)
}

/// One pass over the followed auto-memory, when one is followed and no other command holds the
/// import ledger. The config is read each time, so following starts without a restart.
fn follow_memory(
    dirs: &Dirs,
    idx: &mut Index,
    clock: &dyn Clock,
    missed: &mut Option<Instant>,
) -> anyhow::Result<Option<Followed>> {
    let config = Config::load(dirs)?;
    let Some(followed) = &config.memory.projects else {
        return Ok(None);
    };
    let Some(_held) = Lock::try_acquire(&dirs.data.join(import::LOCK))? else {
        return Ok(None);
    };
    let vault = Vault::open(&config.vault)?;
    let w = Written::for_memory(&config.me, &vault);
    told("memory");
    let done = import::sync(dirs, &vault, followed, &w, clock.today(), |vault| {
        let r = pass(idx, vault, clock, missed)?;
        forget(dirs, &r, clock.now());
        Ok(())
    })?;
    Ok(Some(done))
}

/// Drops what traces and verdicts kept of the notes a pass saw go, but not of a followed memory
/// brain archived: that one is set aside, and comes back with its source. With the archive
/// records unreadable nothing is dropped. Then the paths of the purged gone notes are hashed,
/// once they are no longer named for what the person told brain of them.
pub fn forget(dirs: &Dirs, r: &Reindexed, now: jiff::Timestamp) {
    let archive = match Archive::load(dirs) {
        Ok(archive) => archive,
        Err(e) => {
            let said = format!("no trace was purged: {e:#}");
            eprintln!("{}", terminal(&said));
            return;
        }
    };
    let gone = r.gone.iter().map(ToString::to_string);
    // Done once, purged or spared: the record then stops asking, so traces made after it, of a note
    // that came back or was shared again, stay. One whose scrub is still owed keeps asking.
    if purge(dirs, gone.filter(|id| !archive.names(id)))
        && let Err(e) = Store::open(&dirs.data).and_then(|s| {
            let mut done = r.gone.clone();
            done.retain(|id| !r.unscrubbed.contains(id));
            s.mark_purged(&done)
        })
    {
        eprintln!(
            "{}",
            terminal(&format!("the purge is asked for again next pass: {e:#}"))
        );
    }
    let hashed = Store::open(&dirs.data).and_then(|s| {
        let due = [&r.gone[..], &s.due_for_hashing(now)?].concat();
        s.hash_gone_paths(&due, now)
    });
    if let Err(e) = hashed {
        eprintln!(
            "{}",
            terminal(&format!(
                "the paths of removed notes are hashed next pass: {e:#}"
            ))
        );
    }
}

/// Purges the notes `ids` from traces and verdicts, and says whether it did. A failure is said
/// and no more: both stores also prune by age.
pub fn purge(dirs: &Dirs, ids: impl Iterator<Item = String>) -> bool {
    let sources: Vec<String> = ids.map(|id| format!("note:{id}")).collect();
    match brain_reflex::purge(&dirs.data, &sources) {
        Ok(_) => true,
        Err(e) => {
            eprintln!(
                "{}",
                terminal(&format!(
                    "purging removed notes from the traces failed: {e:#}"
                ))
            );
            false
        }
    }
}

/// Installs a newer signed release over the install this daemon runs from, through the same
/// checks `brain update` makes, and returns what to say of it. One put there already by another
/// process is taken as it is. A failure is said and leaves this version running; a brain run from
/// anywhere but its install (a dev build) never replaces anything.
fn update_self(
    dirs: &Dirs,
    clock: &dyn Clock,
    releases: &Releases,
) -> anyhow::Result<Option<String>> {
    if let Some(said) = releases.put_in() {
        return Ok(Some(said));
    }
    let current = update::install_dir(&dirs.bin);
    if releases.started.is_none() {
        eprintln!("update: this brain was not run from its install, so it never updates itself");
        return Ok(None);
    }
    let version = env!("CARGO_PKG_VERSION");
    let installed = match releases.from_dir {
        Some(dir) => {
            let source = || update::LocalDir(dir.to_path_buf());
            update::newer(source, &update::release_trust(), &current, version)
        }
        None => update::newer(
            || update::GitHub,
            &update::release_trust(),
            &current,
            version,
        ),
    };
    installed
        .map(|v| v.map(|v| format!("installed brain {v}")))
        .inspect_err(|e| {
            eprintln!("{}", terminal(&format!("update failed: {e:#}")));
            usage::count(&dirs.data, clock.today(), Event::ErrorUpdate, None);
        })
}

/// Runs the daemon until it installs a newer release or finds another put in its install, then runs
/// that release in its place with the same arguments: the same process under launchd, and the same
/// terminal elsewhere.
pub fn run(dirs: &Dirs, clock: Arc<dyn Clock>, from_dir: Option<&Path>) -> anyhow::Result<()> {
    // First: from now on the install may be replaced.
    let releases = Releases {
        from_dir,
        started: update::started_from(&update::install_dir(&dirs.bin)),
    };
    // Private before anything is written in it: the lock, the endpoint, the store.
    brain_platform::fs::create_dir_private(&dirs.data)?;
    // The daemon's own lock next, for as long as it serves: it is held while the daemon waits for
    // setup, and for the writer's.
    let daemon = wait_for(&dirs.data.join(brain_index::files::DAEMON_LOCK))?;
    // Made now and not held: a start that fails for a full disk could not make it then. Where it
    // cannot be made now, that start says so.
    let _ = ensure_private_file(&dirs.data, Path::new(brain_index::files::START_RETRY_LOCK));
    // A dead daemon's socket, beside this lock, reads as a daemon too busy to answer for as long as
    // this one serves no models: through the wait for another writer, and a start that fails.
    let _ = ipc::clear(&dirs.data, ipc::INFER);
    // An update restarts the daemon, which is when an installed plugin learns the new release.
    // An editor can take seconds to answer, so this comes after the lock a daemon is known by.
    if let Err(e) = plugin::refresh(dirs) {
        eprintln!(
            "{}",
            terminal(&format!("an editor plugin was not updated: {e:#}"))
        );
    }
    // An earlier release's login item runs this in the background, where a busy Mac barely lets
    // it run.
    if brain_platform::service::SUPPORTED {
        let said = match crate::cli::launchctl().and_then(|agent| Ok(agent.raise_priority()?)) {
            Ok(false) => None,
            Ok(true) => Some("brain runs at normal priority from your next login".into()),
            Err(e) => Some(format!("the login item was left as it is: {e:#}")),
        };
        if let Some(said) = said {
            eprintln!("{}", terminal(&said));
        }
    }
    // Started once, so they outlive a change of notes folder and a missing drive.
    // Only now: a launch file of a daemon still running is that daemon's.
    web::clear_launch_files(&dirs.data);
    let (host, control) = start_views(dirs, &clock, CONTROL_TIMEOUT);
    let mut failing = Failing::new();
    // A `brain init` over another folder ends one service and starts the next on that vault.
    let next = loop {
        let update = || update_self(dirs, &*clock, &releases).ok().flatten();
        if let Some(said) = wait_for_config(dirs, &mut failing, update, || {
            std::thread::sleep(CONFIG_EVERY)
        }) {
            break said;
        }
        if let Some(said) = serve(dirs, &clock, &releases, &mut failing)? {
            break said;
        }
    };
    eprintln!("{next}; starting it");
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let started = hand_over(host, control, failing, daemon, || {
        process::replace(&exe, &args)
    });
    Err(anyhow::Error::new(started).context(format!("starting {}", exe.display())))
}

/// Lets go of the control endpoint, the host, `start-retry.lock` and `daemon.lock`, in that order,
/// then calls `start`: on Windows the next release runs as a child of this process, and anything
/// still held would block it.
fn hand_over<T>(
    host: Option<web::Host>,
    control: Option<Control>,
    failing: Failing,
    daemon: Lock,
    start: impl FnOnce() -> T,
) -> T {
    // First, so nobody is given the port of a host that has closed.
    drop(control);
    drop(host);
    // The next release may need its lock for a start of its own.
    drop(failing);
    // Last: a daemon waiting for it binds the endpoint next, which must find this one's gone.
    drop(daemon);
    start()
}

/// The lock at `path`, said to be waited for when another process holds it.
fn wait_for(path: &Path) -> anyhow::Result<Lock> {
    if let Some(lock) = Lock::try_acquire(path)? {
        return Ok(lock);
    }
    eprintln!("waiting for another brain writer to finish");
    Ok(Lock::acquire(path)?)
}

/// Writes this process's id to `daemon.up`: what `brain take-over` takes to say the daemon has
/// started.
fn say_up(dirs: &Dirs) {
    report(
        write_atomic_unsynced(
            &dirs.data,
            Path::new(brain_index::files::DAEMON_UP),
            std::process::id().to_string().as_bytes(),
            Privacy::Private,
        )
        .map_err(Into::into),
    );
}

/// Returns once there is a config, or one that cannot be read, which `serve` says; or with what to
/// say of an update installed meanwhile, looked for once a day as `serve` does. No
/// `writer.lock` is held meanwhile, so a `brain setup` in a terminal builds the index itself, and a
/// config it writes during an update is found by the release that update starts. With no config
/// there is no start to make, so none that failed is held on to. `update` installs one, and `pause`
/// is what goes by between two looks for a config.
fn wait_for_config(
    dirs: &Dirs,
    failing: &mut Failing,
    mut update: impl FnMut() -> Option<String>,
    mut pause: impl FnMut(),
) -> Option<String> {
    let mut said = false;
    let mut last_update: Option<Instant> = None;
    while matches!(Config::find(dirs), Ok(None)) {
        if !said {
            failing.over(dirs);
            eprintln!("waiting for setup: `brain setup` chooses your notes folder");
            // There is no store to open yet.
            say_up(dirs);
            said = true;
        }
        if last_update.is_none_or(|t| t.elapsed() >= UPDATE_EVERY) {
            last_update = Some(Instant::now());
            if let Some(v) = update() {
                return Some(v);
            }
        }
        pause();
    }
    None
}

/// The web host and the control endpoint. Neither stops the daemon: views are off, and why is
/// logged and answered over the endpoint, or the endpoint is missing and that is logged. Each
/// client of the endpoint has `each` for its message and answer.
fn start_views(
    dirs: &Dirs,
    clock: &Arc<dyn Clock>,
    each: Duration,
) -> (Option<web::Host>, Option<Control>) {
    // In this process alone, so every session ends with it.
    let store = Arc::new(web::Store::new(Arc::clone(clock)));
    let host = listen().and_then(|listener| {
        web::serve(
            listener,
            web::table(&store),
            web::sessions(&store),
            web::Limits::default(),
        )
    });
    let views = match &host {
        Ok(host) => Views::On(host.port()),
        Err(e) => {
            let why = format!("the web host could not listen: {e}");
            eprintln!("{}", terminal(&format!("views are off: {why}")));
            Views::Off(why)
        }
    };
    let launcher = web::Launcher {
        views,
        store,
        data: dirs.data.clone(),
    };
    match Control::start(&dirs.data, launcher, each) {
        Ok(control) => (host.ok(), Some(control)),
        Err(e) => {
            // Nobody could learn the web host's port, so it is stopped too: before that is said.
            let stopped = if host.is_ok() {
                "; the web host is stopped too"
            } else {
                ""
            };
            drop(host);
            eprintln!(
                "{}",
                terminal(&format!("the control endpoint did not start: {e}{stopped}"))
            );
            (None, None)
        }
    }
}

fn listen() -> io::Result<std::net::TcpListener> {
    if brain_platform::debug::var("BRAIN_TEST_NO_LISTEN").is_some() {
        return Err(io::Error::other("a test asked for no listener"));
    }
    brain_platform::web::listen()
}

/// The control endpoint: the daemon binds it, and `brain::web` answers each message.
struct Control {
    data: PathBuf,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
    /// How long its thread has to end when this is dropped.
    ends_within: Duration,
}

impl Control {
    fn start(data: &Path, launcher: web::Launcher, each: Duration) -> io::Result<Control> {
        let server = ipc::Server::bind(data, ipc::CONTROL)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let accepting = std::thread::Builder::new()
            .name("control".into())
            .spawn(move || {
                while !stopping.load(Ordering::SeqCst) {
                    let Ok(mut stream) = server.accept() else {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    };
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    // One client at a time.
                    let limit = ipc::Stream::set_io_timeout;
                    let _ = one_client(&mut stream, &launcher, each, |_| Instant::now(), limit);
                }
                // The server is dropped here, which takes its socket away.
            })?;
        Ok(Control {
            data: data.to_path_buf(),
            stop,
            accepting: Some(accepting),
            ends_within: web::THREAD_END,
        })
    }
}

/// Reads a client's message and answers it. The two have one deadline, `each` from now, so no
/// client keeps the endpoint: before every read and the answer, `limit` holds the stream to what is
/// left of it, and once none is the client is let go. `now` is the time on the client's clock.
fn one_client<S: Read + io::Write>(
    stream: &mut S,
    launcher: &web::Launcher,
    each: Duration,
    now: impl Fn(&S) -> Instant,
    limit: impl Fn(&S, Duration) -> io::Result<()>,
) -> io::Result<()> {
    let deadline = now(stream) + each;
    let hold = |stream: &S| {
        let left = deadline.saturating_duration_since(now(stream));
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        limit(stream, left)
    };
    let asked = read_control(stream, hold)?;
    hold(stream)?;
    ipc::write_frame(stream, &web::answer_control(&asked, launcher))
}

/// One control message, refused from its length past `CONTROL_MAX`. `hold` is asked before every
/// read: it holds the read to what is left of the client's time, or fails once none is.
fn read_control<S: Read>(
    stream: &mut S,
    hold: impl Fn(&S) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    read_held(stream, &mut len, &hold)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > CONTROL_MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = vec![0u8; len];
    read_held(stream, &mut message, &hold)?;
    Ok(message)
}

fn read_held<S: Read>(
    stream: &mut S,
    buf: &mut [u8],
    hold: impl Fn(&S) -> io::Result<()>,
) -> io::Result<()> {
    let mut got = 0;
    while got < buf.len() {
        hold(stream)?;
        match stream.read(&mut buf[got..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accepting) = self.accepting.take() {
            // The loop waits for a client: be one until it has seen the stop. One that cannot be
            // reached, its socket taken away, is let go: it holds nothing the next release needs,
            // and its server, when it ends, removes only a published name that is still its own.
            let wait = Duration::from_millis(100);
            web::end_thread(accepting, "the control endpoint", self.ends_within, || {
                let _ = ipc::connect(&self.data, ipc::CONTROL, wait, wait);
            });
        }
    }
}

/// Runs the chat reader beside brain, when one is installed there. A failure to start its thread
/// is said and costs the daemon nothing else.
fn chats(dirs: &Dirs) -> Option<brain_chats::supervise::Supervisor> {
    // macOS names the link brain was started through, and the reader is beside the real file.
    std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .and_then(|exe| {
            let name = format!("brain-whatsapp{}", std::env::consts::EXE_SUFFIX);
            // The reader is another process, so it is given the folder whole.
            let data = std::path::absolute(&dirs.data)?;
            brain_chats::supervise::Supervisor::spawn(data, exe.with_file_name(name))
        })
        .inspect_err(|e| eprintln!("brain: the chat reader could not be run: {e}"))
        .ok()
}

/// The daemon's work, holding the writer lock and the vault watcher, which it lets go of when it
/// returns: with what to say of the release to run now, or with nothing when the config names
/// another vault. Between the tries of a start that fails it lets go of the writer lock too, and `failing` says
/// so.
fn serve(
    dirs: &Dirs,
    clock: &Arc<dyn Clock>,
    releases: &Releases,
    failing: &mut Failing,
) -> anyhow::Result<Option<String>> {
    let mut writer = match failing.writer(dirs, &**clock, releases) {
        Ok(lock) => Some(lock),
        Err(v) => return Ok(Some(v)),
    };
    // Held until this returns, before the daemon's lock goes, so no two daemons run a reader. A
    // start that fails keeps it: the one reader reads on, and it needs no record of the notes.
    let _chats = chats(dirs);
    // A vault on a disk not yet mounted at login is waited for, not exited on, so launchd never
    // restarts the daemon into the same failure every few seconds.
    let root = Config::load(dirs)?.vault;
    let mut missing = HashSet::new();
    // While this waits it holds the lock a `brain init` in the folder's new place would need to take
    // up an earlier release's record, so this takes it up. One it cannot take is said, and still
    // waited with: the folder's return, or brain's next start, tries again.
    let mut away = format!("the notes folder {} is not there", root.display());
    if !is_folder(&root)
        && let Err(e) = writer_record(dirs, clock.now())
    {
        eprintln!("{}", terminal(&format!("{e:#}")));
        away = format!("{away}; and {e:#}");
    }
    // Whether the wait ended at a link, which is refused when it is opened.
    let mut link = false;
    while !is_folder(&root) {
        // Nothing runs until the folder is back, so nothing is left for this daemon meanwhile.
        failing.failed(dirs, &away);
        // Where the folder was: a link left there is not resolved, or the folder it leads to
        // would be the one already known.
        let known = match (root.parent(), root.file_name()) {
            (Some(parent), Some(name)) => resolved(parent).join(name),
            _ => root.clone(),
        };
        if another_vault(dirs, &root) || seek(dirs, &root, &known, &mut missing) {
            return Ok(None);
        }
        // A link brain cannot follow is the person's to sort out, and opening it says how.
        if root.is_dir() {
            link = true;
            break;
        }
        let put_in = releases.put_in();
        if let Some(said) = put_in.or_else(|| failing.update(dirs, &**clock, releases)) {
            return Ok(Some(said));
        }
        std::thread::sleep(RETRY);
    }
    let mut watch = FedWatch::new();
    // The writer's start upgrades the record. One that fails is tried again rather than exited on:
    // only macOS restarts the daemon, and only a running one takes the release that mends it.
    let (vault, mut idx) = loop {
        if writer.is_none() {
            writer = match failing.writer(dirs, &**clock, releases) {
                Ok(lock) => Some(lock),
                Err(v) => return Ok(Some(v)),
            };
            // Another folder named through the sleep and that wait is not started over the old one.
            // One that moved is found as it is opened.
            if another_vault(dirs, &root) {
                return Ok(None);
            }
        }
        wait_at_gate("BRAIN_TEST_OPEN_GATE");
        let vault = match Vault::open(&root) {
            // Moved while this started, a link left where it was too: the wait above finds it, and
            // ends at a link it cannot follow, which is then refused here.
            Err(_) if !root.is_dir() || (!link && !is_folder(&root)) => return Ok(None),
            vault => vault?,
        };
        wait_at_gate("BRAIN_TEST_START_GATE");
        let e = match writer_index(dirs, &vault, clock.now()) {
            Ok(idx) => break (vault, idx),
            Err(e) => e,
        };
        // Before the writer's lock goes, and before any wait: no look finds a daemon that serves.
        failing.failed(dirs, &format!("{e:#}"));
        // Until the next try, so another writer takes the start and says why it fails, and no
        // reader is told one is at work. The daemon's own lock stays: its host and endpoint are
        // served under it, and `brain take-over` finds the daemon by it.
        drop(writer.take());
        // Moved, a link left where it was too, or another folder named: the next look finds it.
        if !is_folder(&root) || another_vault(dirs, &root) {
            return Ok(None);
        }
        if let Some(said) = failing.wait(dirs, &**clock, releases, &e) {
            return Ok(Some(said));
        }
    };
    failing.over(dirs);
    let mut last_update = failing.answered;
    let (provider, reranker) = load_models();
    // Not before the store is open.
    say_up(dirs);
    // Every session on this computer asks these two models, so none loads its own. Served until
    // this returns, which is before the daemon lock is let go.
    // One slot for the host and the rechecks, so both score on whatever scores best now.
    // Kept from one recheck to the next, so each asks the cross-encoder only for what is new.
    let scores = Arc::new(Mutex::new(Scores::default()));
    let reranker = reranker.map(|(scorer, workers)| {
        let held = Arc::clone(&scores);
        let rebuild = Box::new(move || {
            let first = build_reranker(workers)?;
            forget_held(&held);
            Ok(first)
        });
        (Arc::new(Swappable::new(scorer, rebuild)), workers)
    });
    let stop_core_ml = StopOnDrop::default();
    let host = match (&provider, &reranker) {
        (Some(embedder), Some((slot, workers))) => InferHost::start(
            &dirs.data,
            Arc::clone(embedder),
            Arc::clone(slot) as Arc<dyn Reranker>,
            *workers,
            Limits::default(),
        )
        .inspect_err(|e| {
            eprintln!(
                "{}",
                terminal(&format!("sessions load their own models: {e:#}"))
            )
        })
        .ok()
        .inspect(|host| {
            start_core_ml(
                dirs,
                Arc::clone(slot),
                host.interactive_rerank_waiting(),
                Arc::clone(&stop_core_ml.0),
                Arc::clone(&scores),
            )
        }),
        _ => None,
    };
    let mut passes = 0u64;
    let mut due = true;
    // When the last pass missed a note or failed.
    let mut missed = None;
    let mut embedding = false;
    let mut heard = false;
    let mut changed = false;
    let mut last_recheck: Option<Instant> = None;
    let mut rechecking: Option<JoinHandle<()>> = None;
    let recheck_every = test_ms("BRAIN_TEST_RECHECK_EVERY_MS").unwrap_or(RECHECK_EVERY);
    let mut last_slips: Option<Instant> = None;
    let mut slipping: Option<JoinHandle<()>> = None;
    let slips_every = test_ms("BRAIN_TEST_SLIPS_EVERY_MS").unwrap_or(slips::EVERY);
    let mut last_send: Option<Instant> = None;
    let mut last_follow: Option<Instant> = None;
    let mut follow_said = None;
    let mut trimmer = Trimmer::default();
    let mut trim_said = None;
    let mut hours = hours_cmd::Turn::default();
    let mut hours_said = None;
    let send_every = test_ms("BRAIN_TEST_SEND_EVERY_MS").unwrap_or(SEND_EVERY);
    let bridge_every = test_ms("BRAIN_TEST_BRIDGE_EVERY_MS").unwrap_or(BRIDGE_EVERY);
    let mut last_bridge: Option<Instant> = None;
    let mut bridging: Option<JoinHandle<Option<String>>> = None;
    let mut bridge_said = None;
    let mut mark_said = None;
    let mut next_sessions = Instant::now();
    let sessions_said = SaidOnce::default();
    let mut sessions_read = Beside::default();
    // Wall clock decides what is due; this is only how often to look, so a sleep makes a post
    // late by at most one look once the machine wakes.
    let scheduled_every = test_ms("BRAIN_TEST_SCHEDULED_EVERY_MS").unwrap_or(SCHEDULED_EVERY);
    let mut next_scheduled = Instant::now();
    let mut posting: Option<JoinHandle<Option<String>>> = None;
    let mut sweeping: Option<JoinHandle<Said>> = None;
    let mut next = Instant::now();
    let mut last_request: Option<Instant> = None;
    let mut asking = None;
    say_unanswered(dirs, clock.now());
    let mut naming = names_seen::Turn::default();
    // The next pass is the routine one, and nothing has asked for it sooner.
    let mut routine = false;
    let mut took_before = Duration::ZERO;
    let mut ear = Ear::new(Instant::now());
    // When a pass last did what follows it, and what the last pass found owed a purge.
    let mut tidied = Instant::now();
    let mut owed = Vec::new();
    let retries_every = test_ms("BRAIN_TEST_RETRIES_EVERY_MS").unwrap_or(BACKSTOP);
    let mut rekeyed = false;
    // A doubt may be left by an earlier daemon, so the first pass that goes through takes it back.
    let mut doubted = true;
    loop {
        told("turn");
        let mut events = Vec::new();
        if another_vault(dirs, &root) {
            return Ok(None);
        }
        // Before any pass: a folder that moved is followed, not read as gone.
        let away = !is_folder(&vault.root);
        if away {
            if seek(dirs, &root, &vault.root, &mut missing) {
                return Ok(None);
            }
        } else if !missing.is_empty() {
            // Back from away: some systems report nothing of the return, and their watch went
            // with the folder.
            missing.clear();
            watch.close();
            due = true;
            routine = false;
        }
        let polled = last_request.is_none_or(|t: Instant| t.elapsed() >= requests_every());
        // A window says how many notes a folder holds, so a waiting request gets a pass of its
        // own first: a note saved a moment ago is counted.
        let request = polled
            && asking.is_none()
            && !(trimmer.is_asking() || hours.is_asking() || naming.is_asking())
            && share::waiting(dirs);
        due |= request;
        routine &= !request;
        if due {
            // The watch first, then the pass: what was saved before is found by the pass, what
            // comes after is heard by the watch.
            // Not while the folder is away: there is nothing to watch, and nothing to say of it.
            let was_open =
                !away && ear.ensure(&mut watch, |tx| open_watch(&vault.root, tx), Instant::now());
            let led_by_event = std::mem::take(&mut heard);
            let started = Instant::now();
            if routine {
                wait_at_gate("BRAIN_TEST_ROUTINE_GATE");
            }
            // A folder that is away is sought above and waited for: there is nothing to pass over.
            match (!away).then(|| pass(&mut idx, &vault, &**clock, &mut missed)) {
                None => next = Instant::now() + RETRY,
                Some(Ok(r)) => {
                    let took = started.elapsed();
                    if std::mem::take(&mut doubted) {
                        report(Store::open(&dirs.data).and_then(|s| s.withdraw(DOUBT)));
                    }
                    let found = r.found() > 0;
                    // A routine pass with nothing new is a look and no more, so what failed is
                    // tried again no sooner than every `BACKSTOP`.
                    let newly_owed = r.gone.iter().any(|id| !owed.contains(id));
                    owed.clone_from(&r.gone);
                    if found || !routine || newly_owed || tidied.elapsed() >= retries_every {
                        tidied = Instant::now();
                        forget(dirs, &r, clock.now());
                        embedding = provider.is_some();
                    }
                    if found || !routine {
                        passes += 1;
                        let unheard = if routine {
                            ", found before the watcher reported it"
                        } else {
                            ""
                        };
                        let said = format!("pass {passes}: {}{unheard}", summary(&r));
                        eprintln!("{}", terminal(&said));
                    }
                    if r.mark_problem != mark_said {
                        if let Some(problem) = &r.mark_problem {
                            eprintln!("{}", terminal(problem));
                        }
                        mark_said.clone_from(&r.mark_problem);
                    }
                    // Once, after a pass has found the vault's record; again while another
                    // command holds the ledger.
                    if !rekeyed {
                        rekeyed = import::rekey_if_free(dirs, &vault);
                    }
                    routine = r.removed == 0;
                    let before = std::mem::replace(&mut took_before, took);
                    let usual = test_ms("BRAIN_TEST_BACKSTOP_MS");
                    let wait = ear.wait(usual, took, before, Instant::now());
                    // And a pass comes when that falls due, however dear passes are.
                    let wait = wait.min(retries_every.saturating_sub(tidied.elapsed()));
                    next = Instant::now() + if routine { wait } else { RETRY };
                    // A pass found notes no event reported: the watch is dead or was slow. A new
                    // one costs nothing, and the pass after it, which is no routine one, finds
                    // what was saved while it opened.
                    if found && !led_by_event && was_open {
                        // A save made while the pass ran is found by it before its event is read,
                        // so what comes next says whether the watcher is deaf.
                        if cfg!(debug_assertions)
                            && std::env::var_os("BRAIN_TEST_WATCH_ERROR").is_some()
                        {
                            let error = notify::Error::generic("a watcher error");
                            watch.send(Err(vec![error]));
                        }
                        if !reports_within(JUDGED_AFTER, &vault.root, watch.reports(), &mut events)
                        {
                            let said = ear.miss(&vault.root, &events, &r, Instant::now());
                            eprintln!("{}", terminal(&said));
                            watch.close();
                            // `miss` took them in, and they are no word of the next watch.
                            count_watch_errors(dirs, &**clock, &events);
                            events.clear();
                            routine = false;
                            next = Instant::now();
                        }
                    }
                    changed |= r.added + r.changed + r.removed > 0;
                }
                Some(Err(e)) => {
                    passes += 1;
                    // A question only a person can answer goes to the next session as well, kept
                    // before it is said here so whoever reads the line finds it.
                    if let Some(Doubted(question)) = e.downcast_ref() {
                        doubted = true;
                        report(Store::open(&dirs.data).and_then(|s| s.raise(DOUBT, question)));
                    }
                    eprintln!("{}", terminal(&format!("pass {passes} failed: {e:#}")));
                    usage::count(&dirs.data, clock.today(), Event::ErrorIndex, None);
                    next = Instant::now() + RETRY;
                    routine = false;
                    // A vault folder that went away and came back is a new folder to the
                    // watcher on some systems; watching it again costs nothing when it is not.
                    watch.close();
                    embedding = provider.is_some();
                }
            }
            // At start and hourly; a pass comes at least every BACKSTOP, so the hour holds.
            if last_send.is_none_or(|t: Instant| t.elapsed() >= send_every) {
                last_send = Some(Instant::now());
                crate::push::sweep(&dirs.data, clock.now().into());
                if let Err(e) = brain_reflex::prune(&dirs.data, clock.now()) {
                    eprintln!("{}", terminal(&format!("pruning traces failed: {e:#}")));
                }
                // One a day: a copy already made today is kept as it is.
                if let Err(e) = brain_index::store::copy_today(&dirs.data, clock.today()) {
                    eprintln!("{}", terminal(&format!("{e:#}")));
                }
                match usage::send_due(dirs, &idx, &**clock) {
                    Ok(s) => eprintln!("{}", s.line()),
                    Err(e) => eprintln!("{}", terminal(&format!("usage: sending failed: {e:#}"))),
                }
            }
            // Not while a recheck runs: off Unix the old process waits on the new one, and the
            // recheck would run on beside it.
            if rechecking.as_ref().is_none_or(JoinHandle::is_finished)
                && last_update.is_none_or(|t: Instant| t.elapsed() >= UPDATE_EVERY)
            {
                last_update = Some(Instant::now());
                if let Ok(Some(said)) = update_self(dirs, &**clock, releases) {
                    return Ok(Some(said));
                }
            }
        }
        if last_follow.is_none_or(|t: Instant| t.elapsed() >= follow_every()) {
            last_follow = Some(Instant::now());
            let said = match follow_memory(dirs, &mut idx, &**clock, &mut missed) {
                Ok(Some(done)) => {
                    changed |= done.changed();
                    embedding |= done.changed() && provider.is_some();
                    let news = done.changed()
                        || !done.kept.is_empty()
                        || !done.skipped.is_empty()
                        || done.lost.is_some();
                    news.then(|| {
                        let mut said = format!("memory: {}", done.summary());
                        for path in &done.kept {
                            said.push_str(&format!("\nmemory: kept as it is: {path}"));
                        }
                        if let Some(why) = &done.lost {
                            said.push_str(&format!("\nmemory: {why}"));
                        }
                        said
                    })
                }
                Ok(None) => None,
                Err(e) => Some(format!("memory: {e:#}")),
            };
            // A folder that stays away is said once, not every minute.
            if said.is_some() && said != follow_said {
                eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
            }
            follow_said = said;
            let another = asking.is_some() || hours.is_asking() || naming.is_asking();
            let said = trimmer
                .turn(dirs, clock.now(), another)
                .unwrap_or_else(|e| Some(format!("memory trim: {e:#}")));
            if said.is_some() && said != trim_said {
                eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
            }
            trim_said = said;
            if bridging.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(pass) = bridging.take()
            {
                let said = pass
                    .join()
                    .unwrap_or_else(|_| Some("hours: the pass stopped part-way".into()));
                if said.is_some() && said != bridge_said {
                    eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
                }
                bridge_said = said;
            }
            if bridging.is_none()
                && last_bridge.is_none_or(|t: Instant| t.elapsed() >= bridge_every)
            {
                last_bridge = Some(Instant::now());
                bridging = Some(bridge(dirs, &vault.root, clock.clone()));
            }
            // Not while a pass runs: it holds the store an answer is written to, and an answer
            // taken from its window and not kept would be asked for again.
            if bridging.is_none() {
                let another = asking.is_some() || trimmer.is_asking() || naming.is_asking();
                let said = hours.turn(dirs, another).err().map(|e| format!("{e:#}"));
                if said.is_some() && said != hours_said {
                    eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
                }
                hours_said = said;
                told("follow");
            }
        }
        if polled {
            last_request = Some(Instant::now());
            // A request left since the look above waits for the next poll, and its pass.
            let opened = trimmer.is_asking() || hours.is_asking() || naming.is_asking();
            if (request && !opened) || asking.is_some() {
                share_turn(dirs, &vault, &idx, clock.now(), &mut asking);
            }
            let another = asking.is_some() || trimmer.is_asking() || hours.is_asking();
            naming.turn(dirs, another);
            let open = [
                asking.is_some(),
                trimmer.is_asking(),
                hours.is_asking(),
                naming.is_asking(),
            ];
            told(&format!(
                "poll, {} open",
                open.iter().filter(|o| **o).count()
            ));
        }
        if sessions_read
            .0
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(read) = sessions_read.0.take()
        {
            // One that stopped part-way waits as a routine one does.
            next_sessions = read.join().unwrap_or_else(|_| {
                sessions_said.say("sessions: the reading stopped part-way".into());
                Instant::now() + sessions_every()
            });
        }
        if sessions_read.0.is_none() && Instant::now() >= next_sessions {
            let said = sessions_said.clone();
            sessions_read.0 = Some(sessions_beside(dirs, clock.clone(), said));
        }
        // One batch a turn, so a save made during a long first embed waits for one batch only.
        if embedding && let Some(p) = &provider {
            // A person's search is waiting on the embedder: it goes first.
            if host
                .as_ref()
                .is_some_and(|h| h.interactive_embed_waiting().load(Ordering::Relaxed) > 0)
            {
                std::thread::sleep(YIELD);
            }
            embedding = match idx.embed_batch(&**p, EMBED_BATCH, clock.today()) {
                Ok(e) => {
                    if let Some(why) = &e.stopped {
                        eprintln!("{}", terminal(&format!("embedding stopped: {why}")));
                        usage::count(&dirs.data, clock.today(), Event::ErrorEmbed, None);
                    }
                    e.pending > 0 && e.stopped.is_none()
                }
                Err(e) => {
                    eprintln!("{}", terminal(&format!("embedding failed: {e:#}")));
                    usage::count(&dirs.data, clock.today(), Event::ErrorEmbed, None);
                    false
                }
            };
        }
        // Each recheck searches every open gap, so it waits for a pass that changed notes and for
        // their vectors, and runs at most once an hour, never once per save.
        if changed
            && !embedding
            && last_recheck.is_none_or(|t: Instant| t.elapsed() >= recheck_every)
            && rechecking.as_ref().is_none_or(JoinHandle::is_finished)
        {
            changed = false;
            last_recheck = Some(Instant::now());
            let (provider, clock, scores) = (provider.clone(), clock.clone(), scores.clone());
            let scorer = reranker
                .as_ref()
                .map(|(slot, _)| Arc::clone(slot) as Arc<dyn Reranker>);
            let waiting = host.as_ref().map(InferHost::interactive_rerank_waiting);
            rechecking = Some(recheck(
                &dirs.data, provider, scorer, waiting, clock, scores,
            ));
        }
        // While the vault is away too: a post due then is held with why.
        if Instant::now() >= next_scheduled {
            if posting.as_ref().is_none_or(JoinHandle::is_finished) {
                let said = posting.take().and_then(|p| p.join().ok());
                let said = said.unwrap_or_default();
                posting = Some(post_scheduled(dirs, &vault.root, clock.clone(), said));
            }
            next_scheduled = Instant::now() + scheduled_every;
            if !away && sweeping.as_ref().is_none_or(JoinHandle::is_finished) {
                let said = sweeping.take().and_then(|s| s.join().ok());
                let said = said.unwrap_or_default();
                sweeping = Some(sweep_answers(dirs, &vault.root, clock.clone(), said));
            }
        }
        if last_slips.is_none_or(|t: Instant| t.elapsed() >= slips_every)
            && slipping.as_ref().is_none_or(JoinHandle::is_finished)
        {
            last_slips = Some(Instant::now());
            slipping = Some(raise_slips(dirs, &vault.root, clock.clone()));
        }
        let wait = if embedding || !events.is_empty() {
            Duration::ZERO
        } else {
            // A tick still running is no reason to wake: the next starts only once it ends.
            let slipped = last_slips
                .filter(|_| slipping.as_ref().is_none_or(JoinHandle::is_finished))
                .map(|t| slips_every.saturating_sub(t.elapsed()));
            let followed = last_follow.map(|t| follow_every().saturating_sub(t.elapsed()));
            let asked = last_request.map(|t| requests_every().saturating_sub(t.elapsed()));
            // Nor is a reading of sessions, which the next poll for requests finds done.
            let sessions = sessions_read
                .0
                .is_none()
                .then(|| next_sessions.saturating_duration_since(Instant::now()));
            next.saturating_duration_since(Instant::now())
                .min(followed.unwrap_or_default())
                .min(asked.unwrap_or_default())
                .min(sessions.unwrap_or(Duration::MAX))
                .min(next_scheduled.saturating_duration_since(Instant::now()))
                .min(slipped.unwrap_or(Duration::MAX))
        };
        // `watch` holds the sender too, so the channel only ever times out.
        if let Ok(event) = watch.reports().recv_timeout(wait) {
            events.push(event);
        }
        take_queued(watch.reports(), &mut events);
        due = Instant::now() >= next;
        count_watch_errors(dirs, &**clock, &events);
        for event in &events {
            if ear.take_in(&vault.root, event, Instant::now()) {
                say(&woken_lines(event));
                due = true;
                heard = true;
                routine = false;
            }
        }
    }
}

/// Whether the config now names a notes folder other than `root`, said when it does.
fn another_vault(dirs: &Dirs, root: &Path) -> bool {
    // An unreadable config is a passing state, not another vault.
    let other = Config::load(dirs).is_ok_and(|c| c.vault != root);
    if other {
        eprintln!("the vault has changed; starting over on it");
    }
    other
}

/// Counts the watcher's own errors among `events`: once each, as the loop is done with them.
fn count_watch_errors(dirs: &Dirs, clock: &dyn Clock, events: &[DebounceEventResult]) {
    for _ in events.iter().filter(|event| event.is_err()) {
        usage::count(&dirs.data, clock.today(), Event::ErrorWatch, None);
    }
}

/// Every event waiting, onto `events`.
fn take_queued(rx: &Receiver<DebounceEventResult>, events: &mut Vec<DebounceEventResult>) {
    take_at_most(usize::MAX, rx, events);
}

/// The first `most` events waiting, onto `events`. A test can make the watch deaf, and then only
/// errors come.
fn take_at_most(
    most: usize,
    rx: &Receiver<DebounceEventResult>,
    events: &mut Vec<DebounceEventResult>,
) {
    events.extend(rx.try_iter().take(most));
    if deaf_watch() {
        events.retain(Result::is_err);
    }
}

/// The most of what the watcher has sent that `reports_within` reads between two looks at the time.
const MOST_QUEUED: usize = 1024;

/// Whether the watcher reports a save under `root` within `wait`. Returns as soon as it does. What
/// it sends goes onto `events`, and an error of its own is no report. What is queued when the time
/// is up still counts, up to `MOST_QUEUED`.
fn reports_within(
    wait: Duration,
    root: &Path,
    rx: &Receiver<DebounceEventResult>,
    events: &mut Vec<DebounceEventResult>,
) -> bool {
    let deadline = Instant::now() + wait;
    let time_left = || deadline.saturating_duration_since(Instant::now());
    // How many of `events` have been looked at. A deaf watch may have dropped some of them since.
    let mut seen = 0;
    loop {
        // Read before the queue is, so what was queued by the deadline is always read after it.
        let left = time_left();
        take_at_most(MOST_QUEUED, rx, events);
        let mut unseen = events.iter().skip(seen);
        if unseen.any(|e| e.is_ok() && matters(root, e)) {
            return true;
        }
        seen = events.len();
        if left.is_zero() {
            return false;
        }
        // Asked again, since the reading took some of it.
        match rx.recv_timeout(time_left()) {
            Ok(event) => events.push(event),
            // The next turn reads the queue once more: a report may have come as time ran out.
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// Raised when the daemon's loop ends, so the thread that loads Core ML starts nothing more.
#[derive(Default)]
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Where Core ML's files go, or nothing when this computer has no Core ML GPU or a setting keeps
/// the CPU pool. A debug build with the test embedder never has one, so no test downloads a model.
fn core_ml_root(
    dirs: &Dirs,
    env: Option<&str>,
    config: Option<&str>,
    test_build: bool,
    supported: bool,
) -> Option<PathBuf> {
    coreml::enabled(supported && !test_build, env, config).then(|| dirs.models.join("coreml"))
}

/// Starts the thread that moves the reranker onto Core ML where `core_ml_root` says. Searches are
/// answered by the pool until it swaps in, and a failure is said once. A compile already running
/// when the daemon ends is not interrupted.
fn start_core_ml(
    dirs: &Dirs,
    slot: Arc<Swappable>,
    searching: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    scores: Arc<Mutex<Scores>>,
) {
    let config = Config::load(dirs).ok().map(|c| c.rerank.backend);
    let Some(root) = core_ml_root(
        dirs,
        std::env::var("BRAIN_RERANK_BACKEND").ok().as_deref(),
        config.as_deref(),
        cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_EMBEDDER").is_some(),
        brain_platform::SUPPORTS_COREML,
    ) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("rerank-coreml".into())
        .spawn(move || {
            // The first compile takes a gigabyte for ten seconds: not while a search is asked.
            while searching.load(Ordering::SeqCst) > 0 && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(1));
            }
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match coreml::run(&slot, &root) {
                Ok(()) => forget_held(&scores),
                Err(e) => eprintln!(
                    "{}",
                    terminal(&format!("reranking stays on the CPU: {e:#}"))
                ),
            }
        });
}

/// What is held was scored by the other model, and is not the new one's to repeat.
fn forget_held(scores: &Mutex<Scores>) {
    scores
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .forget();
}

/// The reranker and how many workers it was loaded with.
type Scorer = (Arc<dyn Reranker>, usize);

/// How long background work waits for a person's request to the models.
const YIELD: Duration = Duration::from_millis(10);

/// The reranker the daemon holds. A debug build told to use the test embedder, with no ONNX
/// Runtime to load the model in, scores by shared words instead, so a test needs no model.
fn load_reranker() -> Option<Scorer> {
    let workers = if cfg!(debug_assertions)
        && std::env::var_os("BRAIN_TEST_EMBEDDER").is_some()
        && std::env::var_os("ORT_DYLIB_PATH").is_none()
    {
        1
    } else {
        rerank::host_workers()
    };
    build_reranker(workers)
        .map_err(|e| {
            eprintln!(
                "{}",
                terminal(&format!("reranking off, search is not judged: {e:#}"))
            )
        })
        .ok()
        .map(|scorer| (scorer, workers))
}

/// The reranker on the CPU with `workers` threads, or the test one that scores by shared words
/// where a debug build told to use the test embedder has no ONNX Runtime to load the model in.
fn build_reranker(workers: usize) -> anyhow::Result<Arc<dyn Reranker>> {
    if cfg!(debug_assertions)
        && std::env::var_os("BRAIN_TEST_EMBEDDER").is_some()
        && std::env::var_os("ORT_DYLIB_PATH").is_none()
    {
        return Ok(Arc::new(WordOverlap));
    }
    Ok(Arc::new(LocalReranker::load(workers)?))
}

/// The models the daemon serves with, each left out when it cannot be loaded.
fn load_models() -> (Option<Arc<dyn EmbeddingProvider>>, Option<Scorer>) {
    let provider = embed::load()
        .map_err(|e| {
            eprintln!(
                "{}",
                terminal(&format!(
                    "embeddings off, search uses words and links: {e:#}"
                ))
            )
        })
        .ok()
        .map(Arc::<dyn EmbeddingProvider>::from);
    (provider, load_reranker())
}

/// A watch of the notes folder at `root`, feeding `tx`.
fn open_watch(
    root: &Path,
    tx: mpsc::Sender<DebounceEventResult>,
) -> notify::Result<Debouncer<notify::RecommendedWatcher, NoCache>> {
    if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_NO_WATCHER").is_some() {
        return Err(notify::Error::generic("a watcher that cannot be made"));
    }
    // The default file-id cache walks the tree following links; the daemon needs no rename
    // pairing, so it keeps none, and the watcher itself follows no link, as the vault walk does not.
    let config = notify_debouncer_full::Config::default()
        .with_timeout(DEBOUNCE)
        .with_notify_config(
            notify::Config::default()
                .with_event_kinds(EventKindMask::CORE)
                .with_follow_symlinks(false),
        );
    let heard = move |result: DebounceEventResult| {
        let lines = heard_lines(&result);
        // Said once sent, so a test that reads the line knows the loop has the report. A watch
        // that was closed has no one to send to.
        if tx.send(result).is_ok() {
            say(&lines);
        }
    };
    let mut watcher = notify_debouncer_full::new_debouncer_opt::<_, notify::RecommendedWatcher, _>(
        config, heard, NoCache,
    )?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

// What a test asks a debug build to say of its watcher. A release build says nothing, and holds
// none of the words.

/// One line for each path of each event in `result`, whether or not it matters, with how long the
/// debouncer held it.
#[cfg(debug_assertions)]
fn heard_lines(result: &DebounceEventResult) -> Vec<String> {
    if std::env::var_os("BRAIN_TEST_SAY_REPORTS").is_none() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for event in result.iter().flatten() {
        let held = event.time.elapsed().as_millis();
        for path in &event.paths {
            lines.push(format!("reported after {held} ms: {}", path.display()));
        }
    }
    lines
}

/// One line for a report the loop woke for: how long after the debouncer first had it, and every
/// path in it, whether or not that path matters.
#[cfg(debug_assertions)]
fn woken_lines(result: &DebounceEventResult) -> Vec<String> {
    if std::env::var_os("BRAIN_TEST_SAY_REPORTS").is_none() {
        return Vec::new();
    }
    let events: Vec<_> = result.iter().flatten().collect();
    let waited = events.iter().map(|e| e.time.elapsed().as_millis()).max();
    let paths: Vec<String> = events
        .iter()
        .flat_map(|e| &e.paths)
        .map(|p| p.display().to_string())
        .collect();
    waited
        .map(|ms| format!("woken after {ms} ms by {}", paths.join(" | ")))
        .into_iter()
        .collect()
}

#[cfg(not(debug_assertions))]
fn heard_lines(_: &DebounceEventResult) -> Vec<String> {
    Vec::new()
}

#[cfg(not(debug_assertions))]
fn woken_lines(_: &DebounceEventResult) -> Vec<String> {
    Vec::new()
}

fn say(lines: &[String]) {
    for line in lines {
        eprintln!("{}", terminal(line));
    }
}

/// One pass of hours' bridge beside the daemon's loop, on its own read of the notes folder: over
/// weeks of segments it takes a minute, and every save would wait for it. What it gives back is
/// what of the pass needs someone.
fn bridge(dirs: &Dirs, root: &Path, clock: Arc<dyn Clock>) -> JoinHandle<Option<String>> {
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        let passed =
            Vault::open(&root).and_then(|vault| hours_bridge::pass(&dirs, &vault, clock.now()));
        match passed {
            Ok(passed) => passed.trouble(),
            Err(e) => Some(format!("hours: {e:#}")),
        }
    })
}

/// Searches the open gaps again beside the daemon's loop, on its own read of the index: each is a
/// reranked search, and a few hundred in turn would keep every save waiting for minutes.
fn recheck(
    data: &Path,
    provider: Option<Arc<dyn EmbeddingProvider>>,
    reranker: Option<Arc<dyn Reranker>>,
    waiting: Option<Arc<AtomicUsize>>,
    clock: Arc<dyn Clock>,
    scores: Arc<Mutex<Scores>>,
) -> JoinHandle<()> {
    let data = data.to_path_buf();
    std::thread::spawn(move || {
        give_way("recheck");
        // Taken out and put back, as only one recheck runs at a time: the lock is never held
        // across one, so a recheck that panics loses the memory and no more.
        let mut told = scores.lock().unwrap().take();
        let before = told.pairs_scored();
        let filled = Index::open(&data).and_then(|idx| {
            let activity = Activity::open(&data)?;
            let interactive = || {
                waiting
                    .as_ref()
                    .is_some_and(|w| w.load(Ordering::Relaxed) > 0)
            };
            gaps::recheck(
                &idx,
                &activity,
                provider.as_deref(),
                reranker.as_deref(),
                &*clock,
                &mut told,
                &interactive,
            )
        });
        let scored = told.pairs_scored() - before;
        scores.lock().unwrap().restore(told);
        match filled {
            Ok(n) => eprintln!("recheck: {n} gaps filled, {scored} pairs scored"),
            Err(e) => eprintln!("{}", terminal(&format!("recheck failed: {e:#}"))),
        }
    })
}

/// One look for held room posts that are due, beside the daemon's loop: under a room guard it
/// reads the client records, which no save should wait on. What failed as a whole is said once and
/// returned; a post that fails is said by `scheduled::fire` itself.
fn post_scheduled(
    dirs: &Dirs,
    root: &Path,
    clock: Arc<dyn Clock>,
    said: Option<String>,
) -> JoinHandle<Option<String>> {
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        brain_platform::fs::wait_at_gate("BRAIN_TEST_POSTING_GATE");
        let fired = Config::load(&dirs).and_then(|config| {
            scheduled::fire(
                &dirs.data,
                &root,
                &config,
                clock.now(),
                &jiff::tz::TimeZone::system(),
            )
        });
        match fired {
            Ok(0) => None,
            Ok(n) => {
                eprintln!("scheduled posts: {n} posted");
                None
            }
            Err(e) => {
                let why = Some(format!("scheduled posts: {e:#}"));
                if why != said {
                    eprintln!("{}", terminal(why.as_deref().unwrap_or_default()));
                }
                why
            }
        }
    })
}

/// What the sweeps for answers have said, so what stays wrong is said once.
#[derive(Default)]
struct Said {
    /// Each node whose close was refused, and the state it was then in.
    refused: HashMap<String, String>,
    /// What the last sweep could not read.
    unread: HashSet<String>,
}

/// Closes each node whose answer is posted, beside the daemon's loop: it reads every room a node
/// waits in, which no save should wait on.
fn sweep_answers(
    dirs: &Dirs,
    root: &Path,
    clock: Arc<dyn Clock>,
    mut said: Said,
) -> JoinHandle<Said> {
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        let unread = match close_answered(&dirs, &root, &*clock, &mut said.refused) {
            Ok(unread) => unread,
            // A folder that is away is waited for, and said once, by the loop.
            Err(_) if !is_folder(&root) => return said,
            Err(e) => [format!("{e:#}")].into(),
        };
        for why in unread.difference(&said.unread) {
            eprintln!("{}", terminal(&format!("answers: {why}")));
        }
        said.unread = unread;
        said
    })
}

/// One sweep; gives each room and post that could not be read, with why.
fn close_answered(
    dirs: &Dirs,
    root: &Path,
    clock: &dyn Clock,
    refused: &mut HashMap<String, String>,
) -> anyhow::Result<HashSet<String>> {
    let vault = Vault::open(root)?;
    let rooms = VaultRooms {
        vault: &vault,
        unread: RefCell::default(),
    };
    let mut work = Work::open_in(&dirs.data)?;
    let now_ms = clock.now().as_millisecond();
    let swept = sweep(work.conn(), &rooms, now_ms)?;
    for (node, close) in swept.closes {
        match close {
            Ok(done) => {
                refused.remove(&node);
                for post in done.cancel_follow_ups {
                    if let Err(e) = scheduled::cancel(&dirs.data, root, &post) {
                        let said = format!("answers: the follow-up {post} is not cancelled: {e:#}");
                        eprintln!("{}", terminal(&said));
                    }
                }
            }
            // Someone else changed the node while its room was read; the next sweep reads anew.
            Err(WriteError::Stale { .. }) => {}
            Err(why) => {
                let now = show(work.conn(), &node, now_ms).ok().flatten();
                let state = now.map(|view| view.node.state).unwrap_or_default();
                if refused.get(&node) != Some(&state) {
                    let said = format!("answers: {node} stays open: {why}");
                    eprintln!("{}", terminal(&said));
                    refused.insert(node, state);
                }
            }
        }
    }
    let mut unread = rooms.unread.into_inner();
    let shut = swept.unread.into_iter();
    unread.extend(shut.map(|(room, why)| format!("room {room}: {why:#}")));
    Ok(unread)
}

/// The rooms of the vault, for the sweep.
struct VaultRooms<'a> {
    vault: &'a Vault,
    /// Each post that could not be read, and why.
    unread: RefCell<HashSet<String>>,
}

impl RoomPosts for VaultRooms<'_> {
    fn posts_since(&self, room: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>> {
        room::check_room(room)?;
        let from = jiff::Timestamp::from_second(since_s)?;
        let posts = room::posts_since(self.vault, room, from)?.into_iter();
        Ok(posts
            .filter_map(|p| match p.read {
                Ok(m) => Some(RoomPost {
                    uuid: m.id,
                    author: m.author,
                    text: m.body,
                    // The time the room is read by; a file with none is no post.
                    at_s: posted_at(&p.file)?.as_second(),
                    copy_of: m.copy_of,
                }),
                Err(why) => {
                    let said = format!("{}: {why}", p.rel);
                    self.unread.borrow_mut().insert(said);
                    None
                }
            })
            .collect())
    }
}

/// Raises the asks nobody was shown beside the daemon's loop: a tick reads a week of rooms and
/// every reader's seen sets, which no save should wait on.
fn raise_slips(dirs: &Dirs, root: &Path, clock: Arc<dyn Clock>) -> JoinHandle<()> {
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        let raised = Vault::open(&root).and_then(|vault| {
            let config = Config::load(&dirs)?;
            slips::tick(&dirs.data, &vault, &config, clock.now())
        });
        match raised {
            Ok(0) => {}
            Ok(n) => eprintln!("unread asks: {n} posted"),
            // A folder that is away is waited for, and said once, by the loop.
            Err(_) if !is_folder(&root) => {}
            Err(e) => eprintln!("{}", terminal(&format!("unread asks failed: {e:#}"))),
        }
    })
}

/// One look for a notes folder that is no longer at `known`, which the config names as
/// `configured`: true when brain followed it. Each thing there is to say is said once in `said`.
fn seek(dirs: &Dirs, configured: &Path, known: &Path, said: &mut HashSet<String>) -> bool {
    // What failed is what is said once: its cause may name a temporary file of its own each try.
    let (what, line) = match follow(dirs, configured, known) {
        Ok(true) => return true,
        Ok(false) => {
            let line = format!(
                "no vault at {} yet; waiting for it; if you moved it to another disk, run \
                 `brain init` in the new place",
                configured.display()
            );
            (line.clone(), line)
        }
        Err(e) => (e.to_string(), format!("{e:#}")),
    };
    if said.insert(what) {
        eprintln!("{}", terminal(&line));
    }
    false
}

/// Finds the folder that was at `known` by its identity, and follows it when it may.
fn follow(dirs: &Dirs, configured: &Path, known: &Path) -> anyhow::Result<bool> {
    let store = match Store::open(&dirs.data) {
        Err(e) if e.is::<Updating>() => return Ok(false),
        store => store?,
    };
    let Some(vault) = store.vault_id(known)? else {
        return Ok(false);
    };
    let Some(identity) = store.vault_identity(&vault)? else {
        return Ok(false);
    };
    let found = identity
        .parse::<DirId>()
        .ok()
        .and_then(|held| held.resolve());
    let Some(found) = followable(&vault, known, found)? else {
        return Ok(false);
    };
    settle(dirs, &vault, configured, known, &found, &identity)?;
    Ok(true)
}

/// `found`, when brain may follow the notes folder of the vault `vault` there from `root`: a
/// folder, not `root` itself, with no `.brain` or this vault's. One in a Trash is refused by name.
fn followable(vault: &str, root: &Path, found: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {
    let trashed = |f: &Path| {
        f.components()
            .any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes")
    };
    let Some(found) = found.filter(|f| f != root) else {
        return Ok(None);
    };
    anyhow::ensure!(
        !trashed(&found),
        "your notes folder is in the Trash, so brain did not follow it; waiting for it to come back"
    );
    let why = match mark::read(&found) {
        Ok(None) => return Ok(Some(found)),
        Ok(Some(m)) if m.id.to_string() == vault => return Ok(Some(found)),
        Ok(Some(_)) => "its .brain names another vault".to_string(),
        Err(e) => e.to_string(),
    };
    anyhow::bail!(
        "your notes folder is now at {}, but {why}, so brain did not follow it",
        found.display()
    )
}

/// Keeps the vault `vault` as followed from `from` to `to`: the record first, then the config,
/// then the notice, so no notice says a move that did not finish. A config that no longer names
/// `configured` is someone's newer choice and is left alone.
fn settle(
    dirs: &Dirs,
    vault: &str,
    configured: &Path,
    from: &Path,
    to: &Path,
    identity: &str,
) -> anyhow::Result<()> {
    let store = Store::open(&dirs.data)?;
    // The identity it was found by, not whatever is at `to` by now.
    store.follow_to(vault, to, identity)?;
    let mut followed = false;
    Config::edit(dirs, |c| {
        followed = c.vault == configured;
        if followed {
            c.move_vault(to);
        }
    })
    .context("brain could not write the new folder to its config")?;
    if followed {
        // Quoted, since a folder's name must not read as brain's words.
        let notice = format!("your notes folder moved from {from:?} to {to:?}; brain followed it");
        store.notify(MOVED, &notice)?;
        let said = format!(
            "your notes folder moved to {}; brain followed it",
            to.display()
        );
        eprintln!("{}", terminal(&said));
    }
    Ok(())
}

/// Says a failure to leave or take back a notice; it never stops a pass.
fn report(done: anyhow::Result<()>) {
    if let Err(e) = done {
        eprintln!(
            "{}",
            terminal(&format!("the notice could not be kept: {e:#}"))
        );
    }
}

/// Whether a batch of watcher events can change the index. The exact events an editor's save
/// makes differ by system and editor, so any `.md` path counts, and so does any creation, rename
/// or removal, which can bring or take a folder of notes (Windows reports a folder moved in as
/// one creation); nothing inside a hidden folder does.
fn matters(root: &Path, result: &DebounceEventResult) -> bool {
    matters_with(brain_note::floor::floors_enabled(), root, result)
}

/// `matters` with the gate given: a floor file's edit counts only while floors are on.
fn matters_with(floors: bool, root: &Path, result: &DebounceEventResult) -> bool {
    let Ok(events) = result else {
        return true;
    };
    events.iter().any(|e| event_matters(floors, root, e))
}

fn event_matters(floors: bool, root: &Path, e: &notify::Event) -> bool {
    e.need_rescan()
        || e.paths.iter().any(|p| {
            let Ok(rel) = p.strip_prefix(root) else {
                return true;
            };
            // A folder's floor file is the one hidden name that counts: it changes who may read.
            let floor = floors && p.file_name().is_some_and(|n| n == brain_note::floor::FILE);
            let shown = if floor {
                rel.parent().unwrap_or(rel)
            } else {
                rel
            };
            let hidden = shown
                .components()
                .any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('.')));
            !hidden
                && (floor
                    || p.extension().is_some_and(|x| x == "md")
                    || matches!(
                        e.kind,
                        EventKind::Create(_)
                            | EventKind::Modify(ModifyKind::Name(_))
                            | EventKind::Remove(_)
                    ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(path: &str) -> DebounceEventResult {
        use notify::event::{DataChange, ModifyKind};
        let event = notify::Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any)))
            .add_path(Path::new("/v").join(path));
        Ok(vec![notify_debouncer_full::DebouncedEvent::new(
            event,
            std::time::Instant::now(),
        )])
    }

    fn a_watcher_error() -> DebounceEventResult {
        Err(vec![notify::Error::generic("a watcher error")])
    }

    /// A temporary file has a new name at every try, and is no other cause for it.
    #[test]
    fn a_cause_that_names_a_new_temporary_file_is_said_once() {
        let line = |name: &str| format!("writing /data/{TEMP_PREFIX}{name}: disk full");
        let said = SaidOnce::default();
        for name in ["aB3x9Q", "Zz81kk", "0aaaaa"] {
            said.say_as(cause(&line(name)), &line(name));
        }
        assert_eq!(said.0.lock().unwrap().len(), 1);
        assert_ne!(cause("damaged notes"), cause("damaged hours"));
        assert_ne!(
            cause(&line("aB3x9Q")),
            cause(&line("aB3x9Q").replace("disk full", "denied"))
        );
    }

    /// A lock that could not be taken is tried for at the next failed start, and once a start goes
    /// through it is free and the same cause would be said again.
    #[test]
    fn a_failed_start_takes_its_lock_late_and_one_that_goes_through_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        create_dir_private(&dirs.data).unwrap();
        let lock = dirs.data.join(brain_index::files::START_RETRY_LOCK);
        // No file can be made where a folder is.
        create_dir_private(&lock).unwrap();
        let mut failing = Failing::new();
        failing.failed(&dirs, "a full disk");
        assert!(failing.lock.is_none());
        assert_eq!(failing.said.0.lock().unwrap().len(), 1);

        let name = Path::new(brain_index::files::START_RETRY_LOCK);
        rename_within(&dirs.data, name, Path::new("aside")).unwrap();
        failing.failed(&dirs, "a damaged file");
        assert!(Lock::is_held(&lock));
        assert_eq!(why_not_started(&dirs).unwrap(), "a damaged file");

        // Where the cause cannot be kept, no older one stands for it. No file is put over a folder.
        let why = dirs.data.join(brain_index::files::START_RETRY_WHY);
        remove(&why).unwrap();
        create_dir_private(&why).unwrap();
        failing.failed(&dirs, "another");
        assert_eq!(why_not_started(&dirs), None);
        remove_empty_dir(&why).unwrap();
        failing.failed(&dirs, "another");
        assert_eq!(why_not_started(&dirs).unwrap(), "another");

        failing.over(&dirs);
        assert_eq!(why_not_started(&dirs), None);
        assert!(!Lock::is_held(&lock));
        assert!(failing.said.0.lock().unwrap().is_empty());
    }

    /// The wait is a minute, so only a loop that gives up early can miss the report, and only one
    /// that sleeps the whole of it can take half.
    #[test]
    fn a_report_still_on_its_way_is_waited_for_and_no_longer() {
        // Holds nothing, so each send returns only once it is read.
        let (tx, rx) = mpsc::sync_channel(0);
        let sending = std::thread::spawn(move || {
            for sent in [a_watcher_error(), saved(".git/a.md"), saved("a.md")] {
                // Long enough for a loop that had stopped waiting to be gone.
                std::thread::sleep(Duration::from_millis(50));
                if tx.send(sent).is_err() {
                    break;
                }
            }
            tx
        });
        let mut events = Vec::new();
        let minute = Duration::from_secs(60);
        let started = Instant::now();
        assert!(reports_within(minute, Path::new("/v"), &rx, &mut events));
        assert!(started.elapsed() < minute / 2, "{:?}", started.elapsed());
        assert_eq!(events.len(), 3, "what was read is kept for the loop");
        drop(sending.join().unwrap());
    }

    #[test]
    fn a_silent_watcher_or_one_with_nothing_that_matters_reports_nothing() {
        let (tx, rx) = mpsc::channel();
        let mut events = Vec::new();
        let wait = Duration::from_millis(1);
        assert!(!reports_within(wait, Path::new("/v"), &rx, &mut events));
        tx.send(a_watcher_error()).unwrap();
        assert!(!reports_within(wait, Path::new("/v"), &rx, &mut events));
        tx.send(saved(".git/a.md")).unwrap();
        assert!(!reports_within(wait, Path::new("/v"), &rx, &mut events));
        assert_eq!(events.len(), 2);
    }

    /// The wait is a minute, so only one that goes on with nobody left to report can take half.
    #[test]
    fn a_watcher_that_is_gone_ends_the_wait() {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let mut events = Vec::new();
        let minute = Duration::from_secs(60);
        let started = Instant::now();
        assert!(!reports_within(minute, Path::new("/v"), &rx, &mut events));
        assert!(started.elapsed() < minute / 2, "{:?}", started.elapsed());
    }

    /// With no time left, a report already queued still counts, and more than `MOST_QUEUED` of what
    /// does not matter is not read through: a watcher that never stops sending cannot hold this
    /// wait.
    #[test]
    fn a_wait_that_is_over_reads_what_is_queued_and_returns() {
        let (tx, rx) = mpsc::channel();
        let mut events = Vec::new();
        tx.send(saved(".git/a.md")).unwrap();
        tx.send(saved("a.md")).unwrap();
        assert!(reports_within(
            Duration::ZERO,
            Path::new("/v"),
            &rx,
            &mut events
        ));

        events.clear();
        for _ in 0..=MOST_QUEUED {
            tx.send(saved(".git/a.md")).unwrap();
        }
        assert!(!reports_within(
            Duration::ZERO,
            Path::new("/v"),
            &rx,
            &mut events
        ));
        assert_eq!(events.len(), MOST_QUEUED);
        assert!(rx.try_recv().is_ok(), "the rest is left for the loop");
    }

    #[test]
    fn a_floor_file_edit_matters_as_the_gate_says() {
        // Whatever the gate says, a note's edit wakes the daemon.
        assert!(matters(Path::new("/v"), &saved("retainers/case.md")));
        assert_eq!(
            matters(Path::new("/v"), &saved("retainers/.brain-floor.toml")),
            brain_note::floor::floors_enabled()
        );
    }

    #[test]
    fn a_floor_file_edit_matters_only_with_floors_on_and_another_hidden_file_never_does() {
        let root = Path::new("/v");
        for on in [true, false] {
            assert_eq!(
                matters_with(on, root, &saved("retainers/.brain-floor.toml")),
                on
            );
            assert_eq!(matters_with(on, root, &saved(".brain-floor.toml")), on);
            assert!(!matters_with(on, root, &saved(".hidden/.brain-floor.toml")));
            assert!(!matters_with(on, root, &saved("retainers/.other")));
        }
    }

    #[test]
    fn the_core_ml_thread_is_told_to_stop_when_the_loop_ends() {
        let stop = StopOnDrop::default();
        let flag = Arc::clone(&stop.0);
        assert!(!flag.load(Ordering::SeqCst));
        drop(stop);
        assert!(flag.load(Ordering::SeqCst));
    }

    /// Core ML's folder is named only where the computer has Core ML and nothing keeps the pool:
    /// not under a test build, not on `cpu` from the environment or the config.
    #[test]
    fn core_ml_starts_only_where_it_is_supported_and_not_switched_off() {
        let dirs = Dirs::from_home(Path::new("/brain"));
        let root = |env, config, test_build, supported| {
            core_ml_root(&dirs, env, config, test_build, supported)
        };
        assert_eq!(
            root(None, Some("auto"), false, true),
            Some(dirs.models.join("coreml"))
        );
        assert_eq!(root(None, None, true, true), None);
        assert_eq!(root(None, None, false, false), None);
        assert_eq!(root(Some("cpu"), None, false, true), None);
        assert_eq!(root(None, Some("cpu"), false, true), None);
        assert!(root(Some("auto"), Some("cpu"), false, true).is_some());
    }

    #[test]
    fn a_miss_or_a_failed_pass_holds_the_next_one() {
        let whole = Reindexed::default();
        let missed = Reindexed {
            removed: 1,
            ..Reindexed::default()
        };
        assert!(!holds_the_next(&Ok(whole)));
        assert!(holds_the_next(&Ok(missed)));
        assert!(holds_the_next(&Err(anyhow::anyhow!(
            "after the first write"
        ))));
    }
    use brain_platform::clock::SystemClock;
    use brain_platform::fs::{
        Privacy, create_dir_private, remove_empty_dir, rename_within, write_atomic,
    };

    /// Writes a file in `root`, making its folders.
    fn put(root: &Path, rel: &str) {
        create_dir_private(root).unwrap();
        write_atomic(root, Path::new(rel), b"not a mark\n", Privacy::Private).unwrap();
    }

    #[test]
    fn a_resolved_path_equal_to_the_root_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (root, other) = (dir.path().join("root"), dir.path().join("other"));
        create_dir_private(&root).unwrap();
        create_dir_private(&other).unwrap();
        assert_eq!(followable("id", &root, Some(root.clone())).unwrap(), None);
        let elsewhere = followable("id", &root, Some(other.clone())).unwrap();
        assert_eq!(elsewhere, Some(other));
    }

    #[test]
    fn a_folder_in_a_trash_or_with_a_mark_brain_cannot_read_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        for trash in [".Trash", ".Trashes/501"] {
            let found = dir.path().join(trash).join("notes");
            create_dir_private(&found).unwrap();
            let refused = followable("id", &root, Some(found)).unwrap_err();
            assert!(refused.to_string().contains("in the Trash"), "{refused}");
        }
        let found = dir.path().join("notes");
        put(&found, ".brain");
        let refused = followable("id", &root, Some(found)).unwrap_err();
        assert!(
            refused.to_string().contains("did not follow it"),
            "{refused}"
        );
    }

    /// brain set up over `old` in `root`, with one pass done: the dirs, the vault's id and the
    /// folder identity on record.
    fn recorded(root: &Path) -> (Dirs, String, String) {
        let old = root.join("old");
        put(&old, "a.md");
        let dirs = Dirs::from_home(&root.join("home"));
        Config::update(&dirs, |_| Ok(Config::new(old.clone(), "riley".into()))).unwrap();
        let vault = Vault::open(&old).unwrap();
        let now = SystemClock.now();
        writer_index(&dirs, &vault, now)
            .unwrap()
            .reindex(&vault, now)
            .unwrap();
        let store = Store::open(&dirs.data).unwrap();
        let id = store.vault_id(&old).unwrap().unwrap();
        let identity = store.vault_identity(&id).unwrap().unwrap();
        (dirs, id, identity)
    }

    #[test]
    fn a_window_result_is_kept_with_its_clearing_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (dirs, _, _) = recorded(&root);
        let store = Store::open(&dirs.data).unwrap();
        store.set_meta(share::OPEN, "yes").unwrap();
        // A stop between the two writes, as a window that cannot clear.
        brain_index::db::open(
            &dirs.data.join(brain_index::files::BRAIN),
            brain_index::store::MIGRATIONS,
            brain_index::db::Durability::Full,
        )
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER stop BEFORE UPDATE ON meta WHEN NEW.key = 'share.open'
                 BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
        keep(&dirs, Ok("no"), SystemClock.now());
        assert_eq!(store.meta(share::RESULT).unwrap(), None);
        assert_eq!(store.meta(share::OPEN).unwrap().as_deref(), Some("yes"));
    }

    #[test]
    fn a_yes_is_granted_with_its_result_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (dirs, id, _) = recorded(&root);
        let store = Store::open(&dirs.data).unwrap();
        store.set_meta(share::OPEN, "yes").unwrap();
        let conn = brain_index::db::open(
            &dirs.data.join(brain_index::files::BRAIN),
            brain_index::store::MIGRATIONS,
            brain_index::db::Durability::Full,
        )
        .unwrap();
        // A stop as the result is written: the grant goes with it.
        conn.execute_batch(
            "CREATE TRIGGER stop BEFORE INSERT ON meta WHEN NEW.key = 'share.result'
             BEGIN SELECT RAISE(ABORT, 'stopped'); END",
        )
        .unwrap();
        let asking = Asking {
            vault: id,
            folder: String::new(),
            offs: 0,
            answer: mpsc::channel().1,
        };
        let shared = || -> Option<String> {
            conn.query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
                .unwrap()
        };
        let now = SystemClock.now();
        assert!(answered(&dirs, &asking, Answer::Yes, now).is_err());
        assert_eq!(shared(), None);
        assert_eq!(store.meta(share::OPEN).unwrap().as_deref(), Some("yes"));
        conn.execute_batch("DROP TRIGGER stop").unwrap();
        assert_eq!(answered(&dirs, &asking, Answer::Yes, now).unwrap(), None);
        assert_eq!(shared().as_deref(), Some(""));
        assert_eq!(store.meta(share::OPEN).unwrap().as_deref(), Some(""));
        assert!(
            store
                .meta(share::RESULT)
                .unwrap()
                .is_some_and(|r| r.starts_with("yes ("))
        );
    }

    #[test]
    fn a_request_taken_is_kept_taken_until_done() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        let requests = dirs.data.join(share::REQUESTS);
        create_dir_private(&requests).unwrap();
        let now = SystemClock.now();
        let asked = share::Request {
            vault: dir.path().to_path_buf(),
            folder: String::new(),
            at: now,
            offs: 0,
        };
        let write = || {
            let bytes = serde_json::to_vec(&asked).unwrap();
            write_atomic(
                &requests,
                Path::new(share::REQUEST),
                &bytes,
                Privacy::Private,
            )
            .unwrap();
        };
        write();
        assert!(share::take(&dirs, now).unwrap().is_some());
        // A stop here: the next serve says the request was lost, as it does a half read one.
        let lost = share::take(&dirs, now).unwrap_err();
        assert!(
            lost.to_string().contains("lost when brain stopped"),
            "{lost}"
        );
        write();
        assert!(share::take(&dirs, now).unwrap().is_some());
        share::done(&dirs).unwrap();
        assert!(share::take(&dirs, now).unwrap().is_none());
    }

    #[test]
    fn a_follow_keeps_the_identity_it_found_when_the_folder_moved_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (old, new) = (root.join("old"), root.join("new"));
        let (dirs, id, identity) = recorded(&root);
        // Resolved to `new`, and gone from there before the record was written.
        rename_within(&root, Path::new("old"), Path::new("third")).unwrap();
        settle(&dirs, &id, &old, &old, &new, &identity).unwrap();
        let store = Store::open(&dirs.data).unwrap();
        assert_eq!(store.vault_identity(&id).unwrap(), Some(identity));
    }

    #[test]
    fn a_follow_moves_the_guards_with_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (old, new) = (root.join("old"), root.join("new"));
        let (dirs, id, identity) = recorded(&root);
        let kept = root.join("elsewhere");
        Config::edit(&dirs, |c| {
            c.guards.require_in = vec![old.join("work"), old.clone(), "plain".into(), kept.clone()];
        })
        .unwrap();
        rename_within(&root, Path::new("old"), Path::new("new")).unwrap();
        settle(&dirs, &id, &old, &old, &new, &identity).unwrap();
        let held = Config::load(&dirs).unwrap().guards.require_in;
        assert_eq!(held, [new.join("work"), new.clone(), "plain".into(), kept]);
    }

    #[test]
    fn a_config_changed_under_the_daemon_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (old, new, other) = (root.join("old"), root.join("new"), root.join("other"));
        let (dirs, id, identity) = recorded(&root);
        rename_within(&root, Path::new("old"), Path::new("new")).unwrap();
        create_dir_private(&other).unwrap();
        Config::edit(&dirs, |c| c.vault = other.clone()).unwrap();
        settle(&dirs, &id, &old, &old, &new, &identity).unwrap();
        assert_eq!(Config::load(&dirs).unwrap().vault, other);
        let store = Store::open(&dirs.data).unwrap();
        assert_eq!(store.vault_paths(&id).unwrap()[0], new.to_string_lossy());
        assert_eq!(store.meta("notice.moved").unwrap(), None);
    }

    #[test]
    fn the_routine_pass_waits_by_what_a_pass_costs_between_a_minute_and_ten() {
        let s = Duration::from_secs;
        for (took, before, wait) in [
            (s(0), s(0), s(60)),
            (s(2), s(2), s(100)),
            (s(30), s(30), s(600)),
            (Duration::MAX, Duration::MAX, s(600)),
            (s(8), s(2), s(100)),
            (s(2), s(8), s(100)),
        ] {
            let got = backstop(took, before, BACKSTOP_FLOOR);
            assert_eq!(got, wait, "{took:?} after {before:?}");
        }
        for (took, wait) in [(s(0), s(6)), (s(1), s(50)), (s(30), s(600))] {
            assert_eq!(backstop(took, took, RETRY), wait, "{took:?}, lately deaf");
        }
    }

    #[test]
    fn an_update_lets_go_of_the_lock_and_the_port_before_the_new_release_starts() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        brain_platform::fs::create_dir_private(&dirs.data).unwrap();
        let lock_path = dirs.data.join(brain_index::files::DAEMON_LOCK);
        let lock = Lock::acquire(&lock_path).unwrap();
        let (host, control) = start_views(
            &dirs,
            &(Arc::new(brain_platform::clock::SystemClock) as Arc<dyn Clock>),
            CONTROL_TIMEOUT,
        );
        let port = host.as_ref().unwrap().port();
        assert_eq!(views(&dirs), Some(Views::On(port)));
        let retry_path = dirs.data.join(brain_index::files::START_RETRY_LOCK);
        let mut failing = Failing::new();
        failing.failed(&dirs, "a damaged file");
        assert!(Lock::is_held(&retry_path));
        let free = hand_over(host, control, failing, lock, || {
            (
                !Lock::is_held(&lock_path) && !Lock::is_held(&retry_path),
                !brains_page_at(port),
                matches!(
                    ipc::connect(&dirs.data, ipc::CONTROL, CONTROL_TIMEOUT, CONTROL_TIMEOUT),
                    Err(ipc::ConnectError::NotFound)
                ),
            )
        });
        assert_eq!(
            free,
            (true, true, true),
            "locks free, port refused, endpoint gone"
        );
    }

    /// The endpoint goes first, so nobody is given the port of a host that has closed: it is gone
    /// by the time the host lets go of its routes.
    #[test]
    fn an_update_lets_go_of_the_endpoint_before_the_host() {
        /// Looks for the endpoint as it is dropped, with the route that holds it.
        struct Looks(Dirs, mpsc::Sender<Option<Views>>);
        impl Drop for Looks {
            fn drop(&mut self) {
                self.1.send(views(&self.0)).unwrap();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        brain_platform::fs::create_dir_private(&dirs.data).unwrap();
        let (saw, seen) = mpsc::channel();
        let looks = Looks(Dirs::from_home(dir.path()), saw);
        let route = web::Route::launch("/looks", move |_| {
            let _held = &looks;
            web::Response::refused(401)
        });
        let sessions = Box::new(|_: &str| None);
        let limits = web::Limits::default();
        let host = web::serve(listen().unwrap(), vec![route], sessions, limits).unwrap();
        let on = Views::On(host.port());
        let launcher = launcher(&dirs, on.clone());
        let control = Control::start(&dirs.data, launcher, CONTROL_TIMEOUT).unwrap();
        assert_eq!(views(&dirs), Some(on));
        let lock = Lock::acquire(&dirs.data.join(brain_index::files::DAEMON_LOCK)).unwrap();
        hand_over(Some(host), Some(control), Failing::new(), lock, || ());
        let seen = seen.recv().unwrap();
        assert_eq!(seen, None, "the endpoint answers while the host closes");
    }

    /// What the endpoint of `dirs` answers with, for a host whose views are `views`.
    fn launcher(dirs: &Dirs, views: Views) -> web::Launcher {
        let clock: Arc<dyn Clock> = Arc::new(brain_platform::clock::SystemClock);
        web::Launcher {
            views,
            store: Arc::new(web::Store::new(clock)),
            data: dirs.data.clone(),
        }
    }

    /// Whether brain's page is served at `port`. Another process may be given a port once it is
    /// let go, so only brain's own page counts. One that takes the connection and says nothing is
    /// read until it lets go.
    fn brains_page_at(port: u16) -> bool {
        use std::io::Write as _;
        let Ok(mut stream) = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
        else {
            return false;
        };
        let asked = format!("GET /status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        let mut page = Vec::new();
        let _ = stream
            .write_all(asked.as_bytes())
            .and_then(|()| stream.read_to_end(&mut page));
        String::from_utf8_lossy(&page).contains("brain is running on this computer")
    }

    /// A data folder whose views and control endpoint are started, each client of the endpoint
    /// with `each` for its message and answer.
    fn started(each: Duration) -> (tempfile::TempDir, Dirs, Option<web::Host>, Option<Control>) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        brain_platform::fs::create_dir_private(&dirs.data).unwrap();
        let (host, control) = start_views(
            &dirs,
            &(Arc::new(brain_platform::clock::SystemClock) as Arc<dyn Clock>),
            each,
        );
        assert!(host.is_some() && control.is_some());
        (dir, dirs, host, control)
    }

    /// The silent client is cut off at its own limit; the one after it waits for its answer as
    /// long as that takes.
    #[test]
    fn a_silent_control_client_holds_up_neither_the_next_nor_an_update() {
        let (_dir, dirs, host, control) = started(Duration::from_secs(1));
        let hour = Duration::from_secs(3600);
        let client = || ipc::connect(&dirs.data, ipc::CONTROL, hour, hour).unwrap();
        let _silent = client();
        let mut next = client();
        ipc::write_frame(&mut next, br#"{"views":null}"#).unwrap();
        let said = web::read_answer(&ipc::read_frame(&mut next).unwrap());
        assert_eq!(said, Some(Views::On(host.as_ref().unwrap().port())));
        let _another = client();
        let lock = Lock::acquire(&dirs.data.join(brain_index::files::DAEMON_LOCK)).unwrap();
        assert!(hand_over(host, control, Failing::new(), lock, || true));
    }

    /// Each byte comes soon and the whole message never does: the one limit is for all of it.
    #[test]
    fn a_dripping_control_client_is_cut_off() {
        /// Gives a byte every two seconds, of a message as long as may be, and keeps its own time.
        struct Drip {
            now: std::cell::Cell<Instant>,
            limit: std::cell::Cell<Duration>,
            given: usize,
        }
        impl io::Read for Drip {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let takes = Duration::from_secs(2);
                self.now.set(self.now.get() + takes.min(self.limit.get()));
                if takes > self.limit.get() {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                let len = (CONTROL_MAX as u32).to_le_bytes();
                buf[0] = len.get(self.given).copied().unwrap_or(b' ');
                self.given += 1;
                Ok(1)
            }
        }
        impl io::Write for Drip {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let launcher = launcher(&Dirs::from_home(dir.path()), Views::On(1));
        let began = Instant::now();
        let mut drip = Drip {
            now: began.into(),
            limit: Duration::MAX.into(),
            given: 0,
        };
        let each = CONTROL_TIMEOUT;
        let limit = |drip: &Drip, left| {
            drip.limit.set(left);
            Ok(())
        };
        let read = one_client(&mut drip, &launcher, each, |drip| drip.now.get(), limit);
        assert!(read.is_err(), "answered after {} bytes", drip.given);
        // To the moment: its last read is held to the second that is left.
        assert_eq!(drip.now.get() - began, CONTROL_TIMEOUT);
    }

    #[test]
    fn a_control_message_past_its_cap_is_refused_from_its_length() {
        use std::io::Write as _;
        let (_dir, dirs, _host, _control) = started(CONTROL_TIMEOUT);
        let wait = Duration::from_secs(2);
        let mut asker = ipc::connect(&dirs.data, ipc::CONTROL, wait, wait).unwrap();
        asker
            .write_all(&(CONTROL_MAX as u32 + 1).to_le_bytes())
            .unwrap();
        let mut byte = [0u8; 1];
        let read = asker.read(&mut byte);
        assert!(
            matches!(&read, Ok(0))
                || read
                    .as_ref()
                    .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionReset),
            "{read:?}"
        );
    }

    /// The endpoint's thread is one of the test's own, which waits for a client that cannot come
    /// and looks at no stop: the endpoint's own may see the stop before it waits, and end.
    #[test]
    fn an_update_goes_on_when_the_endpoint_is_gone() {
        let (_dir, dirs, host, control) = started(CONTROL_TIMEOUT);
        drop(control);
        let (client, comes) = mpsc::channel::<()>();
        let (ends, ended) = mpsc::channel();
        let waiting = std::thread::spawn(move || {
            let _ = comes.recv();
            let _ = ends.send(());
        });
        let control = Control {
            data: dirs.data.clone(),
            stop: Arc::default(),
            accepting: Some(waiting),
            ends_within: Duration::from_millis(200),
        };
        let lock = Lock::acquire(&dirs.data.join(brain_index::files::DAEMON_LOCK)).unwrap();
        assert!(hand_over(host, Some(control), Failing::new(), lock, || {
            true
        }));
        assert_eq!(ended.try_recv(), Err(TryRecvError::Empty), "it had ended");
        drop(client);
        ended.recv().unwrap();
    }

    /// A daemon waiting for setup looks for an update once, not at every look for a config.
    #[test]
    fn a_waiting_daemon_looks_for_an_update_once() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(dir.path());
        let (updates, pauses) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let update = || {
            updates.set(updates.get() + 1);
            None
        };
        // The config is there after the third look for it.
        let pause = || {
            pauses.set(pauses.get() + 1);
            if pauses.get() == 3 {
                let vault = dir.path().join("notes");
                Config::update(&dirs, |_| Ok(Config::new(vault, "riley".into()))).unwrap();
            }
        };
        assert_eq!(
            wait_for_config(&dirs, &mut Failing::new(), update, pause),
            None
        );
        assert_eq!((updates.get(), pauses.get()), (1, 3));
    }

    /// A report of a file made at `path`, which came at `at`.
    fn made(path: &str, at: Instant) -> DebounceEventResult {
        let kind = EventKind::Create(notify::event::CreateKind::File);
        let event = notify::Event::new(kind).add_path(path.into());
        Ok(vec![notify_debouncer_full::DebouncedEvent::new(event, at)])
    }

    /// Opens a new watch, as `serve` does: after the one before it, if any, was closed.
    fn new_watch(ear: &mut Ear, watch: &mut FedWatch<(), ()>, at: Instant) {
        watch.close();
        assert!(!ear.ensure(watch, |_| Ok::<_, notify::Error>(()), at));
    }

    /// The sooner passes last a `BACKSTOP` from the last miss and no longer, and a watch that never
    /// missed gets none.
    #[test]
    fn a_deaf_watch_brings_passes_sooner_for_a_while() {
        let start = Instant::now();
        let cheap = Duration::ZERO;
        let root = Path::new("/v");
        let mut ear = Ear::new(start);
        let mut watch = FedWatch::new();
        new_watch(&mut ear, &mut watch, start);
        assert_eq!(ear.wait(None, cheap, cheap, start), BACKSTOP_FLOOR);
        ear.miss(root, &[], &Reindexed::default(), start);
        // Opened again, and not heard yet.
        new_watch(&mut ear, &mut watch, start);
        assert!(!ear.take_in(root, &made("/v/.obsidian/a.md", start), start));
        assert!(ear.was_deaf_lately(start));
        let last = start + BACKSTOP - Duration::from_millis(1);
        assert_eq!(ear.wait(None, cheap, cheap, last), RETRY);
        assert_eq!(
            ear.wait(None, cheap, cheap, start + BACKSTOP),
            BACKSTOP_FLOOR
        );
        assert!(ear.take_in(root, &made("/v/a.md", start), start));
        assert!(!ear.was_deaf_lately(start), "the new watch hears");
    }

    /// Only a report of what a pass would look at ends them: not an error, a notice to look again,
    /// nor a hidden folder's.
    #[test]
    fn a_watch_that_hears_brings_the_usual_passes_back() {
        let root = Path::new("/v");
        let start = Instant::now();
        let mut ear = Ear::new(start);
        ear.deaf = Some(start);
        assert!(ear.take_in(root, &Err(vec![notify::Error::generic("x")]), start));
        let rescan = || {
            let event = notify::Event::new(EventKind::Other)
                .add_path(root.into())
                .set_flag(notify::event::Flag::Rescan);
            notify_debouncer_full::DebouncedEvent::new(event, start)
        };
        assert!(ear.take_in(root, &Ok(vec![rescan()]), start));
        assert!(!ear.take_in(root, &made("/v/.obsidian/a.md", start), start));
        assert!(ear.was_deaf_lately(start));
        assert!(ear.take_in(root, &made("/v/a.md", start), start));
        assert!(!ear.was_deaf_lately(start));
        // A report beside such a notice is a report all the same.
        ear.deaf = Some(start);
        let mut both = made("/v/a.md", start).unwrap();
        both.push(rescan());
        assert!(ear.take_in(root, &Ok(both), start));
        assert!(!ear.was_deaf_lately(start));
    }

    /// What the watch before it reported is not said of a new one, and one still open keeps its
    /// own.
    #[test]
    fn a_new_watch_has_received_nothing() {
        let root = Path::new("/v");
        let start = Instant::now();
        let after = |s| start + Duration::from_secs(s);
        let r = Reindexed::default();
        let mut ear = Ear::new(start);
        let mut watch = FedWatch::new();
        new_watch(&mut ear, &mut watch, after(10));
        let said = ear.miss(root, &[], &r, after(12));
        assert!(said.contains("nothing in the 2 s since"), "{said}");
        new_watch(&mut ear, &mut watch, after(20));
        ear.take_in(root, &made("/v/a.md", after(23)), after(23));
        assert!(ear.ensure(&mut watch, |_| Err("it is open"), after(30)));
        let said = ear.miss(root, &[], &r, after(33));
        assert!(said.contains("received a report 10 s before"), "{said}");
        new_watch(&mut ear, &mut watch, after(40));
        let said = ear.miss(root, &[], &r, after(44));
        assert!(said.contains("nothing in the 4 s since"), "{said}");
    }

    /// There is no new watch to say anything of.
    #[test]
    fn a_watch_that_does_not_open_resets_nothing() {
        let root = Path::new("/v");
        let start = Instant::now();
        let after = |s| start + Duration::from_secs(s);
        let mut ear = Ear::new(start);
        let mut watch = FedWatch::new();
        new_watch(&mut ear, &mut watch, after(1));
        ear.take_in(root, &made("/v/a.md", after(5)), after(5));
        ear.miss(root, &[], &Reindexed::default(), after(6));
        watch.close();
        let fails = |_| Err(notify::Error::generic("a watcher that cannot be made"));
        assert!(!ear.ensure(&mut watch, fails, after(10)));
        assert_eq!(ear.opened, after(1));
        assert_eq!(ear.last.as_ref().map(|last| last.at), Some(after(5)));
    }

    #[test]
    fn a_miss_says_what_the_watch_received_last_and_names_nothing() {
        let root = Path::new("/v");
        let start = Instant::now();
        let after = |s| start + Duration::from_secs(s);
        let r = Reindexed {
            added: 1,
            changed: 2,
            in_root: 1,
            in_folders: 2,
            ..Reindexed::default()
        };
        let mut ear = Ear::new(start);
        let mut watch = FedWatch::new();
        new_watch(&mut ear, &mut watch, start);
        let said = ear.miss(root, &[], &r, after(9));
        assert!(
            said.contains("removed: 1 in the root, 2 in a subfolder)"),
            "{said}"
        );
        assert!(said.contains("received nothing in the 9 s since"), "{said}");
        // What came while the watch was judged, and was of no note, is said by when it came.
        let event = |kind, at| {
            let event = notify::Event::new(kind).add_path("/v/.secret/plan.md".into());
            notify_debouncer_full::DebouncedEvent::new(event, at)
        };
        let made = EventKind::Create(notify::event::CreateKind::File);
        let gone = EventKind::Remove(notify::event::RemoveKind::File);
        let came = Ok(vec![
            event(made, after(11)),
            event(gone, after(13)),
            event(made, after(12)),
        ]);
        new_watch(&mut ear, &mut watch, after(10));
        let said = ear.miss(root, &[came], &r, after(18));
        let last =
            "last received a report 5 s before (events: 3, kinds: Create(File), Remove(File));";
        assert!(said.contains(last), "{said}");
        assert!(!said.contains("secret") && !said.contains("plan"), "{said}");
        // An error says no time of its own, and a path it names stays out as well.
        let error = notify::Error::generic("x").add_path("/v/secret".into());
        new_watch(&mut ear, &mut watch, after(19));
        ear.take_in(root, &Err(vec![error]), after(20));
        let said = ear.miss(root, &[], &r, after(21));
        assert!(
            said.contains("a report 1 s before (events: 1, kinds: an error);"),
            "{said}"
        );
        assert!(!said.contains("secret"), "{said}");
    }
}
