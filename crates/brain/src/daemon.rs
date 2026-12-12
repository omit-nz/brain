//! `brain daemon`: the index's one writer. It holds the writer lock for as long as it runs,
//! watches the vault and brings the index up to date after any change that can matter, so a
//! saved note is searchable seconds later. `brain index` and `brain import` defer to it.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use brain::update;
use brain_index::activity::Activity;
use brain_index::owners::Owner;
use brain_index::store::{DOUBT, MOVED, Store, Updating};
use brain_index::vaults::Doubted;
use brain_index::{Index, Reindexed, Scores, embed};
use brain_note::{Vault, mark};
use brain_platform::clock::Clock;
use brain_platform::dialog::{self, Answer};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{DirId, Lock, create_dir_private, is_folder};
use brain_platform::process;
use brain_report::Event;
use ll_core::embed::EmbeddingProvider;
use notify::event::ModifyKind;
use notify::{EventKind, EventKindMask, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, NoCache};

use crate::config::Config;
use crate::import::{self, Archive, Followed, Written};
use crate::memory_trim::Trimmer;
use crate::out::terminal;
use crate::owners::request::{self, Declaration, Request};
use crate::sessions;
use crate::setup::resolved;
use crate::share;
use crate::{asks, owners, room};
use crate::{gaps, hours_bridge, hours_cmd, plugin, slips, usage};
use brain_platform::fs::wait_at_gate;

/// A routine full pass comes this long after the last at the latest, for whatever the watcher
/// missed. A watch can be dead from the moment it starts, so it comes sooner where a pass is
/// cheap (`backstop`), and no sooner than `BACKSTOP_FLOOR`.
const BACKSTOP: Duration = Duration::from_secs(600);
const BACKSTOP_FLOOR: Duration = Duration::from_secs(60);
const IDLE_PER_PASS: u32 = 50;
/// When a pass failed, or missed a note it will call gone on the next, the next pass comes this
/// soon.
const RETRY: Duration = Duration::from_secs(6);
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
/// How often every owned room is checked, so a start missed while the daemon was down happens.
const OWNERS_EVERY: Duration = Duration::from_secs(600);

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
    Ok(Some(Asking {
        vault,
        folder,
        offs,
        answer: dialog::ask_beside(title, text, yes),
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

/// The window open about an owner declaration.
struct Owning {
    request: Declaration,
    answer: Receiver<io::Result<Answer>>,
}

/// One look at the owner requests, which never waits: the open window's answer, or else, when
/// `free` (no other window is open), the next request. What came of either is the line to say;
/// a look with nothing to say is `None`.
fn owner_turn(
    dirs: &Dirs,
    vault: &Vault,
    now: jiff::Timestamp,
    open: &mut Option<Owning>,
    free: bool,
) -> Option<String> {
    let said = match open.take() {
        Some(owning) => match owning.answer.try_recv() {
            Err(TryRecvError::Empty) => {
                *open = Some(owning);
                return None;
            }
            got => {
                let room = &owning.request.room;
                let kept = match got {
                    Ok(Ok(Answer::Yes)) => owner_yes(dirs, vault, &owning.request, now)
                        .map(|()| format!("room {room:?} is owned as the window was answered")),
                    Ok(Ok(_)) => Ok(format!("room {room:?} keeps its owner: the window said no")),
                    Ok(Err(e)) => Err(anyhow::Error::from(e)
                        .context(format!("the window about room {room:?} did not work"))),
                    Err(e) => Err(anyhow::Error::from(e).context("the window's thread stopped")),
                };
                request::done(dirs).and(kept)
            }
        },
        None if free => match request::take(dirs, now) {
            Ok(None) => return None,
            Ok(Some(Request::Remove { room, .. })) => Store::open(&dirs.data)
                .and_then(|s| s.remove_owner(&room))
                .and_then(|_| request::done(dirs))
                .map(|()| format!("room {room:?} has no owner")),
            Ok(Some(Request::Declare(d))) => {
                let (title, text, yes) = request::window(&d);
                let answer = dialog::ask_beside(title, text, yes);
                *open = Some(Owning { request: d, answer });
                return None;
            }
            Err(e) => Err(e),
        },
        None => return None,
    };
    Some(format!(
        "owners: {}",
        said.unwrap_or_else(|e| format!("{e:#}"))
    ))
}

/// Makes the room of the owner the person said yes to and marks the posts already there seen by
/// it, so its first run reads only what came after, then stores it, once what the window showed
/// still holds. The owner is stored last, so a yes that was not kept stored nothing.
fn owner_yes(
    dirs: &Dirs,
    vault: &Vault,
    d: &Declaration,
    now: jiff::Timestamp,
) -> anyhow::Result<()> {
    let checked = || -> anyhow::Result<()> {
        ensure!(is_folder(&d.folder), "the folder is gone");
        let program = d.start.first().context("the request names no program")?;
        ensure!(
            Path::new(program).is_file(),
            "the program {program:?} is gone"
        );
        ensure!(
            owners::repo_of(&d.folder)?.common == d.repo,
            "the folder's repository changed since the window asked; declare the owner again"
        );
        let names = room::post_names(vault, &d.room)?;
        // A post that lands from here on is the owner's to read.
        wait_at_gate("BRAIN_TEST_OWNER_GATE");
        let folder = vault.root.join(room::folder(&d.room));
        if !is_folder(&folder) {
            create_dir_private(&folder)?;
        }
        room::mark_seen(
            vault,
            &dirs.data,
            &d.room,
            &d.reader,
            &names.iter().collect::<Vec<_>>(),
        )?;
        Store::open(&dirs.data)?.set_owner(&Owner {
            room: d.room.clone(),
            reader: d.reader.clone(),
            name_key: asks::name(&d.reader),
            folder: d.folder.clone(),
            repo: d.repo.clone(),
            start: d.start.clone(),
            env: d.env.clone(),
            declared: now,
        })
    };
    checked().with_context(|| format!("room {:?}: the yes was not kept", d.room))
}

/// One batch of past sessions, and how long to wait for the next. Each failure is said once,
/// and none stops anything else.
fn read_sessions(dirs: &Dirs, clock: &dyn Clock, said: &mut HashSet<String>) -> Duration {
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
/// an older release's, before it opens.
pub fn writer_index(dirs: &Dirs, vault: &Vault, now: jiff::Timestamp) -> anyhow::Result<Index> {
    if let Some(u) = brain_index::upgrade::ready(&dirs.data, vault, now)? {
        eprintln!(
            "brain upgraded its record of your notes: {} notes, {} ids kept, {} vectors kept",
            u.records, u.ids_kept, u.vectors_kept
        );
    }
    // Hours are not the notes: a record of them that cannot come back keeps no note from serving.
    if let Err(e) = hours_cmd::ready(dirs, now) {
        eprintln!("{}", terminal(&format!("{e:#}")));
    }
    Index::open(&dirs.data)
}

/// One pass over the followed auto-memory, when one is followed and no other command holds the
/// import ledger. The config is read each time, so following starts without a restart.
fn follow_memory(
    dirs: &Dirs,
    idx: &mut Index,
    clock: &dyn Clock,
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
        let r = idx.reindex(vault, clock.now())?;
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
    let (vault, mut idx, provider, rx, mut watcher) = match start(dirs, &root, &**clock) {
        // Moved while this started: the wait above finds it.
        Err(_) if !root.is_dir() => return Ok(None),
        started => started?,
    };
    let store = usage::store(dirs);
    let mut passes = 0u64;
    let mut due = true;
    let mut embedding = false;
    let mut rewatch = false;
    let mut changed = false;
    let mut last_recheck: Option<Instant> = None;
    let mut rechecking: Option<JoinHandle<()>> = None;
    let recheck_every = test_ms("BRAIN_TEST_RECHECK_EVERY_MS").unwrap_or(RECHECK_EVERY);
    let mut last_slips: Option<Instant> = None;
    let mut slipping: Option<JoinHandle<()>> = None;
    let slips_every = test_ms("BRAIN_TEST_SLIPS_EVERY_MS").unwrap_or(slips::EVERY);
    // Started on the first turn that finds owners on, so turning them on needs no restart, and
    // again on the turn after it died.
    let mut owners_feed: Option<(mpsc::Sender<String>, JoinHandle<()>)> = None;
    // Kept from one recheck to the next, so each asks the cross-encoder only for what is new.
    let scores = Arc::new(Mutex::new(Scores::default()));
    let mut last_send: Option<Instant> = None;
    let mut last_update: Option<Instant> = None;
    let mut last_follow: Option<Instant> = None;
    let mut follow_said = None;
    let mut trimmer = Trimmer::default();
    let mut trim_said = None;
    let mut owner_said = None;
    let mut hours = hours_cmd::Turn::default();
    let mut hours_said = None;
    let mut ready_said = None;
    let mut hours_unreadable = false;
    let send_every = test_ms("BRAIN_TEST_SEND_EVERY_MS").unwrap_or(SEND_EVERY);
    let bridge_every = test_ms("BRAIN_TEST_BRIDGE_EVERY_MS").unwrap_or(BRIDGE_EVERY);
    let mut last_bridge: Option<Instant> = None;
    let mut bridging: Option<JoinHandle<Option<String>>> = None;
    let mut bridge_said = None;
    let mut mark_said = None;
    let mut next_sessions = Instant::now();
    let mut sessions_said = HashSet::new();
    let mut next = Instant::now();
    let mut last_request: Option<Instant> = None;
    let mut asking = None;
    let mut owning = None;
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
        // A record of hours gone, emptied or found unreadable while brain runs is brought back at
        // the next turn: every hours door waits on it, since only this process may.
        if std::mem::take(&mut hours_unreadable) || brain_hours::lost(&dirs.data) {
            let said = hours_cmd::ready(dirs, clock.now())
                .err()
                .map(|e| format!("{e:#}"));
            if said.is_some() && said != ready_said {
                eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
            }
            ready_said = said;
        }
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
            let _ = watcher.unwatch(&vault.root);
            rewatch = true;
            due = true;
            routine = false;
        }
        let polled = last_request.is_none_or(|t: Instant| t.elapsed() >= requests_every());
        // A window says how many notes a folder holds, so a waiting request gets a pass of its
        // own first: a note saved a moment ago is counted.
        let request = polled && asking.is_none() && owning.is_none() && share::waiting(dirs);
        due |= request;
        routine &= !request;
        if due {
            if rewatch && watcher.watch(&vault.root, RecursiveMode::Recursive).is_ok() {
                rewatch = false;
            }
            let started = Instant::now();
            // A folder that is away is sought above and waited for: there is nothing to pass over.
            match (!away).then(|| idx.reindex(&vault, clock.now())) {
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
                    let _ = watcher.unwatch(&vault.root);
                    rewatch = true;
                    embedding = provider.is_some();
                }
            }
            // At start and hourly; a pass comes at least every BACKSTOP, so the hour holds.
            if last_send.is_none_or(|t: Instant| t.elapsed() >= send_every) {
                last_send = Some(Instant::now());
                if let Err(e) = brain_reflex::prune(&dirs.data, clock.now()) {
                    eprintln!("{}", terminal(&format!("pruning traces failed: {e:#}")));
                }
                // One a day: a copy already made today is kept as it is.
                if let Err(e) = brain_index::store::copy_today(&dirs.data, clock.today()) {
                    eprintln!("{}", terminal(&format!("{e:#}")));
                }
                // A record of hours that opens but does not read whole is brought back within the
                // hour, by the check a turn's size look and open cannot make.
                if let Err(e) = hours_cmd::ready(dirs, clock.now())
                    .and_then(|()| brain_hours::copy_today(&dirs.data, clock.today()))
                {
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
            let said = match follow_memory(dirs, &mut idx, &**clock) {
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
                .turn(
                    dirs,
                    clock.now(),
                    asking.is_some() || owning.is_some() || hours.is_asking(),
                )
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
                    .turn(
                        dirs,
                        clock.now(),
                        asking.is_some() || owning.is_some() || trimmer.is_asking(),
                    )
                    .err()
                    .inspect(|e| hours_unreadable = hours_cmd::lost(e))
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
            // One window at a time: an owner's waits for any share, hours or trim window.
            let free = asking.is_none() && !hours.is_asking() && !trimmer.is_asking();
            // A request that keeps failing is taken again every poll: its line is said once.
            let said = owner_turn(dirs, &vault, clock.now(), &mut owning, free);
            if said.is_some() && said != owner_said {
                eprintln!("{}", terminal(said.as_deref().unwrap_or_default()));
            }
            owner_said = said;
        }
        if Instant::now() >= next_sessions {
            next_sessions = Instant::now() + read_sessions(dirs, &**clock, &mut sessions_said);
        }
        // One batch a turn, so a save made during a long first embed waits for one batch only.
        if embedding && let Some(p) = &provider {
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
            rechecking = Some(recheck(&dirs.data, &store, provider, clock, scores));
        }
        if owners_feed.as_ref().is_none_or(|(_, t)| t.is_finished())
            && Config::load(dirs).is_ok_and(|c| c.owners.enabled)
        {
            owners_feed = Some(start_owners(dirs, &vault.root, clock.clone()));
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
            next.saturating_duration_since(Instant::now())
                .min(followed.unwrap_or_default())
                .min(asked.unwrap_or_default())
                .min(next_sessions.saturating_duration_since(Instant::now()))
                .min(slipped.unwrap_or(Duration::MAX))
        };
        let mut events = Vec::new();
        match rx.recv_timeout(wait) {
            Ok(event) => events.push(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => anyhow::bail!("the vault watcher stopped"),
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
                routine = false;
            }
            if let (Some((feed, _)), Ok(happened)) = (&owners_feed, event) {
                for room in happened
                    .iter()
                    .flat_map(|e| &e.paths)
                    .filter_map(|p| room_of(&vault.root, p))
                {
                    let _ = feed.send(room);
                }
            }
        }
    }
}

type Service = (
    Vault,
    Index,
    Option<Arc<dyn EmbeddingProvider>>,
    Receiver<DebounceEventResult>,
    notify_debouncer_full::Debouncer<notify::RecommendedWatcher, NoCache>,
);

/// What the daemon serves the notes folder at `root` with: the vault, its index, the embedder and
/// the watcher.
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
    let (tx, rx) = mpsc::channel();
    // The default file-id cache walks the tree following links; the daemon needs no rename
    // pairing, so it keeps none, and the watcher itself follows no link, as the vault walk does not.
    let config = notify_debouncer_full::Config::default().with_notify_config(
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE)
            .with_follow_symlinks(false),
    );
    let mut watcher = notify_debouncer_full::new_debouncer_opt::<_, notify::RecommendedWatcher, _>(
        config, tx, NoCache,
    )?;
    watcher.watch(&vault.root, RecursiveMode::Recursive)?;
    Ok((vault, idx, provider, rx, watcher))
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
    clock: Arc<dyn Clock>,
    scores: Arc<Mutex<Scores>>,
) -> JoinHandle<()> {
    let (data, store) = (data.to_path_buf(), store.to_path_buf());
    std::thread::spawn(move || {
        // Taken out and put back, as only one recheck runs at a time: the lock is never held
        // across one, so a recheck that panics loses the memory and no more.
        let mut told = std::mem::take(&mut *scores.lock().unwrap());
        let before = told.pairs_scored();
        let filled = Index::open(&data).and_then(|idx| {
            let activity = Activity::open(&store)?;
            gaps::recheck(&idx, &activity, provider.as_deref(), &*clock, &mut told)
        });
        let scored = told.pairs_scored() - before;
        *scores.lock().unwrap() = told;
        match filled {
            Ok(n) => eprintln!("recheck: {n} gaps filled, {scored} pairs scored"),
            Err(e) => eprintln!("{}", terminal(&format!("recheck failed: {e:#}"))),
        }
    })
}

/// The room anything at `path` is in: a check of a room with nothing new starts nothing.
fn room_of(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root.join(room::ROOMS)).ok()?;
    Some(rel.components().next()?.as_os_str().to_str()?.to_string())
}

/// Starts owners beside the daemon's loop: one room at a time from `feed`, every owned room each
/// `OWNERS_EVERY` and once at the start, so no save waits on a check.
fn start_owners(
    dirs: &Dirs,
    root: &Path,
    clock: Arc<dyn Clock>,
) -> (mpsc::Sender<String>, JoinHandle<()>) {
    let (feed, rooms) = mpsc::channel::<String>();
    let (dirs, root) = (dirs.clone(), root.to_path_buf());
    let every = test_ms("BRAIN_TEST_OWNERS_BACKSTOP_MS").unwrap_or(OWNERS_EVERY);
    let thread = std::thread::spawn(move || {
        let mut next = Instant::now();
        let mut said = None;
        loop {
            let mut waiting = BTreeSet::new();
            match rooms.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(room) => {
                    waiting.insert(room);
                    waiting.extend(rooms.try_iter());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let all = Instant::now() >= next;
            if all {
                next = Instant::now() + every;
            }
            let started = Vault::open(&root).and_then(|vault| {
                let brain = std::env::current_exe()?;
                if all {
                    return owners::start_all_waiting(&dirs, &vault, clock.now(), &brain);
                }
                owners::start_waiting(
                    &dirs,
                    &vault,
                    waiting.iter().map(String::as_str),
                    clock.now(),
                    &brain,
                )
            });
            // A check that keeps failing is said once, until it fails another way; a store being
            // updated is no failure.
            let now_said = started
                .err()
                .filter(|e| !e.is::<Updating>())
                .map(|e| format!("owners: {e:#}"));
            if now_said.is_some() && now_said != said && is_folder(&root) {
                eprintln!("{}", terminal(now_said.as_deref().unwrap_or_default()));
            }
            said = now_said;
        }
    });
    (feed, thread)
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
            assert_eq!(backstop(took, before), wait, "{took:?} after {before:?}");
        }
    }
}
