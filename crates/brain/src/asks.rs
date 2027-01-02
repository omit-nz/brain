//! Asks: a room post whose first line opens "For <name>" is addressed to that reader. The address
//! is read from the text, never from a tag, so no session has to remember to mark one.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use brain_note::Vault;
use brain_platform::fs::Lock;
use jiff::{SignedDuration, Timestamp};

use crate::room;

/// A reader's, author's or addressee's name as brain compares them: lowercased, without a
/// leading "the", a trailing " lane", or anything a session adds after its name (a bracketed or
/// bare session id, a parenthesis), so `bo [c4e2a9]` and `The BO` are one name.
pub fn name(raw: &str) -> String {
    let mut n = raw.to_lowercase();
    if let Some(at) = n.find(['(', '[']) {
        n.truncate(at);
    }
    // A bare session id at its end goes, and the marks before it: a last word of six or more hex
    // digits, one a digit.
    let mut n = trimmed(&n);
    if let Some((before, id)) = n.rsplit_once(char::is_whitespace)
        && id.len() >= 6
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && id.bytes().any(|b| b.is_ascii_digit())
    {
        n = trimmed(before);
    }
    let n = n.strip_prefix("the ").unwrap_or(n);
    n.strip_suffix(" lane").unwrap_or(n).trim().to_string()
}

fn trimmed(n: &str) -> &str {
    n.trim_matches(|c: char| c.is_whitespace() || ".,;:-".contains(c))
}

/// A body's first non-empty line, where its address is.
pub fn first_line(body: &str) -> Option<&str> {
    body.lines().map(str::trim).find(|l| !l.is_empty())
}

/// The names a post asks something of: the first half of its `address`. The person's own name,
/// `me`, is never one: they are not a session that can be gone, and asks for them travel through
/// `due`. Whom a post reaches, the copied too, is `recipients`.
pub fn asked(body: &str, me: &str) -> Vec<String> {
    let me = name(me);
    address(body).0.into_iter().filter(|n| *n != me).collect()
}

/// The address's parts, lowercased, as written. The address is the first non-empty line's, after
/// its "For ", up to the first `:` (a clock time's colon not counted), `. ` or " from " (the sender). What
/// a bracket holds is an aside, and names nobody. A copy list behind the sender ("from bo, cc
/// ana") or behind a colon of its own ("cc: ana") is still part of it.
fn parts(body: &str) -> Vec<String> {
    let Some(rest) = first_line(body).and_then(|l| {
        l.get(..4)
            .filter(|f| f.eq_ignore_ascii_case("for "))
            .map(|_| l[4..].to_lowercase())
    }) else {
        return Vec::new();
    };
    // Each aside shrinks to the bracket that opened it, where `name` cuts.
    let mut depth = 0usize;
    let rest: String = rest
        .chars()
        .filter(|c| match c {
            '(' | '[' => {
                depth += 1;
                depth == 1
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                false
            }
            _ => depth == 0,
        })
        .collect();
    items(&addressed(&rest))
        .map(|(_, item)| item.to_string())
        .collect()
}

/// The items of an address, split on `,`, `&` and " and ", each with where it starts.
fn items(list: &str) -> impl Iterator<Item = (usize, &str)> {
    list.split([',', '&'])
        .flat_map(|p| p.split(" and "))
        .map(|item| (item.as_ptr() as usize - list.as_ptr() as usize, item))
}

/// What an item says after its copy marker, "cc" or "copy to", or nothing when it has none.
/// The one spelling of the marker.
fn copied(item: &str) -> Option<&str> {
    fn word<'a>(p: &'a str, w: &str) -> Option<&'a str> {
        p.strip_prefix(w)
            .filter(|rest| {
                rest.chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '-')
            })
            .map(trimmed)
    }
    let p = trimmed(unarticled(item));
    word(p, "cc").or_else(|| word(p, "copy").and_then(|rest| word(rest, "to")))
}

/// What of a "For " line is its address.
fn addressed(rest: &str) -> String {
    // The colon of a clock time closes nothing.
    let digit = |at: usize| rest.as_bytes().get(at).is_some_and(u8::is_ascii_digit);
    let clock = |at: usize| at > 0 && digit(at - 1) && digit(at + 1);
    let stop = |from: usize| {
        let colon = rest[from..]
            .match_indices(':')
            .map(|(at, _)| from + at)
            .find(|at| !clock(*at));
        let full = rest[from..].find(". ").map(|at| from + at);
        colon.into_iter().chain(full).min()
    };
    let mut end = stop(0).unwrap_or(rest.len());
    // "cc:" opens the copy list rather than closing the address.
    let opens = items(&rest[..end])
        .last()
        .and_then(|(_, item)| copied(item))
        == Some("");
    if opens && rest[end..].starts_with(':') {
        end = stop(end + 1).unwrap_or(rest.len());
    }
    let line = &rest[..end];
    let Some((to, sender)) = line.split_once(" from ") else {
        return line.to_string();
    };
    // The first item behind "from" is the sender, whatever it is called.
    match items(sender)
        .skip(1)
        .find(|(_, item)| copied(item).is_some())
    {
        Some((at, _)) => format!("{to},{}", &sender[at..]),
        None => to.to_string(),
    }
}

// An aside before a name leaves its bracket there, with or without a "the" before it, which
// is not where the name is cut.
fn opening(c: char) -> bool {
    c.is_whitespace() || "([".contains(c)
}

fn unarticled(part: &str) -> &str {
    let p = part.trim_start_matches(opening);
    p.strip_prefix("the ")
        .unwrap_or(p)
        .trim_start_matches(opening)
}

fn named(part: &str) -> String {
    name(unarticled(part))
}

fn distinct(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        // What has no letter, such as 14 or 14:00, is nobody's name.
        if n.chars().any(char::is_alphabetic) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Whom a post by `me`'s brain is delivered to: every name its address is for, then every one it
/// copies, each once, with whether it is only copied. The person's own name is never one.
pub fn recipients(body: &str, me: &str) -> Vec<(String, bool)> {
    let me = name(me);
    let (to, cc) = address(body);
    let copied = cc
        .into_iter()
        .filter(|n| !to.contains(n))
        .map(|n| (n, true));
    let asked = to.iter().map(|n| (n.clone(), false));
    asked.chain(copied).filter(|(n, _)| *n != me).collect()
}

/// Whether an address part is for whoever there is, not one reader.
pub fn everyone(n: &str) -> bool {
    matches!(n, "all" | "every" | "everyone" | "everybody")
        || n.starts_with("all ")
        || n.starts_with("every ")
}

/// A body's address split at its first "cc" or "copy to": who it is to, and who is copied.
pub fn address(body: &str) -> (Vec<String>, Vec<String>) {
    // What follows the marker is read before the part is made a name: "lane" after one is the
    // reader of that name, not a trailing word.
    let parts = parts(body);
    let at = parts
        .iter()
        .position(|p| copied(p).is_some())
        .unwrap_or(parts.len());
    let (to, cc) = parts.split_at(at);
    (
        distinct(to.iter().map(|p| named(p))),
        distinct(cc.iter().map(|p| named(copied(p).unwrap_or(p)))),
    )
}

/// How long since its last read a reader still counts as there.
pub const LIVE: SignedDuration = SignedDuration::from_hours(2);

/// One room a reader reads: its name as it read, and when it last read there, unknown for a
/// reader on a brain that kept no stamp.
#[derive(Debug)]
pub struct Reading {
    pub room: String,
    pub reader: String,
    pub last: Option<Timestamp>,
}

/// Every room a reader named `name` (as `name` compares) reads, the most recently read first.
pub fn readers(vault: &Vault, data: &Path, name: &str) -> anyhow::Result<Vec<Reading>> {
    Ok(Readers::load(vault, data)?.of(data, name))
}

/// Every reader's stamps and the rooms there are, read once, for whoever looks up many names: a
/// tick asks for one per ask, and each look would otherwise read every stamp again.
pub struct Readers {
    stamps: Vec<Reading>,
    rooms: Vec<String>,
}

#[cfg(test)]
thread_local! {
    /// Stamp files read on this thread, so a test can count them.
    pub(crate) static STAMP_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Readers {
    /// Stamps are found by one listing of the readers' folder.
    pub fn load(vault: &Vault, data: &Path) -> anyhow::Result<Readers> {
        let dir = data.join(room::READERS);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e.collect::<Result<Vec<_>, _>>()?,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
        };
        let mut stamps = Vec::new();
        for e in entries {
            if e.path().extension().is_none_or(|x| x != "read") {
                continue;
            }
            #[cfg(test)]
            STAMP_READS.with(|n| n.set(n.get() + 1));
            // A stamp half written or damaged only loses this reader one room.
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let mut lines = text.lines();
            let (Some(at), Some(room), Some(reader)) = (lines.next(), lines.next(), lines.next())
            else {
                continue;
            };
            if let Ok(at) = at.parse() {
                stamps.push(Reading {
                    room: room.to_string(),
                    reader: reader.to_string(),
                    last: Some(at),
                });
            }
        }
        let rooms = room::room_names(vault)?;
        Ok(Readers { stamps, rooms })
    }

    /// Whether `name` has read a room or has a lane room of its own.
    pub fn knows(&self, data: &Path, name: &str) -> bool {
        self.rooms.contains(&room::lane_room(&self::name(name))) || !self.of(data, name).is_empty()
    }

    /// The rooms `name` reads, the most recently read first. A reader that left only its lock is
    /// found by hashing `name` itself against each room.
    pub fn of(&self, data: &Path, name: &str) -> Vec<Reading> {
        let want = self::name(name);
        let mut found: Vec<Reading> = self
            .stamps
            .iter()
            .filter(|r| self::name(&r.reader) == want)
            .map(|r| Reading {
                room: r.room.clone(),
                reader: r.reader.clone(),
                last: r.last,
            })
            .collect();
        found.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.room.cmp(&b.room)));
        // A name that kept no stamp read on a brain that wrote none: its rooms are its locks, the
        // most recently locked first, as near as brain can tell when it last read there. A name
        // with a stamp never falls back, so a room whose stamp was pruned is no longer read.
        if !found.is_empty() {
            return found;
        }
        let mut locked = Vec::new();
        for room in &self.rooms {
            let lock = data.join(room::reader_file(room, &want, "lock"));
            if let Ok(m) = std::fs::metadata(&lock) {
                locked.push((m.modified().ok(), room.clone()));
            }
        }
        locked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        found.extend(locked.into_iter().map(|(_, room)| Reading {
            room,
            reader: want.clone(),
            last: None,
        }));
        found
    }
}

/// Drops the stamps last written before `before`, keeping each name's newest, so a name that
/// stopped reading can still be told gone: stamps grow by one a room a session suffix reads, and
/// every addressed post reads them all. Returns how many it dropped.
pub fn prune(vault: &Vault, data: &Path, before: Timestamp) -> anyhow::Result<usize> {
    let readers = Readers::load(vault, data)?;
    let mut newest: std::collections::HashMap<String, Timestamp> = Default::default();
    for r in &readers.stamps {
        let at = newest
            .entry(self::name(&r.reader))
            .or_insert(Timestamp::MIN);
        *at = (*at).max(r.last.unwrap_or(Timestamp::MIN));
    }
    let mut dropped = 0;
    for r in &readers.stamps {
        let last = r.last.unwrap_or(Timestamp::MIN);
        if last >= before || newest.get(&self::name(&r.reader)) == Some(&last) {
            continue;
        }
        // Under the reader's own lock, which a read holds while it stamps: a reader reading now
        // keeps its stamp, and one that read since is seen by reading the stamp again.
        let Some(_reading) =
            Lock::try_acquire(&data.join(room::reader_file(&r.room, &r.reader, "lock")))?
        else {
            continue;
        };
        let path = data.join(room::reader_file(&r.room, &r.reader, "read"));
        let still = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| t.lines().next().and_then(|at| at.parse::<Timestamp>().ok()));
        if still.is_some_and(|at| at < before) {
            brain_platform::fs::remove(&path)?;
            dropped += 1;
        }
    }
    Ok(dropped)
}

/// When a reader last read any room, if any of its rooms kept a stamp.
pub fn last_read(readings: &[Reading]) -> Option<Timestamp> {
    readings.iter().filter_map(|r| r.last).max()
}

/// Whether a reader reads `room` now: it read there within `LIVE` of its last read anywhere, so
/// a room it read once and left is not one it reads. A reader that kept no stamp reads every room
/// it has a lock in.
pub fn reads(readings: &[Reading], room: &str) -> bool {
    let newest = last_read(readings);
    readings.iter().any(|r| {
        r.room == room
            && match (r.last, newest) {
                (Some(at), Some(newest)) => newest.duration_since(at) <= LIVE,
                _ => true,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    /// A post to a name asks who reads what on every send, and a room can hold thousands of
    /// posts: only the rooms' names are needed, so none is listed.
    #[test]
    fn who_reads_what_is_loaded_without_listing_a_room() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        create_dir_private(&vault.root.join("rooms/kiln")).unwrap();
        let post = Path::new("rooms/kiln/20260101T000000Z-x.md");
        write_atomic(&vault.root, post, b"x", Privacy::Private).unwrap();
        room::LISTINGS.with(|n| n.set(0));
        let readers = Readers::load(&vault, data.path()).unwrap();
        assert_eq!(room::LISTINGS.with(|n| n.get()), 0);
        assert_eq!(readers.rooms, ["kiln"]);
    }

    #[test]
    fn a_time_in_front_of_an_ask_is_no_address() {
        assert!(asked("19:21 For bo: x", "riley").is_empty());
    }

    #[test]
    fn an_ask_names_its_addressee() {
        assert_eq!(
            asked(
                "For ana, from bo: next job, the spring catalogue laid out for print.",
                ""
            ),
            ["ana"]
        );
    }

    #[test]
    fn a_bare_id_goes_after_any_space_and_takes_the_marks_before_it() {
        for raw in ["bo - c4e2a9", "bo. c4e2a9", "bo\u{a0}c4e2a9", "Bo\tc4e2a9"] {
            assert_eq!(name(raw), "bo", "{raw:?}");
        }
    }

    #[test]
    fn addresses_drop_suffixes_and_punctuation() {
        for (body, want) in [
            ("For bo [c4e2a9]: x", "bo"),
            ("For the ana. two things", "ana"),
            ("For the ana.", "ana"),
            ("For kiln review 0a1b2c3d: x", "kiln review"),
            ("For the facade team: x", "facade team"),
            ("For brain facade: x", "brain facade"),
            ("For the ana (from the review, x): y", "ana"),
            ("For the kiln lane. x", "kiln"),
        ] {
            assert_eq!(asked(body, ""), [want], "{body}");
        }
    }

    #[test]
    fn a_joint_address_names_each() {
        assert_eq!(asked("For ana and the bo: x", ""), ["ana", "bo"]);
        assert_eq!(asked("For bo and bo: x", ""), ["bo"]);
        assert_eq!(asked("For ana and Riley: x", "riley [c4e2a9]"), ["ana"]);
    }

    #[test]
    fn a_list_names_every_one_up_to_the_sender() {
        for body in [
            "For ana, bo and carol:",
            "For ana, bo, and carol: x",
            "For ana (the draft, then dan), bo and carol: x",
            "For ana, bo and carol, from dan and eve: x",
            "For ana, bo and carol from dan and eve. x",
            "For ana, bo & carol: x",
            "For ana & bo, & carol: x",
            "For (urgent) ana, [re the draft] bo and carol: x",
            "For the (new) ana, bo and the [c] (new) carol: x",
        ] {
            assert_eq!(asked(body, ""), ["ana", "bo", "carol"], "{body}");
        }
        // Words after a comma are candidates too: one nobody reads is no address.
        assert_eq!(asked("For the kiln lane, ship it", ""), ["kiln", "ship it"]);
    }

    #[test]
    fn only_the_first_line_opening_for_is_an_address() {
        assert_eq!(asked("\n\nfor bo: x", ""), ["bo"]);
        assert!(asked("Hello, for bo", "").is_empty());
        assert!(asked("Format: x", "").is_empty());
        assert!(asked("Fore bo: x", "").is_empty());
        assert!(asked("x\nFor bo: y", "").is_empty());
    }

    fn ts(t: &str) -> Timestamp {
        t.parse().unwrap()
    }

    fn read(vault: &Vault, data: &Path, room: &str, reader: &str, at: &str) {
        crate::room::read_new(
            vault,
            data,
            room,
            reader,
            ts(at),
            crate::room::keep_all,
            |_| ((), 0),
        )
        .unwrap();
    }

    #[test]
    fn a_read_stamps_the_reader_newest_room_first() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        read(
            &vault,
            data.path(),
            "lane-bo",
            "bo [c4e2a9]",
            "2026-12-06T04:44:29Z",
        );
        read(
            &vault,
            data.path(),
            "inbox",
            "The BO",
            "2026-12-06T04:52:36Z",
        );
        read(
            &vault,
            data.path(),
            "lane-other",
            "other",
            "2026-12-06T05:52:36Z",
        );
        let found = readers(&vault, data.path(), "bo").unwrap();
        let got: Vec<(&str, &str, Option<Timestamp>)> = found
            .iter()
            .map(|r| (r.room.as_str(), r.reader.as_str(), r.last))
            .collect();
        assert_eq!(
            got,
            [
                ("inbox", "The BO", Some(ts("2026-12-06T04:52:36Z"))),
                ("lane-bo", "bo [c4e2a9]", Some(ts("2026-12-06T04:44:29Z"))),
            ]
        );
        assert_eq!(last_read(&found), Some(ts("2026-12-06T04:52:36Z")));
    }

    #[test]
    fn an_addressed_post_reads_each_stamp_once_and_a_prune_bounds_them() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        read(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:00:00Z",
        );
        read(&vault, data.path(), "lane-bo", "bo", "2026-12-06T04:00:00Z");
        // Ten earlier sessions of bo, each in a room of its own a fortnight back.
        for n in 0..10 {
            let (room, reader) = (format!("old-{n}"), format!("bo [{n:06x}]"));
            read(&vault, data.path(), &room, &reader, "2026-11-22T04:00:00Z");
        }
        let now = ts("2026-12-06T04:30:00Z");
        assert_eq!(
            prune(
                &vault,
                data.path(),
                now - SignedDuration::from_hours(7 * 24)
            )
            .unwrap(),
            10
        );
        STAMP_READS.with(|n| n.set(0));
        room::post(
            &vault,
            data.path(),
            &Default::default(),
            "inbox",
            "cy",
            "",
            now,
            "For ana and bo: x",
            None,
            None,
            None,
            room::By::Agent,
        )
        .unwrap();
        assert_eq!(STAMP_READS.with(|n| n.get()), 2);
    }

    #[test]
    fn a_room_whose_stamp_was_pruned_is_no_longer_read() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        for room in ["lane-ana", "lane-bo"] {
            crate::room::write(
                &vault,
                &Default::default(),
                room,
                "x",
                ts("2026-11-06T04:00:00Z"),
                "up",
                None,
                &[],
            )
            .unwrap();
        }
        read(
            &vault,
            data.path(),
            "lane-bo",
            "ana",
            "2026-11-06T04:00:00Z",
        );
        read(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:00:00Z",
        );
        let week = SignedDuration::from_hours(7 * 24);
        assert_eq!(
            prune(&vault, data.path(), ts("2026-12-06T04:30:00Z") - week).unwrap(),
            1
        );
        let rooms: Vec<String> = readers(&vault, data.path(), "ana")
            .unwrap()
            .into_iter()
            .map(|r| r.room)
            .collect();
        assert_eq!(rooms, ["lane-ana"]);
    }

    #[test]
    fn a_prune_leaves_the_stamp_of_a_reader_reading_now() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        read(
            &vault,
            data.path(),
            "lane-bo",
            "ana",
            "2026-11-06T04:00:00Z",
        );
        read(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:00:00Z",
        );
        let lock = data
            .path()
            .join(room::reader_file("lane-bo", "ana", "lock"));
        let _reading = Lock::acquire(&lock).unwrap();
        let week = SignedDuration::from_hours(7 * 24);
        assert_eq!(
            prune(&vault, data.path(), ts("2026-12-06T04:30:00Z") - week).unwrap(),
            0
        );
        assert!(
            data.path()
                .join(room::reader_file("lane-bo", "ana", "read"))
                .exists()
        );
    }

    #[test]
    fn a_reader_with_only_a_lock_is_known_but_never_timed() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        crate::room::write(
            &vault,
            &Default::default(),
            "lane-bo",
            "x",
            ts("2026-12-06T03:52:36Z"),
            "hi",
            None,
            &[],
        )
        .unwrap();
        // What a 0.8.0 reader leaves: its lock, no stamp.
        write_atomic(
            data.path(),
            &crate::room::reader_file("lane-bo", "bo", "lock"),
            b"",
            Privacy::Private,
        )
        .unwrap();
        let found = readers(&vault, data.path(), "bo").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].room.as_str(), found[0].last), ("lane-bo", None));
        assert_eq!(last_read(&found), None);
        assert!(readers(&vault, data.path(), "nobody").unwrap().is_empty());
    }

    #[test]
    fn an_unstamped_reader_calls_its_last_locked_room_home() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        for room in ["a-room", "b-room"] {
            crate::room::write(
                &vault,
                &Default::default(),
                room,
                "x",
                ts("2026-12-06T03:52:36Z"),
                "hi",
                None,
                &[],
            )
            .unwrap();
        }
        for room in ["a-room", "b-room"] {
            std::thread::sleep(std::time::Duration::from_millis(50));
            write_atomic(
                data.path(),
                &crate::room::reader_file(room, "bo", "lock"),
                b"",
                Privacy::Private,
            )
            .unwrap();
        }
        let rooms: Vec<String> = readers(&vault, data.path(), "bo")
            .unwrap()
            .into_iter()
            .map(|r| r.room)
            .collect();
        assert_eq!(rooms, ["b-room", "a-room"]);
    }

    #[test]
    fn a_stamp_that_cannot_be_written_never_stops_a_read() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        create_dir_private(
            &data
                .path()
                .join(crate::room::reader_file("r", "bo", "read")),
        )
        .unwrap();
        read(&vault, data.path(), "r", "bo", "2026-12-06T04:44:29Z");
    }

    #[test]
    fn authors_normalise_the_same() {
        assert_eq!(name("bo [c4e2a9]"), name("The BO"));
        assert_eq!(name("ana"), "ana");
    }

    #[test]
    fn a_name_is_known_by_its_lane_room_or_a_room_it_read() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        create_dir_private(&vault.root.join("rooms/lane-kiln-desk")).unwrap();
        create_dir_private(&data.path().join(room::READERS)).unwrap();
        write_atomic(
            data.path(),
            &room::reader_file("squads", "carol", "read"),
            b"2026-11-26T08:00:00Z\nsquads\ncarol",
            Privacy::Private,
        )
        .unwrap();
        let readers = Readers::load(&vault, data.path()).unwrap();
        for known in ["kiln desk", "carol"] {
            assert!(readers.knows(data.path(), known), "{known}");
        }
        assert!(!readers.knows(data.path(), "now"));
    }

    #[test]
    fn recipients_are_the_asked_then_the_copied_each_once() {
        let got = |body| recipients(body, "riley [c4e2a9]");
        let (to, cc) = (
            |n: &str| (n.to_string(), false),
            |n: &str| (n.to_string(), true),
        );
        assert_eq!(
            got("For ana, bo, cc ana, cy: x"),
            [to("ana"), to("bo"), cc("cy")]
        );
        assert_eq!(got("For Riley, ana, cc riley: x"), [to("ana")]);
        assert_eq!(
            got("For ana, copy to the bo lane: x"),
            [to("ana"), cc("bo")]
        );
        assert_eq!(got("For cc ana, bo: x"), [cc("ana"), cc("bo")]);
    }

    #[test]
    fn every_way_a_header_copies_is_read_and_nothing_else_is() {
        let ana: &[&str] = &["ana"];
        let both: &[&str] = &["ana", "cy"];
        for (body, cc) in [
            ("For bo, cc ana: x", ana),
            ("For bo, copy to the ana lane: x", ana),
            ("For bo & cc ana: x", ana),
            ("For bo and cc ana: x", ana),
            ("For bo,cc ana", ana),
            // Its own colon.
            ("For bo, cc: ana", ana),
            ("For bo, cc: ana, cy", both),
            ("For bo, cc: ana.", ana),
            ("For bo,cc: ana: x", ana),
            ("For bo, copy to: ana: x", ana),
            ("For bo, cc: ana, from dan: x", ana),
            // Behind the sender.
            ("For bo, from dan, cc ana: x", ana),
            ("For bo from dan and eve, copy to ana. x", ana),
            ("For bo, from dan & cc ana: x", ana),
            ("For bo, from dan and cc ana, cy: x", both),
            ("For bo, from dan, cc: ana: x", ana),
            // A clock time closes nothing and names nobody.
            ("For bo, from dan, 14:00, cc ana: x", ana),
            ("For bo, from dan 14:00, cc ana: x", ana),
            ("For bo, from dan 14:00, cc ana, cy: x", both),
            ("For bo, cc ana, 14:00: x", ana),
            ("For bo, cc ana, 14: x", ana),
            // A colon with a digit on one side alone is no clock time.
            ("For bo, cc ana:2 failing, cy", ana),
            ("For bo ,  cc :  ana", ana),
            ("For bo, from dan,  copy  to  ana: x", ana),
            // No copy.
            ("For bo: cc ana", &[]),
            ("For bo. cc ana", &[]),
            ("For bo, cc", &[]),
            ("For bo, cc:", &[]),
            ("For bo and cc:", &[]),
            ("For bo, cc: from dan: x", &[]),
            ("For bo from dan, ccing you later: x", &[]),
            ("For bo from dan, cc-list attached: x", &[]),
            ("For bo from the cc lane: x", &[]),
            ("For bo, from dan, cc-desk: x", &[]),
            ("For bo, from dan, cco: x", &[]),
            ("For bo, from dan, copy tool: x", &[]),
            ("For bo, from dan & cco and cc-desk: x", &[]),
        ] {
            let (to, got) = address(body);
            assert_eq!(got, cc, "{body}");
            assert_eq!(to, ["bo"], "{body}");
        }
    }

    #[test]
    fn a_header_that_only_copies_asks_nobody() {
        for body in ["For cc: bo:", "For cc: bo", "For cc bo: x"] {
            assert_eq!(address(body), (vec![], vec!["bo".into()]), "{body}");
        }
    }

    #[test]
    fn address_splits_off_cc() {
        let body = "For ana, cc the bo, carol: x";
        assert_eq!(
            address(body),
            (vec!["ana".into()], vec!["bo".into(), "carol".into()])
        );
        assert_eq!(asked(body, ""), ["ana"]);
        assert_eq!(address("For ana, copy to bo: x").1, ["bo"]);
        assert_eq!(address("For ana, cc bo, cc carol: x").1, ["bo", "carol"]);
        assert_eq!(
            address("For ana, copy to, bo: x"),
            (vec!["ana".into()], vec!["bo".into()])
        );
        assert_eq!(address("For ana and cc:").1, Vec::<String>::new());
        assert_eq!(
            address("For ana, cc, bo: x"),
            (vec!["ana".into()], vec!["bo".into()])
        );
        // A reader named "lane" is not the " lane" a name may trail.
        for body in [
            "For ana, cc lane: x",
            "For ana, copy to lane: x",
            "For ana, cc the lane: x",
            "For ana, copy to the lane: x",
            "For ana, cc  lane: x",
            "For ana, cc the  lane: x",
            "For ana, cc  the lane: x",
            "For ana, copy  to  lane: x",
        ] {
            assert_eq!(
                address(body),
                (vec!["ana".into()], vec!["lane".into()]),
                "{body}"
            );
        }
        // "cc" is a name like any other until it marks a copy.
        assert_eq!(name("the CC lane"), "cc");
        assert_eq!(name("copy to lane"), "copy to");
        assert_eq!(address("For copy desk: x").0, ["copy desk"]);
        assert_eq!(address("For cc-desk: x").0, ["cc-desk"]);
        assert_eq!(address("hello"), (Vec::new(), Vec::new()));
        assert_eq!(address("For : x"), (Vec::new(), Vec::new()));
    }

    #[test]
    fn an_empty_read_stamp_is_skipped() {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        read(&vault, data.path(), "other", "bo", "2026-12-06T04:44:29Z");
        write_atomic(
            data.path(),
            &crate::room::reader_file("r", "bo", "read"),
            b"",
            Privacy::Private,
        )
        .unwrap();
        let found = readers(&vault, data.path(), "bo").unwrap();
        let rooms: Vec<&str> = found.iter().map(|r| r.room.as_str()).collect();
        assert_eq!(rooms, ["other"]);
    }
}
