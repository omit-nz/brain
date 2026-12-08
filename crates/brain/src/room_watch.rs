//! `brain room watch`: each new post in a room as one fenced line, as it lands. The watch sleeps
//! until the room's folder changes, so it starts nothing on a timer; a re-read every minute
//! catches an event the operating system dropped.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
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
    matches!(&p.read, Ok(m) if !m.by_brain() && m.author == reader)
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
                        || brain::words::names(&m.title, reader)
                        || brain::words::names(&m.body, reader)
                        || crate::asks::addressees(&m.body, "")
                            .contains(&crate::asks::name(reader))
                        || (m.by_brain()
                            && !crate::asks::name(reader).is_empty()
                            && brain::words::names(&m.body, &crate::asks::name(reader)))))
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
    let dir = room::folder(name);
    room::refuse_link(vault, Path::new(room::ROOMS))?;
    room::refuse_link(vault, &dir)?;
    // The newest watch under a name wins: each read and each line first checks this still holds
    // its own mark.
    let mark = uuid::Uuid::now_v7().to_string();
    let marked = room::reader_file(name, reader, "watch");
    create_dir_private(data)?;
    write_atomic(data, &marked, mark.as_bytes(), Privacy::Private)?;
    let ours = || fs::read(data.join(&marked)).ok().as_deref() == Some(mark.as_bytes());
    let gave_way = || {
        let _ = writeln!(
            io::stderr(),
            "a newer watch for {reader} in {name} took over"
        );
    };

    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::RecommendedWatcher::new(
        tx,
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE)
            .with_follow_symlinks(false),
    )?;
    // The room never made here, since a person who removed it meant it: the rooms folder is
    // watched for the room to come, and the vault for the rooms folder. inotify watches a folder,
    // not a path, so each is watched again whenever one of them comes or goes.
    let rooms = vault.root.join(room::ROOMS);
    let root = vault.root.join(&dir);
    let arm = |w: &mut notify::RecommendedWatcher| -> notify::Result<()> {
        for at in [&vault.root, &rooms, &root] {
            let _ = w.unwatch(at);
        }
        watch_if_there(w, &root);
        if !watch_if_there(w, &rooms) {
            w.watch(&vault.root, RecursiveMode::NonRecursive)?;
        }
        Ok(())
    };
    arm(&mut watcher)?;
    let deaf = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some();
    let reread = test_ms("BRAIN_TEST_REREAD_MS").unwrap_or(REREAD);

    let mut printed = false;
    let mut said_watching = false;
    let mut said_denied = false;
    loop {
        // Set when a post was left for the rest of its write, so the watch reads again once it
        // has had time to settle rather than at the next re-read.
        let unsettled = std::cell::Cell::new(false);
        loop {
            if !ours() {
                gave_way();
                return Ok(());
            }
            // Each post's file, its line and the ask it puts to the reader; a post of the
            // reader's own has no line.
            let read = room::read_new(
                vault,
                data,
                name,
                reader,
                clock.now(),
                |p| {
                    let wait = !settled(vault, p);
                    unsettled.set(unsettled.get() || wait);
                    !wait && keep(p, reader, named)
                },
                |page| {
                    let lines: Vec<_> = page
                        .posts
                        .iter()
                        .map(|p| {
                            let line =
                                (!own(p, reader)).then(|| fence_post(p).replace('\n', "&#10;"));
                            (p.file.clone(), line, slips::asked_of(p, reader))
                        })
                        .collect();
                    ((lines, page.more), 0)
                },
            );
            // Said once the first read is done, so a post made after it is never half-read by
            // that read and left for a settle the caller did not ask for.
            if !said_watching {
                eprintln!("watching {name} as {reader}");
                said_watching = true;
            }
            let denied = |e: &anyhow::Error| {
                e.chain().any(|c| {
                    c.downcast_ref::<io::Error>()
                        .is_some_and(|io| io.kind() == io::ErrorKind::PermissionDenied)
                })
            };
            let (lines, more) = match read {
                Ok(read) => read,
                // Windows denies a folder while it is being deleted: read it again once that
                // has had time to settle, saying so once in case it never does.
                Err(e) if denied(&e) => {
                    if !said_denied {
                        let _ = writeln!(io::stderr(), "{e:#}; reading it again shortly");
                        said_denied = true;
                    }
                    unsettled.set(true);
                    (Vec::new(), 0)
                }
                Err(e) => return Err(e),
            };
            let mut written = Vec::new();
            let mut asked = Vec::new();
            let mut gone = false;
            let mut lost = false;
            for (file, line, ask) in lines {
                if let Some(line) = &line {
                    if !ours() {
                        lost = true;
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
            // A post whose mark Windows denied while the room is deleted is shown again: at least once.
            match room::mark_seen(
                vault,
                data,
                name,
                reader,
                &written.iter().collect::<Vec<_>>(),
            ) {
                Err(e) if !denied(&e) => return Err(e),
                _ => {}
            }
            if lost {
                gave_way();
            }
            if gone || lost {
                return Ok(());
            }
            if more == 0 {
                break;
            }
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
                    // The room, a post in it not starting with `.`, or the rooms folder itself:
                    // a post in another room, or a note in the vault, wakes nothing.
                    let touches = |p: &std::path::PathBuf| {
                        p == &rooms
                            || (p.starts_with(&root)
                                && !p
                                    .file_name()
                                    .is_some_and(|n| n.to_string_lossy().starts_with('.')))
                    };
                    if !event.need_rescan()
                        && !event.paths.is_empty()
                        && !event.paths.iter().any(touches)
                    {
                        continue;
                    }
                    if event.need_rescan() || event.paths.iter().any(|p| p == &root || p == &rooms)
                    {
                        arm(&mut watcher)?;
                    }
                    break;
                }
                // Windows reports a watched folder going as an error: watch what is there again,
                // which fails for good only if watching itself does.
                Ok(Err(_)) => {
                    arm(&mut watcher).context("watching the room")?;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    arm(&mut watcher)?;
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

    /// A stuck post by `author`, as brain writes one.
    fn stuck_post(author: &str, body: &str) -> Post {
        Post {
            file: "f.md".into(),
            rel: "rooms/r/f.md".into(),
            read: Ok(room::Message {
                id: "1".into(),
                room: "r".into(),
                author: author.into(),
                posted: String::new(),
                title: body.into(),
                body: body.into(),
                copy_of: None,
                posted_in: None,
                slip_of: None,
                stuck_of: Some("4".into()),
            }),
        }
    }

    #[test]
    fn a_watch_delivers_a_stuck_post_to_the_session_it_names() {
        let p = stuck_post(
            "brain",
            "Stuck: pr:1. its owner session:gym stopped reading.",
        );
        assert!(keep(&p, "gym [c4e2a9]", true));
        assert!(!keep(&p, "cfo", true));
        // brain's own stall is nobody's own post, even a reader named brain.
        assert!(!own(&stuck_post("brain", "x"), "brain"));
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
        let store = data.path().join(brain_index::files::ACTIVITY);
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
