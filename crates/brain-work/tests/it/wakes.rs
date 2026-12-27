//! What a blocked node's owner is owed about its blocker, and when it no longer is.

use brain_index::records::{BatchId, Writer};
use brain_work::verbs::{self, Blocker, Claim, FollowUp};
use brain_work::wakes::{Wake, look, next};
use brain_work::{Work, set_wake_posted};
use rusqlite::Connection;
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_999;
const DAY: i64 = 86_400_000;
/// A blocker's own date, and its hard one.
const TARGET: i64 = NOW + DAY;
const DUE: i64 = NOW + 2 * DAY;

struct Graph {
    work: Work,
    _data: TempDir,
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: Work::open_in(data.path()).unwrap(),
        _data: data,
    }
}

impl Graph {
    fn conn(&mut self) -> &mut Connection {
        self.work.conn()
    }

    fn version(&mut self, id: &str) -> i64 {
        let sql = "SELECT version FROM work_nodes WHERE id = ?1";
        self.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    /// A locked node with both dates.
    fn locked(&mut self, owner: &str) -> String {
        let claim = Claim {
            owner: Some(owner),
            target: Some("the bakery menu"),
            target_date: Some(TARGET),
            done_check: Some("the menu is printed"),
        };
        let title = "a secret title";
        let id = verbs::add(self.conn(), me(), NOW, title, None, Some(DUE), claim)
            .unwrap()
            .node;
        verbs::lock(
            self.conn(),
            me(),
            NOW,
            &id,
            0,
            Claim::default(),
            "the proof",
        )
        .unwrap();
        id
    }

    fn block(&mut self, id: &str, class: &str, by: &str, at: i64) -> BatchId {
        let version = self.version(id);
        let ask_again = FollowUp {
            at_ms: at + 9 * DAY,
            room: "bakery",
        };
        verbs::block(
            self.conn(),
            me(),
            at,
            id,
            version,
            Blocker { class, by },
            ask_again,
        )
        .unwrap()
        .batch
    }

    /// Sam's step, blocked at `at` on Noor's decision.
    fn waiting(&mut self, at: i64) -> (String, String) {
        let (step, decision) = (self.locked("sam"), self.locked("noor"));
        let version = self.version(&step);
        verbs::start(self.conn(), me(), NOW, &step, version, Claim::default()).unwrap();
        self.block(&step, "owner_decision", &decision, at);
        (step, decision)
    }

    fn done(&mut self, id: &str) -> BatchId {
        let version = self.version(id);
        verbs::done(self.conn(), me(), NOW, id, version, "hand:s1")
            .unwrap()
            .batch
    }

    fn drop_at(&mut self, id: &str, at: i64) -> BatchId {
        let version = self.version(id);
        verbs::drop_node(self.conn(), me(), at, id, version)
            .unwrap()
            .batch
    }

    fn unblock(&mut self, id: &str) -> BatchId {
        let version = self.version(id);
        verbs::unblock(self.conn(), me(), NOW, id, version)
            .unwrap()
            .batch
    }

    fn undo(&mut self, batch: &BatchId) {
        verbs::undo(self.conn(), me(), NOW, batch).unwrap();
    }

    /// What is owed after a look at `at`.
    fn owed(&mut self, at: i64) -> Vec<Wake> {
        look(self.conn(), at).unwrap();
        let mut owed: Vec<Wake> = Vec::new();
        while let Some(wake) = next(self.conn(), owed.last().map_or("", |w| w.id.as_str())).unwrap()
        {
            owed.push(wake);
        }
        owed
    }

    /// Posts what is owed at `at`; its words.
    fn posted(&mut self, at: i64) -> Vec<String> {
        let owed = self.owed(at);
        for wake in &owed {
            assert_eq!(wake.room, "bakery");
            set_wake_posted(self.conn(), &wake.id, at).unwrap();
        }
        owed.into_iter().map(|w| w.text).collect()
    }

    fn rows(&mut self) -> i64 {
        let sql = "SELECT count(*) FROM work_wakes";
        self.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn freed(step: &str, by: &str) -> String {
    format!("For sam: work:{step} is free because work:{by} is done.")
}

fn dropped(step: &str, by: &str) -> String {
    format!(
        "For sam: work:{step} is still blocked on work:{by}, which was dropped, so no answer is \
         coming."
    )
}

fn late(step: &str, by: &str) -> String {
    format!("For sam: work:{step} is still blocked on work:{by}, which has passed its date.")
}

const NONE: [&str; 0] = [];

#[test]
fn a_done_blocker_owes_its_wake_in_the_same_batch() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    let BatchId(batch) = g.done(&decision);
    // Before any look: the write itself owes it.
    let kept: (String, String, i64) = g
        .conn()
        .query_row("SELECT node, batch, at FROM work_wakes", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(kept, (step.clone(), batch, NOW));
    assert_eq!(g.posted(NOW), [freed(&step, &decision)]);
    assert_eq!(g.posted(NOW + 9 * DAY), NONE);
}

#[test]
fn each_node_a_blocker_held_has_its_own_wake() {
    let mut g = graph();
    let (one, decision) = g.waiting(NOW);
    let (two, other) = g.waiting(NOW);
    g.unblock(&two);
    g.block(&two, "dependency", &decision, NOW);
    g.done(&decision);
    let mut said = g.posted(NOW);
    said.sort();
    let mut both = [freed(&one, &decision), freed(&two, &decision)];
    both.sort();
    assert_eq!(said, both);
    g.done(&other);
    assert_eq!(g.posted(NOW), NONE);
}

#[test]
fn an_unblock_by_hand_owes_nothing() {
    let mut g = graph();
    let (step, _) = g.waiting(NOW);
    g.unblock(&step);
    assert_eq!(g.posted(DUE + 1), NONE);
}

#[test]
fn an_undo_back_into_blocked_takes_the_wake_back_and_a_later_done_owes_one() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    let done = g.done(&decision);
    g.undo(&done);
    assert_eq!(g.rows(), 0);
    assert_eq!(g.posted(NOW), NONE);
    g.done(&decision);
    assert_eq!(g.posted(NOW), [freed(&step, &decision)]);
}

#[test]
fn an_undone_unblock_still_knows_its_room() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    let unblock = g.unblock(&step);
    g.undo(&unblock);
    g.done(&decision);
    assert_eq!(g.posted(NOW), [freed(&step, &decision)]);
}

#[test]
fn a_wake_for_a_node_that_moved_on_is_let_go() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    g.done(&decision);
    let on = g.locked("noor");
    let block = g.block(&step, "dependency", &on, NOW);
    assert_eq!(g.owed(NOW), []);
    // Gone, not kept for a day it would no longer be news.
    g.undo(&block);
    assert_eq!(g.owed(NOW), []);
    assert_eq!(g.rows(), 0);
}

#[test]
fn a_dropped_blocker_owes_one_wake_and_its_node_stays_blocked() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    let drop = g.drop_at(&decision, NOW + 1);
    assert_eq!(g.posted(NOW + 2), [dropped(&step, &decision)]);
    // Nor is a dropped blocker late.
    assert_eq!(g.posted(DUE + 1), NONE);
    let sql = "SELECT state FROM work_nodes WHERE id = ?1";
    let state: String = g.conn().query_row(sql, [&step], |r| r.get(0)).unwrap();
    assert_eq!(state, "blocked");
    // Taken back and dropped again, it is news again.
    g.undo(&drop);
    assert_eq!(g.posted(NOW + 2), NONE);
    g.drop_at(&decision, NOW + 3);
    assert_eq!(g.posted(NOW + 4), [dropped(&step, &decision)]);
}

#[test]
fn a_drop_undone_before_its_post_owes_nothing() {
    let mut g = graph();
    let (_, decision) = g.waiting(NOW);
    let drop = g.drop_at(&decision, NOW + 1);
    assert_eq!(g.owed(NOW + 2).len(), 1);
    g.undo(&drop);
    assert_eq!(g.owed(NOW + 2), []);
}

#[test]
fn a_node_unblocked_before_its_post_is_not_told_of_the_drop() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    g.drop_at(&decision, NOW + 1);
    assert_eq!(g.owed(NOW + 2).len(), 1);
    g.unblock(&step);
    // Not even by a caller that has not looked again.
    assert_eq!(next(g.conn(), "").unwrap(), None);
    assert_eq!(g.owed(NOW + 2), []);
}

#[test]
fn each_date_of_a_blocker_that_passes_owes_one_wake() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    assert_eq!(g.posted(TARGET), NONE);
    assert_eq!(g.posted(TARGET + 1), [late(&step, &decision)]);
    assert_eq!(g.posted(TARGET + 2), NONE);
    assert_eq!(g.posted(DUE + 1), [late(&step, &decision)]);
    assert_eq!(g.posted(DUE + 9 * DAY), NONE);
}

#[test]
fn two_dates_passed_by_one_look_owe_one_wake() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    assert_eq!(g.posted(DUE + 1), [late(&step, &decision)]);
    assert_eq!(g.posted(DUE + 2), NONE);
}

#[test]
fn a_date_already_past_when_the_node_blocked_owes_nothing() {
    let mut g = graph();
    g.waiting(DUE + 1);
    assert_eq!(g.posted(DUE + 9 * DAY), NONE);
}

#[test]
fn a_blocker_done_before_its_post_is_no_longer_late() {
    let mut g = graph();
    let (step, decision) = g.waiting(NOW);
    assert_eq!(g.owed(TARGET + 1).len(), 1);
    g.done(&decision);
    assert_eq!(g.posted(TARGET + 2), [freed(&step, &decision)]);
}

#[test]
fn a_reason_that_spells_a_node_id_owes_nothing() {
    let mut g = graph();
    let (step, _) = g.waiting(NOW);
    g.unblock(&step);
    let other = g.locked("noor");
    g.block(&step, "missing_ruling", &other, NOW);
    assert_eq!(g.posted(DUE + 1), NONE);
    g.drop_at(&other, NOW);
    assert_eq!(g.posted(DUE + 1), NONE);
}
