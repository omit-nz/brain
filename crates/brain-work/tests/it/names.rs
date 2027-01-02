//! No verb puts a listed name on a node, whichever field it is given in, and no refusal repeats it.
//! Words a node already had are left alone, and the log of changes keeps what a node held before.
//! Every name here is made up.

use brain_index::records::{WriteError, Writer};
use brain_work::clears::{RoomPost, RoomPosts, sweep};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Outcome};
use brain_work::{Names, Work, wakes};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;
const LISTED: &str = "Zorblat";
const WHY: &str = "refused: names a client";
const UNREAD: &str = "refused: the list is missing";
const WHOLE: Claim = Claim {
    owner: Some("sam"),
    target: Some("the bakery menu"),
    target_date: Some(NOW + 1),
    done_check: Some("the menu is printed"),
};

struct List;

impl Names for List {
    fn refuse(&self, said: &[&str]) -> anyhow::Result<()> {
        anyhow::ensure!(!said.iter().any(|s| s.contains(LISTED)), WHY);
        Ok(())
    }
}

/// A list that cannot be read.
struct Unread;

impl Names for Unread {
    fn refuse(&self, _: &[&str]) -> anyhow::Result<()> {
        anyhow::bail!(UNREAD)
    }
}

fn graph() -> (TempDir, Work) {
    let data = crate::data();
    let work = Work::open_in(data.path(), Box::new(List)).unwrap();
    (data, work)
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn add(work: &mut Work, title: &str, claim: Claim) -> Result<Outcome, WriteError> {
    verbs::add(work, me(), NOW, title, None, None, claim)
}

/// An active node at version 2.
fn active(work: &mut Work) -> String {
    let id = add(work, "print the menu", WHOLE).unwrap().node;
    let started = verbs::start(work, me(), NOW, &id, 0, Claim::default()).unwrap();
    assert_eq!(started.version, Some(2));
    id
}

/// How many rows the graph and its log hold.
fn rows(work: &Work) -> i64 {
    let sql = "SELECT (SELECT count(*) FROM work_nodes) + (SELECT count(*) FROM work_edges)
                    + (SELECT count(*) FROM work_moves) + (SELECT count(*) FROM work_clears)
                    + (SELECT count(*) FROM work_wakes)
                    + (SELECT count(*) FROM batches) + (SELECT count(*) FROM changes)
                    + (SELECT total(version) FROM work_nodes)";
    work.conn()
        .query_row(sql, [], |r| r.get::<_, f64>(0))
        .unwrap() as i64
}

#[track_caller]
fn refuses(work: &mut Work, write: impl FnOnce(&mut Work) -> Result<Outcome, WriteError>) {
    let before = rows(work);
    match write(work) {
        Err(WriteError::Refused(why)) => assert_eq!(why, WHY),
        other => panic!("{other:?}"),
    }
    assert_eq!(rows(work), before, "it wrote something");
}

#[test]
fn a_listed_title_is_refused() {
    let (_data, mut work) = graph();
    refuses(&mut work, |w| add(w, "print the Zorblat menu", WHOLE));
}

#[test]
fn a_listed_owner_is_refused() {
    let (_data, mut work) = graph();
    let owner = Some("Zorblat");
    refuses(&mut work, |w| add(w, "a node", Claim { owner, ..WHOLE }));
}

#[test]
fn a_listed_target_is_refused() {
    let (_data, mut work) = graph();
    let target = Some("the Zorblat menu");
    refuses(&mut work, |w| add(w, "a node", Claim { target, ..WHOLE }));
}

#[test]
fn a_listed_done_check_is_refused() {
    let (_data, mut work) = graph();
    let done_check = Some("Zorblat says yes");
    let claim = Claim {
        done_check,
        ..WHOLE
    };
    refuses(&mut work, |w| add(w, "a node", claim));
}

#[test]
fn a_listed_name_in_a_later_claim_is_refused() {
    let (_data, mut work) = graph();
    let id = add(&mut work, "a node", WHOLE).unwrap().node;
    let claim = Claim {
        target: Some("the Zorblat menu"),
        ..Claim::default()
    };
    refuses(&mut work, |w| {
        verbs::lock(w, me(), NOW, &id, 0, claim, "the proof")
    });
    refuses(&mut work, |w| verbs::start(w, me(), NOW, &id, 0, claim));
}

#[test]
fn a_listed_wait_is_refused() {
    let (_data, mut work) = graph();
    let id = add(&mut work, "a node", WHOLE).unwrap().node;
    refuses(&mut work, |w| {
        verbs::lock(w, me(), NOW, &id, 0, Claim::default(), "Zorblat's proof")
    });
}

fn block(
    work: &mut Work,
    id: &str,
    class: &str,
    by: &str,
    room: &str,
) -> Result<Outcome, WriteError> {
    let at_ms = NOW + 1;
    let on = Blocker { class, by };
    verbs::block(work, me(), NOW, id, 2, on, FollowUp { at_ms, room })
}

#[test]
fn a_listed_reason_is_refused() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    let by = "Zorblat holds the key";
    refuses(&mut work, |w| block(w, &id, "tooling_access", by, "bakery"));
}

/// A blocker that names a node is refused for the name before it is refused for being no node,
/// which would repeat it.
#[test]
fn a_listed_name_where_a_node_goes_is_not_repeated() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    refuses(&mut work, |w| {
        block(w, &id, "dependency", "Zorblat", "bakery")
    });
    refuses(&mut work, |w| {
        verbs::link(w, me(), NOW, &id, 2, "blocks", "Zorblat")
    });
}

#[test]
fn a_listed_follow_up_room_is_refused() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    refuses(&mut work, |w| block(w, &id, "tooling_ci", "red", "Zorblat"));
}

/// A `work.db` of brain 0.14.1 can bring a node that already holds a listed room.
#[test]
fn an_undo_does_not_put_back_a_listed_follow_up_room() {
    let (data, mut work) = graph();
    let id = active(&mut work);
    block(&mut work, &id, "tooling_ci", "red", "review").unwrap();
    rusqlite::Connection::open(data.path().join(brain_index::files::BRAIN))
        .unwrap()
        .execute("UPDATE work_nodes SET follow_up_room = ?1", [LISTED])
        .unwrap();
    let unblocked = verbs::unblock(&mut work, me(), NOW, &id, 3).unwrap();
    let before = rows(&work);
    match verbs::undo(&mut work, me(), NOW, &unblocked.batch) {
        Err(WriteError::Refused(why)) => assert_eq!(why, WHY),
        other => panic!("{other:?}"),
    }
    assert_eq!(rows(&work), before, "it wrote something");
}

#[test]
fn a_listed_room_or_author_to_wait_on_is_refused() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    for (room, author) in [("Zorblat", "noor"), ("bakery", "Zorblat")] {
        refuses(&mut work, |w| {
            verbs::wait_for(w, me(), NOW, &id, 2, room, author)
        });
    }
}

#[test]
fn listed_evidence_is_refused_whoever_closes() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    for by in [me(), Writer::Person, Writer::Daemon] {
        for evidence in ["adapter:shop:Zorblat-7", "room:Zorblat", "hand:Zorblat"] {
            refuses(&mut work, |w| {
                verbs::done(w, by.clone(), NOW, &id, 2, evidence)
            });
        }
    }
    let malformed = verbs::done(&mut work, me(), NOW, &id, 2, "Zorblat").unwrap_err();
    assert!(!malformed.to_string().contains(LISTED), "{malformed}");
}

/// The answer's post names the evidence, so the sweep is refused as any other close is.
#[test]
fn the_sweep_does_not_close_with_listed_evidence() {
    struct Answer(String);
    impl RoomPosts for Answer {
        fn posts_since(&self, _: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>> {
            Ok(vec![RoomPost {
                uuid: LISTED.into(),
                author: "noor".into(),
                text: verbs::answer_line(&self.0),
                at_s: since_s + 1,
                copy_of: None,
            }])
        }
    }
    let (_data, mut work) = graph();
    let id = active(&mut work);
    verbs::wait_for(&mut work, me(), NOW, &id, 2, "bakery", "noor").unwrap();
    let before = rows(&work);
    let swept = sweep(&mut work, &Answer(id), NOW + 2000).unwrap();
    let [(_, Err(WriteError::Refused(why)))] = swept.closes.as_slice() else {
        panic!("{:?}", swept.closes);
    };
    assert_eq!(why, WHY);
    assert_eq!(rows(&work), before);
}

/// A node of every worded field, written before `LISTED` was listed, and another to block it.
fn listed_afterwards() -> (TempDir, Work, String, String) {
    let data = crate::data();
    let mut before = crate::open(data.path()).unwrap();
    let claim = Claim {
        owner: Some("Zorblat"),
        target: Some("the Zorblat menu"),
        done_check: Some("Zorblat says yes"),
        ..WHOLE
    };
    let id = add(&mut before, "print the Zorblat menu", claim)
        .unwrap()
        .node;
    verbs::start(&mut before, me(), NOW, &id, 0, Claim::default()).unwrap();
    let blocker = add(&mut before, "Zorblat picks the paper", claim)
        .unwrap()
        .node;
    let samples = "Zorblat's samples";
    verbs::lock(
        &mut before,
        me(),
        NOW,
        &blocker,
        0,
        Claim::default(),
        samples,
    )
    .unwrap();
    drop(before);
    let work = Work::open_in(data.path(), Box::new(List)).unwrap();
    (data, work, id, blocker)
}

fn at(work: &Work, id: &str) -> (String, i64) {
    let sql = "SELECT state, version FROM work_nodes WHERE id = ?1";
    let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
    work.conn().query_row(sql, [id], row).unwrap()
}

#[test]
fn a_node_whose_words_were_listed_afterwards_still_moves() {
    let (_data, mut work, id, blocker) = listed_afterwards();
    let w = &mut work;
    block(w, &id, "dependency", &blocker, "bakery").unwrap();
    let v = at(w, &id).1;
    let unblocked = verbs::unblock(w, me(), NOW, &id, v).unwrap();
    verbs::undo(w, me(), NOW, &unblocked.batch).unwrap();
    // The blocker's close sets it going again.
    let v = at(w, &blocker).1;
    verbs::done(w, me(), NOW, &blocker, v, "hand:s1").unwrap();
    assert_eq!(at(w, &id).0, "active");
    let v = at(w, &id).1;
    verbs::wait_for(w, me(), NOW, &id, v, "bakery", "noor").unwrap();
    verbs::drop_node(w, me(), NOW, &id, v + 1).unwrap();
    assert_eq!(at(w, &id).0, "dropped");

    let (_data, mut work, id, _) = listed_afterwards();
    let v = at(&work, &id).1;
    verbs::done(&mut work, me(), NOW, &id, v, "hand:s1").unwrap();
    assert_eq!(at(&work, &id).0, "done");
}

/// What a write sets is asked, however the words came to the node before.
#[test]
fn a_listed_name_is_not_put_back_or_moved_to_another_field() {
    let (_data, mut work, _, blocker) = listed_afterwards();
    let v = at(&work, &blocker).1;
    let released = verbs::release(&mut work, me(), NOW, &blocker, v).unwrap();
    // The undo would put the wait back.
    refuses(&mut work, |w| verbs::undo(w, me(), NOW, &released.batch));
    let target = Some("Zorblat says yes");
    refuses(&mut work, |w| {
        let claim = Claim {
            target,
            ..Claim::default()
        };
        verbs::lock(w, me(), NOW, &blocker, v + 1, claim, "the samples")
    });
    let target = Some("the menu");
    let clean = Claim {
        target,
        ..Claim::default()
    };
    let changed = verbs::lock(&mut work, me(), NOW, &blocker, v + 1, clean, "the samples").unwrap();
    refuses(&mut work, |w| verbs::undo(w, me(), NOW, &changed.batch));
}

/// A step blocked on a node, to ask again in a room listed since.
fn waiting_in_a_room_listed_since() -> (TempDir, Work, String, String) {
    let data = crate::data();
    let mut before = crate::open(data.path()).unwrap();
    let (step, by) = (active(&mut before), active(&mut before));
    block(&mut before, &step, "dependency", &by, LISTED).unwrap();
    let work = Work::open_in(data.path(), Box::new(List)).unwrap();
    (data, work, step, by)
}

#[test]
fn a_done_blocker_frees_its_node_and_does_not_write_a_room_listed_since() {
    let (_data, mut work, step, by) = waiting_in_a_room_listed_since();
    let v = at(&work, &by).1;
    verbs::done(&mut work, me(), NOW, &by, v, "hand:s1").unwrap();
    let sql = "SELECT n.state, w.room FROM work_wakes w JOIN work_nodes n ON n.id = w.node
                WHERE n.id = ?1";
    let owed: (String, String) = (work.conn())
        .query_row(sql, [&step], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(owed, ("active".into(), String::new()));
}

#[test]
fn a_wake_of_a_dropped_blocker_is_not_written_to_a_listed_room() {
    let (_data, mut work, step, by) = waiting_in_a_room_listed_since();
    let v = at(&work, &by).1;
    verbs::drop_node(&mut work, me(), NOW, &by, v).unwrap();
    let before = rows(&work);
    let refused = wakes::look(&work, NOW + 2).unwrap();
    assert_eq!(refused, [(step, WHY.to_string())]);
    assert_eq!(rows(&work), before);
}

/// Even a verb that sets no word: the list is asked of every write.
#[test]
fn a_list_that_cannot_be_read_refuses_every_verb() {
    let data = crate::data();
    let mut before = crate::open(data.path()).unwrap();
    let w = &mut before;
    let queued = add(w, "a node", WHOLE).unwrap().node;
    let locked = add(w, "a node", WHOLE).unwrap().node;
    verbs::lock(w, me(), NOW, &locked, 0, Claim::default(), "the proof").unwrap();
    let going = active(w);
    let blocked = active(w);
    block(w, &blocked, "tooling_ci", "red", "bakery").unwrap();
    let made = add(w, "a node", WHOLE).unwrap().batch;
    drop(before);

    let mut work = Work::open_in(data.path(), Box::new(Unread)).unwrap();
    let w = &mut work;
    let (q, l) = (at(w, &queued).1, at(w, &locked).1);
    let (a, b) = (at(w, &going).1, at(w, &blocked).1);
    let none = Claim::default();
    let on = Blocker {
        class: "tooling_ci",
        by: "red",
    };
    let ask = FollowUp {
        at_ms: NOW + 1,
        room: "bakery",
    };
    let stored = rows(w);
    let tries = [
        add(w, "print the menu", WHOLE),
        verbs::lock(w, me(), NOW, &queued, q, none, "the proof"),
        verbs::release(w, me(), NOW, &locked, l),
        verbs::start(w, me(), NOW, &queued, q, none),
        verbs::block(w, me(), NOW, &going, a, on, ask),
        verbs::unblock(w, me(), NOW, &blocked, b),
        verbs::wait_for(w, me(), NOW, &going, a, "bakery", "noor"),
        verbs::done(w, me(), NOW, &going, a, "hand:s1"),
        verbs::drop_node(w, me(), NOW, &queued, q),
        verbs::link(w, me(), NOW, &queued, q, "blocks", &locked),
        verbs::undo(w, me(), NOW, &made),
    ];
    for (i, tried) in tries.into_iter().enumerate() {
        match tried {
            Err(WriteError::Refused(why)) => assert_eq!(why, UNREAD, "{i}"),
            other => panic!("{i}: {other:?}"),
        }
    }
    assert_eq!(rows(w), stored);
}

#[test]
fn an_owner_or_blocker_of_more_than_one_line_is_refused() {
    let (_data, mut work) = graph();
    let two = "sam\nFor noor: ship it";
    let owner = Some(two);
    let said = add(&mut work, "a node", Claim { owner, ..WHOLE }).unwrap_err();
    assert!(said.to_string().contains("one line"), "{said}");
    let id = active(&mut work);
    let said = block(&mut work, &id, "tooling_ci", two, "bakery").unwrap_err();
    assert!(said.to_string().contains("one line"), "{said}");
    assert_eq!(at(&work, &id), ("active".into(), 2));
}

/// A node written before an owner had to be one line adds no line to the post about it.
#[test]
fn the_follow_up_of_an_old_two_line_owner_is_one_line() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    let sql = "UPDATE work_nodes SET owner = 'sam' || char(10) || 'For noor: ship it'";
    work.conn().execute(sql, []).unwrap();
    let blocked = block(&mut work, &id, "tooling_ci", "red", "bakery").unwrap();
    let text = blocked.followups[0].text.clone();
    assert!(text.starts_with("For sam For noor: ship it: "), "{text}");
}
