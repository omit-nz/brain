//! `brain daemon`: the index's one writer. It holds the writer lock for as long as it runs,
//! watches the vault and brings the index up to date after any change that can matter, so a
//! saved note is searchable seconds later. `brain index` and `brain import` defer to it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use brain::update;
use brain_index::activity::Activity;
use brain_index::infer::{InferHost, Limits};
use brain_index::records::WriteError;
use brain_index::rerank::{self, LocalReranker, Reranker, WordOverlap};
use brain_index::store::{DOUBT, MOVED, Restored, Store, Updating};
use brain_index::vaults::Doubted;
use brain_index::{Index, Reindexed, Scores, embed};
use brain_note::{Vault, mark};
use brain_platform::clock::Clock;
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{DirId, Lock, is_folder};
use brain_platform::ipc;
use brain_platform::process;
use brain_report::Event;
use brain_work::clears::{RoomPost, RoomPosts, sweep};
use brain_work::open::show;
use brain_work::{Work, set_wake_posted, wakes};
use ll_core::embed::EmbeddingProvider;
use notify::event::ModifyKind;
use notify::{EventKind, EventKindMask, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, NoCache};

use crate::config::Config;
use crate::held_watch::Held;
use crate::import::wait_at_gate;
use crate::import::{self, Archive, Followed, Written};
use crate::memory_trim::Trimmer;
use crate::out::terminal;
use crate::sessions;
use crate::setup::resolved;
use crate::share;
use crate::{gaps, hours_bridge, hours_cmd, late, plugin, room, scheduled, slips, usage, work_cmd};

/// A routine full pass comes this long after the last at the latest, for whatever the watcher
/// missed. A watch can be dead from the moment it starts, so it comes sooner where a pass is
/// cheap (`backstop`), and no sooner than `BACKSTOP_FLOOR`.
const BACKSTOP: Duration = Duration::from_secs(600);
const BACKSTOP_FLOOR: Duration = Duration::from_secs(60);
const IDLE_PER_PASS: u32 = 50;
/// When a pass failed, or missed a note it will call gone on the next, the next pass comes this
/// soon.
const RETRY: Duration = Duration::from_secs(6);
/// How long the watcher holds an event, so what one save does in a burst (a temporary file, a
/// rename) is one pass. It counts from the first event and never waits for quiet: a longer one
/// only delays every save. What a pass catches halfway, the event of the next step puts right.
const DEBOUNCE: Duration = Duration::from_millis(50);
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

/// Whether a daemon runs. Any writer holds `writer.lock`; only a daemon holds this one.
pub fn running(dirs: &Dirs) -> bool {
    Lock::is_held(&dirs.data.join(brain_index::files::DAEMON_LOCK))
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
    let outcome = outcome.map_or_else(
        |e| {
            eprintln!("{}", terminal(&format!("share: {e:#}")));
            share::failed(&e)
        },
        str::to_string,
    );
    // One commit: a stop between the two would be told next serve as a window left unanswered.
    let result = share::result(&outcome, now);
    let kept = Store::open(&dirs.data).and_then(|s| s.set_metas(&share::closed(&result)));
    if let Err(e) = kept {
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

/// One batch of past sessions, and how long to wait for the next. Each failure is said once,
/// and none stops anything else.
fn read_sessions(dirs: &Dirs, clock: &dyn Clock, said: &mut HashSet<String>) -> Duration {
    // A test holds one reading here, or stops it part-way.
    wait_at_gate("BRAIN_TEST_SESSIONS_GATE");
    let stop = std::env::var_os("BRAIN_TEST_SESSIONS_PANIC").filter(|_| cfg!(debug_assertions));
    if stop.is_some_and(|file| Path::new(&file).exists()) {
        panic!("a session reading a test stops part-way");
    }
    let passed = sessions::projects()
        .and_then(|projects| sessions::pass(dirs, &projects, clock.now(), sessions::BATCH_BYTES));
    let (news, failures, left) = match &passed {
        Ok(p) => (p.news(), p.failures().collect(), p.left),
        Err(e) => (None, vec![format!("{e:#}")], 0),
    };
    if let Some(news) = news {
        eprintln!("{}", terminal(&news));
    }
    for failure in failures {
        let line = format!("sessions: {failure}");
        if said.insert(line.clone()) {
            eprintln!("{}", terminal(&line));
        }
    }
    if left > 0 {
        BATCH_APART
    } else {
        sessions_every()
    }
}

/// `read_sessions` beside the daemon's loop: listing the session files can take a busy computer
/// many seconds, and every save would wait for it. What it gives back is when the next is due,
/// counted from its end, and what has been said.
fn sessions_beside(
    dirs: &Dirs,
    clock: Arc<dyn Clock>,
    mut said: HashSet<String>,
) -> JoinHandle<(Instant, HashSet<String>)> {
    let dirs = dirs.clone();
    std::thread::spawn(move || {
        brain_platform::process::give_way();
        let wait = read_sessions(&dirs, &*clock, &mut said);
        (Instant::now() + wait, said)
    })
}

/// The reading of sessions beside the loop. `serve` waits for it as it returns: started over,
/// or run as a new version, it would read beside this one.
#[derive(Default)]
struct Beside(Option<JoinHandle<(Instant, HashSet<String>)>>);

impl Drop for Beside {
    fn drop(&mut self) {
        if let Some(read) = self.0.take() {
            // What stopped it part-way it has said itself.
            let _ = read.join();
        }
    }
}

/// How long after a pass the routine one comes: `IDLE_PER_PASS` times what a pass costs, taken as
/// the cheaper of the last two, so one slow reread of many notes does not stretch the wait.
fn backstop(took: Duration, before: Duration) -> Duration {
    took.min(before)
        .saturating_mul(IDLE_PER_PASS)
        .clamp(BACKSTOP_FLOOR, BACKSTOP)
}

/// Whether a debug build is to hear nothing from its watcher, as a dead one does.
fn deaf_watch() -> bool {
    cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some()
}

/// The index, for the holder of `writer.lock`: the store and the index are made, or upgraded from
/// an older release's, before it opens. The work graph's own file is made beside them.
pub fn writer_index(dirs: &Dirs, vault: &Vault, now: jiff::Timestamp) -> anyhow::Result<Index> {
    if let Some(u) = brain_index::upgrade::ready(&dirs.data, vault, now)? {
        eprintln!(
            "brain upgraded its record of your notes: {} notes, {} ids kept, {} vectors kept",
            u.records, u.ids_kept, u.vectors_kept
        );
    }
    // Nothing of the notes is in it, so one that cannot be opened stops no pass.
    match Work::make_in(&dirs.data, now) {
        Ok(None) => {}
        Ok(Some(Restored::FromCopy(day))) => {
            eprintln!("brain restored the work graph from its copy of {day}");
        }
        Ok(Some(Restored::Fresh)) => {
            eprintln!(
                "brain could not read the work graph or a copy of it, and started a fresh one"
            );
        }
        Err(e) => eprintln!("{}", terminal(&format!("the work graph is off: {e:#}"))),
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
    // Done once, purged or spared: the record stops asking, so traces made after it, of a note
    // that came back or was shared again, stay.
    if purge(dirs, gone.filter(|id| !archive.names(id)))
        && let Err(e) = Store::open(&dirs.data).and_then(|s| s.mark_purged(&r.gone))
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
/// checks `brain update` makes, and returns its version. A failure leaves this version running; a
/// brain run from anywhere but its install (a dev build) never replaces anything.
fn update_self(
    dirs: &Dirs,
    store: &Path,
    clock: &dyn Clock,
    from_dir: Option<&Path>,
) -> Option<String> {
    let current = update::install_dir(&dirs.bin);
    if !update::runs_from(&current) {
        eprintln!("update: this brain was not run from its install, so it never updates itself");
        return None;
    }
    let version = env!("CARGO_PKG_VERSION");
    let installed = match from_dir {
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
        .map_err(|e| {
            eprintln!("{}", terminal(&format!("update failed: {e:#}")));
            usage::count(store, clock.today(), Event::ErrorUpdate, None);
        })
        .ok()
        .flatten()
}

/// Runs the daemon until it installs a newer release, then runs that release in its place with
/// the same arguments: the same process under launchd, and the same terminal elsewhere.
pub fn run(dirs: &Dirs, clock: Arc<dyn Clock>, from_dir: Option<&Path>) -> anyhow::Result<()> {
    // An update restarts the daemon, which is when an installed plugin learns the new release.
    if let Err(e) = plugin::refresh(dirs) {
        eprintln!(
            "{}",
            terminal(&format!("the Claude Code plugin was not updated: {e:#}"))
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
    // A `brain init` over another folder ends one service and starts the next on that vault.
    let v = loop {
        if let Some(v) = serve(dirs, &clock, from_dir)? {
            break v;
        }
    };
    eprintln!("installed brain {v}; starting it");
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    Err(anyhow::Error::new(process::replace(&exe, &args))
        .context(format!("starting {}", exe.display())))
}

/// The daemon's work, holding the writer lock and the vault watcher, which it lets go of when it
/// returns: with the version it installed, or with nothing when the config names another vault.
fn serve(
    dirs: &Dirs,
    clock: &Arc<dyn Clock>,
    from_dir: Option<&Path>,
) -> anyhow::Result<Option<String>> {
    let wait_for = |path: &Path| -> anyhow::Result<Lock> {
        if let Some(lock) = Lock::try_acquire(path)? {
            return Ok(lock);
        }
        eprintln!("waiting for another brain writer to finish");
        Ok(Lock::acquire(path)?)
    };
    // The daemon's own first: it runs while it waits for the writer's.
    let _daemon = wait_for(&dirs.data.join(brain_index::files::DAEMON_LOCK))?;
    let _lock = wait_for(&writer_lock(dirs))?;
    // A vault on a disk not yet mounted at login is waited for, not exited on, so launchd never
    // restarts the daemon into the same failure every few seconds.
    let root = Config::load(dirs)?.vault;
    let mut missing = HashSet::new();
    while !is_folder(&root) {
        // Where the folder was: a link left there is not resolved, or the folder it leads to
        // would be the one already known.
        let known = match (root.parent(), root.file_name()) {
            (Some(parent), Some(name)) => resolved(parent).join(name),
            _ => root.clone(),
        };
        if Config::load(dirs).is_ok_and(|c| c.vault != root)
            || seek(dirs, &root, &known, &mut missing)
        {
            return Ok(None);
        }
        // A link brain cannot follow is the person's to sort out, and opening it says how.
        if root.is_dir() {
            break;
        }
        std::thread::sleep(RETRY);
    }
    // `tx` stays here, so the channel never closes: a watch that is missing or dead is a loop with
    // no events, and the passes by the clock carry on.
    let (tx, rx) = mpsc::channel();
    let mut watch: Held<Debouncer<notify::RecommendedWatcher, NoCache>> = Held::new();
    let (vault, mut idx, provider, reranker) = match start(dirs, &root, &**clock) {
        // Moved while this started: the wait above finds it.
        Err(_) if !root.is_dir() => return Ok(None),
        started => started?,
    };
    let store = usage::store(dirs);
    // Every session on this computer asks these two models, so none loads its own. Served until
    // this returns, which is before the daemon lock is let go.
    let host = match (&provider, &reranker) {
        (Some(embedder), Some((scorer, workers))) => InferHost::start(
            &dirs.data,
            Arc::clone(embedder),
            Arc::clone(scorer),
            *workers,
            Limits::default(),
        )
        .inspect_err(|e| {
            eprintln!(
                "{}",
                terminal(&format!("sessions load their own models: {e:#}"))
            )
        })
        .ok(),
        _ => {
            let _ = ipc::clear(&dirs.data);
            None
        }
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
    // Kept from one recheck to the next, so each asks the cross-encoder only for what is new.
    let scores = Arc::new(Mutex::new(Scores::default()));
    let mut last_send: Option<Instant> = None;
    let mut last_update: Option<Instant> = None;
    let mut last_follow: Option<Instant> = None;
    let mut follow_said = None;
    let mut trimmer = Trimmer::default();
    let mut trim_said = None;
    let mut hours = hours_cmd::Turn::default();
    let mut hours_said = None;
    let bridge_every = test_ms("BRAIN_TEST_BRIDGE_EVERY_MS").unwrap_or(BRIDGE_EVERY);
    let mut last_bridge: Option<Instant> = None;
    let mut bridging: Option<JoinHandle<Option<String>>> = None;
    let mut bridge_said = None;
    let mut mark_said = None;
    let mut next_sessions = Instant::now();
    let mut sessions_said = HashSet::new();
    let mut sessions_read = Beside::default();
    // Wall clock decides what is due; this is only how often to look, so a sleep makes a post
    // late by at most one look once the machine wakes.
    let scheduled_every = test_ms("BRAIN_TEST_SCHEDULED_EVERY_MS").unwrap_or(SCHEDULED_EVERY);
    let mut next_scheduled = Instant::now();
    let mut looking: Option<JoinHandle<Said>> = None;
    let mut next = Instant::now();
    let mut last_request: Option<Instant> = None;
    let mut asking = None;
    say_unanswered(dirs, clock.now());
    // The next pass is the routine one, and nothing has asked for it sooner.
    let mut routine = false;
    let mut took_before = Duration::ZERO;
    // When a pass last did what follows it, and what the last pass found owed a purge.
    let mut tidied = Instant::now();
    let mut owed = Vec::new();
    let retries_every = test_ms("BRAIN_TEST_RETRIES_EVERY_MS").unwrap_or(BACKSTOP);
    let mut rekeyed = false;
    // A doubt may be left by an earlier daemon, so the first pass that goes through takes it back.
    let mut doubted = true;
    loop {
        // An unreadable config is a passing state, not another vault.
        if Config::load(dirs).is_ok_and(|c| c.vault != root) {
            eprintln!("the vault has changed; starting over on it");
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
        let request = polled && asking.is_none() && share::waiting(dirs);
        due |= request;
        routine &= !request;
        if due {
            // The watch first, then the pass: what was saved before is found by the pass, what
            // comes after is heard by the watch.
            // Not while the folder is away: there is nothing to watch, and nothing to say of it.
            let mut opened = false;
            let up = !away
                && watch
                    .ensure(|| {
                        opened = true;
                        open_watch(&vault.root, tx.clone())
                    })
                    .is_some();
            let was_open = up && !opened;
            let led_by_event = std::mem::take(&mut heard);
            let started = Instant::now();
            // A folder that is away is sought above and waited for: there is nothing to pass over.
            match (!away).then(|| pass(&mut idx, &vault, &**clock, &mut missed)) {
                None => next = Instant::now() + RETRY,
                Some(Ok(r)) => {
                    let took = started.elapsed();
                    if std::mem::take(&mut doubted) {
                        report(Store::open(&dirs.data).and_then(|s| s.withdraw(DOUBT)));
                    }
                    let found = r.added + r.changed + r.moved + r.removed > 0;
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
                    let wait = backstop(took, std::mem::replace(&mut took_before, took));
                    let wait = test_ms("BRAIN_TEST_BACKSTOP_MS").unwrap_or(wait);
                    // And a pass comes when that falls due, however dear passes are.
                    let wait = wait.min(retries_every.saturating_sub(tidied.elapsed()));
                    next = Instant::now() + if routine { wait } else { RETRY };
                    // A pass found notes no event reported: the watch is dead or was slow. A new
                    // one costs nothing, and the pass after it, which is no routine one, finds
                    // what was saved while it opened.
                    if found && !led_by_event && was_open {
                        eprintln!(
                            "{}",
                            terminal(
                                "the watcher reported nothing of the notes just found; watching the notes folder again"
                            )
                        );
                        watch.close();
                        routine = false;
                        next = Instant::now();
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
                    usage::count(&store, clock.today(), Event::ErrorIndex, None);
                    next = Instant::now() + RETRY;
                    routine = false;
                    // A vault folder that went away and came back is a new folder to the
                    // watcher on some systems; watching it again costs nothing when it is not.
                    watch.close();
                    embedding = provider.is_some();
                }
            }
            // At start and hourly; a pass comes at least every BACKSTOP, so the hour holds.
            if last_send.is_none_or(|t: Instant| t.elapsed() >= SEND_EVERY) {
                last_send = Some(Instant::now());
                if let Err(e) = brain_reflex::prune(&dirs.data, clock.now()) {
                    eprintln!("{}", terminal(&format!("pruning traces failed: {e:#}")));
                }
                // One a day: a copy already made today is kept as it is.
                if let Err(e) = brain_index::store::copy_today(&dirs.data, clock.today()) {
                    eprintln!("{}", terminal(&format!("{e:#}")));
                }
                if let Err(e) = brain_work::copy_today(&dirs.data, clock.today()) {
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
                if let Some(v) = update_self(dirs, &store, &**clock, from_dir) {
                    return Ok(Some(v));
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
            let said = trimmer
                .turn(dirs, clock.now(), asking.is_some() || hours.is_asking())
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
                let said = hours
                    .turn(dirs, clock.now(), asking.is_some() || trimmer.is_asking())
                    .err()
                    .map(|e| format!("{e:#}"));
                if said.is_some() && said != hours_said {
                    eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
                }
                hours_said = said;
            }
        }
        if polled {
            last_request = Some(Instant::now());
            // A request left since the look above waits for the next poll, and its pass.
            if request || asking.is_some() {
                share_turn(dirs, &vault, &idx, clock.now(), &mut asking);
            }
        }
        if sessions_read
            .0
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(read) = sessions_read.0.take()
        {
            // One that stopped part-way waits as a routine one does.
            (next_sessions, sessions_said) = read
                .join()
                .unwrap_or_else(|_| (Instant::now() + sessions_every(), HashSet::new()));
        }
        if sessions_read.0.is_none() && Instant::now() >= next_sessions {
            let said = std::mem::take(&mut sessions_said);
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
                        usage::count(&store, clock.today(), Event::ErrorEmbed, None);
                    }
                    e.pending > 0 && e.stopped.is_none()
                }
                Err(e) => {
                    eprintln!("{}", terminal(&format!("embedding failed: {e:#}")));
                    usage::count(&store, clock.today(), Event::ErrorEmbed, None);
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
            let scorer = reranker.as_ref().map(|(scorer, _)| Arc::clone(scorer));
            let waiting = host.as_ref().map(InferHost::interactive_rerank_waiting);
            rechecking = Some(recheck(
                &dirs.data, &store, provider, scorer, waiting, clock, scores,
            ));
        }
        // While the vault is away too: a post due then is held with why.
        if Instant::now() >= next_scheduled {
            next_scheduled = Instant::now() + scheduled_every;
            if looking.as_ref().is_none_or(JoinHandle::is_finished) {
                let said = looking.take().and_then(|l| l.join().ok());
                let said = said.unwrap_or_default();
                looking = Some(look_in_rooms(dirs, &vault.root, clock.clone(), said));
            }
        }
        if last_slips.is_none_or(|t: Instant| t.elapsed() >= slips_every)
            && slipping.as_ref().is_none_or(JoinHandle::is_finished)
        {
            last_slips = Some(Instant::now());
            slipping = Some(raise_slips(dirs, &vault.root, &store, clock.clone()));
        }
        let wait = if embedding {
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
        let mut events = Vec::new();
        // `tx` is held above, so the channel only ever times out.
        if let Ok(event) = rx.recv_timeout(wait) {
            events.push(event);
        }
        events.extend(rx.try_iter());
        if deaf_watch() {
            events.clear();
        }
        due = Instant::now() >= next;
        for event in &events {
            if event.is_err() {
                usage::count(&store, clock.today(), Event::ErrorWatch, None);
            }
            if matters(&vault.root, event) {
                due = true;
                heard = true;
                routine = false;
            }
        }
    }
}

/// The reranker and how many workers it was loaded with.
type Scorer = (Arc<dyn Reranker>, usize);

type Service = (
    Vault,
    Index,
    Option<Arc<dyn EmbeddingProvider>>,
    Option<Scorer>,
);

/// How long background work waits for a person's request to the models.
const YIELD: Duration = Duration::from_millis(10);

/// The reranker the daemon holds. A debug build told to use the test embedder, with no ONNX
/// Runtime to load the model in, scores by shared words instead, so a test needs no model.
fn load_reranker() -> Option<Scorer> {
    if cfg!(debug_assertions)
        && std::env::var_os("BRAIN_TEST_EMBEDDER").is_some()
        && std::env::var_os("ORT_DYLIB_PATH").is_none()
    {
        return Some((Arc::new(WordOverlap), 1));
    }
    let workers = rerank::host_workers();
    LocalReranker::load(workers)
        .map_err(|e| {
            eprintln!(
                "{}",
                terminal(&format!("reranking off, search is not judged: {e:#}"))
            )
        })
        .ok()
        .map(|scorer| (Arc::new(scorer) as Arc<dyn Reranker>, workers))
}

/// What the daemon serves the notes folder at `root` with: the vault, its index and the models.
fn start(dirs: &Dirs, root: &Path, clock: &dyn Clock) -> anyhow::Result<Service> {
    let vault = Vault::open(root)?;
    wait_at_gate("BRAIN_TEST_START_GATE");
    let idx = writer_index(dirs, &vault, clock.now())?;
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
    Ok((vault, idx, provider, load_reranker()))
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
        // Sent first, so a test that reads the line knows the loop has the report.
        let _ = tx.send(result);
        for line in lines {
            eprintln!("{}", terminal(&line));
        }
    };
    let mut watcher = notify_debouncer_full::new_debouncer_opt::<_, notify::RecommendedWatcher, _>(
        config, heard, NoCache,
    )?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

/// For a test, in a debug build: one line for each path the watcher reports, with how long the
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

#[cfg(not(debug_assertions))]
fn heard_lines(_: &DebounceEventResult) -> Vec<String> {
    Vec::new()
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
    store: &Path,
    provider: Option<Arc<dyn EmbeddingProvider>>,
    reranker: Option<Arc<dyn Reranker>>,
    waiting: Option<Arc<AtomicUsize>>,
    clock: Arc<dyn Clock>,
    scores: Arc<Mutex<Scores>>,
) -> JoinHandle<()> {
    let (data, store) = (data.to_path_buf(), store.to_path_buf());
    std::thread::spawn(move || {
        brain_platform::process::give_way();
        // Taken out and put back, as only one recheck runs at a time: the lock is never held
        // across one, so a recheck that panics loses the memory and no more.
        let mut told = std::mem::take(&mut *scores.lock().unwrap());
        let before = told.pairs_scored();
        let filled = Index::open(&data).and_then(|idx| {
            let activity = Activity::open(&store)?;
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
        *scores.lock().unwrap() = told;
        match filled {
            Ok(n) => eprintln!("recheck: {n} gaps filled, {scored} pairs scored"),
            Err(e) => eprintln!("{}", terminal(&format!("recheck failed: {e:#}"))),
        }
    })
}

/// One look for held room posts that are due. What failed as a whole is returned, to be said
/// once; a post that fails is said by `scheduled::fire` itself.
fn post_scheduled(
    dirs: &Dirs,
    root: &Path,
    clock: &dyn Clock,
    unsent: &mut HashSet<String>,
) -> Option<String> {
    let fired = Config::load(dirs).and_then(|config| {
        scheduled::fire(
            &dirs.data,
            root,
            &config,
            clock.now(),
            &jiff::tz::TimeZone::system(),
            unsent,
        )
    });
    match fired {
        Ok(0) => None,
        Ok(n) => {
            eprintln!("scheduled posts: {n} posted");
            None
        }
        Err(e) => Some(format!("scheduled posts: {e:#}")),
    }
}

/// What the looks in rooms have said, so what stays wrong is said once.
#[derive(Default)]
struct Said {
    /// Each node whose close was refused, with the state it was then in and why.
    refused: HashMap<String, String>,
    /// What the last sweep could not read.
    unread: HashSet<String>,
    /// What the last look said of held posts it could not read, or that wait for another vault.
    unsent: HashSet<String>,
    /// Why the held posts could not be looked at.
    unposted: Option<String>,
    /// Each wake that could not be posted, or written down, and why.
    owed: HashMap<String, String>,
    /// The same of nodes past a date.
    late: HashMap<String, String>,
}

/// Closes each node whose answer is posted, then posts the held posts that are due and what each
/// owner is owed, then what is past a date, beside the daemon's loop: it reads every room a node waits in, which no save
/// should wait on. In that order, so nothing is asked again that was answered while no daemon ran.
fn look_in_rooms(
    dirs: &Dirs,
    root: &Path,
    clock: Arc<dyn Clock>,
    mut said: Said,
) -> JoinHandle<Said> {
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    std::thread::spawn(move || {
        let swept =
            is_folder(&root).then(|| close_answered(&dirs, &root, &*clock, &mut said.refused));
        // A folder that is away, or went meanwhile, is waited for and said once by the loop.
        if let Some(swept) = swept
            && is_folder(&root)
        {
            let unread = swept.unwrap_or_else(|e| [format!("{e:#}")].into());
            for why in unread.difference(&said.unread) {
                eprintln!("{}", terminal(&format!("answers: {why}")));
            }
            said.unread = unread;
        }
        let unposted = post_scheduled(&dirs, &root, &*clock, &mut said.unsent);
        if let Some(why) = &unposted
            && unposted != said.unposted
        {
            eprintln!("{}", terminal(why));
        }
        said.unposted = unposted;
        // Of a graph that cannot be opened the sweep has said why.
        if is_folder(&root)
            && let Ok(mut work) = work_cmd::graph_of(&dirs, Some(&root))
        {
            let owed = post_wakes(&dirs, &root, &*clock, &work)
                .unwrap_or_else(|e| [(String::new(), format!("{e:#}"))].into());
            for (wake, why) in &owed {
                if said.owed.get(wake) != Some(why) {
                    eprintln!("{}", terminal(&format!("wakes: {why}")));
                }
            }
            said.owed = owed;
            said.late = late::look(&dirs, &root, clock.now(), &mut work, &said.late);
        }
        said
    })
}

/// Tells each node's owner what became of its blocker, one post for each wake owed; gives each
/// that could not be posted, with why. That one stays owed and stops no other. This is the one
/// place a wake is posted, so one written with no daemon running waits here, and one posted by a
/// daemon that died before it said so is found in its room and not posted again.
fn post_wakes(
    dirs: &Dirs,
    root: &Path,
    clock: &dyn Clock,
    work: &Work,
) -> anyhow::Result<HashMap<String, String>> {
    let now = clock.now();
    let mut failed: HashMap<_, _> = wakes::look(work, now.as_millisecond())?
        .into_iter()
        .map(|(node, why)| {
            let said = format!("the owner of {node} is not told of its blocker: {why}");
            (node, said)
        })
        .collect();
    let mut config = None;
    let mut after = String::new();
    while let Some(wake) = wakes::next(work, &after)? {
        after.clone_from(&wake.id);
        // To the second, as a post's time is, or its room would seem not to hold it.
        let at = jiff::Timestamp::from_second(wake.at_ms.div_euclid(1000))?;
        // A clock set back: a post made now would be dated before it was owed, and not found.
        if at > now {
            continue;
        }
        // No try can post it, so it is said of its node and left.
        if wake.room.is_empty() {
            let said = format!(
                "the owner of {} is not told of its blocker: it was blocked by an earlier release, \
                 which kept no room, or its room holds a listed name",
                wake.node
            );
            failed.insert(wake.id, said);
            continue;
        }
        let config = match &mut config {
            Some(config) => config,
            none => none.insert(Config::load(dirs)?),
        };
        let posted = scheduled::post_owed(
            &dirs.data,
            root,
            config,
            now,
            work_cmd::AUTHOR,
            (&wake.vault, &wake.room),
            &wake.text,
            wake.id.parse()?,
            at,
        );
        match posted {
            Ok(()) => set_wake_posted(work, &wake.id, now.as_millisecond())?,
            Err(why) => {
                let said = format!("{} is not posted, and is tried again: {why}", wake.id);
                failed.insert(wake.id, said);
            }
        }
    }
    Ok(failed)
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
    let mut work = work_cmd::graph_of(dirs, Some(root))?;
    let now_ms = clock.now().as_millisecond();
    let swept = sweep(&mut work, &rooms, now_ms)?;
    for (node, close) in swept.closes {
        match close {
            Ok(done) => {
                refused.remove(&node);
                for post in done.cancel_follow_ups {
                    if let Err(e) = scheduled::cancel(&dirs.data, root, &post)
                        && !e.is::<scheduled::AlreadyPosted>()
                    {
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
                let state = format!("{state}: {why}");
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
        let from = jiff::Timestamp::from_second(since_s)?;
        let posts = room::posts_since(self.vault, room, from)?.into_iter();
        Ok(posts
            .filter_map(|p| match p.read {
                Ok(m) => Some(RoomPost {
                    uuid: m.id,
                    author: m.author,
                    text: m.body,
                    // The time the room is read by; a file with none is no post.
                    at_s: room::posted_at(&p.file)?.as_second(),
                    copy_of: m.copy_of,
                    at_terminal: m.at_terminal,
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
fn raise_slips(dirs: &Dirs, root: &Path, store: &Path, clock: Arc<dyn Clock>) -> JoinHandle<()> {
    let (dirs, root, store) = (dirs.clone(), root.to_path_buf(), store.to_path_buf());
    std::thread::spawn(move || {
        let raised = Vault::open(&root).and_then(|vault| {
            let config = Config::load(&dirs)?;
            slips::tick(&dirs.data, &store, &vault, &config, clock.now())
        });
        match raised {
            Ok(0) => {}
            Ok(n) => eprintln!("slips: {n} posted"),
            // A folder that is away is waited for, and said once, by the loop.
            Err(_) if !is_folder(&root) => {}
            Err(e) => eprintln!("{}", terminal(&format!("slips failed: {e:#}"))),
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
    let Ok(events) = result else {
        return true;
    };
    events.iter().any(|e| {
        e.need_rescan()
            || e.paths.iter().any(|p| {
                let Ok(rel) = p.strip_prefix(root) else {
                    return true;
                };
                let hidden = rel.components().any(
                    |c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('.')),
                );
                !hidden
                    && (p.extension().is_some_and(|x| x == "md")
                        || matches!(
                            e.kind,
                            EventKind::Create(_)
                                | EventKind::Modify(ModifyKind::Name(_))
                                | EventKind::Remove(_)
                        ))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    use brain_platform::fs::{Privacy, create_dir_private, rename_within, write_atomic};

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
        Config::update(&dirs, |_| Ok(Config::new(old.clone(), "robin".into()))).unwrap();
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
            &dirs.data.join(brain_index::files::STORE),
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
            &dirs.data.join(brain_index::files::STORE),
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
            assert_eq!(backstop(took, before), wait, "{took:?} after {before:?}");
        }
    }
}
