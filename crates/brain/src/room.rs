//! Rooms: a room is the vault folder `rooms/<name>/` and a post is a private note in it, named by
//! its UTC second and title so the folder lists in posting order. Each reader keeps the set of
//! posts it has been shown in brain's data folder, never in the vault, so it never syncs.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_note::{Frontmatter, MAX_NOTE_BYTES, Split, Vault, rel_key, text_of};
use brain_platform::fs::{
    Lock, Privacy, create_dir_private, create_new, is_folder, is_link, write_atomic,
};
use jiff::Timestamp;
use sha2::{Digest, Sha256};

use crate::capture::slug;

pub const DEFAULT_ROOM: &str = "squads";
pub(crate) const ROOMS: &str = "rooms";
const TITLE_CHARS: usize = 80;
const MAX_TITLE_CHARS: usize = 200;
/// Posts shown by one `new`.
pub const PAGE: usize = 50;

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

/// A reader's or author's name: 1 to 60 characters on one line.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let n = name.chars().count();
    anyhow::ensure!(
        (1..=60).contains(&n) && !name.chars().any(char::is_control),
        "a name is 1 to 60 characters on one line"
    );
    Ok(())
}

/// A post just written: its vault path, id and title.
pub struct Posted {
    pub rel: String,
    pub id: uuid::Uuid,
    pub title: String,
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

/// Writes `text` as a post by `author` into `room`, named
/// `<UTC time as YYYYMMDDTHHMMSSZ>-<slug of the title>.md`, then `-1`, `-2` and on, taking the
/// first name no file holds, so two writers in one second never overwrite each other.
pub fn post(
    vault: &Vault,
    room: &str,
    author: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
) -> anyhow::Result<Posted> {
    check_room(room)?;
    check_name(author)?;
    anyhow::ensure!(!text.trim().is_empty(), "a post is empty");
    let title = match title {
        Some(t) => {
            anyhow::ensure!(
                t.chars().count() <= MAX_TITLE_CHARS && !t.chars().any(char::is_control),
                "a title is at most 200 characters, with no line break or other control character"
            );
            t.to_string()
        }
        None => first_line(text),
    };
    let id = uuid::Uuid::now_v7();
    let mut fm =
        Frontmatter::new_with("id", &id.to_string(), "\n").map_err(|e| anyhow::anyhow!("{e:?}"))?;
    for (key, value) in [
        ("room", room.to_string()),
        ("author", author.to_string()),
        ("posted", now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()),
        ("title", title.clone()),
        // Until rooms have permissions, a post never reaches colleague search or a sync.
        ("visibility", "private".to_string()),
    ] {
        fm.set(key, &value)
            .map_err(|_| anyhow::anyhow!("{key} cannot hold a line break"))?;
    }
    let body = format!("{}\n", text.trim_end());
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
    let base = format!("{}-{}", now.strftime("%Y%m%dT%H%M%SZ"), slug(&title));
    let dir = folder(room);
    for n in 0.. {
        let name = match n {
            0 => format!("{base}.md"),
            n => format!("{base}-{n}.md"),
        };
        let rel = dir.join(name);
        match create_new(&vault.root, &rel, note.as_bytes(), Privacy::Normal) {
            Ok(()) => {
                return Ok(Posted {
                    rel: rel_key(&rel),
                    id,
                    title,
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("writing {}", rel_key(&rel))),
        }
    }
    unreachable!("a name is always free")
}

fn folder(room: &str) -> PathBuf {
    Path::new(ROOMS).join(room)
}

fn refuse_link(vault: &Vault, rel: &Path) -> anyhow::Result<()> {
    let at = vault.root.join(rel);
    anyhow::ensure!(
        !is_link(&at),
        "{} is a link; brain reads rooms only where they live",
        rel_key(rel)
    );
    Ok(())
}

/// The post file names in `room`, in posting order: plain `.md` files not starting with `.`, so
/// a writer's temporary file is never read half written. A missing room holds none.
fn post_names(vault: &Vault, room: &str) -> anyhow::Result<Vec<String>> {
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
        let e = e?;
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if e.file_type()?.is_file() && name.ends_with(".md") && !name.starts_with('.') {
            names.push(name);
        }
    }
    // By name without `.md`, so `<base>.md` comes before the `<base>-1.md` written after it.
    names.sort_by(|a, b| stem(a).cmp(stem(b)));
    Ok(names)
}

fn stem(name: &str) -> &str {
    name.strip_suffix(".md").unwrap_or(name)
}

pub struct Message {
    pub id: String,
    pub room: String,
    pub author: String,
    pub posted: String,
    pub title: String,
    pub body: String,
}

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
        posted: match get("posted") {
            t if t.is_empty() => time_of(file).unwrap_or_default(),
            t => t,
        },
        title: if title.is_empty() {
            first_line(split.body)
        } else {
            title
        },
        body: split.body.to_string(),
    })
}

/// Where `reader`'s seen set for `room` lives, under brain's data folder: named by a hash, so
/// any name is a safe file name and two pairs never share a file.
fn seen_file(room: &str, reader: &str) -> PathBuf {
    let hash = Sha256::digest(format!("{room}\0{reader}").as_bytes());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    Path::new(ROOMS).join(hex)
}

/// The posts in `room` that `reader` has not been shown, oldest first, at most `PAGE`, handed
/// to `render`, which returns its reply and how many of the page's first posts the reply holds.
/// Only those are added to the reader's seen set, and only once the reply is built, so neither a
/// failure nor a reply cut short ever skips a post. A set rather than a last-seen mark, so a post
/// written late in a second already read is still new. One reader at a time: two sessions under
/// one name would otherwise both be shown the same page.
pub fn read_new<T>(
    vault: &Vault,
    data: &Path,
    room: &str,
    reader: &str,
    render: impl FnOnce(&Page) -> (T, usize),
) -> anyhow::Result<T> {
    check_room(room)?;
    check_name(reader)?;
    create_dir_private(data)?;
    let _one_reader = Lock::acquire(&data.join("rooms.lock"))?;
    let rel = seen_file(room, reader);
    let at = data.join(&rel);
    // Read as far as it goes: a damaged line only means its post is shown again.
    let seen: BTreeSet<String> = match fs::read(&at) {
        Ok(b) => String::from_utf8_lossy(&b)
            .lines()
            .map(String::from)
            .collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("reading what this reader has seen, {}", at.display()));
        }
    };
    let names = post_names(vault, room)?;
    let unseen: Vec<&String> = names.iter().filter(|n| !seen.contains(*n)).collect();
    let more = unseen.len().saturating_sub(PAGE);
    let posts: Vec<Post> = unseen
        .into_iter()
        .take(PAGE)
        .map(|file| Post {
            read: read_post(vault, room, file),
            rel: rel_key(&folder(room).join(file)),
            file: file.clone(),
        })
        .collect();
    let page = Page { posts, more };
    let (out, shown) = render(&page);
    if shown > 0 {
        let shown: BTreeSet<&String> = page.posts[..shown].iter().map(|p| &p.file).collect();
        // Only names still in the room, so the set never outgrows it.
        let text: String = names
            .iter()
            .filter(|n| seen.contains(*n) || shown.contains(n))
            .map(|n| format!("{n}\n"))
            .collect();
        write_atomic(data, &rel, text.as_bytes(), Privacy::Private)
            .with_context(|| format!("saving what this reader has seen, {}", at.display()))?;
    }
    Ok(out)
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
    let posts = names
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

pub struct RoomInfo {
    pub name: String,
    /// How many posts it holds and the newest one's time (RFC 3339, read from its file name),
    /// or why its folder cannot be read.
    pub posts: Result<(usize, Option<String>), String>,
}

/// When a post named `20261126T080000Z-...` was posted.
fn posted_at(file: &str) -> Option<Timestamp> {
    let t = file.get(..16)?;
    let zoned = jiff::fmt::strtime::parse("%Y%m%dT%H%M%SZ", t)
        .ok()?
        .to_datetime()
        .ok()?
        .to_zoned(jiff::tz::TimeZone::UTC)
        .ok()?;
    Some(zoned.timestamp())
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
    let rooms = named(vault)?.into_iter().filter(|(_, at)| is_folder(at));
    let info = |(name, _): (String, PathBuf)| {
        let posts = post_names(vault, &name)
            .map(|names| (names.len(), names.last().and_then(|n| time_of(n))))
            .map_err(|e| format!("{e:#}"));
        RoomInfo { name, posts }
    };
    Ok(rooms.map(info).collect())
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

    fn say(vault: &Vault, room: &str, time: &str, body: &str) {
        post(vault, room, "ana", time.parse().unwrap(), body, None).unwrap();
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
        say(&vault, "kiln", EIGHT, "first");
        say(&vault, "kiln", "2026-11-26T09:30:00Z", "second");
        say(&vault, "glaze", "2026-11-27T10:00:00Z", "third");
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
    fn all_posts_skips_an_unreadable_post() {
        let (_dir, vault) = vault();
        say(&vault, "kiln", EIGHT, "first");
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
}
