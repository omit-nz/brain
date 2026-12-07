//! Slips: an ask its addressee was never shown. brain finds them itself from the rooms and each
//! reader's seen set, so no session has to remember to check that an ask reached anyone.

use std::path::Path;

use brain_note::Vault;
use jiff::{SignedDuration, Timestamp};

use crate::{asks, room};

/// How long an ask may go unshown before it is a slip.
pub const SLIP_AFTER: SignedDuration = SignedDuration::from_hours(2);
/// How long a shown ask may go with no word from its addressee before it is kept as a shadow
/// slip, counted and never posted.
pub const UNANSWERED_AFTER: SignedDuration = SignedDuration::from_hours(12);
/// How far back a tick looks for asks.
pub const WINDOW: SignedDuration = SignedDuration::from_hours(7 * 24);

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
/// or one shown with no post from its addressee in any room `UNANSWERED_AFTER` after it.
pub fn due(
    vault: &Vault,
    data: &Path,
    now: Timestamp,
    since: Timestamp,
) -> anyhow::Result<Vec<Due>> {
    let from = since.max(now - WINDOW);
    // Every post in the window: (time, room, post), oldest first.
    let mut posts = Vec::new();
    for r in room::list(vault)? {
        for p in room::posts_since(vault, &r.name, from)? {
            let Some(at) = room::time_of(&p.file).and_then(|t| t.parse::<Timestamp>().ok()) else {
                continue;
            };
            if let Ok(m) = p.read {
                posts.push((at, r.name.clone(), p.file, p.rel, m));
            }
        }
    }
    posts.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (at, room_name, file, rel, m) in &posts {
        if m.copy_of.is_some() || now.duration_since(*at) < SLIP_AFTER {
            continue;
        }
        for owes in asks::addressees(&m.body) {
            let readings = asks::readers(vault, data, &owes)?;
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
            let mut shown = false;
            for (r, f) in &delivered {
                for reading in &readings {
                    shown |= room::seen_by(data, r, &reading.reader)?.contains(*f);
                }
            }
            let answered = || {
                posts
                    .iter()
                    .any(|p| p.0 > *at && asks::name(&p.4.author) == owes)
            };
            let kind = if !shown {
                "unshown"
            } else if now.duration_since(*at) >= UNANSWERED_AFTER && !answered() {
                "unanswered"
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
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASK: &str = "For ana, from bo: next job, viral formats adapted to our niche.";

    fn ts(t: &str) -> Timestamp {
        t.parse().unwrap()
    }

    fn home() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let (dir, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let vault = Vault::open(dir.path()).unwrap();
        (dir, data, vault)
    }

    fn reads(vault: &Vault, data: &Path, room: &str, reader: &str, at: &str) {
        room::write(vault, room, reader, ts(at), "up", None, &[]).unwrap();
        room::read_new(vault, data, room, reader, ts(at), room::keep_all, |p| {
            ((), p.posts.len())
        })
        .unwrap();
    }

    fn post(vault: &Vault, data: &Path, room: &str, author: &str, at: &str, text: &str) {
        room::post(vault, data, room, author, ts(at), text, None).unwrap();
    }

    /// Two asks for ana posted where ana does not read, half an hour after ana last read.
    fn two_asks() -> (tempfile::TempDir, tempfile::TempDir, Vault) {
        let (dir, data, vault) = home();
        reads(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            "2026-12-06T04:51:53Z",
        );
        post(
            &vault,
            data.path(),
            "lane-bo",
            "bo [f0807d]",
            "2026-12-06T05:21:06Z",
            "For ana, from bo: the export is in.",
        );
        post(
            &vault,
            data.path(),
            "lane-bo",
            "bo [f0807d]",
            "2026-12-06T05:22:23Z",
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
        let since = ts("2026-12-06T05:00:00Z");
        let one = due(&vault, data.path(), ts("2026-12-06T07:22:22Z"), since).unwrap();
        assert_eq!(kinds(&one), [("unshown", "ana", "lane-bo")]);
        assert_eq!(one[0].asker, "bo [f0807d]");
        let two = due(&vault, data.path(), ts("2026-12-06T07:22:24Z"), since).unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!(
            two[1].title,
            "For ana, from bo: next job, viral formats adapted to our niche."
        );
    }

    #[test]
    fn a_copy_seen_closes_the_ask() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:30:00Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        let none = due(
            &vault,
            data.path(),
            ts("2026-12-06T08:00:00Z"),
            ts("2026-12-06T05:00:00Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_shown_ask_unanswered_for_twelve_hours_is_a_shadow_slip() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:30:00Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        let since = ts("2026-12-06T05:00:00Z");
        assert!(
            due(&vault, data.path(), ts("2026-12-06T17:21:05Z"), since)
                .unwrap()
                .is_empty()
        );
        let shadow = due(&vault, data.path(), ts("2026-12-06T17:21:07Z"), since).unwrap();
        assert_eq!(kinds(&shadow), [("unanswered", "ana", "lane-bo")]);
    }

    #[test]
    fn an_answer_anywhere_closes_the_shadow() {
        let (_d, data, vault) = two_asks();
        room::read_new(
            &vault,
            data.path(),
            "lane-ana",
            "ana",
            ts("2026-12-06T05:30:00Z"),
            room::keep_all,
            |p| ((), p.posts.len()),
        )
        .unwrap();
        room::write(
            &vault,
            "elsewhere",
            "ana [1a2b3c]",
            ts("2026-12-06T06:00:00Z"),
            "on it",
            None,
            &[],
        )
        .unwrap();
        let none = due(
            &vault,
            data.path(),
            ts("2026-12-07T05:00:00Z"),
            ts("2026-12-06T05:00:00Z"),
        )
        .unwrap();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn asks_older_than_since_or_the_window_are_left_out() {
        let (_d, data, vault) = two_asks();
        let late = due(
            &vault,
            data.path(),
            ts("2026-12-06T08:00:00Z"),
            ts("2026-12-06T05:22:00Z"),
        )
        .unwrap();
        assert_eq!(late.len(), 1, "only the ask after since");
        let old = due(
            &vault,
            data.path(),
            ts("2026-12-13T05:23:00Z"),
            ts("2026-12-01T00:00:00Z"),
        )
        .unwrap();
        assert!(old.is_empty(), "{old:?}");
    }
}
