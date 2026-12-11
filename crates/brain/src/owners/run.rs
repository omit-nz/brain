//! `brain owner-run`: one run of a room's owner, for the posts waiting in it, under the room's
//! run lock, a slot and the record's limits, its command's group stopped whatever happens.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, ensure};
use brain_index::activity::Activity;
use brain_index::owners::{Begun, GRACE, How, Owner, RUN_LIMIT, SLOTS};
use brain_index::store::Store;
use brain_note::Vault;
use brain_platform::clock::{Clock, day_start};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, create_private, is_folder};
use brain_platform::group::{self, Ended, Group};
use jiff::tz::TimeZone;

use super::{Check, PROMPT, brain_key, check, run_lock, start_all_waiting, tree, waiting};
use crate::config::Config;
use crate::daemon::test_ms;
use crate::{daemon, machine};

/// The most of a run's output its log keeps.
const LOG_CAP: u64 = 1 << 20;

/// Runs `room`'s owner once, when a post waits for it and the limits allow. Every way it ends
/// without starting the command is quiet; a run that started is recorded however it ends, and
/// once its locks are freed, while the daemon runs, every owned room is checked again, so posts
/// that came during it, or an owner held back for a slot, start with no wait.
pub fn main(dirs: &Dirs, room: &str, clock: &dyn Clock) -> anyhow::Result<()> {
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let mut began = false;
    let ran = once(dirs, &vault, room, clock, &mut began);
    let next = if began && daemon::running(dirs) {
        start_all_waiting(dirs, &vault, clock.now(), &std::env::current_exe()?)
    } else {
        Ok(())
    };
    ran.and(next)
}

fn once(
    dirs: &Dirs,
    vault: &Vault,
    room: &str,
    clock: &dyn Clock,
    began: &mut bool,
) -> anyhow::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    group::on_term(stop.clone())?;
    let Some(_run) = Lock::try_acquire(&run_lock(&dirs.data, room))? else {
        return Ok(());
    };
    if check(dirs, vault, room, clock.now())? != Check::Go {
        return Ok(());
    }
    let Some(owner) = Store::open(&dirs.data)?
        .owners()?
        .into_iter()
        .find(|o| o.room == room)
    else {
        return Ok(());
    };
    let machine = machine::id(&dirs.data)?;
    let listed = waiting(vault, &dirs.data, &owner, &machine)?;
    let Some(newest) = listed.last() else {
        return Ok(());
    };
    let Some(_slot) = slot(&dirs.data)? else {
        return Ok(());
    };
    let grace = test_ms("BRAIN_TEST_OWNER_GRACE_MS").unwrap_or(GRACE);
    let activity = Activity::open(&dirs.data.join("activity.db"))?;
    let now = clock.now();
    let day = day_start(now, &TimeZone::system());
    let (begun, stale) = activity.begin_run(room, newest, now, day)?;
    // A killed owner-run's command may still run: stopped, unless its group id is another's now.
    let stopped = stale.into_iter().try_for_each(|(pgid, started)| {
        if group::start_time(pgid)?.as_deref() == Some(started.as_str()) {
            group::stop_group(pgid, grace)?;
        }
        anyhow::Ok(())
    });
    let Begun::Run { id } = begun else {
        return stopped;
    };
    *began = true;
    let mut log = None;
    let ran = stopped.and_then(|()| {
        let path = dirs.data.join("owners").join(format!("{room}.log"));
        let log = log.insert(create_private(&path).with_context(|| path.display().to_string())?);
        let run = Started {
            activity: &activity,
            id,
            grace,
            stop: &stop,
        };
        startable(&owner)?;
        let ready = tree::ready(&dirs.data, &owner, log)?;
        let env = env(&owner.env, tree::env(&dirs.data, room)?);
        let (how, exit) = match run.command(&owner, &ready, env, log)? {
            Ended::Exited(Some(0)) => {
                // Only what the run was started for: a post may share its second with one listed.
                let left = waiting(vault, &dirs.data, &owner, &machine)?;
                let done = !left.iter().any(|name| listed.contains(name));
                (if done { How::Done } else { How::Unseen }, Some(0))
            }
            Ended::Exited(code) => (How::Failed, code),
            Ended::TimedOut => (How::TimedOut, None),
            Ended::Stopped => (How::Failed, None),
        };
        let found = if tree::restore(&ready)? {
            vec!["the copy's git config or hooks".to_string()]
        } else {
            tree::protected_changes(&ready)?
        };
        if !found.is_empty() {
            tree::undo(&ready)?;
            writeln!(log, "blocked, undone: {}", found.join(", "))?;
            return Ok((How::Blocked, exit));
        }
        let tip = tree::passed(&ready)?;
        if matches!(how, How::Done | How::Unseen) && !tree::bring_back(&ready, &tip)? {
            activity.kept(id, &ready.copy.to_string_lossy())?;
        }
        Ok((how, exit))
    });
    // A failure goes in the log when there is one, and to the caller when there is not.
    let (how, exit, unsaid) = match ran {
        Ok((how, exit)) => (how, exit, None),
        Err(e) => {
            let said = log.as_mut().is_some_and(|l| writeln!(l, "{e:#}").is_ok());
            (How::Failed, None, (!said).then_some(e))
        }
    };
    activity.end_run(id, how, exit, clock.now())?;
    unsaid.map_or(Ok(()), Err)
}

/// One of the machine's run slots, if one is free.
pub fn slot(data: &Path) -> anyhow::Result<Option<Lock>> {
    for n in 0..SLOTS {
        let path = super::slot_lock(data, n);
        if let Some(lock) = Lock::try_acquire(&path).with_context(|| path.display().to_string())? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

/// `start` with `{prompt}`, `{room}`, `{as}` and `{copy}` filled wherever they stand, in one pass
/// over each argument, so nothing a fill put in is filled again.
pub fn fill(start: &[String], room: &str, r#as: &str, copy: &Path) -> Vec<String> {
    let prompt = fill_one(PROMPT, &[("{room}", room), ("{as}", r#as)]);
    let copy = copy.to_string_lossy();
    let names = [
        ("{prompt}", prompt.as_str()),
        ("{room}", room),
        ("{as}", r#as),
        ("{copy}", &copy),
    ];
    start.iter().map(|a| fill_one(a, &names)).collect()
}

fn fill_one(text: &str, names: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match names.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A run the record holds as running.
struct Started<'a> {
    activity: &'a Activity,
    id: i64,
    grace: std::time::Duration,
    stop: &'a AtomicBool,
}

/// Whether the owner's folder and program are still the ones said yes to.
fn startable(owner: &Owner) -> anyhow::Result<()> {
    let folder = &owner.folder;
    ensure!(
        is_folder(folder) && folder.canonicalize().ok().as_ref() == Some(folder),
        "the folder is gone"
    );
    let program = owner.start.first().context("the owner names no program")?;
    ensure!(
        group::resolve(program, OsStr::new("")).is_ok_and(|p| p == Path::new(program)),
        "the program is gone; declare the owner again"
    );
    Ok(())
}

impl Started<'_> {
    /// Starts the owner's command in its place in the copy, and waits for it to end, the time
    /// limit or a stop; its group is stopped whichever comes first.
    fn command(
        &self,
        owner: &Owner,
        ready: &tree::Ready,
        env: BTreeMap<OsString, OsString>,
        log: &mut File,
    ) -> anyhow::Result<Ended> {
        let program = owner.start.first().context("the owner names no program")?;
        let args = fill(&owner.start[1..], &owner.room, &owner.reader, &ready.copy);
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&ready.cwd)
            .env_clear()
            .envs(env);
        let output = log.try_clone()?;
        // A stop that came while the run was being set up starts nothing.
        if self.stop.load(Ordering::SeqCst) {
            return Ok(Ended::Stopped);
        }
        let mut group = Group::start(command)?;
        let (read, copied) = mpsc::channel();
        if let Some(from) = group.output() {
            std::thread::spawn(move || {
                let _ = keep(from, output);
                let _ = read.send(());
            });
        }
        let ended = self.wait(&mut group);
        let stopped = group.stop(self.grace);
        // A child that left the group can hold the output open: the run does not wait on it.
        let _ = copied.recv_timeout(self.grace);
        stopped?;
        ended
    }

    /// Records the command's group, then waits for it to end, the time limit or a stop.
    fn wait(&self, group: &mut Group) -> anyhow::Result<Ended> {
        let pgid = group.id();
        self.activity
            .started(self.id, pgid, group::start_time(pgid)?)?;
        let limit = test_ms("BRAIN_TEST_OWNER_LIMIT_MS").unwrap_or(RUN_LIMIT);
        Ok(group.wait(Instant::now() + limit, self.stop)?)
    }
}

/// The command's environment: owner-run's own with the owner's over it, then brain's own keys,
/// `run`'s among them, whatever either held.
fn env(
    declared: &BTreeMap<String, String>,
    run: Vec<(&'static str, OsString)>,
) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    env.extend(declared.iter().map(|(k, v)| (k.into(), v.into())));
    env.retain(|k, _| !k.to_str().is_some_and(brain_key));
    env.insert("BRAIN_OWNER_HOP".into(), "1".into());
    env.extend(std::env::vars_os().filter(|(k, _)| {
        k.to_str()
            .is_some_and(|k| k == "BRAIN_HOME" || k.starts_with("XDG_"))
    }));
    env.extend(run.into_iter().map(|(k, v)| (k.into(), v)));
    env
}

/// Copies `output` into `log` up to `LOG_CAP`, then reads the rest away, so the command is never
/// held on a full pipe; a log that cannot be written keeps nothing more.
fn keep(mut output: impl Read, mut log: File) -> io::Result<()> {
    let mut left = LOG_CAP;
    let mut buf = [0; 64 * 1024];
    loop {
        let n = output.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let kept = n.min(left as usize);
        left = match log.write_all(&buf[..kept]) {
            Ok(()) => left - kept as u64,
            Err(_) => 0,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_reads_on_when_the_log_cannot_be_written() {
        let mut output = io::Cursor::new(vec![b'a'; 3 * 64 * 1024]);
        // Opened only to read, so every write to it fails.
        let unwritable = File::open(std::env::current_exe().unwrap()).unwrap();
        keep(&mut output, unwritable).unwrap();
        assert_eq!(output.position(), 3 * 64 * 1024);
    }

    #[test]
    fn fill_fills_four_names_anywhere_and_nothing_else() {
        let start: Vec<String> = [
            "--x={room}/{as}",
            "{prompt}",
            "Edit({copy}/AGENTS.md)",
            "{other}-{room}",
        ]
        .map(String::from)
        .into();
        let filled = fill(&start, "app", "builder", Path::new("/c/copy"));
        assert_eq!(filled[0], "--x=app/builder");
        assert!(
            filled[1].starts_with("You own room app as builder."),
            "{}",
            filled[1]
        );
        assert!(!filled[1].contains('{'), "{}", filled[1]);
        assert_eq!(filled[2], "Edit(/c/copy/AGENTS.md)");
        assert_eq!(filled[3], "{other}-app");
        let filled = fill(&start, "app", "x{copy}", Path::new("/c/copy"));
        assert_eq!(filled[0], "--x=app/x{copy}");
        assert!(filled[1].contains("as x{copy}."), "{}", filled[1]);
    }
}
