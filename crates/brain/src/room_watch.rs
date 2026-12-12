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

/// Whether a post's title or text holds one of `ignore`, in any case. One that cannot be read is
/// never passed over.
fn ignored(p: &Post, ignore: &[String]) -> bool {
    p.read.as_ref().is_ok_and(|m| {
        let text = format!("{}\n{}", m.title, m.body).to_lowercase();
        ignore.iter().any(|i| text.contains(&i.to_lowercase()))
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
        })
        .collect();
    hear(
        vault,
        data,
        &mut || follows.clone(),
        None,
        Lost::Stop,
        w.once,
        w.ignore,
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
    ignore: &[String],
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
        let _ = w.unwatch(&vault.root);
        let _ = w.unwatch(&rooms);
        for root in roots {
            let _ = w.unwatch(root);
        }
        // Each folder is watched before the one below it is looked for, so one made in between
        // is found by the look or announced by an event, and never missed until the next re-read.
        if !watch_if_there(w, &rooms) {
            w.watch(&vault.root, RecursiveMode::NonRecursive)?;
            watch_if_there(w, &rooms);
        }
        if let Some(gap) = test_ms("BRAIN_TEST_ARM_GAP_MS") {
            std::thread::sleep(gap);
        }
        for root in roots {
            watch_if_there(w, root);
        }
        if let Some(at) = also_in {
            let _ = w.unwatch(at);
            watch_if_there(w, at);
        }
        Ok(())
    };
    let deaf = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some();
    let reread = test_ms("BRAIN_TEST_REREAD_MS").unwrap_or(REREAD);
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
    // The posts a peek has given, which no seen set on disk records.
    let mut peeked: std::collections::HashSet<PathBuf> = Default::default();
    loop {
        if reload {
            current = load(&mut said)?;
            roots = current
                .iter()
                .map(|f| vault.root.join(room::folder(&f.room)))
                .collect();
            arm(&mut watcher, &roots)?;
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
            let ours = || {
                f.mark.as_ref().is_none_or(|mark| {
                    fs::read(data.join(&marked)).ok().as_deref() == Some(mark.as_bytes())
                })
            };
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
                    let lines: Vec<_> = page
                        .posts
                        .iter()
                        .map(|p| {
                            let skipped = ignored(p, ignore);
                            let line = (!skipped && !own(p, &f.reader))
                                .then(|| fence_post(p).replace('\n', "&#10;"));
                            let ask = slips::asked_of(p, &f.reader).filter(|_| !skipped);
                            (p.file.clone(), line, ask)
                        })
                        .collect();
                    (lines, page.more)
                };
                let read = match f.mark {
                    Some(_) => room::read_new(
                        vault,
                        data,
                        &f.room,
                        &f.reader,
                        clock.now(),
                        wanted,
                        |page| (lines(page), 0),
                    ),
                    None => room::peek_new(
                        vault,
                        data,
                        &f.room,
                        &f.reader,
                        |file| peeked.contains(&room::folder(&f.room).join(file)),
                        wanted,
                    )
                    .map(|page| lines(&page)),
                };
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
        let until = Instant::now()
            + if unsettled.get() {
                reread.min(SETTLE)
            } else {
                reread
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
                        arm(&mut watcher, &roots)?;
                    }
                    break;
                }
                // Windows reports a watched folder going as an error: watch what is there again,
                // which fails for good only if watching itself does.
                Ok(Err(_)) => {
                    arm(&mut watcher, &roots).context("watching the room")?;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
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

/// Watches `at` if it can, and says whether it does: a folder removed, or going, as it is
/// watched is simply not there, whatever the platform calls the failure.
fn watch_if_there(w: &mut notify::RecommendedWatcher, at: &Path) -> bool {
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
            room::write(&vault, "r", "w", at, t, None, &[]).unwrap();
        }
        watch_one_line(&vault, data.path(), "ana");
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
            room::write(&vault, "r", "w", at, t, None, &[]).unwrap();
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
}
