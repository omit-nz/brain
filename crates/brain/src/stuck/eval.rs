//! An item and its facts, read from the store.

use brain_index::activity::{Activity, WorkRow};
use jiff::Timestamp;

use super::rules::{Facts, Item, Move, Need, Next};

/// What the store knows about `item`: which needs ask about it, whether the last one went,
/// whether an open item replaces it, and its own need values when it is a need.
pub fn facts(act: &Activity, item: &Item, owner_read: Option<Timestamp>) -> anyhow::Result<Facts> {
    let ties = act.ties_of(&item.key)?;
    let mut asking = Vec::new();
    let mut replaced: Option<(Timestamp, String)> = None;
    let mut ties_open = false;
    for t in &ties {
        match t.kind.as_str() {
            "need" if t.other == item.key => asking.push(t.key.clone()),
            "need" if t.key == item.key && t.other != item.key => {
                ties_open |= act.work(&t.other)?.is_some_and(|w| w.open);
            }
            "replaces" if t.other == item.key => {
                let open = act.work(&t.key)?.is_some_and(|w| w.open);
                if open && replaced.as_ref().is_none_or(|(at, _)| t.at < *at) {
                    replaced = Some((t.at, t.key.clone()));
                }
            }
            _ => {}
        }
    }
    let own = act.need(&item.key)?;
    let mut asked = own.as_ref().is_some_and(|n| n.status == "open");
    let mut went: Option<Timestamp> = None;
    for key in asking.iter().filter(|k| **k != item.key) {
        if let Some(n) = act.need(key)? {
            if n.status == "open" {
                asked = true;
            } else {
                went = went.max(n.closed_at);
            }
        }
    }
    Ok(Facts {
        owner_read,
        asked,
        ask_went: if asked { None } else { went },
        replaced,
        need: own.map(|n| Need {
            status: n.status,
            closed_by: n.closed_by,
            closed_at: n.closed_at,
            said: n.said,
            review_start: n.review_start,
        }),
        ties_open,
    })
}

/// The item a row keeps, with the keys it replaces as its ties say.
pub fn item_of(row: &WorkRow, replaces: Vec<String>) -> Item {
    Item {
        key: row.key.clone(),
        source: row.source.clone(),
        open: row.open,
        owner: row.owner.clone(),
        next: Next::parse(&row.next).unwrap_or(Next::Owner),
        by: row.by,
        progress: row.progress,
        replaces,
        names: row.names.clone(),
        why: row.why.clone(),
        no_ai: row.no_ai,
        first_seen: row.first_seen,
        moves: row
            .moves
            .iter()
            .filter_map(|(kind, at)| Some((Move::parse(kind)?, *at)))
            .collect(),
    }
}

/// The row an item is kept as. Its last event is the caller's to set.
pub fn row_of(item: &Item, anchor: &str, stuck_at: Option<Timestamp>) -> WorkRow {
    WorkRow {
        key: item.key.clone(),
        source: item.source.clone(),
        open: item.open,
        owner: item.owner.clone(),
        next: item.next.name(),
        by: item.by,
        progress: item.progress,
        why: item.why.clone(),
        no_ai: item.no_ai,
        first_seen: item.first_seen,
        last_event: None,
        last_event_at: None,
        anchor: anchor.to_string(),
        stuck_at,
        moves: item.moves.iter().map(|(m, at)| (m.name(), *at)).collect(),
        names: item.names.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use brain_index::activity::{NeedRow, Tie};
    use jiff::SignedDuration;

    use super::*;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn item(key: &str) -> Item {
        Item {
            key: key.into(),
            source: "brain".into(),
            open: true,
            owner: None,
            next: Next::Person,
            by: None,
            progress: None,
            replaces: Vec::new(),
            names: Vec::new(),
            why: None,
            no_ai: false,
            first_seen: t(0),
            moves: BTreeMap::new(),
        }
    }

    fn need(key: &str, status: &str, closed_at: Option<Timestamp>) -> NeedRow {
        NeedRow {
            key: key.into(),
            status: status.into(),
            closed_by: closed_at.map(|_| "expired".into()),
            closed_at,
            said: Some(t(0)),
            review_start: t(48),
            text: String::new(),
        }
    }

    fn tie(key: &str, other: &str, kind: &str, at: Timestamp) -> Tie {
        Tie {
            key: key.into(),
            other: other.into(),
            kind: kind.into(),
            name: String::new(),
            at,
        }
    }

    #[test]
    fn facts_read_asked_ask_went_and_replaced_from_ties() {
        let dir = tempfile::tempdir().unwrap();
        let act = Activity::open(&dir.path().join(brain_index::files::ACTIVITY)).unwrap();
        let x = item("pr:1");
        act.put_work(&row_of(&x, "pr:1", None)).unwrap();
        assert_eq!(
            facts(&act, &x, Some(t(1))).unwrap(),
            Facts {
                owner_read: Some(t(1)),
                ..Facts::default()
            }
        );

        // One need closed, none open: the ask went at its close.
        act.put_need(&need("need:a", "done", Some(t(5)))).unwrap();
        act.tie(&tie("need:a", "pr:1", "need", t(1))).unwrap();
        act.put_need(&need("need:b", "done", Some(t(7)))).unwrap();
        act.tie(&tie("need:b", "pr:1", "need", t(1))).unwrap();
        let f = facts(&act, &x, None).unwrap();
        assert_eq!((f.asked, f.ask_went), (false, Some(t(7))));

        // An open need asks again.
        act.put_need(&need("need:c", "open", None)).unwrap();
        act.tie(&tie("need:c", "pr:1", "need", t(1))).unwrap();
        let f = facts(&act, &x, None).unwrap();
        assert_eq!((f.asked, f.ask_went), (true, None));

        // Replaced by the earliest open replacer; a closed one counts for nothing.
        for (key, at, open) in [("pr:2", 9, true), ("pr:3", 6, false), ("pr:4", 12, true)] {
            let mut r = item(key);
            r.open = open;
            act.put_work(&row_of(&r, key, None)).unwrap();
            act.tie(&tie(key, "pr:1", "replaces", t(at))).unwrap();
        }
        assert_eq!(
            facts(&act, &x, None).unwrap().replaced,
            Some((t(9), "pr:2".into()))
        );

        // A need item: its own values, asked while open, and whether it ties an open item.
        let n = item("need:c");
        act.put_work(&row_of(&n, "need:c", None)).unwrap();
        let f = facts(&act, &n, None).unwrap();
        assert!(f.asked && f.ties_open);
        assert_eq!(f.need.map(|n| n.review_start), Some(t(48)));

        // Its tied item closed: it ties nothing open.
        act.put_work(&row_of(
            &Item {
                open: false,
                ..x.clone()
            },
            "pr:1",
            None,
        ))
        .unwrap();
        assert!(!facts(&act, &n, None).unwrap().ties_open);

        // A status other than open, as a hand-written file may say, is no ask.
        act.put_need(&need("need:c", "waiting", None)).unwrap();
        assert!(!facts(&act, &n, None).unwrap().asked);
    }

    #[test]
    fn item_of_and_row_of_round_trip() {
        let mut x = item("pr:1");
        x.owner = Some("session:a".into());
        x.next = Next::Party("acme".into());
        x.by = Some(t(3));
        x.progress = Some(t(2));
        x.names = vec!["#1".into()];
        x.why = Some("conflicts".into());
        x.no_ai = true;
        x.moves.insert(Move::Progress, t(2));
        x.moves.insert(Move::Read, t(4));
        x.replaces = vec!["pr:0".into()];
        let row = row_of(&x, "pr:0", Some(t(9)));
        assert_eq!((row.anchor.as_str(), row.stuck_at), ("pr:0", Some(t(9))));
        assert_eq!(item_of(&row, vec!["pr:0".into()]), x);
    }
}
