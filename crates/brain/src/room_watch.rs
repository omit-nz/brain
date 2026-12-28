//! `brain room watch`: each new post in a room as one fenced line, as it lands. The watch sleeps
//! until the room's folder changes, so it starts nothing on a timer; a re-read every minute
//! catches an event the operating system dropped.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use brain_note::Vault;
use brain_platform::clock::Clock;
use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
use notify::{EventKindMask, RecursiveMode, Watcher};

use crate::daemon::test_ms;
use crate::mcp::fence_post;
use crate::room::{self, Post};
use crate::slips;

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

/// A slip is written as `brain`, and is nobody's own, even a reader of that name.
fn own(p: &Post, reader: &str) -> bool {
    matches!(&p.read, Ok(m) if m.slip_of.is_none() && m.author == reader)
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

/// Whether a post read cleanly, or has stood unread long enough that its write is done. A file
/// with no time, or one dated ahead, has nothing to wait for.
fn settled(vault: &Vault, p: &Post) -> bool {
    p.read.is_ok()
        || fs::metadata(vault.root.join(&p.rel))
            .and_then(|m| m.modified())
            .map_or(true, |t| t.elapsed().map_or(true, |age| age >= SETTLE))
}

/// One room a reader hears: its posts are printed only while the room's watch mark holds `mark`.
#[derive(Clone, PartialEq)]
pub(crate) struct Follow {
    pub room: String,
    pub reader: String,
    pub named: bool,
    pub mark: String,
}

/// What a follow does when its mark has been taken by a newer reader under its name.
pub(crate) enum Lost {
    /// Say so and stop hearing anything: `brain room watch`.
    Stop,
    /// Say so once and go on hearing the other follows: a session's listener, whose follow may be
    /// taken back by a later join of its own.
    Skip,
}

/// Writes each unseen post `keep` takes to `out` as one line, then again on every change to the
/// room's folder, until the reader goes, a newer watch under the same name takes over, or, with
/// `once`, a line was written. A post is marked seen only once its line is written, and the
/// lines are written outside the reader's lock, so a reader that stops draining holds up no
/// newer watch under its name.
#[allow(clippy::too_many_arguments)]
pub fn watch(
    vault: &Vault,
    data: &Path,
    name: &str,
    reader: &str,
    named: bool,
    once: bool,
    clock: &dyn Clock,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    room::check_room(name)?;
    room::check_name(reader)?;
    refuse_links(vault, name)?;
    // The newest watch under a name wins: each read and each line first checks the mark is still
    // its own.
    let mark = uuid::Uuid::now_v7().to_string();
    create_dir_private(data)?;
    write_atomic(
        data,
        &room::reader_file(name, reader, "watch"),
        mark.as_bytes(),
        Privacy::Private,
    )?;
    let follow = Follow {
        room: name.to_string(),
        reader: reader.to_string(),
        named,
        mark,
    };
    hear(
        vault,
        data,
        &mut || vec![follow.clone()],
        None,
        Lost::Stop,
        once,
        &format!("watching {name} as {reader}"),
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
    ready: &str,
    clock: &dyn Clock,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::RecommendedWatcher::new(
        tx,
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE)
            .with_follow_symlinks(false),
    )?;
    let rooms = vault.root.join(room::ROOMS);
    let also_in = also.and_then(Path::parent);
    // A room is never made here, since a person who removed it meant it: the rooms folder is
    // watched for the room to come, and the vault for the rooms folder. inotify watches a folder,
    // not a path, so each is watched again whenever one of them comes or goes.
    let arm = |w: &mut notify::RecommendedWatcher, roots: &[PathBuf]| -> notify::Result<()> {
        watch_down(w, &vault.root, &rooms, roots)?;
        if let Some(at) = also_in {
            let _ = w.unwatch(at);
            if let Some(gap) = test_ms("BRAIN_TEST_REARM_MS") {
                std::thread::sleep(gap);
            }
            watch_if_there(w, at);
        }
        Ok(())
    };
    let deaf = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some();
    let named_reread = test_ms("BRAIN_TEST_REREAD_MS");
    let reread = named_reread.unwrap_or(REREAD);
    // A test that names the re-read gap gets that gap throughout.
    let mut rereads = if named_reread.is_some() { u32::MAX } else { 0 };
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
    let mut roots: Vec<PathBuf> = Vec::new();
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
    let mut printed = false;
    let mut said_ready = false;
    loop {
        if reload {
            current = load(&mut said)?;
            loop {
                roots = current
                    .iter()
                    .map(|f| vault.root.join(room::folder(&f.room)))
                    .collect();
                arm(&mut watcher, &roots)?;
                if also.is_none() {
                    break;
                }
                // A change made while the watch was being set again was heard by neither watch.
                let now = load(&mut said)?;
                if now == current {
                    break;
                }
                current = now;
            }
            reload = false;
        }
        // Set when a post was left for the rest of its write, so the room is read again once it
        // has had time to settle rather than at the next re-read.
        let unsettled = std::cell::Cell::new(false);
        // Follows whose first read is still to come on this pass.
        let mut to_read = current.len();
        for f in &current {
            let mut first = true;
            let marked = room::reader_file(&f.room, &f.reader, "watch");
            let ours = || fs::read(data.join(&marked)).ok().as_deref() == Some(f.mark.as_bytes());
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
                // reader's own has no line.
                let read = room::read_new(
                    vault,
                    data,
                    &f.room,
                    &f.reader,
                    clock.now(),
                    |p| {
                        let wait = !settled(vault, p);
                        unsettled.set(unsettled.get() || wait);
                        !wait && keep(p, &f.reader, f.named)
                    },
                    |page| {
                        let lines: Vec<_> = page
                            .posts
                            .iter()
                            .map(|p| {
                                let line = (!own(p, &f.reader))
                                    .then(|| fence_post(p).replace('\n', "&#10;"));
                                (p.file.clone(), line, slips::asked_of(p, &f.reader))
                            })
                            .collect();
                        ((lines, page.more), 0)
                    },
                );
                let (lines, more) = match read {
                    Ok(read) => read,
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
                slips::keep_asked(data, asked.into_iter());
                // A post whose mark Windows denied while the room is deleted is shown again: at
                // least once.
                let marked = room::mark_seen(
                    vault,
                    data,
                    &f.room,
                    &f.reader,
                    &written.iter().collect::<Vec<_>>(),
                );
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
        let gap = reread_gap(rereads, reread);
        let until = Instant::now()
            + if unsettled.get() {
                gap.min(SETTLE)
            } else {
                gap
            };
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(_) if deaf => continue,
                Ok(Ok(event)) => {
                    // A followed room, a post in it not starting with `.`, the rooms folder
                    // itself, or the follows: a post in another room, or a note in the vault,
                    // wakes nothing.
                    let follows_changed = event.paths.iter().any(|p| Some(p.as_path()) == also);
                    let touches = |p: &PathBuf| {
                        p == &rooms
                            || roots.iter().any(|root| {
                                p.starts_with(root)
                                    && !p
                                        .file_name()
                                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                            })
                    };
                    if !event.need_rescan()
                        && !event.paths.is_empty()
                        && !follows_changed
                        && !event.paths.iter().any(touches)
                    {
                        continue;
                    }
                    if follows_changed {
                        reload = true;
                    } else if event.need_rescan()
                        || event.paths.iter().any(|p| p == &rooms || roots.contains(p))
                    {
                        reload = also.is_some();
                        arm(&mut watcher, &roots)?;
                    }
                    break;
                }
                // Windows reports a watched folder going as an error: watch what is there again,
                // which fails for good only if watching itself does.
                Ok(Err(_)) => {
                    reload = also.is_some();
                    arm(&mut watcher, &roots).context("watching the room")?;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    rereads = rereads.saturating_add(1);
                    reload = also.is_some();
                    arm(&mut watcher, &roots)?;
                    break;
                }
                Err(RecvTimeoutError::Disconnected) => bail!("the room's watch stopped"),
            }
        }
        if brain_platform::process::reader_gone(io::stdout()) {
            return Ok(());
        }
    }
}

/// Refuses a room reached through a link, or whose rooms folder is one.
pub(crate) fn refuse_links(vault: &Vault, name: &str) -> anyhow::Result<()> {
    room::refuse_link(vault, Path::new(room::ROOMS))?;
    room::refuse_link(vault, &room::folder(name))
}

/// Watches the vault, its rooms folder, then each room, and lets go of the vault once the rooms folder
/// is watched. Each folder is watched before the one in it is tried, so one made just after it was
/// found missing is still heard. A vault that cannot be watched matters only while there is no rooms
/// folder to watch.
fn watch_down(
    w: &mut impl Watcher,
    vault: &Path,
    rooms: &Path,
    roots: &[PathBuf],
) -> notify::Result<()> {
    let _ = w.unwatch(vault);
    let above = w.watch(vault, RecursiveMode::NonRecursive);
    let _ = w.unwatch(rooms);
    if watch_if_there(w, rooms) {
        let _ = w.unwatch(vault);
    } else {
        above?;
    }
    for root in roots {
        let _ = w.unwatch(root);
        watch_if_there(w, root);
    }
    Ok(())
}

/// Watches `at` if it can, and says whether it does: a folder removed, or going, as it is
/// watched is simply not there, whatever the platform calls the failure.
fn watch_if_there(w: &mut impl Watcher, at: &Path) -> bool {
    match w.watch(at, RecursiveMode::NonRecursive) {
        Ok(()) => true,
        Err(e) => {
            let gone = matches!(&e.kind, notify::ErrorKind::PathNotFound)
                || matches!(&e.kind, notify::ErrorKind::Io(io) if io.kind() == io::ErrorKind::NotFound)
                || !at.is_dir();
            // Windows denies a folder that is being deleted. Whatever else stops a watch, the
            // folder above it and the minute's re-read still hear the room.
            if !gone {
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

    /// Makes `late` just after its watch finds it missing, as another process's first post may, and
    /// cannot watch `refused`, as inotify cannot watch a folder it may not read.
    struct MadeLate {
        inner: notify::RecommendedWatcher,
        late: PathBuf,
        refused: PathBuf,
    }

    impl Watcher for MadeLate {
        fn new<F: notify::EventHandler>(f: F, config: notify::Config) -> notify::Result<Self> {
            Ok(MadeLate {
                inner: notify::RecommendedWatcher::new(f, config)?,
                late: PathBuf::new(),
                refused: PathBuf::new(),
            })
        }
        fn watch(&mut self, at: &Path, mode: RecursiveMode) -> notify::Result<()> {
            if at == self.refused {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
            }
            let watched = self.inner.watch(at, mode);
            if watched.is_err() && at == self.late {
                create_dir_private(at).unwrap();
            }
            watched
        }
        fn unwatch(&mut self, at: &Path) -> notify::Result<()> {
            self.inner.unwatch(at)
        }
        fn kind() -> notify::WatcherKind {
            notify::RecommendedWatcher::kind()
        }
    }

    /// Waits for an event on `late`, past any on another folder.
    fn heard(rx: &mpsc::Receiver<notify::Result<notify::Event>>, late: &Path) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let event = rx
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("{} was not heard", late.display()))
                .unwrap();
            if event.paths.iter().any(|p| p.ends_with(late)) {
                break;
            }
        }
    }

    /// A folder made between the look for it and the watch above it would be neither found nor heard,
    /// and its posts left for the minute's re-read.
    #[test]
    fn a_folder_made_as_it_is_found_missing_is_heard() {
        for late in [room::ROOMS.into(), room::folder("r")] {
            let dir = tempfile::tempdir().unwrap();
            let rooms = dir.path().join(room::ROOMS);
            let root = dir.path().join(room::folder("r"));
            let at = dir.path().join(&late);
            if at == root {
                create_dir_private(&rooms).unwrap();
            }
            let (tx, rx) = mpsc::channel();
            let mut w = MadeLate::new(tx, notify::Config::default()).unwrap();
            w.late = at.clone();
            watch_down(&mut w, dir.path(), &rooms, &[root]).unwrap();
            assert!(at.is_dir(), "{} was not made", late.display());
            heard(&rx, &late);
        }
    }

    #[test]
    fn a_vault_that_cannot_be_watched_matters_only_with_no_rooms_folder() {
        let dir = tempfile::tempdir().unwrap();
        let rooms = dir.path().join(room::ROOMS);
        let root = dir.path().join(room::folder("r"));
        let (tx, rx) = mpsc::channel();
        // macOS also tells of a folder made just before its watch.
        let made = notify::Event::new(notify::EventKind::Any).add_path(rooms.clone());
        tx.send(Ok(made)).unwrap();
        let mut w = MadeLate::new(tx, notify::Config::default()).unwrap();
        w.refused = dir.path().into();
        assert!(watch_down(&mut w, dir.path(), &rooms, std::slice::from_ref(&root)).is_err());
        create_dir_private(&rooms).unwrap();
        watch_down(&mut w, dir.path(), &rooms, std::slice::from_ref(&root)).unwrap();
        create_dir_private(&root).unwrap();
        heard(&rx, &room::folder("r"));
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
        watch(
            &vault,
            data.path(),
            "r",
            "ana",
            false,
            false,
            &SystemClock,
            &mut OneLine(false),
        )
        .unwrap();
        let store = data.path().join("activity.db");
        let activity = brain_index::activity::Activity::open(&store).unwrap();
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
        watch(
            &vault,
            data.path(),
            "r",
            "me",
            false,
            false,
            &SystemClock,
            &mut OneLine(false),
        )
        .unwrap();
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
}
