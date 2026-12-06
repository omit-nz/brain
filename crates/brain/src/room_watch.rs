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
use brain_platform::fs::{Privacy, create_dir_private, create_dirs, write_atomic};
use notify::{EventKindMask, RecursiveMode, Watcher};

use crate::daemon::test_ms;
use crate::mcp::fence_post;
use crate::room::{self, Post};

/// How long a watch sleeps with no event before it reads the room again.
const REREAD: Duration = Duration::from_secs(60);

fn own(p: &Post, reader: &str) -> bool {
    matches!(&p.read, Ok(m) if m.author == reader)
}

/// What a watch takes from the unseen posts: one it cannot read, so it is named; its reader's
/// own, to be marked seen unprinted; and any other with words in it that, under `named`, names
/// the reader. A post still empty is left for the write that fills it.
fn keep(p: &Post, reader: &str, named: bool) -> bool {
    match &p.read {
        Err(_) => true,
        Ok(m) => {
            m.author == reader
                || (!m.body.trim().is_empty()
                    && (!named || room::names(&m.title, reader) || room::names(&m.body, reader)))
        }
    }
}

/// Writes each unseen post `keep` takes to `out` as one line, then again on every change to the
/// room's folder, until the reader goes, a newer watch under the same name takes over, or, with
/// `once`, a line was written. A post is marked seen only once its line is written.
pub fn watch(
    vault: &Vault,
    data: &Path,
    name: &str,
    reader: &str,
    named: bool,
    once: bool,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    room::check_room(name)?;
    room::check_name(reader)?;
    let dir = room::folder(name);
    room::refuse_link(vault, Path::new(room::ROOMS))?;
    room::refuse_link(vault, &dir)?;
    create_dirs(&vault.root, &dir).with_context(|| format!("making the room {name}"))?;
    // The newest watch under a name wins: each read first checks this still holds its own mark.
    let mark = uuid::Uuid::now_v7().to_string();
    let marked = room::reader_file(name, reader, "watch");
    create_dir_private(data)?;
    write_atomic(data, &marked, mark.as_bytes(), Privacy::Private)?;

    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::RecommendedWatcher::new(
        tx,
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE)
            .with_follow_symlinks(false),
    )?;
    watcher.watch(&vault.root.join(&dir), RecursiveMode::NonRecursive)?;
    eprintln!("watching {name} as {reader}");
    let deaf = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_DEAF_WATCH").is_some();
    let reread = test_ms("BRAIN_TEST_REREAD_MS").unwrap_or(REREAD);

    let mut printed = false;
    loop {
        if fs::read(data.join(&marked)).ok().as_deref() != Some(mark.as_bytes()) {
            return Ok(());
        }
        loop {
            let mut gone = false;
            let more = room::read_new(
                vault,
                data,
                name,
                reader,
                |p| keep(p, reader, named),
                |page| {
                    let mut shown = 0;
                    for p in &page.posts {
                        if !own(p, reader) {
                            let line = fence_post(p).replace('\n', "&#10;");
                            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                                gone = true;
                                break;
                            }
                            printed = true;
                        }
                        shown += 1;
                    }
                    (page.more, shown)
                },
            )?;
            if gone {
                return Ok(());
            }
            if more == 0 {
                break;
            }
        }
        if once && printed {
            return Ok(());
        }
        let until = Instant::now() + reread;
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Ok(event)) => {
                    let hidden = |p: &std::path::PathBuf| {
                        p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    };
                    if deaf || (!event.paths.is_empty() && event.paths.iter().all(hidden)) {
                        continue;
                    }
                    break;
                }
                Ok(Err(e)) => return Err(e).context("watching the room"),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => bail!("the room's watch stopped"),
            }
        }
        if brain_platform::process::reader_gone(io::stdout()) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_failed_write_marks_only_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let data = tempfile::tempdir().unwrap();
        for (s, t) in [(0, "one"), (1, "two"), (2, "three")] {
            let at = jiff::Timestamp::from_second(1_800_000_000 + s).unwrap();
            room::post(&vault, "r", "w", at, t, None).unwrap();
        }
        watch(
            &vault,
            data.path(),
            "r",
            "me",
            false,
            false,
            &mut OneLine(false),
        )
        .unwrap();
        let left = room::read_new(&vault, data.path(), "r", "me", room::keep_all, |page| {
            let bodies: Vec<String> = page
                .posts
                .iter()
                .map(|p| p.read.as_ref().unwrap().body.trim().to_string())
                .collect();
            (bodies, 0)
        })
        .unwrap();
        assert_eq!(left, ["two", "three"]);
    }
}
