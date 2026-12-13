//! `brain listen`: one per Claude Code session, started by brain's plugin as a monitor. It prints
//! nothing until the session joins a room, then one fenced line a post, which Claude Code hands
//! the session as an event that wakes it. What a session follows is a file of its own in brain's
//! data folder, written only by its MCP server; the listener holds a lock for its whole life, so
//! the server can tell whether anyone is listening.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use brain_note::Vault;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_dir_private, write_atomic};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::daemon::test_ms;
use crate::room_watch::{self, Lost};

pub(crate) const FOLDER: &str = "push";

/// How long a session's files are kept once nobody listens for it.
const LEFT_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// One thing a session follows. A kind this release does not know is skipped, so a later
/// release's file never stops an earlier listener.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Follow {
    Room {
        room: String,
        #[serde(rename = "as")]
        reader: String,
        named: bool,
    },
}

impl Follow {
    /// Whether both follow one room under one name, whatever else they say.
    pub(crate) fn same_room(&self, other: &Follow) -> bool {
        let (
            Follow::Room { room, reader, .. },
            Follow::Room {
                room: r, reader: n, ..
            },
        ) = (self, other);
        room == r && reader == n
    }
}

const LIVE_EVERY: Duration = Duration::from_secs(60 * 60);

/// Whether `s` names a session a file can carry.
pub(crate) fn valid_session_id(s: &str) -> bool {
    (1..=100).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The session Claude Code started this process for, when it names one a file can carry.
pub(crate) fn session() -> Option<String> {
    std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|s| valid_session_id(s))
}

fn live_file(session: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{session}.live"))
}

/// Says a session is running, for a tool that has no listener to hold a lock. A hook calls it at
/// every step, so it writes only once an hour: a stat is all a step pays.
pub(crate) fn touch_live(data: &Path, session: &str, now: SystemTime) -> anyhow::Result<()> {
    anyhow::ensure!(valid_session_id(session), "not a session id");
    let fresh = fs::metadata(data.join(live_file(session)))
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age < LIVE_EVERY));
    if !fresh {
        create_dir_private(&data.join(FOLDER))?;
        write_atomic(data, &live_file(session), b"", Privacy::Private)?;
    }
    Ok(())
}

pub(crate) fn follows_file(session: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{session}.json"))
}

fn lock_file(session: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{session}.lock"))
}

fn write_lock(session: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{session}.write.lock"))
}

/// The holder a session writes into a room's watch mark when it joins.
pub(crate) fn mark(session: &str) -> String {
    format!("session:{session}")
}

/// Whether `session` has a listener running.
pub(crate) fn alive(data: &Path, session: &str) -> bool {
    Lock::is_held(&data.join(lock_file(session)))
}

/// What `session` follows; a file that does not parse is read as nothing.
pub(crate) fn read(data: &Path, session: &str) -> Vec<Follow> {
    parse(data, session).unwrap_or_default()
}

fn parse(data: &Path, session: &str) -> Option<Vec<Follow>> {
    Some(known(entries(data, session)?).0)
}

/// Every entry in `session`'s file, of any kind.
fn entries(data: &Path, session: &str) -> Option<Vec<serde_json::Value>> {
    match fs::read(data.join(follows_file(session))) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

/// The follows this release knows, and the entries it does not.
fn known(entries: Vec<serde_json::Value>) -> (Vec<Follow>, Vec<serde_json::Value>) {
    let mut follows = Vec::new();
    let mut other = Vec::new();
    for v in entries {
        match serde_json::from_value(v.clone()) {
            Ok(f) => follows.push(f),
            Err(_) => other.push(v),
        }
    }
    (follows, other)
}

/// Changes what `session` follows, under its writer's lock so two calls at once lose nothing. A
/// kind a later release wrote is kept as it stands; a file that does not parse is replaced, since
/// nothing can be heard from it.
fn change(data: &Path, session: &str, edit: impl FnOnce(&mut Vec<Follow>)) -> anyhow::Result<()> {
    create_dir_private(&data.join(FOLDER))?;
    let _held = Lock::acquire(&data.join(write_lock(session)))?;
    let (mut follows, mut all) = known(entries(data, session).unwrap_or_default());
    edit(&mut follows);
    for f in follows {
        all.push(serde_json::to_value(f)?);
    }
    write_atomic(
        data,
        &follows_file(session),
        &serde_json::to_vec(&all)?,
        Privacy::Private,
    )?;
    Ok(())
}

/// Follows `f`, in place of any follow of the same room under the same name.
pub(crate) fn add(data: &Path, session: &str, f: Follow) -> anyhow::Result<()> {
    change(data, session, |all| {
        all.retain(|g| !g.same_room(&f));
        all.push(f);
    })
}

/// Stops following `room` under `reader`, and says whether it was followed.
pub(crate) fn remove(data: &Path, session: &str, room: &str, reader: &str) -> anyhow::Result<bool> {
    let mut was = false;
    change(data, session, |all| {
        let before = all.len();
        all.retain(
            |Follow::Room {
                 room: r, reader: n, ..
             }| !(r == room && n == reader),
        );
        was = all.len() != before;
    })?;
    Ok(was)
}

/// Removes the files of sessions nobody listens for that have not changed for a week. A session
/// that never joined has only its listener's lock.
pub(crate) fn sweep(data: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(data.join(FOLDER)) else {
        return;
    };
    // Each session's files and newest one: a session id holds no dot, so it is the name up to
    // the first.
    let mut newest: std::collections::BTreeMap<String, (SystemTime, Vec<String>)> =
        Default::default();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let session = name.split('.').next().unwrap_or_default();
        if session.is_empty() {
            continue;
        }
        let Ok(at) = e.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        let (newest, names) = newest
            .entry(session.to_string())
            .or_insert((at, Vec::new()));
        *newest = (*newest).max(at);
        names.push(name);
    }
    for (session, (at, names)) in newest {
        let old = now.duration_since(at).is_ok_and(|age| age >= LEFT_FOR);
        if old && !alive(data, &session) {
            for name in names {
                let _ = brain_platform::fs::remove(&data.join(FOLDER).join(name));
            }
        }
    }
}

/// Listens for the session Claude Code started this for, until its reader goes.
pub fn listen(dirs: &Dirs, clock: &dyn Clock, out: &mut impl Write) -> anyhow::Result<()> {
    let Some(session) = session() else {
        return idle("no session to listen for");
    };
    let Some(config) = Config::find(dirs)? else {
        return idle("brain is not set up");
    };
    let data = &dirs.data;
    create_dir_private(&data.join(FOLDER))?;
    let Some(_held) = Lock::try_acquire(&data.join(lock_file(&session)))? else {
        return idle(&format!("another listener has session {session}"));
    };
    let vault = Vault::open(&config.vault)?;
    // The folder as the operating system names it in events: macOS reports /private/var for
    // /var.
    let also = fs::canonicalize(data.join(FOLDER))?
        .join(follows_file(&session).file_name().expect("a file name"));
    let mark = mark(&session);
    let mut broken = false;
    let mut follows = || match parse(data, &session) {
        Some(all) => {
            broken = false;
            all.into_iter()
                .map(
                    |Follow::Room {
                         room,
                         reader,
                         named,
                     }| room_watch::Follow {
                        room,
                        reader,
                        named,
                        mark: Some(mark.clone()),
                    },
                )
                .collect()
        }
        None => {
            if !broken {
                let _ = writeln!(
                    io::stderr(),
                    "what this session follows does not read; following nothing until it does"
                );
                broken = true;
            }
            Vec::new()
        }
    };
    room_watch::hear(
        &vault,
        data,
        &mut follows,
        Some(&also),
        Lost::Skip,
        false,
        &[],
        &format!("listening for {session}"),
        clock,
        out,
    )
}

/// Prints nothing, so its session is never woken, until its reader goes.
fn idle(why: &str) -> anyhow::Result<()> {
    eprintln!("{why}");
    let every = test_ms("BRAIN_TEST_REREAD_MS").unwrap_or(Duration::from_secs(60));
    while !brain_platform::process::reader_gone(io::stdout()) {
        std::thread::sleep(every);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::clock::SystemClock;

    const HOUR: Duration = Duration::from_secs(3_600);

    fn modified(data: &Path, id: &str) -> SystemTime {
        fs::metadata(data.join(live_file(id)))
            .unwrap()
            .modified()
            .unwrap()
    }

    #[test]
    fn touch_live_writes_once_an_hour_in_a_private_folder() {
        let data = tempfile::tempdir().unwrap();
        let (data, now) = (data.path(), SystemClock.now().into());
        touch_live(data, "s1", now).unwrap();
        let first = modified(data, "s1");
        // Within the hour nothing is written again.
        touch_live(data, "s1", now + HOUR / 2).unwrap();
        assert_eq!(modified(data, "s1"), first);
        // Past the hour it is written again.
        std::thread::sleep(Duration::from_millis(20));
        touch_live(data, "s1", now + HOUR * 2).unwrap();
        assert!(modified(data, "s1") > first);
        for bad in ["", "../x", "a.b"] {
            assert!(touch_live(data, bad, now).is_err());
        }
    }

    #[test]
    fn sweep_removes_every_file_of_a_session_idle_for_a_week() {
        let data = tempfile::tempdir().unwrap();
        let (data, now) = (data.path(), SystemClock.now().into());
        touch_live(data, "s1", now).unwrap();
        let staged = "push/s1.post-write.0123456789abcdef";
        write_atomic(data, Path::new(staged), b"x", Privacy::Private).unwrap();
        sweep(data, now + HOUR);
        assert!(data.join(staged).exists());
        sweep(data, now + LEFT_FOR + HOUR);
        assert!(!data.join(staged).exists() && !data.join(live_file("s1")).exists());
    }
}
