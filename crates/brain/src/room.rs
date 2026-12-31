//! Rooms: a room is the vault folder `rooms/<name>/` and a post is a private note in it, named by
//! its UTC second and title so the folder lists in posting order. Each reader keeps the set of
//! posts it has been shown in brain's data folder, never in the vault, so it never syncs.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::Context;
use brain_index::{Found, Named, overtakers};
use brain_names::{UNSEEN, UNSEEN_CLASS};
pub(crate) use brain_note::SLIP_OF;
use brain_note::{
    COPY_OF, Frontmatter, MAX_NOTE_BYTES, POSTED, SUPERSEDES, Split, Vault, is_post, posted_at,
    posted_day, rel_key, supersedes_of, text_of,
};
use brain_platform::fs::{
    Lock, Privacy, create_dir_private, create_new, is_folder, is_link, write_atomic,
    write_atomic_unsynced,
};
use clap::ValueEnum;
use jiff::Timestamp;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::asks;
use crate::capture::slug;
use crate::room_guard::Guard;
use crate::slips;

pub const DEFAULT_ROOM: &str = "squads";
pub(crate) const ROOMS: &str = "rooms";
/// Where each reader of a room keeps its lock, its watch mark and its last-read stamp.
pub(crate) const READERS: &str = "room-readers";
const TITLE_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 200;
/// Posts shown by one `new`.
pub const PAGE: usize = 50;

/// The frontmatter keys of a slip brain posts: the ask's id, and who was not shown it.
/// For a copy: the room its original was posted in.
pub(crate) const POSTED_IN: &str = "posted_in";
pub(crate) const SESSION: &str = "session";
pub(crate) const OWES: &str = "owes";

/// What a post is for, so a watch can pass over the routine ones. A post with none, or one this
/// release does not know, is an ask: it is never passed over by a watch that gives asks.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Status,
    Ask,
    Red,
    Person,
}

impl Kind {
    pub(crate) const KEY: &'static str = "post_kind";

    pub fn name(self) -> &'static str {
        match self {
            Kind::Status => "status",
            Kind::Ask => "ask",
            Kind::Red => "red",
            Kind::Person => "person",
        }
    }

    /// The kind a post's frontmatter names, if it is one this release knows.
    fn named(value: &str) -> Option<Kind> {
        Kind::value_variants()
            .iter()
            .copied()
            .find(|k| k.name() == value)
    }
}

/// A room name: `^[a-z0-9][a-z0-9-]{0,39}$`. Anything else is refused, never rewritten, so a
/// name can never reach outside `rooms/`.
pub fn check_room(name: &str) -> anyhow::Result<()> {
    let ok = name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    anyhow::ensure!(
        ok,
        "{name:?} is not a room name: 1 to 40 lowercase letters, digits and dashes, starting with a letter or digit"
    );
    Ok(())
}

/// Of what does not show (`UNSEEN_CLASS`), what no name may hold: all but the joiners and
/// variation selectors, which some scripts need in a person's name.
static REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"[[{UNSEEN_CLASS}]--[\x{{200c}}\x{{200d}}\p{{Variation_Selector}}]]"
    ))
    .expect("a fixed pattern")
});

/// A name as `asks::name` reads it, less whatever in it does not show.
fn seen_as(name: &str) -> String {
    asks::name(&UNSEEN.replace_all(name, ""))
}

/// Whether `text` holds no line break, control or character that changes how text around it
/// reads, such as a bidi override, so a window shows it as it is.
pub fn shown_plainly(text: &str) -> bool {
    !text.chars().any(char::is_control) && !REFUSED.is_match(text)
}

/// A reader's or author's name: 1 to 60 characters on one line, with no control or invisible
/// character.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let n = name.chars().count();
    anyhow::ensure!(
        (1..=60).contains(&n) && shown_plainly(name),
        "a name is 1 to 60 characters on one line"
    );
    Ok(())
}

/// A post just written: its vault path, id and title, the rooms a copy went to for an addressee
/// who reads elsewhere, and each copy that could not be made, with why.
pub struct Posted {
    pub rel: String,
    pub id: uuid::Uuid,
    pub title: String,
    pub copies: Vec<String>,
    pub failed: Vec<(String, String)>,
    /// What else whoever posted should hear: who it reached not, or who has gone quiet.
    pub said: Vec<String>,
}

/// Whether `text` names `name`: the name in any case, with no letter or digit against either end.
pub fn names(text: &str, name: &str) -> bool {
    let (text, name) = (text.to_lowercase(), name.to_lowercase());
    text.match_indices(&name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The text's first non-empty line without its control characters, trimmed and cut at 80
/// characters.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(|l| l.replace(char::is_control, "").trim().to_string())
        .find(|l| !l.is_empty());
    line.unwrap_or_default().chars().take(TITLE_CHARS).collect()
}

/// Whether a post in `room` can reach no reader named `name`: none has read under it, and the
/// room is not its own.
fn reaches_nobody(readings: &[asks::Reading], name: &str, room: &str) -> bool {
    readings.is_empty() && !asks::everyone(name) && room != lane_room(name)
}

fn nobody_line(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| format!("Reached nobody: {}.", names.join(", ")))
}

/// Said of a post held for a time, while whoever wrote it is there to hear it.
pub(crate) fn unreached(
    vault: &Vault,
    data: &Path,
    room: &str,
    me: &str,
    text: &str,
) -> anyhow::Result<Option<String>> {
    let recipients = asks::recipients(text, me);
    if recipients.is_empty() {
        return Ok(None);
    }
    let readers = asks::Readers::load(vault, data)?;
    let names: Vec<String> = recipients
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| reaches_nobody(&readers.of(data, name), name, room))
        .collect();
    Ok((!names.is_empty()).then(|| format!("Reaches nobody yet: {}.", names.join(", "))))
}

/// Writes `text` as a post by `author` into `room`, and a copy of it into the room each
/// recipient reads when that is not `room` (see `asks`). One the post is for that has read
/// nothing for `asks::LIVE` refuses the whole post before anything is written: nobody would see
/// it. One it only copies is posted to and said. A name no reader has is said too. A copy
/// that cannot be made leaves the post posted and is named in `failed`, so a retry never posts
/// twice. The post and its copies say they supersede the post `replaces` names.
#[allow(clippy::too_many_arguments)]
pub fn post(
    vault: &Vault,
    data: &Path,
    guard: &Guard,
    room: &str,
    author: &str,
    me: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
    kind: Option<Kind>,
    replaces: Option<&str>,
) -> anyhow::Result<Posted> {
    let quiet_refuses = true;
    deliver(
        vault,
        data,
        guard,
        room,
        author,
        me,
        now,
        text,
        title,
        kind,
        replaces,
        quiet_refuses,
    )
}

/// `post`, where a quiet reader the post is for refuses it only when `quiet_refuses`: a ring's
/// posts wait for their reader.
#[allow(clippy::too_many_arguments)]
pub(crate) fn deliver(
    vault: &Vault,
    data: &Path,
    guard: &Guard,
    room: &str,
    author: &str,
    me: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
    kind: Option<Kind>,
    replaces: Option<&str>,
    quiet_refuses: bool,
) -> anyhow::Result<Posted> {
    // A post that could never be written is refused as such, before anyone is looked up.
    check_room(room)?;
    check_author(author, me)?;
    let replaces = replaces.map(|id| replaced(vault, room, id)).transpose()?;
    let mut homes: Vec<String> = Vec::new();
    let names = asks::recipients(text, me);
    let askers = open_askers(vault, room, author, me, now);
    // Read once a post, not once an addressee; a post with none reads nothing.
    let readers = (!names.is_empty())
        .then(|| asks::Readers::load(vault, data))
        .transpose()?;
    let (mut nobody, mut said) = (Vec::new(), Vec::new());
    for (name, copied) in &names {
        // An open asker hears the answer in its own lane room, and is never refused.
        if let Some((_, home)) = askers.iter().find(|(asker, _)| asker == name) {
            if !homes.contains(home) {
                homes.push(home.clone());
            }
            continue;
        }
        let readings = readers
            .as_ref()
            .map(|r| r.of(data, name))
            .unwrap_or_default();
        if reaches_nobody(&readings, name, room) {
            nobody.push(name.clone());
        }
        let Some(home) = home_of(&readings, room) else {
            continue;
        };
        if let Some(last) = asks::last_read(&readings)
            && now.duration_since(last) > asks::LIVE
        {
            let mut rooms: Vec<&str> = Vec::new();
            for r in &readings {
                if asks::reads(&readings, &r.room) && !rooms.contains(&r.room.as_str()) {
                    rooms.push(&r.room);
                }
            }
            let quiet = format!(
                "{name} has read nothing since {} (it reads {})",
                last.strftime("%Y-%m-%dT%H:%M:%SZ"),
                rooms.join(", ")
            );
            anyhow::ensure!(*copied || !quiet_refuses, "{quiet}; nobody would see this");
            said.push(format!("Posted all the same: {quiet}."));
        }
        if !homes.iter().any(|h| h == home) {
            homes.push(home.to_string());
        }
    }
    // A post that names nobody still answers whoever asked its author, in its author's own room.
    if names.is_empty() {
        for (_, home) in askers {
            if !homes.contains(&home) {
                homes.push(home);
            }
        }
    }
    let own: Vec<(&str, &str)> = kind
        .map(|k| (Kind::KEY, k.name()))
        .into_iter()
        .chain(replaces.as_deref().map(|id| (SUPERSEDES, id)))
        .collect();
    let mut posted = write(vault, guard, room, author, now, text, title, &own)?;
    posted.said = nobody_line(&nobody).into_iter().chain(said).collect();
    let id = posted.id.to_string();
    for home in homes {
        // A room someone removed stays removed.
        let made = if vault.root.join(folder(&home)).is_dir() {
            write(
                vault,
                guard,
                &home,
                author,
                now,
                text,
                Some(&posted.title),
                &[own.as_slice(), &[(COPY_OF, &id), (POSTED_IN, room)]].concat(),
            )
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
        } else {
            Err("its room is gone".to_string())
        };
        match made {
            Ok(()) => posted.copies.push(home),
            Err(why) => posted.failed.push((home, why)),
        }
    }
    Ok(posted)
}

/// The id `replaces` names, as brain writes one, which a post in `room` must have. The post's own
/// is matched in any case but no other spelling, as `overtaken` will match it.
pub(crate) fn replaced(vault: &Vault, room: &str, replaces: &str) -> anyhow::Result<String> {
    let id = uuid::Uuid::parse_str(replaces)
        .map_err(|_| anyhow::anyhow!("{replaces:?} is not a post's id"))?;
    let id = id.to_string();
    let held = post_names(vault, room)?
        .iter()
        .rev()
        .filter_map(|file| read_post(vault, room, file).ok())
        .any(|m| m.id.eq_ignore_ascii_case(&id));
    anyhow::ensure!(held, "no post in {room} has the id {id}");
    Ok(id)
}

/// Where the copy of a post in `room` goes for a reader with `readings`: the room it read last,
/// or none when it reads `room` or nothing brain knows of.
pub(crate) fn home_of<'a>(readings: &'a [asks::Reading], room: &str) -> Option<&'a str> {
    if readings.is_empty() || asks::reads(readings, room) {
        return None;
    }
    Some(&readings[0].room)
}

/// The room a lane named `name` reads: `lane-` and the name with its spaces as dashes.
pub(crate) fn lane_room(name: &str) -> String {
    format!("lane-{}", name.replace(' ', "-"))
}

/// Who asked `author` something in the last `asks::LIVE`, when `room` is `author`'s own lane room:
/// each other author of an original post there whose first line, after an optional `H:MM` or
/// `HH:MM`, is an ask for `author`; with that asker's own lane room, when it exists. A reply goes
/// there whether or not the asker has read this room since, and with no answered state to track a
/// later post by `author` goes there too.
fn open_askers(
    vault: &Vault,
    room: &str,
    author: &str,
    me: &str,
    now: Timestamp,
) -> Vec<(String, String)> {
    let author = asks::name(author);
    if room != lane_room(&author) {
        return Vec::new();
    }
    let Ok(posts) = posts_since(vault, room, now - asks::LIVE) else {
        return Vec::new();
    };
    let mut askers: Vec<(String, String)> = Vec::new();
    for message in posts.into_iter().filter_map(|p| p.read.ok()) {
        let asker = asks::name(&message.author);
        let line = asks::first_line(&message.body).unwrap_or_default();
        let (stamp, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let timed = stamp.split_once(':').is_some_and(|(h, m)| {
            (1..=2).contains(&h.len())
                && m.len() == 2
                && h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
                && h.parse::<u8>().is_ok_and(|h| h <= 23)
                && m.parse::<u8>().is_ok_and(|m| m <= 59)
        });
        let ask = if timed { rest.trim_start() } else { line };
        let home = lane_room(&asker);
        if message.copy_of.is_none()
            && message.slip_of.is_none()
            && asker != author
            && home != room
            && check_room(&home).is_ok()
            && refuse_link(vault, &folder(&home)).is_ok()
            && asks::asked(ask, me).contains(&author)
            && vault.root.join(folder(&home)).is_dir()
            && !askers.iter().any(|(a, _)| *a == asker)
        {
            askers.push((asker, home));
        }
    }
    askers
}

/// Whether `name` is this computer's owner name, however it is written.
pub(crate) fn is_owner(name: &str, me: &str) -> bool {
    seen_as(name) == seen_as(me)
}

/// The name rules, and no session signs as its owner: a session that signs as its owner is how
/// one command forges the owner.
pub(crate) fn check_author(author: &str, me: &str) -> anyhow::Result<()> {
    check_name(author)?;
    anyhow::ensure!(
        crate::push::session().is_none() || !is_owner(author, me),
        "a session cannot post as {me}; pass --as <lane name>"
    );
    Ok(())
}

/// Everything a post is made of. `write` fills `id` and `session` itself.
pub(crate) struct Draft<'a> {
    pub room: &'a str,
    pub author: &'a str,
    pub text: &'a str,
    pub title: Option<&'a str>,
    pub now: Timestamp,
    pub id: uuid::Uuid,
    pub session: Option<&'a str>,
    pub extra: &'a [(&'a str, &'a str)],
}

/// A post as it would be written: its title, its whole note and its file name without `.md`.
pub(crate) struct Composed {
    pub title: String,
    pub note: String,
    pub base: String,
}

/// Every check `write` makes, the guard's included, and the note it would write. Writes nothing.
pub(crate) fn compose(guard: &Guard, d: &Draft) -> anyhow::Result<Composed> {
    check_room(d.room)?;
    check_name(d.author)?;
    anyhow::ensure!(!d.text.trim().is_empty(), "a post is empty");
    let title = match d.title {
        Some(t) => {
            anyhow::ensure!(
                t.chars().count() <= MAX_TITLE_CHARS && !t.chars().any(char::is_control),
                "a title is at most 200 characters, with no line break or other control character"
            );
            t.to_string()
        }
        None => first_line(d.text),
    };
    let mut fm = Frontmatter::new_with("id", &d.id.to_string(), "\n")
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    for (key, value) in [
        ("room", d.room.to_string()),
        ("author", d.author.to_string()),
        (POSTED, d.now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()),
        ("title", title.clone()),
        // Until rooms have permissions, a post never reaches colleague search or a sync.
        ("visibility", "private".to_string()),
    ]
    .into_iter()
    .chain(d.extra.iter().map(|(k, v)| (*k, v.to_string())))
    // Set last so an `extra` key cannot replace it.
    .chain(d.session.map(|s| (SESSION, s.to_string())))
    {
        fm.set(key, &value)
            .map_err(|_| anyhow::anyhow!("{key} cannot hold a line break"))?;
    }
    let body = format!("{}\n", d.text.trim_end());
    let note = Split {
        bom: false,
        fm: Ok(Some(fm)),
        body: &body,
    }
    .render();
    anyhow::ensure!(
        note.len() as u64 <= MAX_NOTE_BYTES,
        "a post is at most 2 MiB"
    );
    let base = format!("{}-{}", d.now.strftime("%Y%m%dT%H%M%SZ"), slug(&title));
    // All a caller chose that the post holds or is named by.
    let said: Vec<&str> = [d.room, d.author, &title, d.text, &base]
        .into_iter()
        .chain(d.extra.iter().map(|(_, v)| *v))
        .collect();
    guard.check(d.room, &said)?;
    Ok(Composed { title, note, base })
}

/// Writes one post file, named `<UTC time as YYYYMMDDTHHMMSSZ>-<slug of the title>.md`, then
/// `-1`, `-2` and on, taking the first name no file holds, so two writers in one second never
/// overwrite each other. `extra` adds frontmatter after the post's own keys. Every post brain
/// makes is written here, so this is where `guard` is asked. The session is the environment's
/// alone: no flag or argument of a caller can set who a post is from.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write(
    vault: &Vault,
    guard: &Guard,
    room: &str,
    author: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
    extra: &[(&str, &str)],
) -> anyhow::Result<Posted> {
    let session = crate::push::session();
    write_draft(
        vault,
        guard,
        &Draft {
            room,
            author,
            text,
            title,
            now,
            id: uuid::Uuid::now_v7(),
            session: session.as_deref(),
            extra,
        },
    )
}

/// `write` of a post whose id and session the caller gives: the daemon posting a held post.
pub(crate) fn write_draft(vault: &Vault, guard: &Guard, d: &Draft) -> anyhow::Result<Posted> {
    let Composed { title, note, base } = compose(guard, d)?;
    let dir = folder(d.room);
    for n in 0.. {
        let name = match n {
            0 => format!("{base}.md"),
            n => format!("{base}-{n}.md"),
        };
        let rel = dir.join(name);
        match create_new(&vault.root, &rel, note.as_bytes(), Privacy::Normal) {
            Ok(()) => {
                return Ok(Posted {
                    said: Vec::new(),
                    rel: rel_key(&rel),
                    id: d.id,
                    title,
                    copies: Vec::new(),
                    failed: Vec::new(),
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            // Named by its room and its cause: the post's file name and a temporary file's
            // differ on every try, and a held post's failure is said again only when it changes.
            Err(e) => anyhow::bail!("writing a post in {}: {}", rel_key(&dir), io_cause(&e)),
        }
    }
    unreachable!("a name is always free")
}

/// What went wrong, without the temporary file a `tempfile` error names.
fn io_cause(e: &std::io::Error) -> String {
    let said = e.to_string();
    match said.split_once(" at path \"") {
        Some((cause, _)) => cause.to_string(),
        None => said,
    }
}

pub(crate) fn folder(room: &str) -> PathBuf {
    Path::new(ROOMS).join(room)
}

pub(crate) fn refuse_link(vault: &Vault, rel: &Path) -> anyhow::Result<()> {
    let at = vault.root.join(rel);
    anyhow::ensure!(
        !is_link(&at),
        "{} is a link; brain reads rooms only where they live",
        rel_key(rel)
    );
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Room folders listed on this thread, so a test can count them.
    pub(crate) static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Posts read on this thread, so a test can count them.
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The post file names in `room`, in posting order: plain `.md` files not starting with `.`, so
/// a writer's temporary file is never read half written, and holding no control character, so
/// each is one line of a seen set. A missing room holds none.
fn post_names(vault: &Vault, room: &str) -> anyhow::Result<Vec<String>> {
    #[cfg(test)]
    LISTINGS.with(|n| n.set(n.get() + 1));
    refuse_link(vault, Path::new(ROOMS))?;
    let dir = folder(room);
    refuse_link(vault, &dir)?;
    let entries = match fs::read_dir(vault.root.join(&dir)) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", rel_key(&dir))),
    };
    let mut names = Vec::new();
    for e in entries {
        // macOS lists a folder removed mid-listing as NotFound: the room went.
        let e = match e {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", rel_key(&dir))),
        };
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if e.file_type()?.is_file()
            && name.ends_with(".md")
            && !name.starts_with('.')
            && !name.chars().any(char::is_control)
        {
            names.push(name);
        }
    }
    names.sort_by(|a, b| order(a).cmp(&order(b)));
    Ok(names)
}

/// A post's place in its room: its name without `.md`, split from the number `post` added when
/// its second was taken, so `<base>.md` comes first, then `<base>-2.md` before `<base>-10.md`.
fn order(name: &str) -> (&str, u64) {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    match stem.rsplit_once('-') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            (base, n.parse().unwrap_or(u64::MAX))
        }
        _ => (stem, 0),
    }
}

#[derive(Clone)]
pub struct Message {
    pub id: String,
    pub room: String,
    pub author: String,
    /// The session the post was made in, which only the machine's own environment can say; none
    /// for a post written before posts were stamped or by hand.
    pub session: Option<String>,
    pub posted: String,
    pub title: String,
    pub body: String,
    /// The id of the post this one is brain's copy of, for a copy.
    pub copy_of: Option<String>,
    /// For a copy: the room its original was posted in.
    pub posted_in: Option<String>,
    /// For a slip brain posted: the ask's id, and who was not shown it.
    pub slip_of: Option<(String, String)>,
    /// The kind the post was given, if it names one this release knows.
    pub kind: Option<Kind>,
    /// For a post that was held for a time, and its copies: the held post's id.
    pub scheduled_id: Option<String>,
    /// What the post says it supersedes, as written, one name to a line.
    pub supersedes: Option<String>,
}

impl Message {
    /// What shows beside the author: the first eight characters of the session the post was made
    /// in, or `unstamped`.
    pub fn session_mark(&self) -> String {
        match &self.session {
            Some(s) => s.chars().take(8).collect(),
            None => "unstamped".to_string(),
        }
    }

    /// The kind a watch judges the post by: a missing or unknown one is an ask.
    pub fn effective_kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::Ask)
    }
}

#[derive(Clone)]
pub struct Post {
    pub file: String,
    pub rel: String,
    /// The post, or why it could not be read.
    pub read: Result<Message, String>,
}

/// One `new`: the oldest posts the reader has not been shown, and how many more wait. One `read`:
/// the newest posts, and how many older ones are left out.
pub struct Page {
    pub posts: Vec<Post>,
    pub more: usize,
}

/// Posts one `read` gives when not told how many.
pub const READ_DEFAULT: usize = 10;

/// A post as its frontmatter says; one written without frontmatter (by hand, in a notes app) is
/// its text, its time read from its file name and its title its first line.
fn read_post(vault: &Vault, room: &str, file: &str) -> Result<Message, String> {
    #[cfg(test)]
    READS.with(|n| n.set(n.get() + 1));
    let text = vault
        .read(&folder(room).join(file))
        .map_err(|why| why.describe())?;
    let split = Split::parse(&text);
    let get = |k: &str| match &split.fm {
        Ok(Some(fm)) => text_of(fm.get(k)).unwrap_or_default(),
        _ => String::new(),
    };
    if split.fm.is_err() {
        return Err("its frontmatter does not parse".into());
    }
    let title = get("title");
    Ok(Message {
        id: get("id"),
        room: room.to_string(),
        author: get("author"),
        session: Some(get(SESSION)).filter(|s| !s.is_empty()),
        posted: match get(POSTED) {
            t if t.is_empty() => time_of(file).unwrap_or_default(),
            t => t,
        },
        title: if title.is_empty() {
            first_line(split.body)
        } else {
            title
        },
        body: split.body.to_string(),
        copy_of: Some(get(COPY_OF)).filter(|c| !c.is_empty()),
        posted_in: Some(get(POSTED_IN)).filter(|r| !r.is_empty()),
        slip_of: Some((get(SLIP_OF), get(OWES))).filter(|(s, _)| !s.is_empty()),
        kind: Kind::named(&get(Kind::KEY)),
        scheduled_id: Some(get(crate::scheduled::SCHEDULED_ID)).filter(|s| !s.is_empty()),
        supersedes: match &split.fm {
            Ok(Some(fm)) => supersedes_of(fm),
            _ => None,
        },
    })
}

/// Where `reader`'s seen set for `room` lives, under brain's data folder: named by a hash, so
/// any name is a safe file name and two pairs never share a file.
pub(crate) fn seen_file(room: &str, reader: &str) -> PathBuf {
    Path::new(ROOMS).join(reader_key(room, reader))
}

fn reader_key(room: &str, reader: &str) -> String {
    let hash = Sha256::digest(format!("{room}\0{reader}").as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file of one reader of one room's own, under brain's data folder, apart from its seen set
/// so a seen set that cannot be written never stops a reader taking its lock.
pub(crate) fn reader_file(room: &str, reader: &str, kind: &str) -> PathBuf {
    Path::new(READERS).join(format!("{}.{kind}", reader_key(room, reader)))
}

fn lock_file(room: &str, reader: &str) -> PathBuf {
    reader_file(room, reader, "lock")
}

/// How long one `room new` waits for another by the same reader to finish printing.
const PRINT_WAIT: Duration = Duration::from_secs(5);

/// Held by `room new` from its read to its mark, so two at once under one name show each post
/// once. Nothing else takes it.
pub(crate) fn printing(data: &Path, room: &str, reader: &str) -> anyhow::Result<Lock> {
    check_room(room)?;
    check_name(reader)?;
    create_dir_private(data)?;
    let at = data.join(reader_file(room, reader, "new"));
    let deadline = Instant::now() + PRINT_WAIT;
    loop {
        if let Some(lock) = Lock::try_acquire(&at)? {
            return Ok(lock);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "another brain room new for {reader} in {room} is still printing; run it again"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Every post, for a reader that wants them all.
pub fn keep_all(_: &Post) -> bool {
    true
}

/// The posts in `room` that `reader` has not been shown and `keep` wants, oldest first, at most
/// `PAGE`, handed to `render`, which returns its reply and how many of the page's first posts the
/// reply holds. Only those are added to the reader's seen set, and only once the reply is built,
/// so neither a failure nor a reply cut short ever skips a post; a post `keep` passes over stays
/// unseen. A set rather than a last-seen mark, so a post written late in a second already read is
/// still new. One read at a time for each reader of a room: two sessions under one name would
/// otherwise both be shown the same page, while a reader slow to take its reply holds up no other.
/// Each read stamps the reader with `now`, so an addressed post can tell a reader still there,
/// a watch included, from one long gone.
pub fn read_new<T>(
    vault: &Vault,
    data: &Path,
    room: &str,
    reader: &str,
    now: Timestamp,
    keep: impl Fn(&Post) -> bool,
    render: impl FnOnce(&Page) -> (T, usize),
) -> anyhow::Result<T> {
    read_new_stamped(vault, data, room, reader, now, true, keep, PAGE, render)
}

/// `read_new`, stamping the reader only when `stamp` is true, for a caller that stamps the reader
/// some other way. The stamp is a soft liveness mark, so it is replaced without a flush to disk.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_new_stamped<T>(
    vault: &Vault,
    data: &Path,
    room: &str,
    reader: &str,
    now: Timestamp,
    stamp: bool,
    keep: impl Fn(&Post) -> bool,
    limit: usize,
    render: impl FnOnce(&Page) -> (T, usize),
) -> anyhow::Result<T> {
    check_room(room)?;
    check_name(reader)?;
    create_dir_private(data)?;
    let _one_reader = Lock::acquire(&data.join(lock_file(room, reader)))?;
    if stamp {
        let text = format!("{}\n{room}\n{reader}\n", now.strftime("%Y-%m-%dT%H:%M:%SZ"));
        // A stamp that cannot be written costs only how live this reader looks, never its read.
        let _ = write_atomic_unsynced(
            data,
            &reader_file(room, reader, "read"),
            text.as_bytes(),
            Privacy::Private,
        );
    }
    let seen = seen_by(data, room, reader)?;
    let names = post_names(vault, room)?;
    let page = page_of(vault, room, &names, |n| seen.contains(n), keep, limit);
    let (out, shown) = render(&page);
    let shown = &page.posts[..shown];
    let files: BTreeSet<&String> = shown.iter().map(|p| &p.file).collect();
    save_seen(data, room, reader, &names, &seen, &files)?;
    slips::read_by(data, reader, shown);
    Ok(out)
}

/// The page `read_new` would give `reader`, less the files `passed` names, read without a trace:
/// no lock, no stamp, nothing marked seen and no ask counted as shown.
pub(crate) fn peek_new(
    vault: &Vault,
    data: &Path,
    room: &str,
    reader: &str,
    passed: impl Fn(&str) -> bool,
    keep: impl Fn(&Post) -> bool,
    limit: usize,
) -> anyhow::Result<Page> {
    check_room(room)?;
    check_name(reader)?;
    let seen = seen_by(data, room, reader)?;
    let names = post_names(vault, room)?;
    let skip = |n: &str| seen.contains(n) || passed(n);
    Ok(page_of(vault, room, &names, skip, keep, limit))
}

/// The posts among `names` that `skip` does not name and `keep` wants, oldest first, at most
/// `limit`.
fn page_of(
    vault: &Vault,
    room: &str,
    names: &[String],
    skip: impl Fn(&str) -> bool,
    keep: impl Fn(&Post) -> bool,
    limit: usize,
) -> Page {
    let mut posts: Vec<Post> = names
        .iter()
        .filter(|n| !skip(n))
        .map(|file| Post {
            read: read_post(vault, room, file),
            rel: rel_key(&folder(room).join(file)),
            file: file.clone(),
        })
        .filter(|p| keep(p))
        .collect();
    let more = posts.len().saturating_sub(limit);
    posts.truncate(limit);
    Page { posts, more }
}

/// Adds `files` to `reader`'s seen set for `room`, for a reader that renders a page outside the
/// lock: a watch writing to a reader that stops draining must hold up no newer reader.
pub fn mark_seen(
    vault: &Vault,
    data: &Path,
    room: &str,
    reader: &str,
    files: &[&String],
) -> anyhow::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let _one_reader = Lock::acquire(&data.join(lock_file(room, reader)))?;
    let seen = seen_by(data, room, reader)?;
    let names = post_names(vault, room)?;
    save_seen(
        data,
        room,
        reader,
        &names,
        &seen,
        &files.iter().copied().collect(),
    )
}

pub(crate) fn seen_by(data: &Path, room: &str, reader: &str) -> anyhow::Result<BTreeSet<String>> {
    let at = data.join(seen_file(room, reader));
    // Read as far as it goes: a damaged line only means its post is shown again.
    match fs::read(&at) {
        Ok(b) => Ok(String::from_utf8_lossy(&b)
            .lines()
            .map(String::from)
            .collect()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => {
            Err(e).with_context(|| format!("reading what this reader has seen, {}", at.display()))
        }
    }
}

fn save_seen(
    data: &Path,
    room: &str,
    reader: &str,
    names: &[String],
    seen: &BTreeSet<String>,
    shown: &BTreeSet<&String>,
) -> anyhow::Result<()> {
    if shown.is_empty() {
        return Ok(());
    }
    let rel = seen_file(room, reader);
    // Only names still in the room, so the set never outgrows it.
    let text: String = names
        .iter()
        .filter(|n| seen.contains(*n) || shown.contains(n))
        .map(|n| format!("{n}\n"))
        .collect();
    write_atomic(data, &rel, text.as_bytes(), Privacy::Private).with_context(|| {
        format!(
            "saving what this reader has seen, {}",
            data.join(&rel).display()
        )
    })
}

/// Every post in `room` whose file name dates it at or after `from`, in posting order, read: a
/// window of a busy room without reading its older posts.
pub(crate) fn posts_since(vault: &Vault, room: &str, from: Timestamp) -> anyhow::Result<Vec<Post>> {
    let from = from.strftime("%Y%m%dT%H%M%SZ").to_string();
    Ok(post_names(vault, room)?
        .into_iter()
        .filter(|n| n.get(..16).is_some_and(|t| t >= from.as_str()))
        .map(|file| Post {
            read: read_post(vault, room, &file),
            rel: rel_key(&folder(room).join(&file)),
            file,
        })
        .collect())
}

/// The last `last` posts in `room`, oldest of them first, whoever has been shown them: no
/// reader's seen set is read or written, so a read takes nothing from `new`.
pub fn read_last(vault: &Vault, room: &str, last: usize) -> anyhow::Result<Page> {
    check_room(room)?;
    anyhow::ensure!(
        (1..=PAGE).contains(&last),
        "last is a number of posts, 1 to {PAGE}"
    );
    let names = post_names(vault, room)?;
    let more = names.len().saturating_sub(last);
    let posts: Vec<Post> = names
        .iter()
        .skip(more)
        .map(|file| Post {
            read: read_post(vault, room, file),
            rel: rel_key(&folder(room).join(file)),
            file: file.clone(),
        })
        .collect();
    Ok(Page { posts, more })
}

/// Which of `posts` another of them by the same author supersedes, as search marks notes: the path
/// of each with the id of the one that does, or its path when it has none. Give it only the posts
/// that are shown, so no mark names one that is not. The author must match for a person's post too:
/// one with no session is as likely an agent's in a tool that names none.
pub fn overtaken<'a>(posts: &[&'a Post]) -> HashMap<&'a str, String> {
    let mut by_author: HashMap<String, Vec<Named>> = HashMap::new();
    for p in posts {
        let Ok(m) = &p.read else {
            continue;
        };
        let by = asks::name(&m.author);
        // A post that names no author shares one with no other post.
        if by.is_empty() {
            continue;
        }
        by_author.entry(by).or_default().push(Named {
            path: p.rel.clone(),
            id: Some(m.id.clone()).filter(|id| !id.is_empty()),
            said: posted_day(&m.posted),
            corrects: None,
            supersedes: m.supersedes.clone(),
            seen: true,
            file_ns: m
                .posted
                .parse::<Timestamp>()
                .ok()
                .and_then(|t| i64::try_from(t.as_nanosecond()).ok())
                .unwrap_or(0),
        });
    }
    let mut marks: HashMap<&str, String> = HashMap::new();
    for named in by_author.values() {
        for (old, over) in overtakers(named) {
            let id = named
                .iter()
                .find(|o| o.path == over)
                .and_then(|o| o.id.clone());
            marks.insert(old, id.unwrap_or_else(|| over.to_string()));
        }
    }
    posts
        .iter()
        .filter_map(|p| Some((p.rel.as_str(), marks.remove(p.rel.as_str())?)))
        .collect()
}

/// Takes from what a search found each mark on a post that another author's post made, by the rule
/// `overtaken` keeps. The index holds no author, so the two posts are read.
pub fn unmark_other_authors(vault: &Vault, found: &mut Found) {
    let author = |rel: &str| {
        let (room, file) = rel.strip_prefix("rooms/")?.split_once('/')?;
        Some(asks::name(&read_post(vault, room, file).ok()?.author)).filter(|by| !by.is_empty())
    };
    for hit in found.hits.iter_mut().chain(&mut found.near) {
        if let Some(by) = &hit.overtaken_by
            && is_post(Path::new(by))
            && is_post(Path::new(&hit.path))
            && author(by).is_none_or(|by| author(&hit.path) != Some(by))
        {
            hit.overtaken_by = None;
        }
    }
}

pub struct RoomInfo {
    pub name: String,
    /// How many posts it holds and the newest one's time (RFC 3339, read from its file name),
    /// or why its folder cannot be read.
    pub posts: Result<(usize, Option<String>), String>,
}

/// `20261126T080000Z-...` as `2026-11-26T08:00:00Z`.
fn time_of(file: &str) -> Option<String> {
    let at = posted_at(file)?;
    Some(at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Every post of every room with the time its file name gives, and how many were left out: a
/// post that cannot be read or whose name gives no time, and a room that is a link.
#[derive(Default)]
pub struct AllPosts {
    pub posts: Vec<(Timestamp, Message)>,
    pub unreadable: usize,
}

pub fn all_posts(vault: &Vault) -> anyhow::Result<AllPosts> {
    let mut out = AllPosts::default();
    for (room, at) in named(vault)? {
        if is_link(&at) {
            out.unreadable += 1;
            continue;
        }
        if !is_folder(&at) {
            continue;
        }
        for file in post_names(vault, &room)? {
            match (posted_at(&file), read_post(vault, &room, &file)) {
                // A copy is its original again, as search leaves it out, and a slip quotes one.
                (Some(_), Ok(message))
                    if message.copy_of.is_some() || message.slip_of.is_some() => {}
                (Some(at), Ok(message)) => out.posts.push((at, message)),
                _ => out.unreadable += 1,
            }
        }
    }
    Ok(out)
}

/// What is in the rooms folder under a room's name, and where: a room, or something in its place.
fn named(vault: &Vault) -> anyhow::Result<Vec<(String, PathBuf)>> {
    refuse_link(vault, Path::new(ROOMS))?;
    let entries = match fs::read_dir(vault.root.join(ROOMS)) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).context("reading rooms"),
    };
    let mut names = Vec::new();
    for e in entries {
        let e = e?;
        if let Ok(name) = e.file_name().into_string()
            && check_room(&name).is_ok()
        {
            names.push((name, e.path()));
        }
    }
    names.sort();
    Ok(names)
}

/// Every room, by name; a folder whose name is not a room name is not a room.
pub fn list(vault: &Vault) -> anyhow::Result<Vec<RoomInfo>> {
    let info = |name: String| {
        let posts = post_names(vault, &name)
            .map(|names| (names.len(), names.last().and_then(|n| time_of(n))))
            .map_err(|e| format!("{e:#}"));
        RoomInfo { name, posts }
    };
    Ok(room_names(vault)?.into_iter().map(info).collect())
}

/// Every room's name, without listing what any room holds.
pub fn room_names(vault: &Vault) -> anyhow::Result<Vec<String>> {
    let rooms = named(vault)?.into_iter().filter(|(_, at)| is_folder(at));
    Ok(rooms.map(|(name, _)| name).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        (dir, vault)
    }

    /// Each post as its room, the time its file name gives and its body.
    fn bodies(all: &AllPosts) -> Vec<(String, String, String)> {
        let post =
            |(at, m): &(Timestamp, Message)| (m.room.clone(), at.to_string(), m.body.clone());
        let mut out: Vec<_> = all.posts.iter().map(post).collect();
        out.sort();
        out
    }

    fn said(room: &str, time: &str, body: &str) -> (String, String, String) {
        (room.into(), time.into(), format!("{body}\n"))
    }

    fn say_in(vault: &Vault, room: &str, time: &str, body: &str) {
        write(
            vault,
            &Default::default(),
            room,
            "ana",
            time.parse().unwrap(),
            body,
            None,
            &[],
        )
        .unwrap();
    }

    /// A file under the rooms folder, written as another program would.
    fn put(vault: &Vault, rel: &str, bytes: &[u8]) {
        let rel = Path::new(ROOMS).join(rel);
        create_new(&vault.root, &rel, bytes, Privacy::Normal).unwrap();
    }

    const EIGHT: &str = "2026-11-26T08:00:00Z";

    #[test]
    fn all_posts_reads_every_room() {
        let (_dir, vault) = vault();
        assert!(all_posts(&vault).unwrap().posts.is_empty());
        say_in(&vault, "kiln", EIGHT, "first");
        say_in(&vault, "kiln", "2026-11-26T09:30:00Z", "second");
        say_in(&vault, "glaze", "2026-11-27T10:00:00Z", "third");
        // A file where a room would be is not a room.
        put(&vault, "stray", b"words");
        let listed: Vec<String> = list(&vault).unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(listed, ["glaze", "kiln"]);
        let all = all_posts(&vault).unwrap();
        assert_eq!(
            bodies(&all),
            [
                said("glaze", "2026-11-27T10:00:00Z", "third"),
                said("kiln", EIGHT, "first"),
                said("kiln", "2026-11-26T09:30:00Z", "second"),
            ]
        );
        assert_eq!(all.unreadable, 0);
    }

    #[test]
    fn all_posts_leaves_out_a_copy() {
        let (_dir, vault) = vault();
        say_in(&vault, "kiln", EIGHT, "For bo: yes, ship it.");
        let at = EIGHT.parse().unwrap();
        let of = [(COPY_OF, "an id"), (POSTED_IN, "kiln")];
        write(
            &vault,
            &Default::default(),
            "bo",
            "ana",
            at,
            "For bo: yes, ship it.",
            None,
            &of,
        )
        .unwrap();
        let all = all_posts(&vault).unwrap();
        assert_eq!(bodies(&all), [said("kiln", EIGHT, "For bo: yes, ship it.")]);
        assert_eq!(all.unreadable, 0);
    }

    #[test]
    fn all_posts_leaves_out_a_slip() {
        let (_dir, vault) = vault();
        let at = EIGHT.parse().unwrap();
        let of = [(SLIP_OF, "an id"), (OWES, "bo")];
        write(
            &vault,
            &Default::default(),
            "kiln",
            "brain",
            at,
            "Slip: ana asked bo.",
            None,
            &of,
        )
        .unwrap();
        let all = all_posts(&vault).unwrap();
        assert!(bodies(&all).is_empty());
        assert_eq!(all.unreadable, 0);
    }

    #[test]
    fn all_posts_skips_an_unreadable_post() {
        let (_dir, vault) = vault();
        say_in(&vault, "kiln", EIGHT, "first");
        // Frontmatter that does not parse, a name that gives no time, and bytes that are not text.
        let torn = "---\ntitle: never closed\nwords\n";
        put(&vault, "kiln/20261126T090000Z-torn.md", torn.as_bytes());
        put(&vault, "kiln/by-hand.md", b"words\n");
        put(
            &vault,
            "kiln/20261126T100000Z-bytes.md",
            &[0xff, 0xfe, 0x00],
        );
        let all = all_posts(&vault).unwrap();
        assert_eq!(bodies(&all), [said("kiln", EIGHT, "first")]);
        assert_eq!(all.unreadable, 3);
    }

    const AT: &str = "2026-11-26T08:00:00Z";

    fn say(vault: &Vault, author: &str, text: &str) {
        write(
            vault,
            &Default::default(),
            "r",
            author,
            AT.parse().unwrap(),
            text,
            None,
            &[],
        )
        .unwrap();
    }

    /// The authors of what one `new` shows `reader`, and how many more wait.
    fn authors(
        vault: &Vault,
        data: &Path,
        reader: &str,
        keep: impl Fn(&Post) -> bool,
    ) -> (Vec<String>, usize) {
        read_new(
            vault,
            data,
            "r",
            reader,
            AT.parse().unwrap(),
            keep,
            |page| {
                let names = page
                    .posts
                    .iter()
                    .map(|p| p.read.as_ref().unwrap().author.clone())
                    .collect();
                ((names, page.more), page.posts.len())
            },
        )
        .unwrap()
    }

    #[test]
    fn names_matches_whole_words_only() {
        assert!(names("ask Ana now", "ana"));
        assert!(names("office manager: go", "Office Manager"));
        assert!(names("Ana", "ana"));
        assert!(!names("banana", "ana"));
        assert!(!names("anagram", "ana"));
    }

    #[test]
    fn a_skipped_post_stays_unseen() {
        let (_d, v) = vault();
        let data = tempfile::tempdir().unwrap();
        for a in ["a", "b", "c"] {
            say(&v, a, a);
        }
        let not_b = |p: &Post| p.read.as_ref().unwrap().author != "b";
        assert_eq!(authors(&v, data.path(), "me", not_b).0, ["a", "c"]);
        assert_eq!(authors(&v, data.path(), "me", keep_all).0, ["b"]);
    }

    #[test]
    fn a_kept_post_behind_a_full_page_of_skipped_ones_is_found() {
        let (_d, v) = vault();
        let data = tempfile::tempdir().unwrap();
        for i in 0..60 {
            say(&v, "x", &format!("x {i}"));
        }
        say(&v, "y", "y");
        let only_y = |p: &Post| p.read.as_ref().unwrap().author == "y";
        assert_eq!(
            authors(&v, data.path(), "me", only_y),
            (vec!["y".to_string()], 0)
        );
    }

    /// What is replaced is most often recent, and a room only grows.
    #[test]
    fn a_replaced_post_is_looked_for_from_the_newest() {
        let (_d, v) = vault();
        for i in 0..5 {
            say(&v, "x", &format!("x {i}"));
        }
        let newest = post_names(&v, "r").unwrap().pop().unwrap();
        let id = read_post(&v, "r", &newest).unwrap().id;
        let before = READS.with(|n| n.get());
        assert_eq!(replaced(&v, "r", &id).unwrap(), id);
        assert_eq!(READS.with(|n| n.get()) - before, 1);
    }

    #[test]
    fn a_tenth_post_in_one_second_sorts_after_the_second() {
        let (_d, v) = vault();
        for name in ["T-x-10.md", "T-x.md", "T-x-2.md"] {
            create_new(&v.root, &folder("r").join(name), b"a", Privacy::Normal).unwrap();
        }
        assert_eq!(
            post_names(&v, "r").unwrap(),
            ["T-x.md", "T-x-2.md", "T-x-10.md"]
        );
    }

    #[test]
    fn a_held_reader_does_not_hold_another() {
        let (_d, v) = vault();
        let data = tempfile::tempdir().unwrap();
        say(&v, "a", "a");
        // Reader one stays inside its render, as a watch does while its reader is slow to drain.
        let (inside, is_inside) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (root, d) = (v.root.clone(), data.path().to_path_buf());
        let one = std::thread::spawn(move || {
            let v = Vault::open(&root).unwrap();
            read_new(&v, &d, "r", "one", AT.parse().unwrap(), keep_all, |page| {
                inside.send(()).unwrap();
                released.recv().unwrap();
                ((), page.posts.len())
            })
            .unwrap();
        });
        is_inside.recv().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, d) = (v.root.clone(), data.path().to_path_buf());
        std::thread::spawn(move || {
            let v = Vault::open(&root).unwrap();
            tx.send(authors(&v, &d, "two", keep_all).0).unwrap();
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(2));
        release.send(()).unwrap();
        one.join().unwrap();
        assert_eq!(got.expect("reader two waited on reader one"), ["a"]);
    }

    /// macOS's readdir answers NotFound now and then when the folder goes while it is listed:
    /// the room is then as gone as one never made, not an error that ends a watch.
    #[test]
    fn a_room_removed_while_it_is_listed_holds_no_posts() {
        let (_dir, vault) = vault();
        let room = vault.root.join(folder("r"));
        brain_platform::fs::create_dir_private(room.parent().unwrap()).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let churn: Vec<_> = (0..8)
            .map(|_| {
                let (room, stop) = (room.clone(), stop.clone());
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let _ = brain_platform::fs::create_dir_private(&room);
                        let _ = brain_platform::fs::remove_any(&room);
                    }
                })
            })
            .collect();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
        // Windows denies a folder while it is deleted instead, which the watch reads again.
        let going = |e: &anyhow::Error| {
            e.chain().any(|c| {
                c.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == ErrorKind::PermissionDenied)
            })
        };
        let mut listed = Ok(Vec::new());
        while std::time::Instant::now() < end {
            listed = post_names(&vault, "r");
            if listed.as_ref().is_err_and(|e| !going(e)) {
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        churn.into_iter().for_each(|t| t.join().unwrap());
        if let Err(e) = listed.as_ref() {
            assert!(going(e), "{e:#}");
        }
    }

    #[test]
    fn read_new_stamped_false_skips_stamp_while_marking_seen() {
        let (_d, v) = vault();
        let data = tempfile::tempdir().unwrap();
        say(&v, "a", "hello");
        let stamp_path = data.path().join(reader_file("r", "me", "read"));
        let got = read_new_stamped(
            &v,
            data.path(),
            "r",
            "me",
            AT.parse().unwrap(),
            false,
            keep_all,
            PAGE,
            |page| (page.posts.len(), page.posts.len()),
        )
        .unwrap();
        assert_eq!(got, 1);
        assert!(!stamp_path.exists(), "stamp = false must not create .read");
        assert_eq!(seen_by(data.path(), "r", "me").unwrap().len(), 1);

        // Calling with stamp = true writes the exact 3-line stamp format.
        let again = read_new_stamped(
            &v,
            data.path(),
            "r",
            "me",
            AT.parse().unwrap(),
            true,
            keep_all,
            PAGE,
            |page| (page.posts.len(), page.posts.len()),
        )
        .unwrap();
        assert_eq!(again, 0);
        assert_eq!(
            fs::read_to_string(&stamp_path).unwrap(),
            format!("{AT}\nr\nme\n")
        );
    }

    #[test]
    fn a_read_stamp_is_written_without_a_sync() {
        let (_d, v) = vault();
        let data = tempfile::tempdir().unwrap();
        say(&v, "a", "hello");
        let syncs = |stamp: bool| {
            let before = brain_platform::fs::syncs_on_this_thread();
            read_new_stamped(
                &v,
                data.path(),
                "r",
                "me",
                AT.parse().unwrap(),
                stamp,
                keep_all,
                PAGE,
                |page| ((), page.posts.len()),
            )
            .unwrap();
            brain_platform::fs::syncs_on_this_thread() - before
        };
        // The first read saves what it showed, a durable write; the second shows nothing.
        let without = syncs(false);
        assert!(without > 0, "the read saved nothing durably");
        let stamp_path = data.path().join(reader_file("r", "me", "read"));
        assert!(!stamp_path.exists());
        let with = syncs(true);
        assert!(stamp_path.exists());
        assert_eq!(
            with, 0,
            "a read that shows nothing and stamps must not sync"
        );
    }
}
