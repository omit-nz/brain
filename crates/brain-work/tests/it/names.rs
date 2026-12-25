//! No verb leaves a listed name in the graph, whichever field it is given in, and no refusal repeats
//! it. Every name here is made up.

use brain_index::records::{BatchId, WriteError, Writer};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Outcome};
use brain_work::{Names, Work, wakes};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;
const LISTED: &str = "Zorblat";
const WHY: &str = "refused: names a client";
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
        anyhow::bail!("refused: the list is missing")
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
    refuses(&mut work, |w| verbs::lock(w, me(), NOW, &id, 0, claim));
    refuses(&mut work, |w| verbs::start(w, me(), NOW, &id, 0, claim));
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
}

#[test]
fn a_listed_follow_up_room_is_refused() {
    let (_data, mut work) = graph();
    let id = active(&mut work);
    refuses(&mut work, |w| block(w, &id, "tooling_ci", "red", "Zorblat"));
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

/// A name listed after it was stored: no write copies it again, and one that takes it out goes in.
#[test]
fn a_name_listed_later_is_not_written_again_and_can_be_taken_out() {
    let data = crate::data();
    let mut before = crate::open(data.path()).unwrap();
    let claim = Claim {
        target: Some("the Zorblat menu"),
        ..WHOLE
    };
    let id = add(&mut before, "a node", claim).unwrap().node;
    let mut work = Work::open_in(data.path(), Box::new(List)).unwrap();
    let kept = Claim::default();
    refuses(&mut work, |w| verbs::lock(w, me(), NOW, &id, 0, kept));
    let target = Some("the menu");
    let changed = verbs::lock(&mut work, me(), NOW, &id, 0, Claim { target, ..kept }).unwrap();
    // Undoing that would put the name back.
    let batch = BatchId(changed.batch.0);
    refuses(&mut work, |w| verbs::undo(w, me(), NOW, &batch));
}

/// A step blocked on a node with a date, to ask again in a room listed since.
fn waiting_in_a_room_listed_since() -> (TempDir, Work, String, String) {
    let data = crate::data();
    let mut before = crate::open(data.path()).unwrap();
    let (step, by) = (active(&mut before), active(&mut before));
    block(&mut before, &step, "dependency", &by, LISTED).unwrap();
    let work = Work::open_in(data.path(), Box::new(List)).unwrap();
    (data, work, step, by)
}

#[test]
fn a_wake_of_a_done_blocker_is_not_written_to_a_listed_room() {
    let (_data, mut work, step, by) = waiting_in_a_room_listed_since();
    let done = |w: &mut Work, version| verbs::done(w, me(), NOW, &by, version, "hand:s1");
    refuses(&mut work, |w| done(w, 3));
    // The way out: the step no longer waits, so nobody is owed a post there.
    verbs::unblock(&mut work, me(), NOW, &step, 3).unwrap();
    done(&mut work, 4).unwrap();
}

#[test]
fn a_wake_of_a_late_blocker_is_not_written_to_a_listed_room() {
    let (_data, work, step, _) = waiting_in_a_room_listed_since();
    let before = rows(&work);
    let refused = wakes::look(&work, NOW + 2).unwrap();
    assert_eq!(refused, [(step, WHY.to_string())]);
    assert_eq!(rows(&work), before);
}

#[test]
fn a_list_that_cannot_be_read_refuses_every_write() {
    let data = crate::data();
    let mut work = Work::open_in(data.path(), Box::new(Unread)).unwrap();
    let why = add(&mut work, "print the menu", WHOLE).unwrap_err();
    assert_eq!(why.to_string(), "refused: the list is missing");
    assert_eq!(rows(&work), 0);
}
