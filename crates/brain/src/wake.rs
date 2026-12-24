//! When a post makes a batched watch print: one verdict a post a reader, from the address line, the
//! post's kind and the time in its file name.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};

use crate::asks;
use crate::room::{self, Kind, Post};

/// The longest a post that could raise an unread ask (at two hours) is held from its reader.
pub const ASK_HOLD: SignedDuration = SignedDuration::from_mins(60);

/// How a batched watch holds posts.
#[derive(Clone)]
pub struct Batch {
    /// How long a post for the reader waits for more to arrive with it.
    pub window: SignedDuration,
    /// Whose `red` posts go through at once; everyone's when empty.
    pub red_from: Vec<String>,
}

/// When this post alone makes `reader`'s watch of `room` print: `None` never, `Timestamp::MIN` at
/// once. The first rule that matches wins.
pub fn due_at(p: &Post, room: &str, reader: &str, batch: &Batch) -> Option<Timestamp> {
    let (Some(posted), Ok(m)) = (room::posted_at(&p.file), &p.read) else {
        return Some(Timestamp::MIN);
    };
    let after = |d| Some(posted.checked_add(d).unwrap_or(Timestamp::MAX));
    let trusted = || {
        let author = asks::name(&m.author);
        batch.red_from.is_empty() || batch.red_from.iter().any(|n| asks::name(n) == author)
    };
    match m.kind {
        Some(Kind::Person) => return Some(Timestamp::MIN),
        Some(Kind::Red) if trusted() => return Some(Timestamp::MIN),
        _ => {}
    }
    let me = asks::name(reader);
    let addressed = asks::addressees(&m.body, "").contains(&me);
    if m.kind == Some(Kind::Status) {
        return addressed.then(|| after(ASK_HOLD)).flatten();
    }
    if asks::first_line(&m.body).is_some_and(|l| l.starts_with("FYI")) {
        return None;
    }
    let (to, cc) = asks::address(&m.body);
    let everyone = |n: &String| {
        matches!(n.as_str(), "all" | "every" | "everyone")
            || n.starts_with("all ")
            || n.starts_with("every ")
    };
    if to.iter().any(|n| *n == me || everyone(n)) {
        after(batch.window)
    } else if addressed {
        after(ASK_HOLD)
    } else if cc.contains(&me) {
        None
    } else if to.is_empty() && cc.is_empty() {
        after(batch.window)
    } else if room == room::lane_room(&me) {
        after(ASK_HOLD)
    } else {
        None
    }
}

/// How long until the earliest of `dues`: zero when one is already due, `None` when there is none.
pub fn opens_in(dues: impl Iterator<Item = Timestamp>, now: Timestamp) -> Option<Duration> {
    dues.min()
        .map(|due| Duration::try_from(due.duration_since(now)).unwrap_or(Duration::ZERO))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::{Kind, Message, Post};

    const AT: &str = "20261126T080000Z-x.md";

    fn post(author: &str, kind: Option<Kind>, body: &str) -> Post {
        Post {
            file: AT.to_string(),
            rel: format!("rooms/squads/{AT}"),
            read: Ok(Message {
                id: "1".into(),
                room: "squads".into(),
                author: author.into(),
                session: None,
                posted: String::new(),
                title: String::new(),
                body: body.into(),
                copy_of: None,
                posted_in: None,
                slip_of: None,
                kind,
                scheduled_id: None,
            }),
        }
    }

    fn batch(red_from: &[&str]) -> Batch {
        Batch {
            window: SignedDuration::from_mins(5),
            red_from: red_from.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn posted() -> Timestamp {
        "2026-11-26T08:00:00Z".parse().unwrap()
    }

    const NOW: Option<Timestamp> = Some(Timestamp::MIN);
    const NEVER: Option<Timestamp> = None;

    fn window() -> Option<Timestamp> {
        Some(posted() + SignedDuration::from_mins(5))
    }

    fn hold() -> Option<Timestamp> {
        Some(posted() + ASK_HOLD)
    }

    fn due(kind: Option<Kind>, body: &str) -> Option<Timestamp> {
        due_at(&post("ana", kind, body), "squads", "bo", &batch(&[]))
    }

    #[test]
    fn row_1() {
        let mut p = post("ana", Some(Kind::Status), "x");
        p.file = "hand.md".into();
        assert_eq!(due_at(&p, "squads", "bo", &batch(&[])), NOW);
        let mut p = post("ana", None, "x");
        p.read = Err("no".into());
        assert_eq!(due_at(&p, "squads", "bo", &batch(&[])), NOW);
    }

    #[test]
    fn row_2() {
        assert_eq!(due(Some(Kind::Person), "For carol: x"), NOW);
    }

    #[test]
    fn row_3() {
        assert_eq!(due(Some(Kind::Red), "For carol: x"), NOW);
        let p = post("The Chief", Some(Kind::Red), "x");
        assert_eq!(due_at(&p, "squads", "bo", &batch(&["chief lane"])), NOW);
    }

    #[test]
    fn an_untrusted_red_is_an_ordinary_ask() {
        let p = post("ana", Some(Kind::Red), "x");
        assert_eq!(due_at(&p, "squads", "bo", &batch(&["chief"])), window());
        let p = post("ana", Some(Kind::Red), "For carol: x");
        assert_eq!(due_at(&p, "squads", "bo", &batch(&["chief"])), NEVER);
    }

    #[test]
    fn row_4() {
        assert_eq!(due(Some(Kind::Status), "For bo: x"), hold());
    }

    #[test]
    fn row_5() {
        assert_eq!(due(Some(Kind::Status), "x"), NEVER);
        assert_eq!(due(None, "FYI bo, x"), NEVER);
        assert_eq!(due(None, "fyi x"), window());
    }

    #[test]
    fn row_6() {
        for body in [
            "For bo: x",
            "For every lane: x",
            "For all: x",
            "For everyone: x",
            "For all lanes: x",
        ] {
            assert_eq!(due(None, body), window(), "{body}");
        }
    }

    #[test]
    fn row_7() {
        assert_eq!(due(None, "For ana, cc carol, bo: x"), hold());
    }

    #[test]
    fn row_8() {
        assert_eq!(due(None, "For ana, cc bo: x"), NEVER);
        // Even in its own lane room.
        let p = post("ana", None, "For ana, cc bo: x");
        assert_eq!(due_at(&p, "lane-bo", "bo", &batch(&[])), NEVER);
    }

    #[test]
    fn row_9() {
        for body in [
            "hello",
            "For (note): x",
            "bo has not seen \"x\", posted in squads",
        ] {
            assert_eq!(due(None, body), window(), "{body}");
        }
    }

    #[test]
    fn row_10() {
        let p = post("ana", None, "For carol: x");
        assert_eq!(due_at(&p, "lane-bo", "bo", &batch(&[])), hold());
    }

    #[test]
    fn row_11() {
        assert_eq!(due(None, "For carol: x"), NEVER);
    }

    #[test]
    fn a_suffixed_reader_is_named() {
        let p = post("ana", None, "For the kiln lane: x");
        let reader = "Kiln lane [c4e2a9]";
        assert_eq!(due_at(&p, "squads", reader, &batch(&[])), window());
        let p = post("ana", None, "For carol: x");
        assert_eq!(due_at(&p, "lane-kiln", reader, &batch(&[])), hold());
    }

    #[test]
    fn every_addressee_is_due_within_the_ask_hold() {
        let kinds = [
            None,
            Some(Kind::Status),
            Some(Kind::Ask),
            Some(Kind::Red),
            Some(Kind::Person),
        ];
        for body in [
            "For bo: x",
            "For ana and the bo: x",
            "For ana & bo (cc): x",
            "For ana, cc carol, bo: x",
            "For ana, copy to carol, bo from ana",
            "for bo. FYI",
        ] {
            assert!(
                crate::asks::addressees(body, "").contains(&"bo".into()),
                "{body}"
            );
            for kind in kinds {
                let got = due_at(&post("x", kind, body), "squads", "bo", &batch(&["y"]));
                assert!(got.is_some() && got <= hold(), "{body}: {got:?}");
            }
        }
    }
}
