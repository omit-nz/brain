//! `brain room watch`: each new post in a room as one fenced line, as it lands. The watch sleeps
//! until the room's folder changes, so it starts nothing on a timer; a re-read every minute
//! catches an event the operating system dropped.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use brain_note::Vault;
use brain_platform::clock::Clock;
use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
use jiff::Timestamp;
use notify::{EventKindMask, RecursiveMode, Watcher};

use crate::asks;
use crate::daemon::test_ms;
use crate::held_watch::Held;
use crate::mcp::fence_posts;
use crate::room::{self, Post};
use crate::slips;
use crate::wake::{self, Batch};

/// How long a watch sleeps with no event before it reads the room again.
const REREAD: Duration = Duration::from_secs(60);

/// The wait before a watch's `step`th timed re-read: a second, then twice as long each time up to
/// `reread`. A post made between a watch's first read and its event stream going live has no event
/// to wake it, and a new watch may be in that gap, so it looks again soon.
pub(crate) fn reread_gap(step: u32, reread: Duration) -> Duration {
    Duration::from_secs(1)
        .saturating_mul(1u32.checked_shl(step).unwrap_or(u32::MAX))
        .min(reread)
}

/// How long a post that does not read is left for the rest of its write before it is named as
/// unreadable: a sync tool or a notes app may write a file in more than one go.
const SETTLE: Duration = Duration::from_secs(2);

/// The most events one wake takes from the queue before it reads.
const DRAIN_MAX: usize = 1024;

/// The fewest seconds between two arms that an error event asked for.
const REARM_GAP: Duration = Duration::from_secs(1);

/// A slip is written as `brain`, and is nobody's own, even a reader of that name. A post that
/// names a session is the reader's own only from the reader's session, and a reader in a session
/// does not take one that names none as its own; a reader in no session is judged by the name alone.
fn own(p: &Post, reader: &str) -> bool {
    matches!(&p.read, Ok(m) if m.slip_of.is_none()
    && m.author == reader
    && match (&m.session, crate::push::session()) {
        (Some(post), Some(mine)) => *post == mine,
        (None, Some(_)) => false,
        (_, None) => true,
    })
}

/// What a watch takes from the unseen posts: one it cannot read, so it is named; its reader's
/// own, to be marked seen unprinted; and any other with words in it that, under `named`, names
/// the reader or is addressed to it, so a reader watching as `ana [c4e2a9]` keeps "For ana", and
/// a slip naming it by any session's suffix, since an asker's later session carries the ask on. A
/// post still empty is left for the write that fills it.
pub(crate) fn keep(p: &Post, reader: &str, named: bool) -> bool {
    match &p.read {
        Err(_) => true,
        Ok(m) => {
            own(p, reader)
                || (!m.body.trim().is_empty()
                    && (!named
                        || room::names(&m.title, reader)
                        || room::names(&m.body, reader)
                        || crate::asks::addressees(&m.body, "")
                            .contains(&crate::asks::name(reader))
                        || (m.slip_of.is_some()
                            && !crate::asks::name(reader).is_empty()
                            && room::names(&m.body, &crate::asks::name(reader)))))
        }
    }
}

/// `posts` as the lines they are said in, a line each.
fn said_as(posts: &[&Post]) -> Vec<String> {
    #[cfg(test)]
    tests::FENCED.with(|n| n.set(n.get() + posts.len()));
    let fenced = fence_posts(posts).into_iter();
    fenced.map(|f| f.replace('\n', "&#10;")).collect()
}

/// Whether a post read cleanly, or has stood unread long enough that its write is done. A file
/// with no time, or one dated ahead, has nothing to wait for.
fn settled(vault: &Vault, p: &Post) -> bool {
    p.read.is_ok()
        || fs::metadata(vault.root.join(&p.rel))
            .and_then(|m| m.modified())
            .map_or(true, |t| t.elapsed().map_or(true, |age| age >= SETTLE))
}

/// What a watch passes over: posts holding one of `ignore`, and, when `kinds` is not empty, posts
/// of any other kind.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pass<'a> {
    pub ignore: &'a [String],
    pub kinds: &'a [room::Kind],
}

/// Whether a post's title or text holds one of `pass.ignore`, in any case, or its kind is not one
/// of `pass.kinds`. One that cannot be read is never passed over.
fn ignored(p: &Post, pass: Pass) -> bool {
    p.read.as_ref().is_ok_and(|m| {
        let text = format!("{}\n{}", m.title, m.body).to_lowercase();
        pass.ignore.iter().any(|i| text.contains(&i.to_lowercase()))
            || (!pass.kinds.is_empty() && !pass.kinds.contains(&m.effective_kind()))
    })
}

/// One room a reader hears: its posts are printed only while the room's watch mark holds `mark`.
/// With no mark the room is only peeked at: this watch keeps what it was given to itself, and
/// writes nothing.
#[derive(Clone)]
pub(crate) struct Follow {
    pub room: String,
    pub reader: String,
    pub named: bool,
    pub mark: Option<String>,
    /// Its posts are held until one is due.
    pub batch: Option<Batch>,
}

/// Whether the follow's watch mark is still its own.
fn holds_mark(data: &Path, f: &Follow) -> bool {
    f.mark.as_ref().is_none_or(|mark| {
        let marked = room::reader_file(&f.room, &f.reader, "watch");
        fs::read(data.join(marked)).ok().as_deref() == Some(mark.as_bytes())
    })
}

/// Whether brain knows a name. The readers are listed only when a verdict asks, and once a pass.
/// A lookup that fails knows nobody, which wakes the reader and holds nothing back.
fn lookup<'a>(vault: &'a Vault, data: &'a Path) -> impl Fn(&str) -> bool + 'a {
    let readers = OnceCell::new();
    let seen = RefCell::new(HashMap::new());
    move |name| {
        *seen
            .borrow_mut()
            .entry(name.to_string())
            .or_insert_with(|| {
                let loaded = readers.get_or_init(|| asks::Readers::load(vault, data).ok());
                loaded.as_ref().is_some_and(|r| r.knows(data, name))
            })
    }
}

/// When each post a batched follow would print now is due, and when to look again at one still
/// being written: the pass that prints may find it written.
fn dues(
    vault: &Vault,
    data: &Path,
    f: &Follow,
    pass: Pass,
    peeked: &std::collections::HashSet<PathBuf>,
    now: Timestamp,
    known: &dyn Fn(&str) -> bool,
) -> Vec<Timestamp> {
    let Some(batch) = f.batch.as_ref().filter(|_| holds_mark(data, f)) else {
        return Vec::new();
    };
    let folder = room::folder(&f.room);
    let writing = Cell::new(false);
    let page = room::peek_new(
        vault,
        data,
        &f.room,
        &f.reader,
        |file| peeked.contains(&folder.join(file)),
        |p| {
            let wait = !settled(vault, p);
            writing.set(writing.get() || wait);
            !wait && keep(p, &f.reader, f.named)
        },
        usize::MAX,
    );
    // A room that does not read is said by the read that follows.
    let Ok(page) = page else {
        return Vec::new();
    };
    let again = writing.get().then(|| now + SETTLE);
    page.posts
        .iter()
        .filter(|p| !ignored(p, pass) && !own(p, &f.reader))
        .filter_map(|p| wake::due_at(p, &f.room, &f.reader, batch, known))
        .chain(again)
        .collect()
}

/// The longest a watch goes between writing its liveness stamps while events keep arriving.
pub(crate) const STAMP_EVERY: Duration = Duration::from_secs(30);

/// What one file event means to a watch.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Dispatch {
    /// Nothing the watch follows.
    Ignore,
    /// The session's push file changed: read the follows again.
    Reload,
    /// The event says too little to tell which room: read every followed room.
    RescanAll,
    /// The platform reported an error: as `RescanAll`, but arming again waits out the gap.
    Failed,
    /// Posts changed in these followed rooms; `dir_changed` holds those whose own folder was
    /// made, moved or removed.
    Rooms {
        rooms: BTreeSet<String>,
        dir_changed: BTreeSet<String>,
    },
}

/// The positions in `follows` of each room's follows, by room name in lower case, as a room's
/// folder is matched without regard to case.
pub(crate) fn index_follows(follows: &[Follow]) -> HashMap<String, Vec<usize>> {
    let mut by_room: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in follows.iter().enumerate() {
        by_room
            .entry(f.room.to_ascii_lowercase())
            .or_default()
            .push(i);
    }
    by_room
}

/// What is left of `path` after `base`, comparing each part without regard to case, as the
/// operating systems that fold case and the paths they report may differ in it. Empty when the
/// two are the same.
fn strip_prefix_ci(path: &Path, base: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for want in base.components() {
        let got = parts.next()?;
        if !got
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&want.as_os_str().to_string_lossy())
        {
            return None;
        }
    }
    Some(parts.collect())
}

fn same_path_ci(a: &Path, b: &Path) -> bool {
    strip_prefix_ci(a, b).is_some_and(|rest| rest.as_os_str().is_empty())
}

/// Sorts one file event: which followed rooms it touched, by its paths alone, so it reads the
/// same on every platform. A file or folder inside a room whose name starts with a dot is the
/// writer's own scratch or a notes app's, and is passed over.
pub(crate) fn classify_event(
    event: &notify::Event,
    rooms: &Path,
    also: Option<&Path>,
    by_room: &HashMap<String, Vec<usize>>,
) -> Dispatch {
    if also.is_some_and(|a| event.paths.iter().any(|p| same_path_ci(p, a))) {
        return Dispatch::Reload;
    }
    if event.need_rescan() || event.paths.is_empty() {
        return Dispatch::RescanAll;
    }
    let mut matched = BTreeSet::new();
    let mut dir_changed = BTreeSet::new();
    for p in &event.paths {
        let Some(rel) = strip_prefix_ci(p, rooms) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            return Dispatch::RescanAll;
        }
        let mut parts = rel.components();
        let Some(Component::Normal(first)) = parts.next() else {
            continue;
        };
        let room = first.to_string_lossy().to_ascii_lowercase();
        let mut rest = parts.peekable();
        if rest
            .clone()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if by_room.contains_key(&room) {
            if rest.peek().is_none() {
                dir_changed.insert(room.clone());
            }
            matched.insert(room);
        }
    }
    if matched.is_empty() {
        Dispatch::Ignore
    } else {
        Dispatch::Rooms {
            rooms: matched,
            dir_changed,
        }
    }
}

/// Whether a watch writes its liveness stamp now: at most once in `STAMP_EVERY`, or in `reread`
/// when that is shorter, or at once when it never has.
pub(crate) fn should_stamp(last: Option<Instant>, now: Instant, reread: Duration) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= reread.min(STAMP_EVERY))
}

/// Queues a follow-up read of each of `rooms` at `now + delay`. A room already queued keeps its
/// earlier deadline, so a room that keeps changing is still read.
pub(crate) fn record_dir_changed(
    dir_due: &mut BTreeMap<String, Instant>,
    rooms: &BTreeSet<String>,
    now: Instant,
    delay: Duration,
) {
    for room in rooms {
        dir_due.entry(room.clone()).or_insert(now + delay);
    }
}

/// The soonest queued follow-up.
pub(crate) fn next_dir_due(dir_due: &BTreeMap<String, Instant>) -> Option<Instant> {
    dir_due.values().copied().min()
}

/// Takes the rooms whose follow-up is due at `now` off the queue.
pub(crate) fn take_due_dirs(
    dir_due: &mut BTreeMap<String, Instant>,
    now: Instant,
) -> BTreeSet<String> {
    let due: BTreeSet<String> = dir_due
        .iter()
        .filter(|(_, at)| **at <= now)
        .map(|(room, _)| room.clone())
        .collect();
    dir_due.retain(|room, _| !due.contains(room));
    due
}

/// How long to wait before arming again: an error event rearms at most once a `REARM_GAP`, since
/// a folder the platform cannot watch reports the same error at every arm.
pub(crate) fn rearm_wait(armed: Instant, now: Instant, errored: bool) -> Duration {
    if errored {
        (armed + REARM_GAP).saturating_duration_since(now)
    } else {
        Duration::ZERO
    }
}

/// The follows to read on this wake: every one, or those of the rooms named, each once.
fn to_read(pending: Pending, by_room: &HashMap<String, Vec<usize>>, all: usize) -> Vec<usize> {
    match pending {
        Pending::All => (0..all).collect(),
        Pending::Rooms(names) => {
            let mut at: Vec<usize> = names
                .iter()
                .flat_map(|n| by_room.get(n).into_iter().flatten().copied())
                .collect();
            at.sort_unstable();
            at.dedup();
            at
        }
    }
}

/// What a watch reads on its next wake.
#[derive(Debug, PartialEq, Eq)]
enum Pending {
    /// Every follow.
    All,
    /// The follows of these rooms, by lower case name.
    Rooms(BTreeSet<String>),
}

/// What the watch loop owes after the events it has heard.
struct Wake<'a> {
    pending: &'a mut Pending,
    reload: &'a mut bool,
    rearm: &'a mut bool,
    dir_due: &'a mut BTreeMap<String, Instant>,
    errored: &'a mut bool,
    /// The rooms followed, by lower case name.
    followed: &'a HashMap<String, Vec<usize>>,
}

impl Wake<'_> {
    /// Takes in one event: a wider read swallows a narrower one, a reload and a new watch are never
    /// taken back, and a room's own folder changing queues one read of it after `follow_up`, for
    /// the posts made before its watch was in place. On Windows a post can also change its room's
    /// folder, which costs one more read of that room, its stamp throttled, so every platform
    /// takes the same path.
    fn absorb(&mut self, dispatch: Dispatch, has_follows_file: bool, follow_up: Duration) {
        match dispatch {
            Dispatch::Ignore => {}
            Dispatch::Reload => {
                *self.pending = Pending::All;
                *self.reload = true;
            }
            Dispatch::Failed => {
                *self.errored = true;
                self.absorb(Dispatch::RescanAll, has_follows_file, follow_up);
            }
            Dispatch::RescanAll => {
                *self.pending = Pending::All;
                *self.reload |= has_follows_file;
                *self.rearm = true;
                // The rooms folder, or a room's, may have come between the last read and the new
                // watch being live: read every followed room once more after `follow_up`.
                let rooms: BTreeSet<String> = self.followed.keys().cloned().collect();
                record_dir_changed(self.dir_due, &rooms, Instant::now(), follow_up);
            }
            Dispatch::Rooms { rooms, dir_changed } => {
                if let Pending::Rooms(set) = self.pending {
                    set.extend(rooms);
                }
                record_dir_changed(self.dir_due, &dir_changed, Instant::now(), follow_up);
            }
        }
    }
}

/// What a follow does when its mark has been taken by a newer reader under its name.
pub(crate) enum Lost {
    /// Say so and stop hearing anything: `brain room watch`.
    Stop,
    /// Say so once and go on hearing the other follows: a session's listener, whose follow may be
    /// taken back by a later join of its own.
    Skip,
}

/// What `brain room watch` was asked to hear.
pub struct Watching<'a> {
    pub rooms: &'a [String],
    pub reader: &'a str,
    /// Only posts naming the reader.
    pub named: bool,
    pub once: bool,
    /// Give posts without taking the room's watch or marking anything seen.
    pub peek: bool,
    /// Posts holding one of these are not given.
    pub ignore: &'a [String],
    /// Posts of any other kind are not given; none given means every kind.
    pub kinds: &'a [room::Kind],
    /// Hold posts until one is due.
    pub batch: Option<Batch>,
}

/// Writes each unseen post `keep` takes to `out` as one line, then again on every change to its
/// room's folder, until the reader goes, a newer watch under the same name takes over, or, with
/// `once`, a line was written. A post is marked seen only once its line is written, or it is one
/// to ignore, and the lines are written outside the reader's lock, so a reader that stops
/// draining holds up no newer watch under its name.
pub fn watch(
    vault: &Vault,
    data: &Path,
    w: &Watching,
    clock: &dyn Clock,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    room::check_name(w.reader)?;
    // Every room is checked before any is taken.
    for name in w.rooms {
        room::check_room(name)?;
        refuse_links(vault, name)?;
    }
    // The newest watch under a name wins: each read and each line first checks the mark is still
    // its own.
    let mark = (!w.peek).then(|| uuid::Uuid::now_v7().to_string());
    if let Some(mark) = &mark {
        create_dir_private(data)?;
        for name in w.rooms {
            write_atomic(
                data,
                &room::reader_file(name, w.reader, "watch"),
                mark.as_bytes(),
                Privacy::Private,
            )?;
        }
    }
    let follows: Vec<Follow> = w
        .rooms
        .iter()
        .map(|name| Follow {
            room: name.clone(),
            reader: w.reader.to_string(),
            named: w.named,
            mark: mark.clone(),
            batch: w.batch.clone(),
        })
        .collect();
    hear(
        vault,
        data,
        &mut || follows.clone(),
        None,
        Lost::Stop,
        w.once,
        Pass {
            ignore: w.ignore,
            kinds: w.kinds,
        },
        &format!("watching {} as {}", w.rooms.join(", "), w.reader),
        clock,
        out,
    )
}

/// What `watch` does for one room, for every room `follows` gives, through one watcher. `follows`
/// is asked again whenever anything in `also`'s folder changes and at every re-read. `ready` is
/// said on stderr once the first read of every follow is done, so a post made after it is never
/// half-read by that read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hear(
    vault: &Vault,
    data: &Path,
    follows: &mut dyn FnMut() -> Vec<Follow>,
    also: Option<&Path>,
    lost: Lost,
    once: bool,
    pass: Pass,
    ready: &str,
    clock: &dyn Clock,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    // `tx` stays here, so the channel never closes: a watcher that is missing or dead is a loop
    // with no events, and the clock carries it.
    let (tx, rx) = mpsc::channel();
    let mut watcher: Held<notify::RecommendedWatcher> = Held::new();
    let rooms = vault.root.join(room::ROOMS);
    let also_in = also.and_then(Path::parent);
    // A room is never made here, since a person who removed it meant it: the rooms folder is
    // watched whole, once, for any room in it to come, and the vault for the rooms folder. inotify
    // watches a folder, not a path, so each is watched again whenever the rooms folder comes or
    // goes.

    // A watch that cannot start is said once, and the timed re-read carries on alone.
    let told = Cell::new(false);
    let arm = |held: &mut Held<notify::RecommendedWatcher>| {
        let Some(w) = held.ensure(|| new_watcher(tx.clone())) else {
            return;
        };
        let _ = w.unwatch(&vault.root);
        let _ = w.unwatch(&rooms);
        let rooms_watched = brain_platform::fs::is_folder(&rooms)
            && watch_if_there(w, &rooms, RecursiveMode::Recursive, &told);
        if !rooms_watched {
            if let Some(gap) = test_ms("BRAIN_TEST_ARM_GAP_MS") {
                std::thread::sleep(gap);
            }
            watch_if_there(w, &vault.root, RecursiveMode::NonRecursive, &told);
            // A rooms folder made since the look had no event to announce it, as nothing above it
            // was watched: look again, now the vault is.
            if brain_platform::fs::is_folder(&rooms) {
                watch_if_there(w, &rooms, RecursiveMode::Recursive, &told);
            }
        }
        if let Some(at) = also_in {
            let _ = w.unwatch(at);
            watch_if_there(w, at, RecursiveMode::NonRecursive, &told);
        }
    };
    let deaf = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some();
    let named_reread = test_ms("BRAIN_TEST_REREAD_MS");
    let reread = named_reread.unwrap_or(REREAD);
    // A test makes each event cost this long, as a busy host does.
    let event_cost = test_ms("BRAIN_TEST_EVENT_MS");
    let denied = |e: &anyhow::Error| {
        e.chain().any(|c| {
            c.downcast_ref::<io::Error>()
                .is_some_and(|io| io.kind() == io::ErrorKind::PermissionDenied)
        })
    };

    // Under Stop a room that cannot be heard ends the watch; under Skip it is said once and the
    // other follows go on.
    let cannot = |said: &mut std::collections::HashSet<(String, String, &'static str)>,
                  f: &Follow,
                  e: anyhow::Error|
     -> anyhow::Result<()> {
        match lost {
            Lost::Stop => Err(e),
            Lost::Skip => {
                if said.insert((f.room.clone(), f.reader.clone(), "bad")) {
                    let _ = writeln!(io::stderr(), "not hearing {}: {e:#}", f.room);
                }
                Ok(())
            }
        }
    };
    let mut current: Vec<Follow> = Vec::new();
    // Each follow's room and reader once it has said it gave way, denied a read, or could not be
    // heard, so each is said once.
    let mut said: std::collections::HashSet<(String, String, &'static str)> = Default::default();
    let mut load = |said: &mut std::collections::HashSet<(String, String, &'static str)>|
     -> anyhow::Result<Vec<Follow>> {
        let mut kept = Vec::new();
        for f in follows() {
            let fine = room::check_room(&f.room)
                .and_then(|()| room::check_name(&f.reader))
                .and_then(|()| refuse_links(vault, &f.room));
            match fine {
                Ok(()) => kept.push(f),
                Err(e) => cannot(said, &f, e)?,
            }
        }
        Ok(kept)
    };
    let mut reload = true;
    let mut rearm = true;
    // The first pass reads every follow, and stamps each as none has been stamped, before `ready` is said.
    let mut pending = Pending::All;
    let mut by_room: HashMap<String, Vec<usize>> = HashMap::new();
    let mut last_stamp: HashMap<(String, String), Instant> = HashMap::new();
    // The rooms, by lower case name, with a post left for the rest of its write, and when they are
    // read again: once it has had time to settle rather than at the next re-read.
    let mut unsettled_rooms: BTreeSet<String> = BTreeSet::new();
    let mut settle_at: Option<Instant> = None;
    // Each room whose own folder changed, with when it is read again: a folder made as it is
    // watched may have posts the watch missed. Apart from `settle_at`, so an earlier unsettled
    // post elsewhere never shortens it.
    let mut dir_due: BTreeMap<String, Instant> = BTreeMap::new();
    // A test that names the re-read gap gets that gap throughout.
    let mut rereads = if named_reread.is_some() { u32::MAX } else { 0 };
    let mut next_reread = Instant::now() + reread_gap(rereads, reread);
    // When a post held by a batch comes due.
    let mut batch_at: Option<Instant>;
    // When the watch was last armed, and whether an error event asked for it again.
    let mut armed = Instant::now();
    let mut errored = false;
    let mut printed = false;
    let mut said_ready = false;
    let started_under = brain_platform::process::parent();
    // The posts a peek has given, which no seen set on disk records.
    let mut peeked: std::collections::HashSet<PathBuf> = Default::default();
    loop {
        if reload {
            current = load(&mut said)?;
            by_room = index_follows(&current);
            last_stamp.retain(|(room, reader), _| {
                current
                    .iter()
                    .any(|f| &f.room == room && &f.reader == reader)
            });
            dir_due.retain(|room, _| by_room.contains_key(room));
            unsettled_rooms.retain(|room| by_room.contains_key(room));
            reload = false;
        }
        if rearm {
            std::thread::sleep(rearm_wait(armed, Instant::now(), errored));
            arm(&mut watcher);
            armed = Instant::now();
            errored = false;
            rearm = false;
        }
        let mut indices = to_read(
            std::mem::replace(&mut pending, Pending::Rooms(BTreeSet::new())),
            &by_room,
            current.len(),
        );
        // One gate for every batched follow: a due post in any prints what all of them hold.
        let known = lookup(vault, data);
        // One reading of the clock: a step back between two would open the gate on a post still
        // being written.
        let now = clock.now();
        let opens = wake::opens_in(
            current
                .iter()
                .flat_map(|f| dues(vault, data, f, pass, &peeked, now, &known)),
            now,
        );
        let shut = opens != Some(Duration::ZERO);
        batch_at = opens
            .filter(|wait| !wait.is_zero())
            .map(|wait| Instant::now() + wait.min(reread));
        // An open gate prints what every batched follow holds, whichever room changed. A shut one
        // has judged them already, so only the rooms that changed are read again.
        if !shut {
            indices.extend((0..current.len()).filter(|&i| current[i].batch.is_some()));
            indices.sort_unstable();
            indices.dedup();
        }
        // Follows whose first read is still to come on this pass.
        let mut to_read = indices.len();
        let mut scanned_rooms: BTreeSet<String> = BTreeSet::new();
        let mut still_unsettled: BTreeSet<String> = BTreeSet::new();
        for idx in indices {
            let f = &current[idx];
            scanned_rooms.insert(f.room.to_ascii_lowercase());
            // Set when a post was left for the rest of its write.
            let unsettled = Cell::new(false);
            let key = (f.room.clone(), f.reader.clone());
            // One stamp a wake, however many pages the read takes.
            let mut want_stamp = f.mark.is_some()
                && should_stamp(last_stamp.get(&key).copied(), Instant::now(), reread);
            let mut first = true;
            let ours = || holds_mark(data, f);
            let held = shut && f.batch.is_some();
            // A held post is never marked seen, so a held pass cut to a page would find it for ever.
            let limit = if held { usize::MAX } else { room::PAGE };
            let gave_way =
                |said: &mut std::collections::HashSet<(String, String, &'static str)>| {
                    if matches!(lost, Lost::Stop)
                        || said.insert((f.room.clone(), f.reader.clone(), "lost"))
                    {
                        let _ = writeln!(
                            io::stderr(),
                            "a newer watch for {} in {} took over",
                            f.reader,
                            f.room
                        );
                    }
                };
            loop {
                if !ours() {
                    gave_way(&mut said);
                    match lost {
                        Lost::Stop => return Ok(()),
                        Lost::Skip => break,
                    }
                }
                said.remove(&(f.room.clone(), f.reader.clone(), "lost"));
                // Each post's file, its line and the ask it puts to the reader; a post of the
                // reader's own, or one to ignore, has no line, and one ignored puts no ask.
                let wanted = |p: &Post| {
                    let wait = !settled(vault, p);
                    unsettled.set(unsettled.get() || wait);
                    !wait && keep(p, &f.reader, f.named)
                };
                let lines = |page: &room::Page| {
                    let shown = |p: &Post| !ignored(p, pass) && !own(p, &f.reader);
                    let said: Vec<&Post> =
                        page.posts.iter().filter(|p| !held && shown(p)).collect();
                    let mut said_as = said_as(&said).into_iter();
                    let lines: Vec<_> = page
                        .posts
                        .iter()
                        .map(|p| {
                            let skipped = ignored(p, pass);
                            let line = shown(p).then(|| said_as.next()).flatten();
                            let ask = slips::asked_of(p, &f.reader).filter(|_| !skipped);
                            (p.file.clone(), line, ask)
                        })
                        // A held post is neither printed nor marked seen.
                        .zip(&page.posts)
                        .filter(|(_, p)| !held || !shown(p))
                        .map(|(entry, _)| entry)
                        .collect();
                    (lines, page.more)
                };
                let read = match f.mark {
                    Some(_) => room::read_new_stamped(
                        vault,
                        data,
                        &f.room,
                        &f.reader,
                        clock.now(),
                        want_stamp,
                        wanted,
                        limit,
                        |page| (lines(page), 0),
                    ),
                    None => room::peek_new(
                        vault,
                        data,
                        &f.room,
                        &f.reader,
                        |file| peeked.contains(&room::folder(&f.room).join(file)),
                        wanted,
                        limit,
                    )
                    .map(|page| lines(&page)),
                };
                let (lines, more) = match read {
                    Ok(read) => {
                        if want_stamp {
                            last_stamp.insert(key.clone(), Instant::now());
                            want_stamp = false;
                        }
                        read
                    }
                    // Windows denies a folder while it is being deleted: read it again once that
                    // has had time to settle, saying so once in case it never does.
                    Err(e) if denied(&e) => {
                        if said.insert((f.room.clone(), f.reader.clone(), "denied")) {
                            let _ = writeln!(io::stderr(), "{e:#}; reading it again shortly");
                        }
                        unsettled.set(true);
                        (Vec::new(), 0)
                    }
                    Err(e) => {
                        cannot(&mut said, f, e)?;
                        break;
                    }
                };
                // Said once the last follow's first read is done and before its lines, so a
                // post made after it is never half-read by that read, and a caller that waits
                // for it before draining is never left behind a full pipe by this room.
                if first {
                    first = false;
                    to_read -= 1;
                    if to_read == 0 && !said_ready {
                        eprintln!("{ready}");
                        said_ready = true;
                    }
                }
                let mut written = Vec::new();
                let mut asked = Vec::new();
                let mut gone = false;
                let mut taken = false;
                for (file, line, ask) in lines {
                    if let Some(line) = &line {
                        if !ours() {
                            taken = true;
                            break;
                        }
                        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                            gone = true;
                            break;
                        }
                        printed = true;
                    }
                    written.push(file);
                    asked.extend(ask);
                }
                // A post whose mark Windows denied while the room is deleted is shown again: at
                // least once.
                let marked = if f.mark.is_some() {
                    slips::keep_asked(data, asked.into_iter());
                    let files: Vec<_> = written.iter().collect();
                    room::mark_seen(vault, data, &f.room, &f.reader, &files)
                } else {
                    let folder = room::folder(&f.room);
                    peeked.extend(written.iter().map(|file| folder.join(file)));
                    Ok(())
                };
                if gone {
                    return Ok(());
                }
                if let Err(e) = marked
                    && !denied(&e)
                {
                    cannot(&mut said, f, e)?;
                    break;
                }
                if taken {
                    gave_way(&mut said);
                    match lost {
                        Lost::Stop => return Ok(()),
                        Lost::Skip => break,
                    }
                }
                if more == 0 {
                    break;
                }
            }
            if unsettled.get() {
                still_unsettled.insert(f.room.to_ascii_lowercase());
            }
        }
        // With nothing to follow, or a follow passed over before its read, there was no last read
        // to say it after.
        if !said_ready {
            eprintln!("{ready}");
            said_ready = true;
        }
        if once && printed {
            return Ok(());
        }
        unsettled_rooms.retain(|room| !scanned_rooms.contains(room));
        unsettled_rooms.extend(still_unsettled);
        settle_at = if unsettled_rooms.is_empty() {
            None
        } else {
            settle_at.or(Some(Instant::now() + reread.min(SETTLE)))
        };
        loop {
            // A session that ended leaves its `--once` watch to launchd, waiting for ever.
            if once && brain_platform::process::orphaned(started_under) {
                return Ok(());
            }
            // What is due by the clock comes first, so events that never stop hold nothing off.
            let now = Instant::now();
            if now >= next_reread {
                rereads = rereads.saturating_add(1);
                next_reread = now + reread_gap(rereads, reread);
                reload = also.is_some();
                rearm = true;
                // A new watch each minute replaces one that died without a word.
                watcher.close();
                // This pass reads the unsettled rooms too.
                if settle_at.is_some_and(|s| now >= s) {
                    settle_at = None;
                }
                pending = Pending::All;
                break;
            }
            let mut due = take_due_dirs(&mut dir_due, now);
            if settle_at.is_some_and(|s| now >= s) {
                settle_at = None;
                due.extend(std::mem::take(&mut unsettled_rooms));
            }
            if !due.is_empty() || batch_at.is_some_and(|b| now >= b) {
                pending = Pending::Rooms(due);
                break;
            }
            let until = next_reread
                .min(settle_at.unwrap_or(next_reread))
                .min(next_dir_due(&dir_due).unwrap_or(next_reread))
                .min(batch_at.unwrap_or(next_reread));
            match rx.recv_timeout(until.saturating_duration_since(now)) {
                Ok(_) if deaf => {
                    if let Some(cost) = event_cost {
                        std::thread::sleep(cost);
                    }
                    continue;
                }
                Ok(Ok(event)) => {
                    if let Some(cost) = event_cost {
                        std::thread::sleep(cost);
                    }
                    let dispatch = classify_event(&event, &rooms, also, &by_room);
                    if dispatch == Dispatch::Ignore {
                        continue;
                    }
                    let mut wake = Wake {
                        pending: &mut pending,
                        reload: &mut reload,
                        rearm: &mut rearm,
                        dir_due: &mut dir_due,
                        errored: &mut errored,
                        followed: &by_room,
                    };
                    wake.absorb(dispatch, also.is_some(), reread.min(SETTLE));
                    // What else is already queued is read by the same pass.
                    drain(&rx, DRAIN_MAX, |event| {
                        let dispatch = match event {
                            Ok(event) => classify_event(&event, &rooms, also, &by_room),
                            Err(_) => Dispatch::Failed,
                        };
                        wake.absorb(dispatch, also.is_some(), reread.min(SETTLE));
                    });
                    break;
                }
                // Windows reports a watched folder going as an error: watch what is there again,
                // which fails for good only if watching itself does.
                Ok(Err(_)) => {
                    Wake {
                        pending: &mut pending,
                        reload: &mut reload,
                        rearm: &mut rearm,
                        dir_due: &mut dir_due,
                        errored: &mut errored,
                        followed: &by_room,
                    }
                    .absorb(
                        Dispatch::Failed,
                        also.is_some(),
                        reread.min(SETTLE),
                    );
                    break;
                }
                // `tx` is held above, so the channel only ever times out.
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
            }
        }
        if brain_platform::process::reader_gone(io::stdout()) {
            return Ok(());
        }
    }
}

/// Hands `each` the events already queued, at most `limit`, so a flood that never ends cannot hold
/// the pass off: the rest is taken by the next wait.
fn drain(
    rx: &Receiver<notify::Result<notify::Event>>,
    limit: usize,
    mut each: impl FnMut(notify::Result<notify::Event>),
) {
    for _ in 0..limit {
        match rx.try_recv() {
            Ok(event) => each(event),
            Err(_) => return,
        }
    }
}

/// A new watcher feeding `tx`.
fn new_watcher(
    tx: mpsc::Sender<notify::Result<notify::Event>>,
) -> notify::Result<notify::RecommendedWatcher> {
    if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_NO_WATCHER").is_some() {
        return Err(notify::Error::generic("a watcher that cannot be made"));
    }
    notify::RecommendedWatcher::new(
        tx,
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE)
            .with_follow_symlinks(false),
    )
}

/// Refuses a room reached through a link, or whose rooms folder is one.
pub(crate) fn refuse_links(vault: &Vault, name: &str) -> anyhow::Result<()> {
    room::refuse_link(vault, Path::new(room::ROOMS))?;
    room::refuse_link(vault, &room::folder(name))
}

/// The most bytes of room posts a hook hands a session at once.
pub(crate) const HOOK_ROOM_BYTES: usize = 8_000;

/// What a hook has said, and so marks seen once its words are out: a hook that ran out of time or
/// whose reader left says nothing, and the posts are said again by the next.
pub(crate) struct Heard {
    room: String,
    reader: String,
    files: Vec<String>,
    asked: Vec<((String, String), jiff::Timestamp)>,
}

/// The new posts of the rooms `follows` names that `holder` still holds, as the lines a watch
/// would print, and the marks to make once they are out. Never more than `max_bytes` of lines
/// (the first is said however long): a post left out stays unseen for the next hook. A reader's
/// own posts are marked with no line. Each hook is a new process, so the reader's stamp is
/// written only when the last one is `STAMP_EVERY` old, which keeps a step that follows rooms
/// from writing to disk at every step.
pub(crate) fn poll_follows(
    vault: &Vault,
    data: &Path,
    clock: &dyn Clock,
    follows: &[crate::push::Follow],
    holder: &str,
    max_bytes: usize,
) -> (Vec<String>, Vec<Heard>) {
    let (mut said, mut heard, mut bytes) = (Vec::new(), Vec::new(), 0);
    for crate::push::Follow::Room {
        room: name,
        reader,
        named,
        ..
    } in follows
    {
        let ours = fs::read(data.join(room::reader_file(name, reader, "watch"))).ok();
        if ours.as_deref() != Some(holder.as_bytes()) {
            continue;
        }
        let stamp = fs::metadata(data.join(room::reader_file(name, reader, "read")))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| {
                std::time::SystemTime::from(clock.now())
                    .duration_since(at)
                    .ok()
            })
            .is_none_or(|age| age >= STAMP_EVERY);
        let wanted = |p: &Post| settled(vault, p) && keep(p, reader, *named);
        let mut now = Heard {
            room: name.clone(),
            reader: reader.clone(),
            files: Vec::new(),
            asked: Vec::new(),
        };
        // The posts taken, own ones among them, and the lines of the others. All are fenced afresh
        // with each page, so a mark stands for what is said together and for nothing left out.
        let (mut taken, mut lines) = (Vec::<Post>::new(), Vec::new());
        let page = |page: &room::Page| (page.posts.clone(), page.more);
        let mut read = room::read_new_stamped(
            vault,
            data,
            name,
            reader,
            clock.now(),
            stamp,
            wanted,
            room::PAGE,
            |p| (page(p), 0),
        );
        loop {
            let Ok((posts, more)) = read else { break };
            taken.extend(posts);
            let all = taken.len();
            // The whole first, then one post fewer at a time until it fits.
            loop {
                let others: Vec<&Post> = taken.iter().filter(|p| !own(p, reader)).collect();
                lines = said_as(&others);
                let size = bytes + lines.iter().map(String::len).sum::<usize>();
                let first = bytes == 0 && lines.len() == 1;
                if size <= max_bytes || first || lines.is_empty() {
                    break;
                }
                taken.pop();
            }
            if taken.len() < all || more == 0 {
                break;
            }
            // More than a page of posts: the rest are peeked at, apart from those taken so far.
            let files: std::collections::HashSet<_> = taken.iter().map(|p| &*p.file).collect();
            read = room::peek_new(
                vault,
                data,
                name,
                reader,
                |f| files.contains(f),
                wanted,
                room::PAGE,
            )
            .map(|p| page(&p));
        }
        bytes += lines.iter().map(String::len).sum::<usize>();
        said.extend(lines);
        now.asked = taken
            .iter()
            .filter_map(|p| slips::asked_of(p, reader))
            .collect();
        now.files = taken.into_iter().map(|p| p.file).collect();
        heard.push(now);
    }
    (said, heard)
}

/// Marks what `poll_follows` gave as seen, now that its lines are out.
pub(crate) fn commit_marks(vault: &Vault, data: &Path, heard: Vec<Heard>) {
    for h in heard {
        slips::keep_asked(data, h.asked.into_iter());
        let files: Vec<_> = h.files.iter().collect();
        // A mark that cannot be written only has its posts said again.
        let _ = room::mark_seen(vault, data, &h.room, &h.reader, &files);
    }
}

/// Watches `at` if it can, and says whether it does: a folder removed, or going, as it is
/// watched is simply not there, whatever the platform calls the failure.
fn watch_if_there(
    w: &mut notify::RecommendedWatcher,
    at: &Path,
    mode: RecursiveMode,
    told: &Cell<bool>,
) -> bool {
    let started = if cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_WATCH_FAILS").is_some()
    {
        Err(notify::Error::generic("a watch that cannot start"))
    } else {
        w.watch(at, mode)
    };
    match started {
        Ok(()) => true,
        Err(e) => {
            let gone = matches!(&e.kind, notify::ErrorKind::PathNotFound)
                || matches!(&e.kind, notify::ErrorKind::Io(io) if io.kind() == io::ErrorKind::NotFound)
                || !at.is_dir();
            // Windows denies a folder that is being deleted. Whatever else stops a watch, the
            // folder above it and the minute's re-read still hear the room.
            if !gone && !told.replace(true) {
                let _ = writeln!(
                    io::stderr(),
                    "could not watch {}, so it is read again within a minute: {e}",
                    at.display()
                );
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::clock::SystemClock;

    fn put(home: &Path, rel: impl AsRef<Path>, bytes: &[u8]) {
        write_atomic(home, rel.as_ref(), bytes, Privacy::Private).unwrap();
    }

    /// The dues of `bo`, batched at five minutes, over one post in `squads`.
    fn dues_of(post: &[u8], prepare: impl FnOnce(&Path)) -> (Vec<Timestamp>, Timestamp) {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("vault/rooms/squads");
        create_dir_private(&folder).unwrap();
        put(
            home.path(),
            "vault/rooms/squads/20261126T080000Z-x.md",
            post,
        );
        prepare(home.path());
        let vault = Vault::open(&home.path().join("vault")).unwrap();
        let data = home.path().join("data");
        let follow = Follow {
            room: "squads".into(),
            reader: "bo".into(),
            named: false,
            mark: None,
            batch: Some(Batch {
                window: jiff::SignedDuration::from_mins(5),
                red_from: Vec::new(),
            }),
        };
        let now = SystemClock.now();
        let known = lookup(&vault, &data);
        let due = dues(
            &vault,
            &data,
            &follow,
            Pass::default(),
            &Default::default(),
            now,
            &known,
        );
        (due, now)
    }

    thread_local! {
        pub(super) static FENCED: Cell<usize> = const { Cell::new(0) };
    }

    /// A clock that steps back ten seconds at every reading.
    struct Backwards(std::sync::Mutex<Timestamp>);

    impl Clock for Backwards {
        fn now(&self) -> Timestamp {
            let mut at = self.0.lock().unwrap();
            *at -= jiff::SignedDuration::from_secs(10);
            *at
        }

        fn today(&self) -> jiff::civil::Date {
            SystemClock.today()
        }
    }

    /// Keeps the lines; as the first line past a page arrives, counts what is still unseen.
    #[derive(Default)]
    struct Lines {
        got: Vec<u8>,
        home: PathBuf,
        unseen_past_a_page: Option<usize>,
    }

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.unseen_past_a_page.is_none() && lines(self) == room::PAGE {
                let vault = Vault::open(&self.home.join("vault")).unwrap();
                let data = self.home.join("data");
                let unseen = room::peek_new(
                    &vault,
                    &data,
                    "squads",
                    "bo",
                    |_| false,
                    |_| true,
                    usize::MAX,
                );
                self.unseen_past_a_page = Some(unseen.unwrap().posts.len());
            }
            self.got.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn squads_post(home: &Path, slug: &str, body: &[u8]) {
        create_dir_private(&home.join("vault/rooms/squads")).unwrap();
        let at = SystemClock.now().strftime("%Y%m%dT%H%M%SZ");
        put(home, format!("vault/rooms/squads/{at}-{slug}.md"), body);
    }

    /// `bo`'s batched watch of `squads`, until its first wake.
    fn watch_once(
        home: &Path,
        window: i64,
        clock: &dyn Clock,
        out: &mut Lines,
    ) -> anyhow::Result<()> {
        let vault = Vault::open(&home.join("vault")).unwrap();
        let rooms = ["squads".to_string()];
        let w = Watching {
            rooms: &rooms,
            reader: "bo",
            named: false,
            once: true,
            peek: false,
            ignore: &[],
            kinds: &[],
            batch: Some(Batch {
                window: jiff::SignedDuration::from_secs(window),
                red_from: Vec::new(),
            }),
        };
        out.home = home.to_path_buf();
        watch(&vault, &home.join("data"), &w, clock, out)
    }

    fn lines(out: &Lines) -> usize {
        out.got.iter().filter(|&&b| b == b'\n').count()
    }

    #[test]
    fn a_clock_that_steps_back_does_not_open_the_gate_on_a_half_written_post() {
        let home = tempfile::tempdir().unwrap();
        squads_post(home.path(), "held", b"For ana: x\n");
        squads_post(home.path(), "half", &[0xff, 0xfe]);
        let clock = Backwards(std::sync::Mutex::new(SystemClock.now()));
        let mut out = Lines::default();
        watch_once(home.path(), 600, &clock, &mut out).unwrap();
        assert_eq!(lines(&out), 2);
    }

    #[test]
    fn an_open_gate_marks_each_page_seen_as_it_is_printed() {
        let home = tempfile::tempdir().unwrap();
        for i in 0..=room::PAGE {
            squads_post(home.path(), &format!("p{i:03}"), b"For bo: x\n");
        }
        let mut out = Lines::default();
        // The window is over by the time the watch looks.
        watch_once(home.path(), 0, &SystemClock, &mut out).unwrap();
        assert_eq!(out.unseen_past_a_page, Some(1));
    }

    #[test]
    fn a_held_pass_fences_nothing() {
        let home = tempfile::tempdir().unwrap();
        squads_post(home.path(), "soon", b"For bo: x\n");
        FENCED.with(|n| n.set(0));
        let mut out = Lines::default();
        watch_once(home.path(), 3, &SystemClock, &mut out).unwrap();
        assert_eq!((lines(&out), FENCED.with(Cell::get)), (1, 1));
    }

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Stands still for two readings, a pass each in a peek, then is an hour on.
    struct OpensOnTheThird(AtomicUsize, Timestamp);

    impl Clock for OpensOnTheThird {
        fn now(&self) -> Timestamp {
            match self.0.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => self.1,
                _ => self.1 + jiff::SignedDuration::from_hours(1),
            }
        }

        fn today(&self) -> jiff::civil::Date {
            SystemClock.today()
        }
    }

    #[test]
    fn a_shut_gate_reads_an_unchanged_room_once() {
        let home = tempfile::tempdir().unwrap();
        create_dir_private(&home.path().join("vault/rooms/squads")).unwrap();
        let held = "vault/rooms/squads/20261126T080000Z-held.md";
        put(home.path(), held, b"For bo: x\n");
        // macOS can report a write made just before the watch was armed, which is one more pass.
        std::thread::sleep(Duration::from_secs(1));
        let vault = Vault::open(&home.path().join("vault")).unwrap();
        let w = Watching {
            rooms: &["squads".to_string()],
            reader: "bo",
            named: false,
            once: true,
            peek: true,
            ignore: &[],
            kinds: &[],
            batch: Some(Batch {
                window: jiff::SignedDuration::from_secs(1),
                red_from: Vec::new(),
            }),
        };
        // Due in 200ms: both waits end before the watch's first re-read, a second in.
        let at = "2026-11-26T08:00:00.800Z".parse().unwrap();
        let clock = OpensOnTheThird(AtomicUsize::new(0), at);
        room::LISTINGS.with(|n| n.set(0));
        let mut out = Lines::default();
        watch(&vault, &home.path().join("data"), &w, &clock, &mut out).unwrap();
        // The gate and the read on the first pass and on the open one, the gate alone between.
        assert_eq!((lines(&out), room::LISTINGS.with(Cell::get)), (1, 5));
    }

    #[test]
    fn a_post_still_being_written_is_looked_at_again_once_it_settles() {
        let (due, now) = dues_of(&[0xff, 0xfe], |_| {});
        assert_eq!(due, [now + SETTLE]);
    }

    #[test]
    fn a_readers_list_that_does_not_read_knows_nobody() {
        let (due, _) = dues_of(b"For carol: x\n", |home| {
            create_dir_private(&home.join("vault/rooms/lane-carol")).unwrap();
            put(home, Path::new("data").join(room::READERS), b"not a folder");
        });
        let window: Timestamp = "2026-11-26T08:05:00Z".parse().unwrap();
        assert_eq!(due, [window]);
    }

    #[test]
    fn a_verdict_that_needs_no_name_lists_no_reader() {
        asks::STAMP_READS.with(|n| n.set(0));
        let (due, _) = dues_of(b"For bo: x\n", |home| {
            put(
                home,
                Path::new("data").join(room::READERS).join("a.read"),
                b"2026-11-26T08:00:00Z\nsquads\ncarol",
            );
        });
        assert_eq!(due.len(), 1);
        assert_eq!(asks::STAMP_READS.with(|n| n.get()), 0);
    }

    #[test]
    fn a_watch_looks_again_at_once_then_less_often_up_to_the_re_read() {
        let r = Duration::from_secs(60);
        let gaps: Vec<u64> = (0..9).map(|n| reread_gap(n, r).as_secs()).collect();
        assert_eq!(gaps, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(reread_gap(u32::MAX, r), r);
        assert_eq!(
            reread_gap(0, Duration::from_millis(500)),
            Duration::from_millis(500)
        );
    }

    /// Takes one line, then fails, as a pipe whose reader left does.
    struct OneLine(bool);

    impl Write for OneLine {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0 = buf.contains(&b'\n');
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Watches room `r` as `reader` into a pipe that takes one line and then fails.
    fn watch_one_line(vault: &Vault, data: &Path, reader: &str) {
        let watching = Watching {
            rooms: &["r".to_string()],
            reader,
            named: false,
            once: false,
            peek: false,
            ignore: &[],
            kinds: &[],
            batch: None,
        };
        watch(vault, data, &watching, &SystemClock, &mut OneLine(false)).unwrap();
    }

    /// An ask a watch could not write was not shown, and is still to be raised.
    #[test]
    fn a_failed_write_keeps_only_the_ask_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let data = tempfile::tempdir().unwrap();
        for (s, t) in [(0, "For ana: one"), (1, "For ana: two")] {
            let at = jiff::Timestamp::from_second(1_800_000_000 + s).unwrap();
            room::write(&vault, &Default::default(), "r", "w", at, t, None, &[]).unwrap();
        }
        crate::usage::make(data.path());
        watch_one_line(&vault, data.path(), "ana");
        let activity = brain_index::activity::Activity::open(data.path()).unwrap();
        assert_eq!(activity.shown().unwrap().len(), 1);
    }

    #[test]
    fn a_failed_write_marks_only_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let data = tempfile::tempdir().unwrap();
        for (s, t) in [(0, "one"), (1, "two"), (2, "three")] {
            let at = jiff::Timestamp::from_second(1_800_000_000 + s).unwrap();
            room::write(&vault, &Default::default(), "r", "w", at, t, None, &[]).unwrap();
        }
        watch_one_line(&vault, data.path(), "me");
        let left = room::read_new(
            &vault,
            data.path(),
            "r",
            "me",
            SystemClock.now(),
            room::keep_all,
            |page| {
                let bodies: Vec<String> = page
                    .posts
                    .iter()
                    .map(|p| p.read.as_ref().unwrap().body.trim().to_string())
                    .collect();
                (bodies, 0)
            },
        )
        .unwrap();
        assert_eq!(left, ["two", "three"]);
    }

    /// What a hook says, in `max_bytes`, of a room with `posts`: each its file and its text.
    fn hooked(posts: &[(String, String)], max_bytes: usize) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let data = tempfile::tempdir().unwrap();
        create_dir_private(&dir.path().join("rooms/r")).unwrap();
        for (file, text) in posts {
            let at = Path::new("rooms/r").join(file);
            write_atomic(dir.path(), &at, text.as_bytes(), Privacy::Normal).unwrap();
        }
        let mark = room::reader_file("r", "cy", "watch");
        write_atomic(data.path(), &mark, b"m", Privacy::Private).unwrap();
        let follow = crate::push::Follow::Room {
            room: "r".into(),
            reader: "cy".into(),
            named: false,
            batch_minutes: None,
        };
        poll_follows(&vault, data.path(), &SystemClock, &[follow], "m", max_bytes).0
    }

    /// Post `n` of a minute, with `keys` in its frontmatter.
    fn nth(n: usize, keys: &str, body: &str) -> (String, String) {
        (
            format!("20261126T1200{n:02}Z-t.md"),
            format!(
                "---\n{keys}author: ana\nposted: 2026-11-26T12:00:{n:02}Z\ntitle: t\n---\n{body}\n"
            ),
        )
    }

    /// What a hook says marks a post only when the one that replaced it is said too.
    #[test]
    fn a_hook_marks_a_post_only_beside_the_one_that_replaced_it() {
        let posts = [
            nth(1, "id: p1\n", "one"),
            nth(2, "id: p2\n", &"x".repeat(1_000)),
            nth(3, "id: p3\nsupersedes: p1\n", "two"),
        ];
        let all = hooked(&posts, 9_000);
        assert_eq!(all.len(), 3);
        assert!(all[0].contains(" overtaken_by=\"p3\""), "{}", all[0]);
        let cut = hooked(&posts, 500);
        assert_eq!(cut.len(), 1);
        assert!(!cut[0].contains("overtaken_by"), "{}", cut[0]);
    }

    #[test]
    fn a_hook_marks_a_post_replaced_on_a_later_page() {
        let last = room::PAGE + 5;
        let mut posts: Vec<_> = (1..last)
            .map(|n| nth(n, &format!("id: p{n}\n"), "words"))
            .collect();
        posts.push(nth(last, "id: new\nsupersedes: p1\n", "words"));
        let all = hooked(&posts, 100_000);
        assert_eq!(all.len(), last);
        assert!(all[0].contains(" overtaken_by=\"new\""), "{}", all[0]);
        assert_eq!(all.concat().matches("overtaken_by").count(), 1);
    }

    /// The first two alone are longer than all three, whose mark is a short id and not a path.
    #[test]
    fn a_hook_says_all_that_fits_together() {
        let (_, second) = nth(2, "supersedes: p1\n", "two");
        let posts = [
            nth(1, "id: p1\n", "one"),
            (format!("20261126T120002Z-{}.md", "&".repeat(120)), second),
            nth(3, "id: p3\nsupersedes: p1\n", "three"),
        ];
        let all = hooked(&posts, 700);
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(hooked(&posts[..2], 700).len() == 1);
    }

    fn follow_for(room: &str, reader: &str) -> Follow {
        Follow {
            room: room.to_string(),
            reader: reader.to_string(),
            named: false,
            mark: Some("m".to_string()),
            batch: None,
        }
    }

    fn event_with(kind: notify::EventKind, paths: &[&Path]) -> notify::Event {
        let mut ev = notify::Event::new(kind);
        for p in paths {
            ev.paths.push(p.to_path_buf());
        }
        ev
    }

    #[test]
    fn a_drain_takes_no_more_than_its_limit_and_leaves_the_rest_queued() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..7 {
            tx.send(Ok(notify::Event::new(notify::EventKind::Any)))
                .unwrap();
        }
        let mut taken = 0;
        drain(&rx, 5, |_| taken += 1);
        assert_eq!(taken, 5);
        drain(&rx, 5, |_| taken += 1);
        assert_eq!(taken, 7);
    }

    #[test]
    fn classify_event_routes_only_followed_room_posts() {
        let rooms = Path::new("/vault/rooms");
        let follows = vec![follow_for("alpha", "r"), follow_for("beta", "r")];
        let by_room = index_follows(&follows);

        let ev_alpha = event_with(
            notify::EventKind::Create(notify::event::CreateKind::File),
            &[Path::new("/vault/rooms/alpha/20261211T000000Z-hi.md")],
        );
        assert_eq!(
            classify_event(&ev_alpha, rooms, None, &by_room),
            Dispatch::Rooms {
                rooms: BTreeSet::from(["alpha".to_string()]),
                dir_changed: BTreeSet::new(),
            }
        );

        let ev_dir = event_with(
            notify::EventKind::Create(notify::event::CreateKind::Folder),
            &[Path::new("/vault/rooms/alpha")],
        );
        assert_eq!(
            classify_event(&ev_dir, rooms, None, &by_room),
            Dispatch::Rooms {
                rooms: BTreeSet::from(["alpha".to_string()]),
                dir_changed: BTreeSet::from(["alpha".to_string()]),
            }
        );

        let ev_other = event_with(
            notify::EventKind::Create(notify::event::CreateKind::File),
            &[Path::new("/vault/rooms/gamma/20261211T000000Z-hi.md")],
        );
        assert_eq!(
            classify_event(&ev_other, rooms, None, &by_room),
            Dispatch::Ignore
        );

        let ev_outside = event_with(
            notify::EventKind::Create(notify::event::CreateKind::File),
            &[Path::new("/vault/notes/20261211-note.md")],
        );
        assert_eq!(
            classify_event(&ev_outside, rooms, None, &by_room),
            Dispatch::Ignore
        );

        let ev_both = event_with(
            notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::Both,
            )),
            &[
                Path::new("/vault/rooms/alpha/a.md"),
                Path::new("/vault/rooms/beta/b.md"),
            ],
        );
        assert_eq!(
            classify_event(&ev_both, rooms, None, &by_room),
            Dispatch::Rooms {
                rooms: BTreeSet::from(["alpha".to_string(), "beta".to_string()]),
                dir_changed: BTreeSet::new(),
            }
        );
    }

    #[test]
    fn classify_event_ignores_dotfiles_and_dotdirs_inside_room() {
        let rooms = Path::new("/vault/rooms");
        let follows = vec![follow_for("alpha", "r")];
        let by_room = index_follows(&follows);

        for p in [
            "/vault/rooms/alpha/.brain-tmp123",
            "/vault/rooms/alpha/.DS_Store",
            "/vault/rooms/alpha/.obsidian/workspace.json",
        ] {
            let ev = event_with(
                notify::EventKind::Create(notify::event::CreateKind::File),
                &[Path::new(p)],
            );
            assert_eq!(
                classify_event(&ev, rooms, None, &by_room),
                Dispatch::Ignore,
                "{p}"
            );
        }
    }

    #[test]
    fn classify_event_handles_rooms_root_rescan_and_empty_paths() {
        let rooms = Path::new("/vault/rooms");
        let also = Path::new("/data/push/s1.json");
        let follows = vec![follow_for("alpha", "r")];
        let by_room = index_follows(&follows);

        let ev_root = event_with(
            notify::EventKind::Create(notify::event::CreateKind::Folder),
            &[rooms],
        );
        assert_eq!(
            classify_event(&ev_root, rooms, Some(also), &by_room),
            Dispatch::RescanAll
        );

        let ev_rescan =
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan);
        assert_eq!(
            classify_event(&ev_rescan, rooms, Some(also), &by_room),
            Dispatch::RescanAll
        );

        // A dropped-events flag rescans even when the event names a path.
        let ev_rescan_path = event_with(
            notify::EventKind::Other,
            &[Path::new("/vault/rooms/alpha/a.md")],
        )
        .set_flag(notify::event::Flag::Rescan);
        assert_eq!(
            classify_event(&ev_rescan_path, rooms, Some(also), &by_room),
            Dispatch::RescanAll
        );

        let ev_empty = notify::Event::new(notify::EventKind::Any);
        assert_eq!(
            classify_event(&ev_empty, rooms, Some(also), &by_room),
            Dispatch::RescanAll
        );

        let ev_also = event_with(
            notify::EventKind::Modify(notify::event::ModifyKind::Any),
            &[also, Path::new("/vault/rooms/alpha/a.md")],
        );
        assert_eq!(
            classify_event(&ev_also, rooms, Some(also), &by_room),
            Dispatch::Reload
        );

        let ev_other_session = event_with(
            notify::EventKind::Modify(notify::event::ModifyKind::Any),
            &[Path::new("/data/push/s2.json")],
        );
        assert_eq!(
            classify_event(&ev_other_session, rooms, Some(also), &by_room),
            Dispatch::Ignore
        );
    }

    #[test]
    fn classify_event_matches_room_names_case_insensitively() {
        let rooms = Path::new("/vault/rooms");
        let also = Path::new("/data/push/s1.json");
        let follows = vec![follow_for("alpha", "r")];
        let by_room = index_follows(&follows);

        for (p, expect_dir) in [
            ("/vault/rooms/Alpha/20261211T000000Z-hi.md", false),
            ("/vault/ROOMS/ALPHA/20261211T000000Z-hi.md", false),
            ("/vault/rooms/Alpha", true),
        ] {
            let ev = event_with(
                notify::EventKind::Create(notify::event::CreateKind::Any),
                &[Path::new(p)],
            );
            let dir_changed = if expect_dir {
                BTreeSet::from(["alpha".to_string()])
            } else {
                BTreeSet::new()
            };
            assert_eq!(
                classify_event(&ev, rooms, Some(also), &by_room),
                Dispatch::Rooms {
                    rooms: BTreeSet::from(["alpha".to_string()]),
                    dir_changed,
                },
                "{p}"
            );
        }

        let ev_also_ci = event_with(
            notify::EventKind::Modify(notify::event::ModifyKind::Any),
            &[Path::new("/data/push/S1.JSON")],
        );
        assert_eq!(
            classify_event(&ev_also_ci, rooms, Some(also), &by_room),
            Dispatch::Reload
        );
    }

    #[test]
    fn index_follows_keeps_multiple_readers_for_one_room() {
        let follows = vec![
            follow_for("squads", "alpha"),
            follow_for("board", "alpha"),
            follow_for("squads", "beta"),
        ];
        let by_room = index_follows(&follows);
        assert_eq!(by_room.get("squads"), Some(&vec![0, 2]));
        assert_eq!(by_room.get("board"), Some(&vec![1]));
    }

    #[test]
    fn a_follow_of_a_mixed_case_room_hears_events_under_its_folded_name() {
        let rooms = Path::new("/vault/rooms");
        let follows = vec![follow_for("Alpha", "r")];
        let by_room = index_follows(&follows);
        assert_eq!(by_room.get("alpha"), Some(&vec![0]));
        let ev = event_with(
            notify::EventKind::Create(notify::event::CreateKind::File),
            &[Path::new("/vault/rooms/alpha/20261211T000000Z-hi.md")],
        );
        assert_eq!(
            classify_event(&ev, rooms, None, &by_room),
            Dispatch::Rooms {
                rooms: BTreeSet::from(["alpha".to_string()]),
                dir_changed: BTreeSet::new(),
            }
        );
    }

    #[test]
    fn should_stamp_stamps_a_new_reader_then_throttles_bursts_and_honors_short_reread() {
        let t0 = Instant::now();
        assert!(should_stamp(None, t0, REREAD));
        assert!(!should_stamp(
            Some(t0),
            t0 + Duration::from_secs(10),
            REREAD
        ));
        assert!(should_stamp(Some(t0), t0 + STAMP_EVERY, REREAD));
        // Short test reread interval caps the throttle window.
        let short = Duration::from_millis(200);
        assert!(!should_stamp(
            Some(t0),
            t0 + Duration::from_millis(100),
            short
        ));
        assert!(should_stamp(Some(t0), t0 + short, short));
    }

    #[test]
    fn dir_due_tracks_independent_followups_without_collapsing_delay() {
        let t0 = Instant::now();
        let delay = Duration::from_secs(2);
        let mut dir_due = BTreeMap::new();
        record_dir_changed(
            &mut dir_due,
            &BTreeSet::from(["alpha".to_string()]),
            t0,
            delay,
        );
        record_dir_changed(
            &mut dir_due,
            &BTreeSet::from(["beta".to_string()]),
            t0 + Duration::from_millis(1900),
            delay,
        );
        assert_eq!(next_dir_due(&dir_due), Some(t0 + delay));

        // At t0 + 2s only alpha is due; beta keeps its full independent deadline at t0 + 3.9s.
        let due_first = take_due_dirs(&mut dir_due, t0 + delay);
        assert_eq!(due_first, BTreeSet::from(["alpha".to_string()]));
        assert_eq!(
            next_dir_due(&dir_due),
            Some(t0 + Duration::from_millis(3900))
        );

        // Repeating beta before its deadline preserves the earlier deadline (never starves).
        record_dir_changed(
            &mut dir_due,
            &BTreeSet::from(["beta".to_string()]),
            t0 + Duration::from_millis(2500),
            delay,
        );
        assert_eq!(
            next_dir_due(&dir_due),
            Some(t0 + Duration::from_millis(3900))
        );

        let due_second = take_due_dirs(&mut dir_due, t0 + Duration::from_millis(3900));
        assert_eq!(due_second, BTreeSet::from(["beta".to_string()]));
        assert_eq!(next_dir_due(&dir_due), None);
    }

    fn names(rooms: &[&str]) -> BTreeSet<String> {
        rooms.iter().map(|r| r.to_string()).collect()
    }

    fn rooms_event(rooms: &[&str], dir_changed: &[&str]) -> Dispatch {
        Dispatch::Rooms {
            rooms: names(rooms),
            dir_changed: names(dir_changed),
        }
    }

    /// What the watch owes after `dispatch` reached one that owed `pending` and nothing else.
    fn owed(
        pending: Pending,
        dispatch: Dispatch,
        has_follows_file: bool,
    ) -> (Pending, bool, bool, BTreeMap<String, Instant>) {
        let (mut pending, mut reload, mut rearm, mut dir_due) =
            (pending, false, false, BTreeMap::new());
        Wake {
            pending: &mut pending,
            reload: &mut reload,
            rearm: &mut rearm,
            dir_due: &mut dir_due,
            errored: &mut false,
            followed: &HashMap::from([("alpha".to_string(), vec![0])]),
        }
        .absorb(dispatch, has_follows_file, Duration::from_secs(2));
        (pending, reload, rearm, dir_due)
    }

    #[test]
    fn a_follows_event_reads_everything_and_reloads_without_watching_again() {
        let (pending, reload, rearm, dir_due) =
            owed(Pending::Rooms(names(&["alpha"])), Dispatch::Reload, true);
        assert_eq!(pending, Pending::All);
        assert!(reload);
        assert!(!rearm);
        assert!(dir_due.is_empty());
    }

    #[test]
    fn a_rescan_event_reads_everything_and_watches_again() {
        let (pending, reload, rearm, _) = owed(
            Pending::Rooms(names(&["alpha"])),
            Dispatch::RescanAll,
            false,
        );
        assert_eq!(pending, Pending::All);
        assert!(rearm);
        assert!(!reload, "a session with no follows file has none to read");
        let (_, reload, _, _) = owed(Pending::Rooms(BTreeSet::new()), Dispatch::RescanAll, true);
        assert!(reload, "a rescan may have dropped a follows event");
    }

    #[test]
    fn a_failed_event_rescans_and_marks_the_watch_errored() {
        let (mut pending, mut reload, mut rearm, mut dir_due, mut errored) = (
            Pending::Rooms(BTreeSet::new()),
            false,
            false,
            BTreeMap::new(),
            false,
        );
        Wake {
            pending: &mut pending,
            reload: &mut reload,
            rearm: &mut rearm,
            dir_due: &mut dir_due,
            errored: &mut errored,
            followed: &HashMap::new(),
        }
        .absorb(Dispatch::Failed, false, Duration::from_secs(2));
        assert!(errored && rearm);
        assert_eq!(pending, Pending::All);
    }

    #[test]
    fn an_error_event_rearms_no_sooner_than_the_gap_and_a_rescan_at_once() {
        let armed = Instant::now();
        assert_eq!(rearm_wait(armed, armed, true), REARM_GAP);
        assert_eq!(
            rearm_wait(armed, armed + REARM_GAP * 2, true),
            Duration::ZERO
        );
        assert_eq!(rearm_wait(armed, armed, false), Duration::ZERO);
    }

    #[test]
    fn a_room_event_reads_the_follows_of_its_rooms_and_no_others() {
        let by_room = HashMap::from([
            ("alpha".to_string(), vec![0, 2]),
            ("beta".to_string(), vec![1]),
        ]);
        assert_eq!(
            to_read(Pending::Rooms(names(&["alpha"])), &by_room, 3),
            [0, 2]
        );
        assert_eq!(
            to_read(Pending::Rooms(names(&["gone"])), &by_room, 3),
            [] as [usize; 0]
        );
        assert_eq!(to_read(Pending::All, &by_room, 3), [0, 1, 2]);
    }

    #[test]
    fn a_rescan_queues_a_follow_up_read_of_each_followed_room() {
        let (_, _, _, dir_due) = owed(Pending::All, Dispatch::RescanAll, false);
        assert_eq!(dir_due.keys().collect::<Vec<_>>(), ["alpha"]);
    }

    #[test]
    fn a_room_event_adds_its_rooms_to_a_narrow_read_and_never_narrows_a_wide_one() {
        let (pending, reload, rearm, _) = owed(
            Pending::Rooms(names(&["alpha"])),
            rooms_event(&["beta"], &[]),
            true,
        );
        assert_eq!(pending, Pending::Rooms(names(&["alpha", "beta"])));
        assert!(!reload && !rearm);
        let (pending, _, _, _) = owed(Pending::All, rooms_event(&["beta"], &[]), true);
        assert_eq!(pending, Pending::All);
    }

    #[test]
    fn a_room_folder_change_queues_one_follow_up_and_a_post_queues_none() {
        let before = Instant::now();
        let (_, _, _, dir_due) = owed(
            Pending::Rooms(BTreeSet::new()),
            rooms_event(&["alpha", "beta"], &["beta"]),
            false,
        );
        assert_eq!(dir_due.keys().collect::<Vec<_>>(), ["beta"]);
        assert!(dir_due["beta"] >= before + Duration::from_secs(2));
    }

    #[test]
    fn an_ignored_event_owes_nothing() {
        let (pending, reload, rearm, dir_due) =
            owed(Pending::Rooms(names(&["alpha"])), Dispatch::Ignore, true);
        assert_eq!(pending, Pending::Rooms(names(&["alpha"])));
        assert!(!reload && !rearm && dir_due.is_empty());
    }
}
