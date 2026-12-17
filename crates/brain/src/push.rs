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
        /// The id of the caller that joined, none for a caller brain could not place. Only that
        /// caller's hooks and listener hear it, so a session that supplies another's id gains
        /// nothing for the follow it writes there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller: Option<String>,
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

    /// The caller that joined: a null safe match, so none matches only none.
    pub(crate) fn is_of(&self, who: Option<&str>) -> bool {
        let Follow::Room { caller, .. } = self;
        caller.as_deref() == who
    }

    /// Whether the hook or listener of `who` hears it: one `who` joined, and one with no caller,
    /// which the release before a follow named one wrote. That one is read through the asker of
    /// whoever hears it, so it shows a caller only what that caller may read.
    pub(crate) fn heard_by(&self, who: Option<&str>) -> bool {
        let Follow::Room { caller, .. } = self;
        caller.is_none() || self.is_of(who)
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

/// How long a session's `.live` file says it is running: twice the hour `touch_live` waits to
/// write it again.
pub(crate) const LIVE_FOR: Duration = Duration::from_secs(2 * 60 * 60);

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

/// Whether a hook has touched `session`'s `.live` file within `LIVE_FOR`.
pub(crate) fn is_live(data: &Path, session: &str, now: SystemTime) -> bool {
    valid_session_id(session)
        && fs::metadata(data.join(live_file(session)))
            .and_then(|m| m.modified())
            .is_ok_and(|at| now.duration_since(at).unwrap_or_default() < LIVE_FOR)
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

/// Runs `f` holding the session's writer lock, so two hooks at once lose nothing.
pub(crate) fn with_write_lock<T>(
    data: &Path,
    session: &str,
    f: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    create_dir_private(&data.join(FOLDER))?;
    let _held = Lock::acquire(&data.join(write_lock(session)))?;
    f()
}

/// Where a session keeps what a write put wrong in the note whose path hashes to `rel_hash`.
pub(crate) fn post_write_file(session: &str, rel_hash: &str) -> PathBuf {
    Path::new(FOLDER).join(format!("{session}.post-write.{rel_hash}"))
}

/// What `session` kept of its writes: each note's path hash and the file it is in.
pub(crate) fn post_write_files(data: &Path, session: &str) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(data.join(FOLDER)) else {
        return Vec::new();
    };
    let prefix = format!("{session}.post-write.");
    let kept = entries.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let hash = name.strip_prefix(&prefix)?.to_string();
        Some((hash, e.path()))
    });
    kept.filter(|_| valid_session_id(session)).collect()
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

/// Follows `f`, in place of any follow of the same room under the same name by the same caller or
/// by none, which `f` carries on.
pub(crate) fn add(data: &Path, session: &str, f: Follow) -> anyhow::Result<()> {
    change(data, session, |all| {
        let Follow::Room { caller, .. } = &f;
        all.retain(|g| !(g.same_room(&f) && g.heard_by(caller.as_deref())));
        all.push(f);
    })
}

/// Stops `caller` following `room` under `reader`, and says whether it was followed. A follow of
/// another caller, in a session this one names, is not this one's to stop, and is not told of; one
/// with no caller, from before follows named one, is every caller's to stop.
pub(crate) fn remove(
    data: &Path,
    session: &str,
    room: &str,
    reader: &str,
    caller: Option<&str>,
) -> anyhow::Result<bool> {
    // A session that follows nothing has no file to change, and a name that is no session's must
    // not make one.
    if !data.join(follows_file(session)).is_file() {
        return Ok(false);
    }
    let mut was = false;
    change(data, session, |all| {
        let before = all.len();
        all.retain(|f| {
            let Follow::Room {
                room: r, reader: n, ..
            } = f;
            !(r == room && n == reader && f.heard_by(caller))
        });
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

/// Removes every file of `session`: it runs, what it follows, its locks and what it staged. An id
/// that no file name could carry removes nothing, since an empty one would match a write's own
/// temporary files and a dotted one another session's.
pub(crate) fn remove_session_files(data: &Path, session: &str) {
    if !valid_session_id(session) {
        return;
    }
    let Ok(entries) = fs::read_dir(data.join(FOLDER)) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().split('.').next() == Some(session) {
            let _ = brain_platform::fs::remove(&e.path());
        }
    }
}

/// Listens for the session Claude Code started this for, until its reader goes, as the caller the
/// plugin staged it with.
pub fn listen(
    dirs: &Dirs,
    clock: &dyn Clock,
    caller: Option<&str>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    crate::callers::say_if_unknown(&dirs.data, caller, "listener");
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
    // Only what this listener's own caller joined, or what none did: a follow written under
    // another's id is not heard here.
    let mut follows = || match parse(data, &session) {
        Some(all) => {
            broken = false;
            all.into_iter()
                .filter(|f| f.heard_by(caller.filter(|id| !id.is_empty())))
                .map(
                    |Follow::Room {
                         room,
                         reader,
                         named,
                         ..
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
    // Asked again at every wake, so a revoke holds on the next one.
    let mut who = || Ok(crate::callers::resolve(data, caller, false));
    room_watch::hear(
        &vault,
        data,
        &mut follows,
        &mut who,
        Some(&also),
        Lost::Skip,
        false,
        room_watch::Pass::default(),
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
    fn remove_session_files_rejects_empty_or_invalid_ids_and_removes_only_exact_session_prefix() {
        let data = tempfile::tempdir().unwrap();
        let (data, now) = (data.path(), SystemClock.now().into());
        // A write's own temporary file, and two sessions whose ids share a start.
        write_atomic(data, Path::new("push/.tmp-atomic"), b"", Privacy::Private).unwrap();
        touch_live(data, "s1", now).unwrap();
        touch_live(data, "s10", now).unwrap();
        for bad in ["", "../s1", "s1.live"] {
            remove_session_files(data, bad);
        }
        let left = |n: &str| data.join(FOLDER).join(n).exists();
        assert!(left(".tmp-atomic") && left("s1.live") && left("s10.live"));
        remove_session_files(data, "s1");
        assert!(!left("s1.live") && left(".tmp-atomic") && left("s10.live"));
    }

    #[test]
    fn is_live_holds_for_two_hours_and_for_a_valid_id_only() {
        let data = tempfile::tempdir().unwrap();
        let (data, now): (_, SystemTime) = (data.path(), SystemClock.now().into());
        touch_live(data, "s1", now).unwrap();
        assert!(is_live(data, "s1", now + HOUR * 3 / 2));
        assert!(!is_live(data, "s1", now + HOUR * 3));
        assert!(!is_live(data, "s2", now));
        assert!(!is_live(data, "", now) && !is_live(data, "../s1", now));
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

    fn room(caller: Option<&str>) -> Follow {
        Follow::Room {
            room: "matter-x".into(),
            reader: "ana".into(),
            named: false,
            caller: caller.map(str::to_string),
        }
    }

    #[test]
    fn a_follow_is_heard_by_the_caller_that_joined_and_by_none_when_none_joined() {
        assert!(room(Some("c1")).is_of(Some("c1")));
        assert!(!room(Some("c1")).is_of(Some("c2")));
        assert!(!room(Some("c1")).is_of(None));
        assert!(!room(None).is_of(Some("c1")));
        assert!(room(None).is_of(None));
    }

    #[test]
    fn a_follow_with_no_caller_is_heard_by_every_caller_and_one_of_a_caller_by_that_caller_alone() {
        for who in [None, Some("c1"), Some("c2")] {
            assert!(room(None).heard_by(who));
        }
        assert!(room(Some("c1")).heard_by(Some("c1")));
        assert!(!room(Some("c1")).heard_by(Some("c2")));
        assert!(!room(Some("c1")).heard_by(None));
    }

    #[test]
    fn a_join_takes_the_place_of_a_follow_from_before_follows_named_a_caller() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        add(data, "s1", room(None)).unwrap();
        add(data, "s1", room(Some("c2"))).unwrap();
        add(data, "s1", room(Some("c1"))).unwrap();
        // The old follow went at the first join; the second caller's follow is its own.
        assert_eq!(read(data, "s1"), [room(Some("c2")), room(Some("c1"))]);
    }

    #[test]
    fn a_leave_stops_a_follow_from_before_follows_named_a_caller() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        add(data, "s1", room(None)).unwrap();
        assert!(remove(data, "s1", "matter-x", "ana", Some("c1")).unwrap());
        assert!(read(data, "s1").is_empty());
    }

    #[test]
    fn two_callers_following_one_room_under_one_name_keep_a_follow_each() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        add(data, "s1", room(Some("c1"))).unwrap();
        add(data, "s1", room(Some("c2"))).unwrap();
        add(data, "s1", room(Some("c2"))).unwrap();
        assert_eq!(read(data, "s1"), [room(Some("c1")), room(Some("c2"))]);
    }

    #[test]
    fn a_caller_stops_only_its_own_follow_and_is_told_of_none_other() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        add(data, "s1", room(Some("c1"))).unwrap();
        add(data, "s1", room(Some("c3"))).unwrap();
        assert!(!remove(data, "s1", "matter-x", "ana", Some("c2")).unwrap());
        assert_eq!(read(data, "s1").len(), 2);
        assert!(remove(data, "s1", "matter-x", "ana", Some("c1")).unwrap());
        assert_eq!(read(data, "s1"), [room(Some("c3"))]);
        assert!(!remove(data, "s1", "matter-x", "ana", Some("c1")).unwrap());
        assert!(!remove(data, "s1", "matter-x", "ana", None).unwrap());
        assert!(remove(data, "s1", "matter-x", "ana", Some("c3")).unwrap());
    }
}
