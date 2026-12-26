//! A room post held for a time: the one that asks again about a blocked node. It is held as one
//! file in brain's data folder, never in the vault, so it is not searchable before its time and a
//! vault a sync tool shares cannot make two machines post it. The daemon posts it once it is due,
//! through the writer every post uses. An older brain does not look in the folder.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::{COPY_OF, Vault, mark};
use brain_platform::fs::{Lock, Privacy, create_dir_private, create_new, is_folder, write_atomic};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::asks;
use crate::config::Config;
use crate::out::terminal;
use crate::room::{self, Draft, POSTED_IN};
use crate::room_guard::Guard;
use crate::work_cmd;

/// The folder of held posts, under brain's data folder.
pub(crate) const HELD: &str = "room-scheduled";
/// Held by whoever reads a held file and then changes it: the daemon's look, and `cancel`.
pub(crate) const LOCK: &str = "room-scheduled.lock";
/// What a held post's author is posted with, so it is nobody's own post and wakes its author.
pub(crate) const SUFFIX: &str = " (scheduled)";
/// Posted more than this after its time, a post says it is late.
pub(crate) const LATE_AFTER: SignedDuration = SignedDuration::from_mins(5);
/// The frontmatter of a post that was held: when it was due, and the held post's id.
pub(crate) const SCHEDULED_FOR: &str = "scheduled_for";
pub(crate) const SCHEDULED_ID: &str = "scheduled_id";
pub(crate) const LATE: &str = "late";
/// On a post that only tells, so nobody owes it an answer: "no".
pub(crate) const NEEDS_ANSWER: &str = "needs_answer";

/// A held post, as its file holds it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Held {
    pub id: Uuid,
    pub room: String,
    /// As given, without `SUFFIX`.
    pub author: String,
    pub title: Option<String>,
    pub text: String,
    pub at: Timestamp,
    /// The id in the `.brain` mark of the vault it was held in.
    pub vault: Uuid,
    /// Whether its room was there when it was held: a room someone removed since stays removed.
    pub room_existed: bool,
    /// Why the last try to post it failed.
    pub error: Option<String>,
}

/// `at` as an instant after `now`: RFC 3339 with an offset, or exactly `YYYY-MM-DD HH:MM` in
/// `tz`, cut to the whole second.
pub(crate) fn parse_at(at: &str, now: Timestamp, tz: &TimeZone) -> anyhow::Result<Timestamp> {
    let t = match at.parse::<Timestamp>() {
        Ok(t) => t,
        Err(_) => {
            // Checked before parsing: a civil parse drops an offset and reads a bare date as
            // midnight.
            let civil = (at.len() == 16)
                .then(|| jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M", at).ok())
                .flatten()
                .with_context(|| {
                    format!(
                        "{at:?} is not a time: give \"YYYY-MM-DD HH:MM\" in this computer's time \
                         zone, or RFC 3339 with an offset, such as 2026-12-18T16:43:00+13:00"
                    )
                })?;
            tz.to_ambiguous_zoned(civil)
                .unambiguous()
                .map_err(|_| {
                    anyhow::anyhow!(
                        "{at} does not exist or happens twice in this computer's time zone, as \
                         clocks change; give it with an offset, such as 2026-12-18T16:43:00+13:00"
                    )
                })?
                .timestamp()
        }
    };
    let t = Timestamp::from_second(t.as_second())?;
    anyhow::ensure!(
        t > now,
        "{} is not after now, {}",
        local(t, tz),
        local(now, tz)
    );
    Ok(t)
}

/// `at` in `tz` as `YYYY-MM-DD HH:MM +HH:MM`.
pub(crate) fn local(at: Timestamp, tz: &TimeZone) -> String {
    at.to_zoned(tz.clone())
        .strftime("%Y-%m-%d %H:%M %:z")
        .to_string()
}

/// The line a post made more than `LATE_AFTER` after its time ends with.
pub(crate) fn late_line(at: Timestamp, tz: &TimeZone) -> String {
    format!("\n(posted late: it was due {})", local(at, tz))
}

/// What one scheduling asks for.
pub(crate) struct Ask<'a> {
    pub room: &'a str,
    pub author: &'a str,
    pub text: &'a str,
    pub title: Option<&'a str>,
    pub at: &'a str,
}

/// The text a held post is posted with, and its own frontmatter keys, late or not.
pub(crate) fn draft(
    held: &Held,
    late: bool,
    tz: &TimeZone,
) -> (String, Vec<(&'static str, String)>) {
    let mut text = held.text.trim_end().to_string();
    if late {
        text.push_str(&late_line(held.at, tz));
    }
    let mut keys = Vec::new();
    keys.push((
        SCHEDULED_FOR,
        held.at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
    ));
    keys.push((SCHEDULED_ID, held.id.to_string()));
    if late {
        keys.push((LATE, "true".to_string()));
    }
    (text, keys)
}

fn held_file(id: &str) -> PathBuf {
    Path::new(HELD).join(format!("{id}.json"))
}

/// Holds a post for `ask.at`, once every check a post makes now passes, bar whether its
/// addressees still read: they are looked up when it is posted.
pub(crate) fn schedule(
    vault: &Vault,
    data: &Path,
    guard: &Guard,
    now: Timestamp,
    tz: &TimeZone,
    ask: &Ask,
) -> anyhow::Result<Held> {
    // The words may hold a name listed since they were stored, which the write that asks for this
    // post did not set.
    guard.check_listed(&[
        ask.room,
        ask.author,
        ask.text,
        ask.title.unwrap_or_default(),
    ])?;
    // Before anything is added to it.
    anyhow::ensure!(!ask.text.trim().is_empty(), "a post is empty");
    room::check_room(ask.room)?;
    room::check_name(ask.author)?;
    let at = parse_at(ask.at, now, tz)?;
    let mark = match mark::read(&vault.root) {
        Ok(Some(m)) => m,
        Ok(None) => anyhow::bail!(
            "{} has no .brain yet, so a held post could not tell this vault from another; run \
             brain index once",
            vault.root.display()
        ),
        Err(e) => anyhow::bail!("the vault's .brain cannot be read: {e}"),
    };
    let held = Held {
        id: made_at(now),
        room: ask.room.to_string(),
        author: ask.author.to_string(),
        title: ask.title.map(str::to_string),
        text: ask.text.to_string(),
        at,
        vault: mark.id,
        room_existed: vault.root.join(room::folder(ask.room)).is_dir(),
        error: None,
    };
    // The biggest note posting it could write, a late copy, so what is held can be posted.
    let (text, keys) = draft(&held, true, tz);
    let id = held.id.to_string();
    let extra: Vec<(&str, &str)> = keys
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .chain([(COPY_OF, id.as_str()), (POSTED_IN, ask.room)])
        .collect();
    let author = format!("{}{SUFFIX}", held.author);
    room::compose(
        guard,
        &Draft {
            room: &held.room,
            author: &author,
            text: &text,
            title: held.title.as_deref(),
            now: at,
            id: held.id,
            extra: &extra,
        },
    )?;
    let dir = data.join(HELD);
    create_dir_private(&dir).with_context(|| format!("making {}", dir.display()))?;
    let bytes = serde_json::to_vec_pretty(&held)?;
    create_new(data, &held_file(&id), &bytes, Privacy::Private)
        .with_context(|| format!("writing {}", data.join(held_file(&id)).display()))?;
    Ok(held)
}

/// A held post that was made before it could be taken back.
#[derive(Debug)]
pub(crate) struct AlreadyPosted(String);

impl std::fmt::Display for AlreadyPosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} was already posted", self.0)
    }
}

impl std::error::Error for AlreadyPosted {}

/// What a look did about one due post.
enum Look {
    Posted,
    /// It was made before, and only its file was left.
    Cleared,
    /// It was held in another vault, by this id.
    Waits(Uuid),
}

/// Every held post, soonest first; one that cannot be read comes after them all, as its file's
/// name and why. Read without `LOCK`, so a file posted or cancelled since the listing is left out.
pub(crate) fn list(data: &Path) -> anyhow::Result<Vec<Result<Held, (String, String)>>> {
    let dir = data.join(HELD);
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut held = Vec::new();
    let mut unreadable = Vec::new();
    for e in entries {
        let e = e.with_context(|| format!("reading {}", dir.display()))?;
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        // A writer's temporary file starts with a dot.
        if name.starts_with('.') || !name.ends_with(".json") {
            continue;
        }
        let bytes = match fs::read(e.path()) {
            // Posted or cancelled since the listing: gone, not broken.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            read => read,
        };
        let read = bytes
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice::<Held>(&b).map_err(|e| e.to_string()))
            // Posting it removes `<id>.json`: a file under another name would be posted again.
            .and_then(|h| {
                (name == format!("{}.json", h.id))
                    .then_some(h)
                    .ok_or_else(|| "its name is not the id it holds".to_string())
            });
        match read {
            Ok(h) => held.push(h),
            Err(why) => unreadable.push((name, why)),
        }
    }
    held.sort_by(|a, b| a.at.cmp(&b.at).then(a.id.cmp(&b.id)));
    unreadable.sort();
    Ok(held
        .into_iter()
        .map(Ok)
        .chain(unreadable.into_iter().map(Err))
        .collect())
}

/// Posts every held post due at `now`, oldest first, into the vault at `vault_root`, and returns
/// how many. Holds `LOCK` for the whole look, so a cancel never meets a post half made. A post
/// that cannot be posted stays held with why, said once while it stays the same; it never stops
/// the others. `unsent` holds what the last look said of those it could not read or
/// that wait for another vault, so each is said once.
pub(crate) fn fire(
    data: &Path,
    vault_root: &Path,
    config: &Config,
    now: Timestamp,
    tz: &TimeZone,
    unsent: &mut HashSet<String>,
) -> anyhow::Result<usize> {
    create_dir_private(data).with_context(|| format!("making {}", data.display()))?;
    let _look = Lock::acquire(&data.join(LOCK)).context("taking the held posts' lock")?;
    let mut posted = 0;
    let mut waiting = HashSet::new();
    for held in list(data)? {
        let held = match held {
            Ok(held) => held,
            Err((file, why)) => {
                let said = format!("held post {file} cannot be read, so it is not posted: {why}");
                say_once(said, unsent, &mut waiting);
                continue;
            }
        };
        if held.at > now {
            continue;
        }
        let asks = held.author == work_cmd::AUTHOR;
        match post_one(data, vault_root, config, now, tz, &held, Why::Held { asks }) {
            Ok(Look::Posted) => posted += 1,
            Ok(Look::Cleared) => {}
            Ok(Look::Waits(vault)) => say_once(
                format!("held post {} waits for vault {vault}", held.id),
                unsent,
                &mut waiting,
            ),
            Err(why) if held.error.as_deref() != Some(why.as_str()) => {
                eprintln!(
                    "{}",
                    terminal(&format!("scheduled post {}: {why}", held.id))
                );
                let mut failed = held;
                failed.error = Some(why);
                let file = held_file(&failed.id.to_string());
                let stored = serde_json::to_vec_pretty(&failed)
                    .map_err(anyhow::Error::from)
                    .and_then(|b| Ok(write_atomic(data, &file, &b, Privacy::Private)?));
                if let Err(e) = stored {
                    let said =
                        format!("scheduled post {}: keeping why it failed: {e:#}", failed.id);
                    eprintln!("{}", terminal(&said));
                }
            }
            Err(_) => {}
        }
    }
    *unsent = waiting;
    Ok(posted)
}

/// Says `line` unless the last look said it, and keeps it in `now`.
fn say_once(line: String, before: &HashSet<String>, now: &mut HashSet<String>) {
    if !before.contains(&line) {
        eprintln!("{}", terminal(&line));
    }
    now.insert(line);
}

/// Whether `room` of the vault at `vault_root` holds the post `post_owed` makes with `id`, owed since
/// `at`. A vault that is away is an error, never no post.
pub(crate) fn made(vault_root: &Path, room: &str, id: Uuid, at: Timestamp) -> anyhow::Result<bool> {
    anyhow::ensure!(is_folder(vault_root), "the vault is missing");
    made_in(&Vault::open(vault_root)?, room, id, at, false)
}

/// Whether `room` holds, dated since `at`, the original of the held post `id`, or with `copy` a copy
/// of it.
fn made_in(vault: &Vault, room: &str, id: Uuid, at: Timestamp, copy: bool) -> anyhow::Result<bool> {
    let id = id.to_string();
    Ok(room::posts_since(vault, room, at)?
        .into_iter()
        .filter_map(|p| p.read.ok())
        .any(|m| {
            m.scheduled_id.as_deref() == Some(id.as_str())
                && if copy {
                    m.copy_of.as_deref() == Some(id.as_str())
                } else {
                    m.copy_of.is_none()
                }
        }))
}

/// What a due post is made for.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// It was held for its time. One that `asks` again about a blocked node is made only while the
    /// node waits for it.
    Held { asks: bool },
    /// The work graph tells of something, and asks nothing.
    Tells,
}

/// Posts one due post: its copies first, then the original.
fn post_one(
    data: &Path,
    vault_root: &Path,
    config: &Config,
    now: Timestamp,
    tz: &TimeZone,
    held: &Held,
    why: Why,
) -> Result<Look, String> {
    // Before anything is written under it: a folder moved away must stay away.
    if !is_folder(vault_root) {
        return Err("the vault is missing".to_string());
    }
    match mark::read(vault_root) {
        Ok(Some(m)) if m.id == held.vault => {}
        Ok(Some(_)) => return Ok(Look::Waits(held.vault)),
        Ok(None) => return Err("the vault has no .brain".to_string()),
        Err(e) => return Err(format!("the vault's .brain cannot be read: {e}")),
    }
    let vault = Vault::open(vault_root).map_err(|e| format!("{e:#}"))?;
    if held.room_existed && !vault.root.join(room::folder(&held.room)).is_dir() {
        return Err("its room is gone".to_string());
    }
    let file = data.join(held_file(&held.id.to_string()));
    if made_in(&vault, &held.room, held.id, held.at, false).map_err(|e| format!("{e:#}"))? {
        // A kill or a failed remove after the post was made: it is not made again.
        brain_platform::fs::remove(&file).map_err(|e| format!("removing its file: {e}"))?;
        return Ok(Look::Cleared);
    }
    if why == (Why::Held { asks: true }) && !work_cmd::still_asks(data, &held.id.to_string()) {
        return Err("no blocked node waits for it".to_string());
    }
    // A name may have been listed since the post was held.
    let said = [&held.room, &held.author, &held.text].map(String::as_str);
    let title = held.title.as_deref().unwrap_or_default();
    (config.guard.check_listed(&[&said[..], &[title]].concat())).map_err(|e| format!("{e:#}"))?;
    let late = now.duration_since(held.at) > LATE_AFTER;
    let (text, mut keys) = draft(held, late, tz);
    if why == Why::Tells {
        keys.push((NEEDS_ANSWER, "no".to_string()));
    }
    let author = format!("{}{SUFFIX}", held.author);
    let id = held.id.to_string();
    let own: Vec<(&str, &str)> = keys.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Copies before the original, each made once, so neither a kill between them nor an original
    // that fails loses or repeats one. No addressee refuses it: a reminder is most needed by one
    // who has read nothing for a while.
    let names = asks::addressees(&held.text, &config.me);
    let readers = (!names.is_empty())
        .then(|| asks::Readers::load(&vault, data))
        .transpose()
        .map_err(|e| format!("{e:#}"))?;
    let mut homes: Vec<String> = Vec::new();
    for name in &names {
        let readings = readers
            .as_ref()
            .map(|r| r.of(data, name))
            .unwrap_or_default();
        if let Some(home) = room::home_of(&readings, &held.room)
            && !homes.iter().any(|h| h == home)
        {
            homes.push(home.to_string());
        }
    }
    // Why a copy was not made: said with the original's error, or once the original is made.
    let mut missed = Vec::new();
    for home in &homes {
        let made = if !vault.root.join(room::folder(home)).is_dir() {
            // A room someone removed stays removed.
            Err("its room is gone".to_string())
        } else {
            match made_in(&vault, home, held.id, held.at, true) {
                Ok(true) => continue,
                Ok(false) => {
                    let extra: Vec<(&str, &str)> = own
                        .iter()
                        .copied()
                        .chain([(COPY_OF, id.as_str()), (POSTED_IN, held.room.as_str())])
                        .collect();
                    room::write_draft(
                        &vault,
                        &config.guard,
                        &Draft {
                            room: home,
                            author: &author,
                            text: &text,
                            title: held.title.as_deref(),
                            now,
                            id: Uuid::now_v7(),
                            extra: &extra,
                        },
                    )
                    .map(|_| ())
                    .map_err(|e| format!("{e:#}"))
                }
                Err(e) => Err(format!("{e:#}")),
            }
        };
        if let Err(why) = made {
            missed.push(format!("not copied to {home}: {why}"));
        }
    }
    let original = room::write_draft(
        &vault,
        &config.guard,
        &Draft {
            room: &held.room,
            author: &author,
            text: &text,
            title: held.title.as_deref(),
            now,
            id: held.id,
            extra: &own,
        },
    );
    if let Err(e) = original {
        missed.insert(0, format!("{e:#}"));
        return Err(missed.join("; "));
    }
    // A test widens the gap between the post and its file going, which a reader can always meet.
    if let Some(gap) = crate::daemon::test_ms("BRAIN_TEST_HELD_REMOVE_MS") {
        std::thread::sleep(gap);
    }
    if let Err(e) = brain_platform::fs::remove(&file) {
        // The next look finds the post and removes the file then.
        missed.push(format!("posted, and its file stays: {e}"));
    }
    if !missed.is_empty() {
        let said = format!("scheduled post {}: {}", held.id, missed.join("; "));
        eprintln!("{}", terminal(&said));
    }
    Ok(Look::Posted)
}

/// Posts `text` now in `room` of the vault whose id is `vault`, as the held post `id` due at `at` is posted, with every check and
/// copy of one, but no file: what says it is owed is the caller's, who calls again until this is
/// no error. A post already made with `id` is not made again, and is no error.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_owed(
    data: &Path,
    vault_root: &Path,
    config: &Config,
    now: Timestamp,
    author: &str,
    (vault, room): (&str, &str),
    text: &str,
    id: Uuid,
    at: Timestamp,
) -> Result<(), String> {
    let vault = match mark::read(vault_root) {
        // Not known when it was owed: the one served.
        Ok(Some(m)) if vault.is_empty() => m.id,
        Ok(Some(_)) => (vault.parse()).map_err(|e| format!("its vault is no id: {e}"))?,
        Ok(None) => return Err("the vault has no .brain".to_string()),
        Err(e) => return Err(format!("the vault's .brain cannot be read: {e}")),
    };
    let held = Held {
        id,
        room: room.to_string(),
        author: author.to_string(),
        title: None,
        text: text.to_string(),
        at,
        vault,
        // Not known, so a room that is not there is made, as any post makes one.
        room_existed: false,
        error: None,
    };
    let _look =
        Lock::acquire(&data.join(LOCK)).map_err(|e| format!("taking the held posts' lock: {e}"))?;
    let tz = TimeZone::system();
    match post_one(data, vault_root, config, now, &tz, &held, Why::Tells)? {
        Look::Posted | Look::Cleared => Ok(()),
        Look::Waits(vault) => Err(format!("it waits for vault {vault}")),
    }
}

/// Takes back the held post `id` before it is posted. `id` is a held file's name, with or without
/// `.json`, as `scheduled` shows it, so a file that cannot be read can be taken back too. A post
/// already made, found in the rooms whether or not its file is left, is an error, and any file
/// left is removed. While the vault is away or its rooms cannot be read, the file alone decides: one
/// that is there is not posted yet, but for the moment between a post and the end of its file.
pub(crate) fn cancel(data: &Path, vault_root: &Path, id: &str) -> anyhow::Result<()> {
    // It becomes a file name in the held folder: any `list` shows, and nothing outside it.
    let id = id.strip_suffix(".json").unwrap_or(id);
    anyhow::ensure!(
        !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\', ':']),
        "{id:?} is not the id of a held post"
    );
    create_dir_private(data).with_context(|| format!("making {}", data.display()))?;
    let _look = Lock::acquire(&data.join(LOCK)).context("taking the held posts' lock")?;
    let file = data.join(held_file(id));
    if is_folder(vault_root) {
        match Vault::open(vault_root).and_then(|vault| posted(&vault, id, &file)) {
            Ok(false) => {}
            Ok(true) => {
                brain_platform::fs::remove(&file)
                    .with_context(|| format!("removing {}", file.display()))?;
                return Err(AlreadyPosted(id.to_string()).into());
            }
            // Left there it would be posted once the rooms can be read again.
            Err(_) if fs::symlink_metadata(&file).is_ok() => {}
            Err(e) => return Err(e),
        }
    }
    // Looked at, then removed, under the lock: nothing else takes a file away meanwhile.
    match fs::symlink_metadata(&file) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            anyhow::bail!("no post {id} is held, and none was posted")
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    }
    brain_platform::fs::remove(&file).with_context(|| format!("removing {}", file.display()))
}

/// A new id that carries `now`, the clock the post is dated by.
fn made_at(now: Timestamp) -> Uuid {
    let seconds = u64::try_from(now.as_second()).unwrap_or_default();
    let nanos = u32::try_from(now.subsec_nanosecond()).unwrap_or_default();
    Uuid::new_v7(uuid::Timestamp::from_unix(uuid::NoContext, seconds, nanos))
}

/// From when a post of the held post `id` can be: from when it was due, as its file says. With no
/// file, from a day before the id was made, since no post is older than the id it carries. An id
/// that names no time bounds nothing.
fn posted_from(id: &str, file: &Path) -> Timestamp {
    let due = fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<Held>(&b).ok())
        .map(|h| h.at);
    let made = || {
        let (seconds, _) = Uuid::parse_str(id).ok()?.get_timestamp()?.to_unix();
        let day = SignedDuration::from_hours(24);
        Timestamp::from_second(i64::try_from(seconds).ok()?)
            .ok()?
            .checked_sub(day)
            .ok()
    };
    due.or_else(made).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// Whether an original post, never a copy, of the held post `id` is in any room.
fn posted(vault: &Vault, id: &str, file: &Path) -> anyhow::Result<bool> {
    let from = posted_from(id, file);
    for room::RoomInfo { name, .. } in room::list(vault)? {
        let found = room::posts_since(vault, &name, from)?
            .into_iter()
            .filter_map(|p| p.read.ok())
            .any(|m| m.scheduled_id.as_deref() == Some(id) && m.copy_of.is_none());
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "2026-11-26T08:00:00Z";
    const T1: &str = "2026-11-26T09:00:00Z";

    /// A data folder, and a vault with its mark.
    fn home() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mark = mark::Mark {
            id: Uuid::now_v7(),
            made: false,
        };
        mark::write(root.path(), &mark).unwrap();
        let vault = Vault::open(root.path()).unwrap();
        (data, root, vault)
    }

    fn hold(vault: &Vault, data: &Path, room: &str, at: &str) -> anyhow::Result<Held> {
        let ask = Ask {
            room,
            author: "ana",
            text: "the pelicans are fed",
            title: None,
            at,
        };
        let now = T.parse().unwrap();
        schedule(vault, data, &Guard::default(), now, &TimeZone::UTC, &ask)
    }

    fn put(data: &Path, rel: &Path, bytes: &[u8]) {
        create_dir_private(&data.join(HELD)).unwrap();
        write_atomic(data, rel, bytes, Privacy::Private).unwrap();
    }

    fn held(data: &Path) -> usize {
        fs::read_dir(data.join(HELD)).map_or(0, |dir| dir.count())
    }

    #[test]
    fn a_post_is_held_whole_and_in_no_room() {
        let (data, root, vault) = home();
        let made = hold(&vault, data.path(), "squads", T1).unwrap();
        let listed = list(data.path()).unwrap();
        let [Ok(found)] = &listed[..] else {
            panic!("{} held", listed.len());
        };
        assert_eq!(found.id, made.id);
        assert_eq!(
            (found.room.as_str(), found.author.as_str()),
            ("squads", "ana")
        );
        assert_eq!(found.text, "the pelicans are fed");
        assert_eq!(found.at, T1.parse().unwrap());
        assert!(!found.room_existed);
        assert!(!root.path().join("rooms").exists());
    }

    /// What is read by the release that follows: a key it needs and does not find would leave the
    /// post held for ever.
    #[test]
    fn a_held_file_has_the_keys_the_next_release_reads() {
        let (data, _root, vault) = home();
        let id = hold(&vault, data.path(), "squads", T1).unwrap().id;
        let text = fs::read(data.path().join(held_file(&id.to_string()))).unwrap();
        let file: serde_json::Value = serde_json::from_slice(&text).unwrap();
        for key in ["id", "room", "author", "text", "at", "vault"] {
            assert!(file[key].is_string(), "{key}: {file}");
        }
        assert!(file["room_existed"].is_boolean(), "{file}");
    }

    #[test]
    fn a_post_with_no_file_is_looked_for_from_when_its_id_was_made() {
        let (data, _root, vault) = home();
        let held = hold(&vault, data.path(), "squads", T1).unwrap();
        let id = held.id.to_string();
        let file = data.path().join(held_file(&id));
        assert_eq!(posted_from(&id, &file), held.at);
        brain_platform::fs::remove(&file).unwrap();
        let now: Timestamp = T.parse().unwrap();
        let day_before = now - SignedDuration::from_hours(24);
        assert_eq!(posted_from(&id, &file), day_before);
        assert_eq!(posted_from("kept-by-hand", &file), Timestamp::UNIX_EPOCH);
    }

    #[test]
    fn what_cannot_be_posted_is_not_held() {
        let (data, root, vault) = home();
        for (room, at) in [
            ("Not A Room", T1),
            ("squads", T),
            ("squads", "2026-11-26"),
            ("squads", "tomorrow"),
        ] {
            assert!(hold(&vault, data.path(), room, at).is_err(), "{room} {at}");
        }
        brain_platform::fs::remove(&root.path().join(".brain")).unwrap();
        let why = hold(&vault, data.path(), "squads", T1).err().unwrap();
        assert!(why.to_string().contains("has no .brain yet"), "{why}");
        assert_eq!(held(data.path()), 0);
    }

    #[test]
    fn a_time_is_read_in_the_zone_it_is_given_in() {
        let tz = TimeZone::get("Pacific/Auckland").unwrap();
        let now = T.parse().unwrap();
        let read = |at: &str| parse_at(at, now, &tz);
        let want: Timestamp = "2026-12-18T03:43:00Z".parse().unwrap();
        assert_eq!(read("2026-12-18 16:43").unwrap(), want);
        assert_eq!(read("2026-12-18T16:43:00+13:00").unwrap(), want);
        // An hour the clocks go back over happens twice, and one they skip not at all.
        for at in ["2027-04-04 02:30", "2027-09-26 02:30"] {
            let why = read(at).unwrap_err().to_string();
            assert!(why.contains("does not exist or happens twice"), "{why}");
        }
    }

    #[test]
    fn a_cancelled_post_goes_with_or_without_its_vault() {
        let (data, root, vault) = home();
        for away in [false, true] {
            let id = hold(&vault, data.path(), "squads", T1).unwrap().id;
            let at = root.path().join(if away { "away" } else { "" });
            cancel(data.path(), &at, &id.to_string()).unwrap();
            assert_eq!(held(data.path()), 0);
        }
    }

    #[test]
    fn a_held_file_that_cannot_be_read_is_cancelled() {
        let (data, root, _vault) = home();
        put(data.path(), &held_file("x"), b"{");
        cancel(data.path(), root.path(), "x").unwrap();
        assert_eq!(held(data.path()), 0);
    }

    #[test]
    fn a_post_is_taken_back_while_the_rooms_cannot_be_read() {
        let (data, root, vault) = home();
        let id = hold(&vault, data.path(), "squads", T1)
            .unwrap()
            .id
            .to_string();
        // A file where the rooms would be.
        write_atomic(root.path(), Path::new("rooms"), b"", Privacy::Normal).unwrap();
        cancel(data.path(), root.path(), &id).unwrap();
        assert_eq!(held(data.path()), 0);
        assert!(cancel(data.path(), root.path(), &id).is_err());
    }

    #[test]
    fn cancelling_after_it_was_posted_says_so_and_takes_the_file() {
        let (data, root, vault) = home();
        let id = hold(&vault, data.path(), "squads", T1)
            .unwrap()
            .id
            .to_string();
        let file = data.path().join(held_file(&id));
        let kept = fs::read(&file).unwrap();
        let config = Config::new(root.path().to_path_buf(), "riley".into());
        let due = "2026-11-26T09:01:00Z".parse().unwrap();
        let posted = fire(
            data.path(),
            root.path(),
            &config,
            due,
            &TimeZone::UTC,
            &mut HashSet::new(),
        )
        .unwrap();
        assert_eq!((posted, held(data.path())), (1, 0));
        put(data.path(), &held_file(&id), &kept);
        for _ in 0..2 {
            let why = cancel(data.path(), root.path(), &id).unwrap_err();
            assert!(why.is::<AlreadyPosted>(), "{why}");
            assert!(why.to_string().contains("already posted"), "{why}");
            assert_eq!(held(data.path()), 0);
        }
    }

    #[test]
    fn cancel_takes_nothing_but_a_held_post() {
        let (data, root, _vault) = home();
        put(data.path(), Path::new("x.json"), b"{}");
        for id in ["../x", ".x", "a/x", "a\\x", "C:x", ""] {
            let why = cancel(data.path(), root.path(), id)
                .unwrap_err()
                .to_string();
            assert!(why.contains("is not the id of a held post"), "{why}");
        }
        let why = cancel(data.path(), root.path(), "x")
            .unwrap_err()
            .to_string();
        assert!(why.contains("no post x is held"), "{why}");
        assert!(data.path().join("x.json").exists());
    }
}
