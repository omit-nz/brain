//! `brain owner-run`: one run of a room's owner, for the posts waiting in it, under the room's
//! run lock, a slot and the record's limits, its command's group stopped whatever happens.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Instant;

use anyhow::{Context, ensure};
use brain_index::activity::Activity;
use brain_index::owners::{Begun, GRACE, How, Owner, RUN_LIMIT, SLOTS};
use brain_index::store::Store;
use brain_note::Vault;
use brain_platform::clock::Clock;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, create_private, is_folder};
use brain_platform::group::{self, Ended, Group};
use jiff::tz::TimeZone;

use super::{PROMPT, brain_key, eligible, repo_of, run_lock};
use crate::config::Config;
use crate::daemon::test_ms;
use crate::{machine, room};

/// The most of a run's output its log keeps.
const LOG_CAP: u64 = 1 << 20;

/// Runs `room`'s owner once, when a post waits for it and the limits allow. Every way it ends
/// without starting the command is quiet; a run that started is recorded however it ends.
pub fn main(dirs: &Dirs, room: &str, clock: &dyn Clock) -> anyhow::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    group::on_term(stop.clone())?;
    let Some(_run) = Lock::try_acquire(&run_lock(&dirs.data, room))? else {
        return Ok(());
    };
    let Some(owner) = Store::open(&dirs.data)?
        .owners()?
        .into_iter()
        .find(|o| o.room == room)
    else {
        return Ok(());
    };
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let machine = machine::id(&dirs.data)?;
    let Some(newest) = waiting(&vault, &dirs.data, &owner, &machine, None)?.pop() else {
        return Ok(());
    };
    let Some(_slot) = slot(&dirs.data) else {
        return Ok(());
    };
    let grace = test_ms("BRAIN_TEST_OWNER_GRACE_MS").unwrap_or(GRACE);
    let activity = Activity::open(&dirs.data.join("activity.db"))?;
    let now = clock.now();
    let day_start = clock.today().to_zoned(TimeZone::system())?.timestamp();
    let (begun, stale) = activity.begin_run(room, &newest, now, day_start)?;
    // A killed owner-run's command may still run: stopped, unless its group id is another's now.
    for (pgid, started) in stale {
        if group::start_time(pgid)?.as_deref() == Some(started.as_str()) {
            group::stop_group(pgid, grace)?;
        }
    }
    let Begun::Run { id } = begun else {
        return Ok(());
    };
    let mut log = create_private(&dirs.data.join("owners").join(format!("{room}.log")))?;
    let run = Started {
        activity: &activity,
        id,
        grace,
        stop: &stop,
    };
    let (how, exit) = match run.command(&owner, &mut log) {
        Ok(Ended::Exited(Some(0))) => {
            let left = waiting(&vault, &dirs.data, &owner, &machine, Some(&newest))?;
            (
                if left.is_empty() {
                    How::Done
                } else {
                    How::Unseen
                },
                Some(0),
            )
        }
        Ok(Ended::Exited(code)) => (How::Failed, code),
        Ok(Ended::TimedOut) => (How::TimedOut, None),
        Ok(Ended::Stopped) => (How::Failed, None),
        Err(e) => {
            writeln!(log, "{e:#}")?;
            (How::Failed, None)
        }
    };
    activity.end_run(id, how, exit, clock.now())
}

/// The file names of the posts waiting for `owner`, oldest first, up to `upto` when given.
fn waiting(
    vault: &Vault,
    data: &Path,
    owner: &Owner,
    machine: &str,
    upto: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    Ok(room::unseen(vault, data, &owner.room, &owner.reader)?
        .into_iter()
        .filter(|p| upto.is_none_or(|upto| p.file.as_str() <= upto))
        .filter(|p| p.read.as_ref().is_ok_and(|m| eligible(m, owner, machine)))
        .map(|p| p.file)
        .collect())
}

/// One of the machine's run slots, if one is free.
pub fn slot(data: &Path) -> Option<Lock> {
    (0..SLOTS).find_map(|n| {
        Lock::try_acquire(&data.join("owners").join(format!("slot-{n}.lock")))
            .ok()
            .flatten()
    })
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

impl Started<'_> {
    /// Starts the owner's command in its folder, as said yes to, and waits for it to end, the
    /// time limit or a stop; its group is stopped whichever comes first.
    fn command(&self, owner: &Owner, log: &mut File) -> anyhow::Result<Ended> {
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
        let copy = repo_of(folder)?.top;
        let args = fill(&owner.start[1..], &owner.room, &owner.reader, &copy);
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(folder)
            .env_clear()
            .envs(env(&owner.env));
        let output = log.try_clone()?;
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
/// whatever either held.
fn env(declared: &BTreeMap<String, String>) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    env.extend(declared.iter().map(|(k, v)| (k.into(), v.into())));
    env.retain(|k, _| !k.to_str().is_some_and(brain_key));
    env.insert("BRAIN_OWNER_HOP".into(), "1".into());
    env.extend(std::env::vars_os().filter(|(k, _)| {
        k.to_str()
            .is_some_and(|k| k == "BRAIN_HOME" || k.starts_with("XDG_"))
    }));
    env
}

/// Copies `output` into `log` up to `LOG_CAP`, then reads the rest away, so the command is never
/// held on a full pipe.
fn keep(mut output: impl Read, mut log: File) -> io::Result<()> {
    let mut left = LOG_CAP;
    let mut buf = [0; 64 * 1024];
    loop {
        let n = output.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let kept = n.min(left as usize);
        log.write_all(&buf[..kept])?;
        left -= kept as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_fills_four_names_anywhere_and_nothing_else() {
        let start: Vec<String> = [
            "--x={room}/{as}",
            "{prompt}",
            "Edit({copy}/AGENTS.md)",
            "{other}",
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
        assert_eq!(filled[3], "{other}");
        let filled = fill(&start, "app", "x{copy}", Path::new("/c/copy"));
        assert_eq!(filled[0], "--x=app/x{copy}");
        assert!(filled[1].contains("as x{copy}."), "{}", filled[1]);
    }
}
