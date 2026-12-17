//! Rooms: a room is the vault folder `rooms/<name>/` and a post is a private note in it, named by
//! its UTC second and title so the folder lists in posting order. Each reader keeps the set of
//! posts it has been shown in brain's data folder, never in the vault, so it never syncs.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Context;
use brain_index::floors::InForce;
use brain_index::{Asker, Index, floor_among};
use brain_note::floor::{Floor, no_lower, strictest};
use brain_note::{COPY_OF, Frontmatter, MAX_NOTE_BYTES, POSTED, Split, Vault, rel_key, text_of};
use brain_platform::fs::{
    Lock, Privacy, create_dir_private, is_folder, is_link, write_atomic, write_atomic_unsynced,
};
use clap::ValueEnum;
use jiff::Timestamp;
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::asks;
use crate::capture::slug;
use crate::slips;
use crate::stamps::{self, Hold};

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
pub(crate) const SLIP_OF: &str = "slip_of";
pub(crate) const OWES: &str = "owes";

/// What a post is for, so a watch can pass over the routine ones. A post with none, or one this
/// release does not know, is an ask: it is never passed over by a watch that gives asks.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    Status,
    Ask,
    Red,
    Person,
}

impl Kind {
    const KEY: &'static str = "post_kind";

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

/// What shows nothing or reorders what does, by Unicode's own property and the three
/// interlinear annotation marks it leaves out: the inside of a regex class.
const UNSEEN_CLASS: &str = r"\p{Default_Ignorable_Code_Point}\x{fff9}-\x{fffb}";

static UNSEEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("[{UNSEEN_CLASS}]")).expect("a fixed pattern"));

/// Those no name may hold: all but the joiners and variation selectors, which some scripts need
/// in a person's name.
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

/// A reader's or author's name: 1 to 60 characters on one line, with no control or invisible
/// character.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let n = name.chars().count();
    anyhow::ensure!(
        (1..=60).contains(&n) && !name.chars().any(char::is_control) && !REFUSED.is_match(name),
        "a name is 1 to 60 characters on one line"
    );
    Ok(())
}

/// Where a room a caller may not read is kept for it: one folder of rooms for each kind of
/// caller, which reads there as it would in a room nobody has posted in.
pub(crate) const HELD: &str = ".held";

/// One room as one caller reaches it: the real folder `rooms/<name>` when the caller meets the
/// room's floor, else the caller's own shadow `rooms/.held/<digest>/<name>`. Every reply names the
/// room, never where it is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    name: String,
    /// The digest of the caller a shadow is kept for; none for the real room.
    held: Option<String>,
}

impl Place {
    /// The real room, whatever the caller. Only the resolver and the person's own scan of every
    /// room build one; a test makes one with `real`.
    fn open(name: &str) -> Place {
        Place {
            name: name.to_string(),
            held: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn real(name: &str) -> Place {
        Place::open(name)
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The path under `rooms/` a reader's files are keyed by: the name for a real room, so a seen
    /// set written before shadows still holds, and the shadow's path for a shadow, so the two
    /// never share a file.
    pub(crate) fn key(&self) -> String {
        match &self.held {
            Some(d) => format!("{HELD}/{d}/{}", self.name),
            None => self.name.clone(),
        }
    }

    /// Where its posts are, in the vault.
    pub(crate) fn dir(&self) -> PathBuf {
        Path::new(ROOMS).join(self.key())
    }

    /// Where its posts would be were it the real room: what a reply says of a post's path.
    fn logical(&self) -> PathBuf {
        Path::new(ROOMS).join(&self.name)
    }

    /// Refuses a room reached through a link, or whose rooms folder or shadow folders are one,
    /// naming the room and never the shadow.
    pub(crate) fn refuse_links(&self, vault: &Vault) -> anyhow::Result<()> {
        let dir = self.dir();
        for rel in dir.ancestors().filter(|a| a.starts_with(ROOMS)) {
            let named = if rel.starts_with(Path::new(ROOMS).join(HELD)) {
                self.logical()
            } else {
                rel.to_path_buf()
            };
            anyhow::ensure!(
                !is_link(&vault.root.join(rel)),
                "{} is a link; brain reads rooms only where they live",
                rel_key(&named)
            );
        }
        Ok(())
    }
}

/// The digest a caller's shadow rooms are kept under: its tier, provider and person, so a free
/// string a tool gives as its provider is never a path.
fn digest_of(asker: &Asker) -> String {
    let text = match asker.caller() {
        Some(c) => format!(
            "{}\0{}\0{}",
            c.tier.as_str(),
            c.provider,
            c.person.as_deref().unwrap_or_default()
        ),
        None => "unknown".to_string(),
    };
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The person at a terminal, who reaches every room as it is.
static PERSON: Asker = Asker::Person;

/// The one resolver of rooms: every room path is built here, for the caller asking. A room is a
/// folder of the vault, so the floor of `rooms/<name>` is the floor any folder has, read once from
/// the index the first time a caller that is not the person needs it.
pub struct Rooms<'a> {
    pub(crate) vault: &'a Vault,
    pub(crate) data: &'a Path,
    asker: &'a Asker,
    floors: OnceCell<Vec<InForce>>,
}

impl<'a> Rooms<'a> {
    pub fn new(vault: &'a Vault, data: &'a Path, asker: &'a Asker) -> Rooms<'a> {
        Rooms {
            vault,
            data,
            asker,
            floors: OnceCell::new(),
        }
    }

    /// The rooms as the person at a terminal, or the daemon, sees them.
    pub fn person(vault: &'a Vault, data: &'a Path) -> Rooms<'a> {
        Rooms::new(vault, data, &PERSON)
    }

    pub(crate) fn asker(&self) -> &Asker {
        self.asker
    }

    /// The floors in force. A caller that cannot be told them cannot be told a room.
    fn floors(&self) -> anyhow::Result<&[InForce]> {
        if self.floors.get().is_none() {
            let in_force = Index::open(self.data)?.floors_in_force()?;
            let _ = self.floors.set(in_force);
        }
        Ok(self.floors.get().map_or(&[], Vec::as_slice))
    }

    /// The floor of the room `name`, where it is: the open floor for the person before any index
    /// has recorded one.
    pub(crate) fn floor(&self, name: &str) -> anyhow::Result<Floor> {
        let rel = rel_key(&Place::open(name).dir());
        match self.floors() {
            Ok(floors) => Ok(floor_among(floors, &rel)),
            Err(_) if self.asker.is_person() => Ok(Floor::open()),
            Err(e) => Err(e),
        }
    }

    /// Where the caller reaches the room `name`: the real room when it meets the room's floor,
    /// else its own shadow of it.
    pub(crate) fn place(&self, name: &str) -> anyhow::Result<Place> {
        check_room(name)?;
        if self.asker.is_person() || self.asker.meets(&self.floor(name)?) {
            return Ok(Place::open(name));
        }
        Ok(Place {
            name: name.to_string(),
            held: Some(digest_of(self.asker)),
        })
    }

    /// The room a reader's files are keyed by, when the caller reaches it: a real room it meets
    /// the floor of, or a shadow of its own.
    pub(crate) fn place_of_key(&self, key: &str) -> Option<Place> {
        match key.strip_prefix(HELD) {
            Some(rest) => {
                let (digest, name) = rest.strip_prefix('/')?.split_once('/')?;
                (!self.asker.is_person()
                    && digest == digest_of(self.asker)
                    && check_room(name).is_ok())
                .then(|| Place {
                    name: name.to_string(),
                    held: Some(digest.to_string()),
                })
            }
            None => self.place(key).ok().filter(|p| !p.is_held()),
        }
    }

    /// The posts of `place` the caller is shown, by file name, in posting order: every read of a
    /// room for a caller lists them through here.
    pub(crate) fn posts(&self, place: &Place) -> anyhow::Result<Vec<String>> {
        let names = post_names(self.vault, place)?;
        self.screen()?.shown(place, names)
    }

    /// What leaves out of a listing each post stamped above the caller. Taken once the folder is
    /// listed: a stamp is recorded before its file is made, so no file listed can be waiting for
    /// its one. The person is shown every post, and needs no index for it.
    fn screen(&self) -> anyhow::Result<Screen> {
        if self.asker.is_person() {
            return Ok(Screen(None));
        }
        let index = Index::open(self.data)?;
        self.asker.apply(&index)?;
        Ok(Screen(Some(index)))
    }

    /// The names of the folders in `dir` under the vault that are room names.
    fn folders_in(&self, dir: &Path) -> anyhow::Result<Vec<String>> {
        let entries = match fs::read_dir(self.vault.root.join(dir)) {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", rel_key(dir))),
        };
        let mut names = Vec::new();
        for e in entries {
            let e = e?;
            if let Ok(name) = e.file_name().into_string()
                && check_room(&name).is_ok()
                && is_folder(&e.path())
            {
                names.push(name);
            }
        }
        Ok(names)
    }

    /// Every room the caller reaches that is there, once, by name: the real rooms it meets the
    /// floor of, and its own shadows of those it does not.
    fn places(&self) -> anyhow::Result<Vec<Place>> {
        refuse_link(self.vault, Path::new(ROOMS))?;
        let mut names = self.folders_in(Path::new(ROOMS))?;
        if !self.asker.is_person() {
            let held = Path::new(ROOMS).join(HELD).join(digest_of(self.asker));
            // A caller's own folder of shadows is as much a room's folder as the rooms one.
            for dir in held
                .ancestors()
                .filter(|a| a.starts_with(Path::new(ROOMS).join(HELD)))
            {
                anyhow::ensure!(
                    !is_link(&self.vault.root.join(dir)),
                    "{ROOMS} is a link; brain reads rooms only where they live"
                );
            }
            names.extend(self.folders_in(&held)?);
        }
        names.sort();
        names.dedup();
        let mut out = Vec::new();
        for name in names {
            let place = self.place(&name)?;
            if is_folder(&self.vault.root.join(place.dir())) {
                out.push(place);
            }
        }
        Ok(out)
    }
}

struct Screen(Option<Index>);

impl Screen {
    fn shown(&self, place: &Place, names: Vec<String>) -> anyhow::Result<Vec<String>> {
        let Some(index) = &self.0 else {
            return Ok(names);
        };
        let dir = place.dir();
        let mut shown = Vec::new();
        for name in names {
            if !index.mark_hides(&rel_key(&dir.join(&name)))? {
                shown.push(name);
            }
        }
        Ok(shown)
    }
}

/// A post just written: its vault path, id and title, the rooms a copy went to for an addressee
/// who reads elsewhere, and each copy that could not be made, with why.
pub struct Posted {
    pub rel: String,
    pub id: uuid::Uuid,
    pub title: String,
    pub copies: Vec<String>,
    pub failed: Vec<(String, String)>,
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

/// Writes `text` as a post by `author` into `room`, and a copy of it into the room each
/// addressee reads when that is not `room` (see `asks`). An addressee that has read nothing for
/// `asks::LIVE` refuses the whole post before anything is written: nobody would see it. A copy
/// that cannot be made leaves the post posted and is named in `failed`, so a retry never posts
/// twice. A post goes where the caller reaches the room; a copy goes only to a room whose floor is
/// no lower than the room's own, so a post never reaches a reader the room was closed to.
#[allow(clippy::too_many_arguments)]
pub fn post(
    rooms: &Rooms,
    room: &str,
    author: &str,
    me: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
    kind: Option<Kind>,
) -> anyhow::Result<Posted> {
    // A post that could never be written is refused as such, before anyone is looked up.
    check_room(room)?;
    check_name(author)?;
    // A session that signs as its owner is how one command forges the owner.
    anyhow::ensure!(
        crate::push::session().is_none() || seen_as(author) != seen_as(me),
        "a session cannot post as {me}; pass --as <lane name>"
    );
    let here = rooms.place(room)?;
    let mut homes: Vec<Place> = Vec::new();
    let names = asks::addressees(text, me);
    let askers = open_askers(rooms, &here, author, me, now);
    // Read once a post, not once an addressee; a post with none reads nothing.
    let readers = (!names.is_empty())
        .then(|| asks::Readers::load(rooms))
        .transpose()?;
    for name in &names {
        // An open asker hears the answer in its own lane room, and is never refused.
        if let Some((_, home)) = askers.iter().find(|(asker, _)| asker == name) {
            if !homes.contains(home) {
                homes.push(home.clone());
            }
            continue;
        }
        let readings = readers
            .as_ref()
            .map(|r| r.of(rooms.data, name))
            .unwrap_or_default();
        if readings.is_empty() || asks::reads(&readings, &here.key()) {
            continue;
        }
        if let Some(last) = asks::last_read(&readings)
            && now.duration_since(last) > asks::LIVE
        {
            let mut seen: Vec<&str> = Vec::new();
            for r in &readings {
                let name = asks::logical(&r.room);
                if asks::reads(&readings, &r.room) && !seen.contains(&name) {
                    seen.push(name);
                }
            }
            anyhow::bail!(
                "{name} has read nothing since {} (it reads {}); nobody would see this",
                last.strftime("%Y-%m-%dT%H:%M:%SZ"),
                seen.join(", ")
            );
        }
        if let Some(home) = rooms.place_of_key(&readings[0].room)
            && !homes.contains(&home)
        {
            homes.push(home);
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
    let own: Vec<(&str, &str)> = kind.map(|k| (Kind::KEY, k.name())).into_iter().collect();
    let hold = Hold::of(rooms.data, rooms.asker())?;
    let mut posted = write(
        rooms.vault,
        &here,
        author,
        now,
        text,
        title,
        &own,
        hold.as_ref(),
    )?;
    let id = posted.id.to_string();
    // What the room is closed to is what a copy of the post may not reach. The shadow of a room
    // is closed to what the real one is.
    // A post a stamped caller wrote is read as at least its tier wherever it lands.
    let closed = rooms.floor(room)?;
    let closed = match &hold {
        Some(hold) => strictest(
            &closed,
            &Floor {
                tier: Some(hold.tier()),
                ..Floor::default()
            },
        ),
        None => closed,
    };
    for home in homes {
        let reach = home.is_held() || no_lower(&rooms.floor(home.name())?, &closed);
        if !reach {
            continue;
        }
        // A room someone removed stays removed.
        let made = if is_folder(&rooms.vault.root.join(home.dir())) {
            write(
                rooms.vault,
                &home,
                author,
                now,
                text,
                Some(&posted.title),
                &[own.as_slice(), &[(COPY_OF, &id), (POSTED_IN, room)]].concat(),
                hold.as_ref(),
            )
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
        } else {
            Err("its room is gone".to_string())
        };
        match made {
            Ok(()) => posted.copies.push(home.name().to_string()),
            Err(why) => posted.failed.push((home.name().to_string(), why)),
        }
    }
    Ok(posted)
}

/// The room a lane named `name` reads: `lane-` and the name with its spaces as dashes.
fn lane_room(name: &str) -> String {
    format!("lane-{}", name.replace(' ', "-"))
}

/// Who asked `author` something in the last `asks::LIVE`, when `room` is `author`'s own lane room:
/// each other author of an original post there whose first line, after an optional `H:MM` or
/// `HH:MM`, is an ask for `author`; with that asker's own lane room, when it exists for this
/// caller. A reply goes there whether or not the asker has read this room since, and with no
/// answered state to track a later post by `author` goes there too.
fn open_askers(
    rooms: &Rooms,
    room: &Place,
    author: &str,
    me: &str,
    now: Timestamp,
) -> Vec<(String, Place)> {
    let author = asks::name(author);
    if room.name() != lane_room(&author) {
        return Vec::new();
    }
    let Ok(posts) = posts_since(rooms, room.name(), now - asks::LIVE) else {
        return Vec::new();
    };
    let mut askers: Vec<(String, Place)> = Vec::new();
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
            && home != room.name()
            && !askers.iter().any(|(a, _)| *a == asker)
            && asks::addressees(ask, me).contains(&author)
            && let Ok(home) = rooms.place(&home)
            && is_folder(&rooms.vault.root.join(home.dir()))
        {
            askers.push((asker, home));
        }
    }
    askers
}

/// Writes one post file, named `<UTC time as YYYYMMDDTHHMMSSZ>-<slug of the title>.md`, then
/// `-1`, `-2` and on, taking the first name no file holds, so two writers in one second never
/// overwrite each other. `extra` adds frontmatter after the post's own keys. The stamp `hold` is
/// of, for a file that carries one, is recorded before the file is made.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write(
    vault: &Vault,
    room: &Place,
    author: &str,
    now: Timestamp,
    text: &str,
    title: Option<&str>,
    extra: &[(&str, &str)],
    hold: Option<&Hold>,
) -> anyhow::Result<Posted> {
    check_room(room.name())?;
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
        ("room", room.name().to_string()),
        ("author", author.to_string()),
        (POSTED, now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()),
        ("title", title.clone()),
        // Until rooms have permissions, a post never reaches colleague search or a sync.
        ("visibility", "private".to_string()),
    ]
    .into_iter()
    .chain(extra.iter().map(|(k, v)| (*k, v.to_string())))
    // From the environment alone: no flag or argument of a caller can set who a post is from,
    // and it is set last so an `extra` key cannot replace it.
    .chain(crate::push::session().map(|s| (SESSION, s)))
    {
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
    let dir = room.dir();
    for n in 0.. {
        let name = match n {
            0 => format!("{base}.md"),
            n => format!("{base}-{n}.md"),
        };
        let rel = dir.join(&name);
        match stamps::create(hold, &vault.root, &rel, note.as_bytes(), Privacy::Normal) {
            Ok(()) => {
                return Ok(Posted {
                    // What a reply says is where the room would be, never where it is kept.
                    rel: rel_key(&room.logical().join(&name)),
                    id,
                    title,
                    copies: Vec::new(),
                    failed: Vec::new(),
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("writing {}", rel_key(&room.logical().join(&name))));
            }
        }
    }
    unreachable!("a name is always free")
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

/// The post file names in `room`, in posting order: plain `.md` files not starting with `.`, so
/// a writer's temporary file is never read half written, and holding no control character, so
/// each is one line of a seen set. A missing room holds none.
fn post_names(vault: &Vault, room: &Place) -> anyhow::Result<Vec<String>> {
    room.refuse_links(vault)?;
    let dir = room.logical();
    let entries = match fs::read_dir(vault.root.join(room.dir())) {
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

pub struct Post {
    pub file: String,
    /// Where the post is in its room, as a reply names it.
    pub rel: String,
    /// Where the file is in the vault: the room's shadow for a caller held out of the room.
    pub(crate) at: PathBuf,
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
fn read_post(vault: &Vault, room: &Place, file: &str) -> Result<Message, String> {
    let text = vault
        .read(&room.dir().join(file))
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
        room: room.name().to_string(),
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
    })
}

/// Where `reader`'s seen set for the room keyed `key` (`Place::key`) lives, under brain's data
/// folder: named by a hash, so any name is a safe file name and two pairs never share a file.
pub(crate) fn seen_file(key: &str, reader: &str) -> PathBuf {
    Path::new(ROOMS).join(reader_key(key, reader))
}

fn reader_key(key: &str, reader: &str) -> String {
    let hash = Sha256::digest(format!("{key}\0{reader}").as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file of one reader of one room's own, under brain's data folder, apart from its seen set
/// so a seen set that cannot be written never stops a reader taking its lock.
pub(crate) fn reader_file(key: &str, reader: &str, kind: &str) -> PathBuf {
    Path::new(READERS).join(format!("{}.{kind}", reader_key(key, reader)))
}

fn lock_file(key: &str, reader: &str) -> PathBuf {
    reader_file(key, reader, "lock")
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
    rooms: &Rooms,
    room: &str,
    reader: &str,
    now: Timestamp,
    keep: impl Fn(&Post) -> bool,
    render: impl FnOnce(&Page) -> (T, usize),
) -> anyhow::Result<T> {
    read_new_stamped(rooms, room, reader, now, true, keep, render)
}

/// `read_new`, stamping the reader only when `stamp` is true, for a caller that stamps the reader
/// some other way. The stamp is a soft liveness mark, so it is replaced without a flush to disk.
pub(crate) fn read_new_stamped<T>(
    rooms: &Rooms,
    room: &str,
    reader: &str,
    now: Timestamp,
    stamp: bool,
    keep: impl Fn(&Post) -> bool,
    render: impl FnOnce(&Page) -> (T, usize),
) -> anyhow::Result<T> {
    check_name(reader)?;
    let (vault, data) = (rooms.vault, rooms.data);
    let here = rooms.place(room)?;
    let key = here.key();
    create_dir_private(data)?;
    let _one_reader = Lock::acquire(&data.join(lock_file(&key, reader)))?;
    if stamp {
        let text = format!("{}\n{key}\n{reader}\n", now.strftime("%Y-%m-%dT%H:%M:%SZ"));
        // A stamp that cannot be written costs only how live this reader looks, never its read.
        let _ = write_atomic_unsynced(
            data,
            &reader_file(&key, reader, "read"),
            text.as_bytes(),
            Privacy::Private,
        );
    }
    let seen = seen_by(data, &key, reader)?;
    let names = rooms.posts(&here)?;
    let page = page_of(vault, &here, &names, |n| seen.contains(n), keep);
    let (out, shown) = render(&page);
    let shown = &page.posts[..shown];
    let files: BTreeSet<&String> = shown.iter().map(|p| &p.file).collect();
    // The seen set is kept to the names in the room, those this caller is not shown included:
    // another may read under the same name.
    save_seen(
        data,
        &key,
        reader,
        &post_names(vault, &here)?,
        &seen,
        &files,
    )?;
    slips::read_by(data, reader, shown);
    Ok(out)
}

/// The page `read_new` would give `reader`, less the files `passed` names, read without a trace:
/// no lock, no stamp, nothing marked seen and no ask counted as shown.
pub(crate) fn peek_new(
    rooms: &Rooms,
    room: &str,
    reader: &str,
    passed: impl Fn(&str) -> bool,
    keep: impl Fn(&Post) -> bool,
) -> anyhow::Result<Page> {
    check_name(reader)?;
    let here = rooms.place(room)?;
    let seen = seen_by(rooms.data, &here.key(), reader)?;
    let names = rooms.posts(&here)?;
    let skip = |n: &str| seen.contains(n) || passed(n);
    Ok(page_of(rooms.vault, &here, &names, skip, keep))
}

/// The posts among `names` that `skip` does not name and `keep` wants, oldest first, at most
/// `PAGE`.
fn page_of(
    vault: &Vault,
    room: &Place,
    names: &[String],
    skip: impl Fn(&str) -> bool,
    keep: impl Fn(&Post) -> bool,
) -> Page {
    let mut posts: Vec<Post> = names
        .iter()
        .filter(|n| !skip(n))
        .map(|file| post_of(vault, room, file))
        .filter(|p| keep(p))
        .collect();
    let more = posts.len().saturating_sub(PAGE);
    posts.truncate(PAGE);
    Page { posts, more }
}

fn post_of(vault: &Vault, room: &Place, file: &str) -> Post {
    Post {
        read: read_post(vault, room, file),
        rel: rel_key(&room.logical().join(file)),
        at: room.dir().join(file),
        file: file.to_string(),
    }
}

/// Adds `files` to `reader`'s seen set for `room`, for a reader that renders a page outside the
/// lock: a watch writing to a reader that stops draining must hold up no newer reader.
pub fn mark_seen(rooms: &Rooms, room: &str, reader: &str, files: &[&String]) -> anyhow::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let (vault, data) = (rooms.vault, rooms.data);
    let here = rooms.place(room)?;
    let key = here.key();
    let _one_reader = Lock::acquire(&data.join(lock_file(&key, reader)))?;
    let seen = seen_by(data, &key, reader)?;
    let names = post_names(vault, &here)?;
    save_seen(
        data,
        &key,
        reader,
        &names,
        &seen,
        &files.iter().copied().collect(),
    )
}

pub(crate) fn seen_by(data: &Path, key: &str, reader: &str) -> anyhow::Result<BTreeSet<String>> {
    let at = data.join(seen_file(key, reader));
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
    key: &str,
    reader: &str,
    names: &[String],
    seen: &BTreeSet<String>,
    shown: &BTreeSet<&String>,
) -> anyhow::Result<()> {
    if shown.is_empty() {
        return Ok(());
    }
    let rel = seen_file(key, reader);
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
pub(crate) fn posts_since(rooms: &Rooms, room: &str, from: Timestamp) -> anyhow::Result<Vec<Post>> {
    let from = from.strftime("%Y%m%dT%H%M%SZ").to_string();
    let here = rooms.place(room)?;
    Ok(rooms
        .posts(&here)?
        .into_iter()
        .filter(|n| n.get(..16).is_some_and(|t| t >= from.as_str()))
        .map(|file| post_of(rooms.vault, &here, &file))
        .collect())
}

/// The last `last` posts in `room`, oldest of them first, whoever has been shown them: no
/// reader's seen set is read or written, so a read takes nothing from `new`.
pub fn read_last(rooms: &Rooms, room: &str, last: usize) -> anyhow::Result<Page> {
    anyhow::ensure!(
        (1..=PAGE).contains(&last),
        "last is a number of posts, 1 to {PAGE}"
    );
    let here = rooms.place(room)?;
    let names = rooms.posts(&here)?;
    let more = names.len().saturating_sub(last);
    let posts = names
        .iter()
        .skip(more)
        .map(|file| post_of(rooms.vault, &here, file))
        .collect();
    Ok(Page { posts, more })
}

pub struct RoomInfo {
    pub name: String,
    /// What a reader's files for it are keyed by (`Place::key`).
    pub key: String,
    /// How many posts it holds and the newest one's time (RFC 3339, read from its file name),
    /// or why its folder cannot be read.
    pub posts: Result<(usize, Option<String>), String>,
}

/// When a post named `20261126T080000Z-...` was posted.
pub(crate) fn posted_at(file: &str) -> Option<Timestamp> {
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

/// Every post of every real room, for the daemon: it works for the person, who is held out of no
/// room.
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
        let room = Place::open(&room);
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

/// Every room the caller reaches, by name; a folder whose name is not a room name is not a room,
/// and a room whose every post is kept from the caller is as one nobody made: its name alone
/// would tell of them.
pub fn list(rooms: &Rooms) -> anyhow::Result<Vec<RoomInfo>> {
    let listed: Vec<_> = rooms
        .places()?
        .into_iter()
        .map(|place| {
            let names = post_names(rooms.vault, &place);
            (place, names)
        })
        .collect();
    // One screen for every room, taken once all are listed.
    let screen = rooms.screen()?;
    let info = |(place, names): (Place, anyhow::Result<Vec<String>>)| {
        let held = names.as_ref().map_or(0, Vec::len);
        let posts = names
            .and_then(|names| screen.shown(&place, names))
            .map(|names| (names.len(), names.last().and_then(|n| time_of(n))))
            .map_err(|e| format!("{e:#}"));
        if held > 0 && matches!(posts, Ok((0, _))) {
            return None;
        }
        Some(RoomInfo {
            name: place.name().to_string(),
            key: place.key(),
            posts,
        })
    };
    Ok(listed.into_iter().filter_map(info).collect())
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::create_new;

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
            &Place::real(room),
            "ana",
            time.parse().unwrap(),
            body,
            None,
            &[],
            None,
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
        let listed: Vec<String> = list(&Rooms::person(&vault, Path::new(".")))
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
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
            &Place::real("bo"),
            "ana",
            at,
            "For bo: yes, ship it.",
            None,
            &of,
            None,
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
            &Place::real("kiln"),
            "brain",
            at,
            "Slip: ana asked bo.",
            None,
            &of,
            None,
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
            &Place::real("r"),
            author,
            AT.parse().unwrap(),
            text,
            None,
            &[],
            None,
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
            &Rooms::person(vault, data),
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

    #[test]
    fn a_tenth_post_in_one_second_sorts_after_the_second() {
        let (_d, v) = vault();
        for name in ["T-x-10.md", "T-x.md", "T-x-2.md"] {
            create_new(
                &v.root,
                &Place::real("r").dir().join(name),
                b"a",
                Privacy::Normal,
            )
            .unwrap();
        }
        assert_eq!(
            post_names(&v, &Place::real("r")).unwrap(),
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
            read_new(
                &Rooms::person(&v, &d),
                "r",
                "one",
                AT.parse().unwrap(),
                keep_all,
                |page| {
                    inside.send(()).unwrap();
                    released.recv().unwrap();
                    ((), page.posts.len())
                },
            )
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
        let room = vault.root.join(Place::real("r").dir());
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
            listed = post_names(&vault, &Place::real("r"));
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
            &Rooms::person(&v, data.path()),
            "r",
            "me",
            AT.parse().unwrap(),
            false,
            keep_all,
            |page| (page.posts.len(), page.posts.len()),
        )
        .unwrap();
        assert_eq!(got, 1);
        assert!(!stamp_path.exists(), "stamp = false must not create .read");
        assert_eq!(seen_by(data.path(), "r", "me").unwrap().len(), 1);

        // Calling with stamp = true writes the exact 3-line stamp format.
        let again = read_new_stamped(
            &Rooms::person(&v, data.path()),
            "r",
            "me",
            AT.parse().unwrap(),
            true,
            keep_all,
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
                &Rooms::person(&v, data.path()),
                "r",
                "me",
                AT.parse().unwrap(),
                stamp,
                keep_all,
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

    fn tool(tier: brain_note::floor::Tier, provider: &str, person: Option<&str>) -> Asker {
        Asker::Tool(brain_note::floor::Caller {
            tier,
            provider: provider.into(),
            person: person.map(str::to_string),
        })
    }

    #[test]
    fn a_shadow_is_kept_apart_from_its_room_and_from_every_other_kind_of_caller() {
        use brain_note::floor::Tier::{Commercial, Consumer};
        let digests: Vec<String> = [
            tool(Consumer, "codex", None),
            tool(Commercial, "codex", None),
            tool(Consumer, "claude", None),
            tool(Consumer, "codex", Some("pat")),
            Asker::Unknown,
        ]
        .iter()
        .map(digest_of)
        .collect();
        for (n, a) in digests.iter().enumerate() {
            assert_eq!(a.len(), 16, "{a}");
            for b in &digests[n + 1..] {
                assert_ne!(a, b);
            }
        }
        let shadow = Place {
            name: "matter-x".into(),
            held: Some(digests[0].clone()),
        };
        let real = Place::real("matter-x");
        assert_eq!(real.key(), "matter-x");
        assert_eq!(shadow.key(), format!(".held/{}/matter-x", digests[0]));
        assert_ne!(
            reader_file(&real.key(), "ana", "read"),
            reader_file(&shadow.key(), "ana", "read")
        );
        assert_eq!(shadow.logical(), real.dir());
    }

    #[test]
    fn a_key_of_another_callers_shadow_is_no_place_for_this_one() {
        use brain_note::floor::Tier::Consumer;
        let (dir, vault) = vault();
        let data = tempfile::tempdir().unwrap();
        let (me, other) = (
            tool(Consumer, "codex", None),
            tool(Consumer, "claude", None),
        );
        let mine = format!(".held/{}/matter-x", digest_of(&me));
        let rooms = Rooms::new(&vault, data.path(), &me);
        assert_eq!(rooms.place_of_key(&mine).unwrap().key(), mine);
        assert!(
            Rooms::new(&vault, data.path(), &other)
                .place_of_key(&mine)
                .is_none()
        );
        assert!(
            Rooms::person(&vault, data.path())
                .place_of_key(&mine)
                .is_none()
        );
        // A key that is not a room name is none either way.
        assert!(
            rooms
                .place_of_key(&format!(".held/{}/../x", digest_of(&me)))
                .is_none()
        );
        drop(dir);
    }
}
