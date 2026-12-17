//! Slips: an ask its addressee was never shown. brain finds them itself from the rooms and each
//! reader's seen set, so no session has to remember to check that an ask reached anyone.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use brain_index::activity::{Activity, NewSlip, Slip, readable};
use brain_index::store::Updating;
use brain_index::{Asker, Index};
use brain_note::Vault;
use brain_note::floor::{Floor, no_lower, strictest};
use brain_platform::fs::Lock;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::asks;
use crate::config::Config;
use crate::room::{self, Rooms};
use crate::stamps::Hold;

/// How long an ask may go unshown before it is a slip.
pub const SLIP_AFTER: SignedDuration = SignedDuration::from_hours(2);
/// How long a shown ask may go with no word from its addressee before it is kept as a shadow
/// slip, counted and never posted.
pub const UNANSWERED_AFTER: SignedDuration = SignedDuration::from_hours(12);
/// The kinds of slip: not shown after `SLIP_AFTER`, shown and not answered after
/// `UNANSWERED_AFTER`, and told to brain by a session.
pub const UNSHOWN: &str = "unshown";
pub const UNANSWERED: &str = "unanswered";
pub const REPORTED: &str = "reported";
/// How far back a tick looks for asks.
pub const WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);
/// How often the daemon ticks.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// The most slips one tick posts; the rest wait for the next.
pub const MOST_POSTED: usize = 10;
/// Held across a whole tick, so two never run at once.
const LOCK: &str = "slips.lock";

/// A slip found and not yet kept.
#[derive(Debug, PartialEq)]
pub struct Due {
    /// `unshown` or `unanswered`.
    pub kind: &'static str,
    pub ask: String,
    pub room: String,
    pub asker: String,
    pub owes: String,
    pub asked_at: Timestamp,
    pub title: String,
    pub rel: String,
}

/// Every ask posted from `since` (and within `WINDOW` of `now`) that is a slip at `now`: one its
/// addressee was not shown, in its room or as brain's copy, `SLIP_AFTER` after it was posted;
/// or one shown with no post from its addressee in any room `UNANSWERED_AFTER` after it. With
/// them, what is now known shown: what `kept` gave and what this look adds.
pub fn due(
    rooms: &Rooms,
    readers: &asks::Readers,
    me: &str,
    now: Timestamp,
    since: Timestamp,
    kept: impl FnOnce() -> anyhow::Result<Shown>,
) -> anyhow::Result<(Vec<Due>, Shown)> {
    let (data, from) = (rooms.data, since.max(now - WINDOW));
    // Every post in the window: (time, room, post), oldest first.
    let mut posts = Vec::new();
    for r in room::list(rooms)? {
        for p in posts_in(rooms, &r.name, from).into_iter().flatten() {
            let Some(at) = room::posted_at(&p.file) else {
                continue;
            };
            if let Ok(m) = p.read {
                posts.push((at, r.name.clone(), p.file, p.rel, m));
            }
        }
    }
    posts.sort_by_key(|p| p.0);
    // Asked for only once the posts are listed: a copy already gone from that list had its read
    // kept before it went.
    let mut known = kept()?;
    // Each seen set is read once a tick, however many asks look in it.
    let mut seen = HashMap::new();
    let mut out = Vec::new();
    for (at, room_name, file, rel, m) in &posts {
        // A post with no id (written by hand) cannot be told apart from another: no ask.
        if m.id.is_empty() || m.copy_of.is_some() {
            continue;
        }
        for owes in asks::addressees(&m.body, me) {
            // A handoff to the author's own name: its successor reads as the author does, so
            // brain cannot say it was not shown. It is delivered, and never raised.
            if owes == asks::name(&m.author) {
                continue;
            }
            let readings = readers.of(data, &owes);
            if readings.is_empty() {
                continue;
            }
            // The ask itself, and each copy brain made of it.
            let mut delivered = vec![(room_name.as_str(), file.as_str())];
            delivered.extend(
                posts
                    .iter()
                    .filter(|p| p.4.copy_of.as_deref() == Some(m.id.as_str()))
                    .map(|p| (p.1.as_str(), p.2.as_str())),
            );
            // Once seen shown, never worked out again: a copy deleted, moved or locked since says
            // nothing about what its reader was shown. Looked at from the first tick, so before
            // anything is likely to have happened to it.
            let key = (m.id.clone(), owes.clone());
            let (mut seen_shown, mut unread) = (known.contains_key(&key), false);
            for (r, f) in &delivered {
                for reading in &readings {
                    let at = (r.to_string(), reading.reader.clone());
                    let seen = seen.entry(at).or_insert_with(|| {
                        room::seen_by(data, r, &reading.reader)
                            .map_err(|e| eprintln!("unread asks: {e:#}"))
                            .ok()
                    });
                    match seen {
                        Some(s) => seen_shown |= s.contains(*f),
                        None => unread = true,
                    }
                }
            }
            // The addressee's own words after the ask, addressed `to` the asker or to anyone. A
            // slip is brain's own writing, no reply from a session named `brain`, and a copy
            // repeats a post, not new words. The person counts as an addressee here: an answer to
            // them is still an answer.
            let asker = asks::name(&m.author);
            let replied = |to: Option<&str>| {
                posts.iter().any(|p| {
                    p.0 > *at
                        && p.4.slip_of.is_none()
                        && p.4.copy_of.is_none()
                        && asks::name(&p.4.author) == owes
                        && to.is_none_or(|t| asks::addressees(&p.4.body, "").iter().any(|n| n == t))
                })
            };
            // An answer to the asker read the ask, whatever its seen set holds, wherever it was
            // posted: the address says whom it answers, as it says whom an ask is for.
            seen_shown = seen_shown || replied(Some(&asker));
            if seen_shown {
                known.insert(key, *at);
            }
            if now.duration_since(*at) < SLIP_AFTER {
                continue;
            }
            // A seen set that cannot be read counts as shown, for this tick only: a slip is
            // raised on what brain knows, never on a read that failed.
            let shown = seen_shown || unread;
            let kind = if !shown {
                UNSHOWN
            } else if seen_shown && now.duration_since(*at) >= UNANSWERED_AFTER && !replied(None) {
                UNANSWERED
            } else {
                continue;
            };
            out.push(Due {
                kind,
                ask: m.id.clone(),
                room: room_name.clone(),
                asker: m.author.clone(),
                owes,
                asked_at: *at,
                title: m.title.clone(),
                rel: rel.clone(),
            });
        }
    }
    Ok((out, known))
}

/// Each ask and name it owes that was seen shown, with when it was asked.
pub type Shown = HashMap<(String, String), Timestamp>;

/// The ask `p` puts to `reader`, as `Shown` keeps it; a copy stands for its original.
pub(crate) fn asked_of(p: &room::Post, reader: &str) -> Option<((String, String), Timestamp)> {
    let m = p.read.as_ref().ok()?;
    let owes = asks::name(reader);
    let ask = m.copy_of.as_ref().unwrap_or(&m.id);
    if ask.is_empty() || !asks::addressees(&m.body, "").contains(&owes) {
        return None;
    }
    Some(((ask.clone(), owes), room::posted_at(&p.file)?))
}

/// Keeps the asks for `reader` among posts just shown to it.
pub(crate) fn read_by(data: &Path, reader: &str, posts: &[room::Post]) {
    keep_asked(data, posts.iter().filter_map(|p| asked_of(p, reader)));
}

/// Keeps what a reader was just shown, at the read, so what happens to a copy before the next
/// tick says nothing. One that cannot be kept is said, and left to the tick's look at the seen
/// set.
pub(crate) fn keep_asked(data: &Path, asked: impl Iterator<Item = ((String, String), Timestamp)>) {
    let asked: Shown = asked.collect();
    if asked.is_empty() {
        return;
    }
    // Nothing is dropped here: only the tick forgets.
    if let Err(e) = Activity::open(data).and_then(|a| a.keep_shown(&asked, Timestamp::MIN)) {
        eprintln!("unread asks: what was shown is not kept: {e:#}");
    }
}

/// The posts of `room` from `from`, or none for a room that cannot be read, which is said: it
/// costs its own asks, never every slip.
fn posts_in(rooms: &Rooms, room: &str, from: Timestamp) -> Option<Vec<room::Post>> {
    room::posts_since(rooms, room, from)
        .map_err(|e| eprintln!("unread asks: {e:#}"))
        .ok()
}

/// Keeps every slip due at `now`, then posts up to `MOST_POSTED` unshown slips not yet posted,
/// each as author `brain`; returns how many it posted. A slip whose post a crash left unmarked is
/// marked, not posted again. A post that fails is said and the rest go on.
pub fn tick(data: &Path, vault: &Vault, config: &Config, now: Timestamp) -> anyhow::Result<usize> {
    let _one_tick = Lock::acquire(&data.join(LOCK))?;
    let activity = Activity::open(data)?;
    let since = activity.slips_since(now)?;
    // Pruning only keeps the stamps few: one that cannot go costs the tick nothing.
    if let Err(e) = asks::prune(data, now - WINDOW) {
        eprintln!("unread asks: stamps not pruned: {e:#}");
    }
    // The daemon works for the person, who is held out of no room.
    let rooms = Rooms::person(vault, data);
    // Every stamp read once a tick, however many asks look and slips post.
    let readers = asks::Readers::load(&rooms)?;
    let kept = || activity.shown();
    let (due, shown) = due(&rooms, &readers, &config.me, now, since, kept)?;
    activity.keep_shown(&shown, now - WINDOW)?;
    for d in &due {
        activity.record_slip(
            now,
            &NewSlip {
                source: "daemon",
                kind: d.kind,
                ask: &d.ask,
                room: &d.room,
                asker: &d.asker,
                owes: &d.owes,
                asked_at: d.asked_at,
                title: &d.title,
                rel: &d.rel,
                what: None,
                by: &Asker::Unknown,
            },
        )?;
    }
    // A slips room that is no room name posts nothing, and is never looked in; status says so.
    if (config.rooms.unread_asks.as_deref()).is_some_and(|r| room::check_room(r).is_err()) {
        return Ok(0);
    }
    // Only a slip still due: one held back by the cap or a failed post may have been shown since.
    let still = |s: &Slip| {
        due.iter()
            .any(|d| d.kind == UNSHOWN && d.ask == s.ask && d.owes == s.owes)
    };
    // Nothing is quoted with no floor, stamp or tag to hold it to: while the index is being made
    // or brought up to date, the slips are kept and a later tick posts them.
    let index = match Index::open(data) {
        Ok(index) => index,
        Err(e) if e.is::<Updating>() => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut posted = 0;
    for slip in activity.unposted_slips()?.into_iter().filter(still) {
        // The cap is on what is posted: one that fails takes no other's place.
        if posted == MOST_POSTED {
            break;
        }
        match post(&rooms, &readers, config, &activity, now, &slip, &index) {
            // Held back, it is not posted: the next tick looks again, in case a floor moved.
            Ok(Posted::Held) => {}
            Ok(posted_now) => {
                activity.mark_slip_posted(slip.id, now)?;
                posted += usize::from(posted_now == Posted::Wrote);
            }
            Err(e) => eprintln!("unread ask {} not posted: {e:#}", slip.id),
        }
    }
    Ok(posted)
}

/// What came of posting a slip.
#[derive(PartialEq)]
enum Posted {
    Wrote,
    /// The room an earlier tick was posting it to holds it already.
    There,
    /// No room it may be written to: nothing is written in its place.
    Held,
}

/// Posts `slip` to the slips room, unless the room an earlier tick was posting it to holds it
/// already: true when it wrote. The room is kept before the write, so a crash between posting and
/// marking never posts it twice, and a room that cannot be looked in holds the slip back.
#[allow(clippy::too_many_arguments)]
fn post(
    rooms: &Rooms,
    readers: &asks::Readers,
    config: &Config,
    activity: &Activity,
    now: Timestamp,
    slip: &Slip,
    index: &Index,
) -> anyhow::Result<Posted> {
    let (vault, data) = (rooms.vault, rooms.data);
    let key = Some((slip.ask.clone(), slip.owes.clone()));
    if let Some(r) = &slip.posting {
        for p in room::posts_since(rooms, r, slip.asked_at)? {
            if p.read.is_ok_and(|m| m.slip_of == key) {
                return Ok(Posted::There);
            }
        }
    }
    // Where the asker hears it: the room it read last that is still there.
    let to = match &config.rooms.unread_asks {
        Some(r) => r.clone(),
        None => (readers.of(data, &slip.asker).into_iter())
            .map(|r| r.room)
            .find(|r| {
                rooms
                    .place(r)
                    .is_ok_and(|p| vault.root.join(p.dir()).is_dir())
            })
            .unwrap_or_else(|| slip.room.clone()),
    };
    // A slip names the asker, the addressee and the room and quotes the title, so it is written
    // only where no one reads who could not read the post, by its folder or by its stamp: nowhere
    // else, and nothing in its place. It carries the post's stamp, as a copy does.
    // A post no model may read is quoted into no room.
    if index.no_ai_at(&slip.rel)? {
        return Ok(Posted::Held);
    }
    let stamp = index.stamp_at(&slip.rel)?;
    let mut held = index.floor_of(&slip.rel)?;
    if let Some(tier) = stamp {
        let floor = Floor {
            tier: Some(tier),
            ..Floor::default()
        };
        held = strictest(&held, &floor);
    }
    if !no_lower(&rooms.floor(&to)?, &held) {
        return Ok(Posted::Held);
    }
    let hold = stamp.map(|tier| Hold::at(data, tier)).transpose()?;
    activity.mark_slip_posting(slip.id, Some(&to))?;
    let text = format!(
        "Unread ask: {} asked {} in {} at {}, and {} has not seen it yet. {}. Post: {}",
        slip.asker,
        slip.owes,
        slip.room,
        slip.asked_at.strftime("%Y-%m-%dT%H:%M:%SZ"),
        slip.owes,
        slip.title.trim_end_matches('.'),
        slip.rel
    );
    let written = room::write(
        vault,
        &rooms.place(&to)?,
        "brain",
        now,
        &text,
        None,
        &[(room::SLIP_OF, &slip.ask), (room::OWES, &slip.owes)],
        hold.as_ref(),
    );
    if written.is_err() {
        // Nothing is there, so the next tick looks nowhere and picks its room afresh.
        activity.mark_slip_posting(slip.id, None)?;
    }
    written.map(|_| Posted::Wrote)
}

/// An ask a session says slipped.
pub struct Report<'a> {
    /// The room the ask was posted in.
    pub room: &'a str,
    /// The ask's id or its path in the vault.
    pub post: &'a str,
    pub owes: &'a str,
    pub what: Option<&'a str>,
}

/// Keeps a slip a session reported, from `source`, its door; returns its number, the one it was
/// kept under already when it was reported before. It never stops the daemon raising its own.
pub fn report(
    rooms: &Rooms,
    index: &Index,
    activity: &Activity,
    now: Timestamp,
    source: &str,
    r: &Report,
) -> anyhow::Result<i64> {
    let by = rooms.asker();
    room::check_room(r.room)?;
    // A post the asker may not read is a post that is not there. Rooms are the asker's own, so a
    // room it is held out of is its own shadow, which holds only what it wrote.
    let find = |room: &str, from: Timestamp, hit: &dyn Fn(&str, &room::Message) -> bool| {
        let held = rooms.place(room)?.is_held();
        anyhow::Ok(
            room::posts_since(rooms, room, from)?
                .into_iter()
                .find_map(|p| {
                    let m = p.read.ok()?;
                    let seen = held || index.sees(&p.rel);
                    (seen && hit(&p.rel, &m)).then(|| (room.to_string(), p.file, p.rel, m))
                }),
        )
    };
    let found = find(r.room, Timestamp::MIN, &|rel, m| {
        rel == r.post || (!m.id.is_empty() && m.id == r.post)
    })?;
    let Some(mut found) = found else {
        anyhow::bail!("no post {} in {}", r.post, r.room);
    };
    // A post with no id (written by hand) cannot be told apart from another: no ask, as in `due`.
    anyhow::ensure!(
        !found.3.id.is_empty(),
        "{} has no id, so it is no ask brain can keep an unread ask for",
        r.post
    );
    // A session where its addressee reads sees brain's copy; the slip is the ask's.
    // Its original is in the room the copy names, written in the same second.
    if let Some(of) = found.3.copy_of.clone() {
        let asked_in = found.3.posted_in.clone().unwrap_or_default();
        room::check_room(&asked_in)?;
        let at = room::posted_at(&found.1).unwrap_or(Timestamp::MIN);
        found = find(&asked_in, at, &|_, m| m.id == of)?.with_context(|| {
            format!(
                "{} is a copy of {of}, which {asked_in} no longer holds",
                r.post
            )
        })?;
    }
    let (asked_in, file, rel, m) = found;
    let owes = asks::name(r.owes);
    anyhow::ensure!(!owes.is_empty(), "{} names nobody", r.owes);
    let asked_at = room::posted_at(&file).unwrap_or(now);
    let slip = NewSlip {
        source,
        kind: REPORTED,
        ask: &m.id,
        room: &asked_in,
        asker: &m.author,
        owes: &owes,
        asked_at,
        title: &m.title,
        rel: &rel,
        what: r.what,
        by,
    };
    if let Some(n) = activity.record_slip(now, &slip)? {
        return Ok(n);
    }
    let kept = activity
        .slips()?
        .into_iter()
        .find(|s| s.kind == REPORTED && s.ask == m.id && s.owes == owes);
    Ok(kept.map(|s| s.id).unwrap_or_default())
}

/// Whether `asker` may read `slip`: the person reads every one, anyone else the rows no stricter
/// than itself, about a post it may read.
pub fn may_read(index: &Index, asker: &Asker, slip: &Slip) -> bool {
    asker.is_person() || (readable(slip.by.as_ref(), asker) && index.sees(&slip.rel))
}

/// A slip as `brain slips --json` lists it.
pub fn row(s: &Slip) -> Value {
    json!({
        "id": s.id,
        "at": s.at.to_string(),
        "source": s.source,
        "kind": s.kind,
        "ask": s.ask,
        "room": s.room,
        "asker": s.asker,
        "owes": s.owes,
        "asked_at": s.asked_at.to_string(),
        "title": s.title,
        "rel": s.rel,
        "what": s.what,
        "posted": s.posted.map(|t| t.to_string()),
    })
}

/// Every slip as a case, oldest first, leaving out those `held` (a cases file's text) has
/// already: the slip, its ask, the copies brain made of it, the posts after it in those rooms up
/// to the slip, and when its addressee last read each room it reads.
pub fn cases(
    activity: &Activity,
    rooms: &Rooms,
    held: &str,
    may_read: &dyn Fn(&Slip) -> bool,
) -> anyhow::Result<Vec<Value>> {
    let store = activity.store_id()?;
    let old: Vec<Value> = held
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let folded: Vec<&str> = old.iter().filter_map(|c| c["slip"].as_str()).collect();
    let mut out = Vec::new();
    for s in activity.slips()?.iter().rev().filter(|s| may_read(s)) {
        let key = format!("{store}/{}", s.id);
        if folded.contains(&key.as_str()) {
            continue;
        }
        // A case is folded once: one whose ask cannot be read now, its room or its file, waits
        // for a later run.
        let Some(asked_in) = posts_in(rooms, &s.room, s.asked_at) else {
            continue;
        };
        if let Some(Err(e)) = asked_in.iter().find(|p| p.rel == s.rel).map(|p| &p.read) {
            eprintln!("unread asks: {}: {e}", s.rel);
            continue;
        }
        // Every post from the ask to the slip, in any room.
        let mut window = Vec::new();
        for r in room::list(rooms)? {
            for p in posts_in(rooms, &r.name, s.asked_at).into_iter().flatten() {
                let at = room::posted_at(&p.file);
                if let Ok(m) = p.read
                    && at.is_some_and(|t| t <= s.at)
                {
                    window.push((p.file, p.rel, m));
                }
            }
        }
        let seen = |(_, rel, m): &(String, String, room::Message)| json!({"id": m.id, "room": m.room, "author": m.author, "posted": m.posted, "title": m.title, "first": asks::first_line(&m.body), "rel": rel});
        let ask = window.iter().find(|p| p.2.id == s.ask);
        let copies: Vec<_> = window
            .iter()
            .filter(|p| p.2.copy_of.as_deref() == Some(s.ask.as_str()))
            .collect();
        let asked_rooms: Vec<&str> = std::iter::once(s.room.as_str())
            .chain(copies.iter().map(|p| p.2.room.as_str()))
            .collect();
        let later: Vec<_> = window
            .iter()
            .filter(|p| p.2.id != s.ask && p.2.copy_of.as_deref() != Some(s.ask.as_str()))
            .filter(|p| asked_rooms.contains(&p.2.room.as_str()))
            .map(seen)
            .collect();
        let readers: Vec<_> = asks::readers(rooms, &s.owes)?
            .iter()
            .map(|r| {
                json!({"room": asks::logical(&r.room), "reader": r.reader,
                       "last": r.last.map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())})
            })
            .collect();
        let mut case = row(s);
        case["slip"] = key.into();
        case["ask"] = ask.map(seen).unwrap_or(Value::Null);
        case["copies"] = copies.into_iter().map(seen).collect();
        case["later"] = later.into();
        case["readers"] = readers.into();
        out.push(case);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::{Privacy, create_dir_private, rename_within, write_atomic};

    const ASK: &str = "For ana, from bo: next job, the spring catalogue laid out for print.";

    fn due_of(
        vault: &Vault,
        data: &Path,
        now: Timestamp,
        since: Timestamp,
    ) -> anyhow::Result<Vec<Due>> {
        let rooms = Rooms::person(vault, data);
        due(
            &rooms,
            &asks::Readers::load(&rooms)?,
            "",
            now,
            since,
            || Ok(Shown::new()),
        )
        .map(|(due, _)| due)
    }

    fn ts(t: &str) -> Timestamp {
        t.parse().unwrap()
    }

    fn home() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        // An index, as the daemon has made one before its first tick.
        brain_index::upgrade::ready(data.path(), &vault, ts("2026-12-06T04:00:00Z")).unwrap();
        crate::usage::make(data.path());
        (dir, data, vault)
    }

    fn reads(vault: &Vault, data: &Path, room: &str, reader: &str, at: &str) {
        room::write(
            vault,
            &room::Place::real(room),
            reader,
            ts(at),
            "up",
            None,
            &[],
            None,
        )
        .unwrap();
        room::read_new(
            &Rooms::person(vault, data),
            room,
            reader,
            ts(at),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
    }

    fn post(vault: &Vault, data: &Path, room: &str, author: &str, at: &str, text: &str) {
        room::post(
            &Rooms::person(vault, data),
            room,
            author,
            "",
            ts(at),
            text,
            None,
            None,
        )
        .unwrap();
    }

    /// Two asks for ana posted where ana does not read, half an hour after ana last read.
    fn two_asks() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let (dir, data, vault) = home();
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:44:29Z",
        );
        post(
            &vault,
            data.path(),
            "lane-bo",
            "bo [c4e2a9]",
            "2026-12-06T05:13:42Z",
            "For ana, from bo: the export is in.",
        );
        post(
            &vault,
            data.path(),
            "lane-bo",
            "bo [c4e2a9]",
            "2026-12-06T05:14:59Z",
            ASK,
        );
        (dir, data, vault)
    }

    fn kinds(d: &[Due]) -> Vec<(&str, &str, &str)> {
        d.iter()
            .map(|d| (d.kind, d.owes.as_str(), d.room.as_str()))
            .collect()
    }

    #[test]
    fn an_ask_unshown_for_two_hours_is_a_slip() {
        let (_d, data, vault) = two_asks();
        let since = ts("2026-12-06T04:52:36Z");
        let one = due_of(&vault, data.path(), ts("2026-12-06T07:14:58Z"), since).unwrap();
        assert_eq!(kinds(&one), [("unshown", "ana", "lane-bo")]);
        assert_eq!(one[0].asker, "bo [c4e2a9]");
        let two = due_of(&vault, data.path(), ts("2026-12-06T07:15:00Z"), since).unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!(
            two[1].title,
            "For ana, from bo: next job, the spring catalogue laid out for print."
        );
    }

    #[test]
    fn a_copy_seen_closes_the_ask() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &Rooms::person(&vault, data.path()),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:22:36Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        let none = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_copy_seen_under_one_session_of_two_in_its_room_closes_the_ask() {
        let (_d, data, vault) = two_asks();
        let read = |reader: &str, at: &str, keep: fn(&room::Post) -> bool| {
            room::read_new(
                &Rooms::person(&vault, data.path()),
                "lane-ana",
                reader,
                ts(at),
                keep,
                |p| ((), p.posts.len()),
            )
            .unwrap();
        };
        read("ana [b2]", "2026-12-06T05:22:36Z", room::keep_all);
        // The newer session read the room too, but was shown nothing in it.
        read("ana [a1]", "2026-12-06T05:32:36Z", |_| false);
        let none = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    /// A successor under the same name reads as the asker does, so brain cannot know it was not
    /// shown, and says nothing, read or not.
    #[test]
    fn a_handoff_to_ones_own_name_is_never_a_slip() {
        let (_d, data, vault) = home();
        for (room, reader) in [("lane-ana", "ana"), ("lane-bo", "bo")] {
            reads(&vault, data.path(), room, reader, "2026-12-06T04:44:29Z");
        }
        // The rest of the list is still owed it.
        let ask = "For ana and bo: next session, resume the export.";
        post(
            &vault,
            data.path(),
            "lane-ana",
            "ana [a1b2c3]",
            "2026-12-06T05:13:42Z",
            ask,
        );
        let due_at =
            |now| due_of(&vault, data.path(), ts(now), ts("2026-12-06T04:52:36Z")).unwrap();
        let unread = due_at("2026-12-06T07:44:00Z");
        assert_eq!(kinds(&unread), [("unshown", "bo", "lane-ana")]);
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T07:50:00Z",
        );
        let read = due_at("2026-12-06T18:00:00Z");
        assert!(read.iter().all(|d| d.owes == "bo"), "{read:?}");
    }

    #[test]
    fn a_shown_ask_unanswered_for_twelve_hours_is_a_shadow_slip() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &Rooms::person(&vault, data.path()),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:22:36Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        let since = ts("2026-12-06T04:52:36Z");
        assert!(
            due_of(&vault, data.path(), ts("2026-12-06T17:13:41Z"), since)
                .unwrap()
                .is_empty()
        );
        let shadow = due_of(&vault, data.path(), ts("2026-12-06T17:13:43Z"), since).unwrap();
        assert_eq!(kinds(&shadow), [("unanswered", "ana", "lane-bo")]);
    }

    #[test]
    fn an_answer_anywhere_closes_the_shadow() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &Rooms::person(&vault, data.path()),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:22:36Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        room::write(
            &vault,
            &room::Place::real("elsewhere"),
            "ana [1a2b3c]",
            ts("2026-12-06T05:52:36Z"),
            "on it",
            None,
            &[],
            None,
        )
        .unwrap();
        let none = due_of(
            &vault,
            data.path(),
            ts("2026-12-07T04:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    /// A reply cut short shows only what it holds, and an ask kept as shown is never reopened.
    #[test]
    fn an_ask_cut_from_a_reply_is_not_kept_as_shown() {
        let (_d, data, vault) = two_asks();
        let copies = |p: &room::Post| p.read.as_ref().is_ok_and(|m| m.copy_of.is_some());
        room::read_new(
            &Rooms::person(&vault, data.path()),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:22:36Z"),
            copies,
            |_| ((), 1),
        )
        .unwrap();
        assert_eq!(
            Activity::open(data.path()).unwrap().shown().unwrap().len(),
            1
        );
    }

    /// A slip is written as `brain`, so it is no reply from a session of that name.
    #[test]
    fn a_slip_is_no_answer_from_a_session_named_brain() {
        let (_d, data, vault) = home();
        reads(
            &vault,
            data.path(),
            "lane-brain",
            "brain",
            "2026-12-06T04:44:29Z",
        );
        let ask = "For brain: the export is in.";
        post(
            &vault,
            data.path(),
            "lane-bo",
            "bo",
            "2026-12-06T05:13:42Z",
            ask,
        );
        room::read_new(
            &Rooms::person(&vault, data.path()),
            "lane-brain",
            "brain",
            ts("2026-12-06T05:22:36Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        room::write(
            &vault,
            &room::Place::real("elsewhere"),
            "brain",
            ts("2026-12-06T07:52:36Z"),
            "Unread ask: ana asked cy in lane-ana, and cy has not seen it yet.",
            None,
            &[(room::SLIP_OF, "another-ask"), (room::OWES, "cy")],
            None,
        )
        .unwrap();
        let shadow = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T17:13:43Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert_eq!(kinds(&shadow), [("unanswered", "brain", "lane-bo")]);
    }

    #[test]
    fn a_seen_set_that_cannot_be_read_raises_no_slip() {
        let (_d, data, vault) = two_asks();
        // ana's seen set where the copies are is a folder, which no platform reads as a file; a
        // path through a file would read as not found on Windows, an empty set.
        let seen = room::seen_file("lane-ana", "ana");
        rename_within(data.path(), &seen, Path::new("set-aside")).unwrap();
        create_dir_private(&data.path().join(&seen)).unwrap();
        let none = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
        // Nor, twelve hours on, a shadow slip: that row would be kept for ever.
        let later = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T17:30:00Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert!(later.is_empty(), "{later:?}");
    }

    /// Another post of the same words in the same second takes the same file name, and being
    /// shown it shows nobody this ask.
    #[test]
    fn a_namesake_shown_in_the_readers_room_is_not_this_ask() {
        let (_d, data, vault) = home();
        let (at, line) = ("2026-12-06T05:13:42Z", "For ana: status?");
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:44:29Z",
        );
        post(&vault, data.path(), "lane-ana", "cy", at, line);
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T05:15:00Z",
        );
        post(&vault, data.path(), "lane-bo", "bo", at, line);
        let due = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert_eq!(kinds(&due), [("unshown", "ana", "lane-bo")]);
    }

    /// A set that cannot be read in a room the ask never went to says nothing about the ask.
    #[test]
    fn a_seen_set_unreadable_elsewhere_hides_no_slip() {
        let (_d, data, vault) = two_asks();
        reads(
            &vault,
            data.path(),
            "old-room",
            "ana",
            "2026-12-06T01:00:00Z",
        );
        let seen = room::seen_file("old-room", "ana");
        rename_within(data.path(), &seen, Path::new("set-aside")).unwrap();
        create_dir_private(&data.path().join(&seen)).unwrap();
        let due = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
        )
        .unwrap();
        assert_eq!(due.len(), 2, "{due:?}");
    }

    /// A set that could not be read counts as shown for that tick, and is not remembered.
    #[test]
    fn a_failed_read_of_a_seen_set_is_never_remembered() {
        let (_d, data, vault) = two_asks();
        let seen = room::seen_file("lane-ana", "ana");
        rename_within(data.path(), &seen, Path::new("set-aside")).unwrap();
        create_dir_private(&data.path().join(&seen)).unwrap();
        let rooms = Rooms::person(&vault, data.path());
        let (none, shown) = due(
            &rooms,
            &asks::Readers::load(&rooms).unwrap(),
            "",
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T04:52:36Z"),
            || Ok(Shown::new()),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
        assert!(shown.is_empty(), "{shown:?}");
    }

    /// Stamps in the readers' folder.
    fn stamps(data: &Path) -> usize {
        std::fs::read_dir(data.join(room::READERS))
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "read")
            })
            .count()
    }

    #[test]
    fn a_tick_drops_stamps_older_than_the_window_but_each_names_newest() {
        let (dir, data, vault) = home();
        for (n, room) in ["one", "two", "three"].into_iter().enumerate() {
            let at = format!("2026-11-2{n}T08:00:00Z");
            reads(&vault, data.path(), room, &format!("ana [a1b2c{n}]"), &at);
        }
        reads(&vault, data.path(), "four", "bo", "2026-11-20T08:00:00Z");
        reads(&vault, data.path(), "five", "bo", "2026-12-05T08:00:00Z");
        assert_eq!(stamps(data.path()), 5);
        let config = Config::new(dir.path().to_path_buf(), "me".into());
        tick(data.path(), &vault, &config, ts("2026-12-06T08:00:00Z")).unwrap();
        // Ana's newest stays, though old, so ana can still be told gone; bo's old one goes.
        assert_eq!(stamps(data.path()), 2);
        let ana = asks::readers(&Rooms::person(&vault, data.path()), "ana").unwrap();
        assert_eq!(ana[0].room, "three");
        assert_eq!(ana[0].last, Some(ts("2026-11-22T08:00:00Z")));
        let bo = asks::readers(&Rooms::person(&vault, data.path()), "bo").unwrap();
        assert_eq!(bo[0].room, "five");
    }

    #[test]
    fn a_tick_reads_each_stamp_once_however_many_slips_it_posts() {
        let (dir, data, vault) = two_asks();
        let config = Config::new(dir.path().to_path_buf(), "me".into());
        tick(data.path(), &vault, &config, ts("2026-12-06T04:52:36Z")).unwrap();
        asks::STAMP_READS.with(|n| n.set(0));
        let posted = tick(data.path(), &vault, &config, ts("2026-12-06T07:24:36Z")).unwrap();
        assert_eq!(posted, 2);
        // One stamp, read by the prune and once by the tick.
        assert_eq!(stamps(data.path()), 1);
        assert_eq!(asks::STAMP_READS.with(|n| n.get()), 2);
    }

    /// The daemon's tick can meet an index being made again, with no floor, stamp or tag to
    /// hold a quote to.
    #[test]
    fn a_tick_posts_nothing_while_the_index_is_being_made() {
        let (dir, data, vault) = two_asks();
        let config = Config::new(dir.path().to_path_buf(), "me".into());
        tick(data.path(), &vault, &config, ts("2026-12-06T04:52:36Z")).unwrap();
        let cache = Path::new(brain_index::files::CACHE);
        let away = Path::new("cache.away");
        rename_within(data.path(), cache, away).unwrap();
        let now = ts("2026-12-06T07:24:36Z");
        assert_eq!(tick(data.path(), &vault, &config, now).unwrap(), 0);
        // What was due is kept, and the next tick with an index posts it.
        rename_within(data.path(), away, cache).unwrap();
        assert_eq!(tick(data.path(), &vault, &config, now).unwrap(), 2);
    }

    #[test]
    fn a_post_with_no_id_is_no_ask() {
        let (_d, data, vault) = home();
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:44:29Z",
        );
        let by_hand = Path::new("rooms/lane-bo/20261206T051342Z-by-hand.md");
        write_atomic(
            &vault.root,
            by_hand,
            b"For ana: written by hand.\n",
            Privacy::Normal,
        )
        .unwrap();
        let none = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T08:00:00Z"),
            ts("2026-12-06T05:00:00Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn asks_older_than_since_or_the_window_are_left_out() {
        let (_d, data, vault) = two_asks();
        let late = due_of(
            &vault,
            data.path(),
            ts("2026-12-06T07:52:36Z"),
            ts("2026-12-06T05:14:36Z"),
        )
        .unwrap();
        assert_eq!(late.len(), 1, "only the ask after since");
        let old = due_of(
            &vault,
            data.path(),
            ts("2026-12-13T05:15:36Z"),
            ts("2026-11-30T23:52:36Z"),
        )
        .unwrap();
        assert!(old.is_empty(), "{old:?}");
    }
}
