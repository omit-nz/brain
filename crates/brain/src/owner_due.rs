//! What brain says of owner rooms waiting on the person, read from the record alone: the lines
//! `due` and the brief give, shared by the tool, the command and the session start.

use std::path::Path;
use std::time::Duration;

use brain_index::activity::Activity;
use brain_index::owners::{How, Owner, Run};
use brain_index::store::{Store, Updating};
use brain_platform::fs::is_folder;
use brain_platform::group;
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// The owners stored, for a post or a slip: none while owners are off, the store is missing or
/// behind; a store still busy after two seconds is an error, so an addressed post is never
/// routed as if its owner did not exist.
pub fn stored(data: &Path, enabled: bool) -> anyhow::Result<Vec<Owner>> {
    if !enabled {
        return Ok(Vec::new());
    }
    match Store::open_current(data, Duration::from_secs(2)) {
        Ok(store) => store.owners(),
        Err(e) if e.is::<Updating>() => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// What `due` says of the owner rooms waiting on the person, a room with each line: a current
/// owner's last run that did not end done, or kept commits it could not bring back, and a
/// removed owner's copy while its last run kept one there. Read from the record: no git runs.
pub fn listed(data: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let record = data.join("activity.db");
    if !record.is_file() {
        return Ok(Vec::new());
    }
    // Owners the store cannot say while it updates are unknown, never removed: nothing is listed.
    let owners = match Store::open_current(data, Duration::from_secs(2)) {
        Ok(store) => store.owners()?,
        Err(e) if e.is::<Updating>() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for run in Activity::open(&record)?.last_runs()? {
        let room = run.room.clone();
        let kept = run.kept.as_deref().map(Path::new);
        let Some(owner) = owners.iter().find(|o| o.room == room) else {
            if let Some(copy) = kept.filter(|c| is_folder(c)) {
                let line = format!(
                    "Removed owner of {room} left commits in {} ({}).",
                    copy.display(),
                    size(copy)
                );
                out.push((room, line));
            }
            continue;
        };
        if run.how != How::Done && run.how != How::Running {
            let again = if run.how == How::Failed && program_gone(owner) {
                "; declare the owner again"
            } else {
                ""
            };
            let line = format!(
                "Owner of {room}: {}; see {}{again}.",
                last_run(&run),
                data.join("owners").join(format!("{room}.log")).display()
            );
            out.push((room.clone(), line));
        }
        if let Some(copy) = kept {
            let line = format!(
                "Owner of {room}: could not bring back owner/{room}; its commits are in {}.",
                copy.display()
            );
            out.push((room, line));
        }
    }
    Ok(out)
}

/// How the run ended and when, as due and `brain owners` say it.
pub fn last_run(run: &Run) -> String {
    format!(
        "last run {} at {}",
        said(run.how),
        at(run.ended.unwrap_or(run.started))
    )
}

/// How a run ended, in words.
pub fn said(how: How) -> &'static str {
    match how {
        How::Running => "running",
        How::Done => "done",
        How::Failed => "failed",
        How::TimedOut => "timed out",
        How::Blocked => "blocked",
        How::Unseen => "left posts unseen",
        How::OverDay => "over the day's limit",
    }
}

/// `t` in local time, to the minute.
pub fn at(t: Timestamp) -> String {
    t.to_zoned(TimeZone::system())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

/// What the files under `path` hold, in whole kilobytes, megabytes or gigabytes.
pub fn size(path: &Path) -> String {
    fn bytes(path: &Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        entries
            .flatten()
            .map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => bytes(&e.path()),
                Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
                _ => 0,
            })
            .sum()
    }
    let n = bytes(path);
    let (unit, of) = [("GB", 1 << 30), ("MB", 1 << 20)]
        .into_iter()
        .find(|(_, of)| n >= *of)
        .unwrap_or(("KB", 1 << 10));
    format!("{} {unit}", (n + of / 2) / of)
}

/// Whether the owner's program is no longer the one said yes to.
pub fn program_gone(owner: &Owner) -> bool {
    !owner.start.first().is_some_and(|program| {
        group::resolve(program, std::ffi::OsStr::new("")).is_ok_and(|p| p == Path::new(program))
    })
}
