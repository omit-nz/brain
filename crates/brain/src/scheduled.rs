//! A room post given a time. It is held as one file in brain's data folder, never in the vault,
//! so it is not searchable before its time and a vault a sync tool shares cannot make two
//! machines post it. The daemon posts it once it is due, through the writer every post uses.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::{COPY_OF, Vault, mark};
use brain_platform::fs::{Privacy, create_dir_private, create_new};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::room::{self, Draft, Kind, POSTED_IN};
use crate::room_guard::Guard;

/// The folder of held posts, under brain's data folder.
pub(crate) const HELD: &str = "room-scheduled";
/// What a held post's author is posted with, so it is nobody's own post and wakes its author.
pub(crate) const SUFFIX: &str = " (scheduled)";
/// The frontmatter of a post that was held: when it was due, and the held post's id.
pub(crate) const SCHEDULED_FOR: &str = "scheduled_for";
pub(crate) const SCHEDULED_ID: &str = "scheduled_id";
pub(crate) const LATE: &str = "late";

/// A held post, as its file holds it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Held {
    pub id: Uuid,
    pub room: String,
    /// As given, without `SUFFIX`.
    pub author: String,
    pub title: Option<String>,
    pub text: String,
    /// `Kind::name`.
    pub kind: Option<String>,
    pub at: Timestamp,
    /// The session that held it: the post is from that session, never from the daemon's.
    pub session: Option<String>,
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
    /// The person's own name.
    pub me: &'a str,
    pub text: &'a str,
    pub title: Option<&'a str>,
    pub kind: Option<Kind>,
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
    if let Some(kind) = &held.kind {
        keys.push((Kind::KEY, kind.clone()));
    }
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
    // Before anything is added to it.
    anyhow::ensure!(!ask.text.trim().is_empty(), "a post is empty");
    room::check_room(ask.room)?;
    room::check_author(ask.author, ask.me)?;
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
        id: Uuid::now_v7(),
        room: ask.room.to_string(),
        author: ask.author.to_string(),
        title: ask.title.map(str::to_string),
        text: ask.text.to_string(),
        kind: ask.kind.map(|k| k.name().to_string()),
        at,
        session: crate::push::session(),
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
            session: held.session.as_deref(),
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

/// Every held post, soonest first; one that cannot be read comes after them all, as its file's
/// name and why.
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
        let read = fs::read(e.path())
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
