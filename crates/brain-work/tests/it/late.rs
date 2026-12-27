//! Open nodes past a date or soon to reach one, told once ahead of each date and once after it in
//! the room the person names. Every name here is made up.

use std::time::Duration;

use brain_index::db;
use brain_index::records::Writer;
use brain_work::late::{LateNode, Owed, Ring, look, owed, still};
use brain_work::verbs::{self, Claim, Refresh};
use brain_work::{FILE, MIGRATIONS, Names, Work, set_late_posted};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;
/// Further apart than the day a date is told of ahead, so a look at one date is clear of the next.
const WEEK: i64 = 7 * DAY;
const TARGET: i64 = NOW + WEEK;
const DUE: i64 = NOW + 2 * WEEK;
const ROOM: &str = "late";

/// A post owed, with what it tells of now.
#[derive(Debug, Clone, PartialEq)]
struct LatePost {
    owed: Owed,
    nodes: Vec<LateNode>,
}

struct Graph {
    work: Work,
    data: TempDir,
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: crate::open(data.path()).unwrap(),
        data,
    }
}

impl Graph {
    fn add(&mut self, owner: &str, target_date: Option<i64>, due: Option<i64>) -> String {
        let claim = Claim {
            owner: Some(owner),
            target: Some("the bakery menu"),
            target_date,
            done_check: Some("the menu is printed"),
        };
        verbs::add(&mut self.work, me(), NOW, "a node", None, due, claim)
            .unwrap()
            .node
    }

    fn version(&self, id: &str) -> i64 {
        let sql = "SELECT version FROM work_nodes WHERE id = ?1";
        (self.work.conn())
            .query_row(sql, [id], |r| r.get(0))
            .unwrap()
    }

    fn drop_it(&mut self, id: &str) -> verbs::Outcome {
        let v = self.version(id);
        verbs::drop_node(&mut self.work, me(), NOW, id, v).unwrap()
    }

    /// Claims it for another date, then gives it back.
    fn move_to(&mut self, id: &str, date: i64) {
        let v = self.version(id);
        let claim = Claim {
            target_date: Some(date),
            ..Claim::default()
        };
        verbs::lock(&mut self.work, me(), NOW, id, v, claim, "the oven maker").unwrap();
        verbs::release(&mut self.work, me(), NOW, id, v + 1).unwrap();
    }

    fn owed(&mut self, room: &str, at: i64) -> Vec<LatePost> {
        assert_eq!(look(&mut self.work, room, None, &[], at).unwrap(), []);
        self.unposted(at)
    }

    fn unposted(&mut self, at: i64) -> Vec<LatePost> {
        let mut all = Vec::new();
        for owed in owed(&self.work).unwrap() {
            let nodes = still(&mut self.work, &owed.id, at).unwrap();
            if !nodes.is_empty() {
                all.push(LatePost { owed, nodes });
            }
        }
        all
    }

    /// Posts what is owed in `room` at `at`: of each post, each node with its date.
    fn posted(&mut self, room: &str, at: i64) -> Vec<Vec<(String, i64)>> {
        let owed = self.owed(room, at);
        for post in &owed {
            assert_eq!(post.owed.room, room);
            set_late_posted(&self.work, &post.owed.id, at).unwrap();
        }
        owed.into_iter()
            .map(|p| p.nodes.into_iter().map(|n| (n.node, n.date)).collect())
            .collect()
    }

    /// The room is named while nothing is late.
    fn named(&mut self) {
        assert_eq!(self.posted(ROOM, NOW), NONE);
    }
}

const NONE: [Vec<(String, i64)>; 0] = [];

#[test]
fn each_date_a_node_passes_is_told_once() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), Some(DUE));
    g.named();
    assert_eq!(g.posted(ROOM, TARGET), [[(id.clone(), TARGET)]]);
    let first = g.owed(ROOM, TARGET + 1);
    let node = &first[0].nodes[0];
    assert_eq!(node.owner, "sam");
    assert_eq!((node.is_target, node.is_due), (true, false));
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id.clone(), TARGET)]]);
    assert_eq!(g.posted(ROOM, TARGET + 2), NONE);
    let second = g.owed(ROOM, DUE + 1);
    let node = &second[0].nodes[0];
    assert_eq!((node.is_target, node.is_due), (false, true));
    assert_eq!(g.posted(ROOM, DUE + 1), [[(id, DUE)]]);
    assert_eq!(g.posted(ROOM, DUE + 9 * DAY), NONE);
}

#[test]
fn one_date_that_is_both_is_told_once_as_both() {
    let mut g = graph();
    g.add(" ", Some(DUE), Some(DUE));
    g.named();
    let owed = g.owed(ROOM, DUE + 1);
    assert_eq!(owed.len(), 1);
    let node = &owed[0].nodes[0];
    assert_eq!(owed[0].nodes.len(), 1);
    assert_eq!(
        (node.is_target, node.is_due, node.owner.as_str()),
        (true, true, "")
    );
}

#[test]
fn nodes_that_pass_a_date_between_two_looks_are_one_post() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let two = g.add("noor", Some(TARGET + 1), None);
    let three = g.add("noor", Some(DUE), None);
    g.named();
    let both = vec![(one, TARGET), (two, TARGET + 1)];
    assert_eq!(g.posted(ROOM, DUE - 2 * DAY), [both]);
    assert_eq!(g.posted(ROOM, DUE + 1), [[(three, DUE)]]);
}

#[test]
fn what_is_late_when_the_room_is_named_is_one_post() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), Some(DUE));
    let two = g.add("noor", Some(TARGET + 1), None);
    let dropped = g.add("noor", Some(TARGET), None);
    g.drop_it(&dropped);
    let all = vec![(one.clone(), TARGET), (two.clone(), TARGET + 1), (one, DUE)];
    assert_eq!(g.posted(ROOM, DUE + 1), [all]);
    assert_eq!(g.posted(ROOM, DUE + 2), NONE);
}

#[test]
fn another_room_is_told_what_the_first_was_not() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(one, TARGET)]]);
    let two = g.add("sam", Some(TARGET + 1), None);
    let three = g.add("sam", Some(TARGET + 2), None);
    // Owed in the first, and never made there.
    assert_eq!(g.owed(ROOM, DUE).len(), 1);
    let both = vec![(two, TARGET + 1), (three, TARGET + 2)];
    assert_eq!(g.posted("bakery", DUE), [both]);
}

#[test]
fn a_date_that_moves_is_told_when_the_new_one_passes() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    g.named();
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id.clone(), TARGET)]]);
    g.move_to(&id, DUE);
    assert_eq!(g.posted(ROOM, DUE - 2 * DAY), NONE);
    assert_eq!(g.posted(ROOM, DUE + 1), [[(id.clone(), DUE)]]);
    // Back to a date it was told of.
    g.move_to(&id, TARGET);
    assert_eq!(g.posted(ROOM, DUE + 2), NONE);
}

#[test]
fn a_post_owed_keeps_its_id_until_it_is_made() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    g.named();
    let first = g.owed(ROOM, TARGET + 1);
    g.work = crate::open(g.data.path()).unwrap();
    assert_eq!(owed(&g.work).unwrap(), [first[0].owed.clone()]);
    assert_eq!(g.owed(ROOM, TARGET + 9), first);
}

#[test]
fn what_is_no_longer_late_is_let_go_and_told_if_it_is_again() {
    let mut g = graph();
    let (one, two) = (
        g.add("sam", Some(TARGET), None),
        g.add("noor", Some(TARGET), None),
    );
    assert_eq!(g.owed(ROOM, DUE)[0].nodes.len(), 2);
    let dropped = g.drop_it(&one);
    // Not even by a caller that has not looked again.
    let left = g.unposted(DUE);
    assert_eq!(left[0].nodes.len(), 1);
    assert_eq!(left[0].nodes[0].node, two);
    g.move_to(&two, NOW + 9 * WEEK);
    assert_eq!(g.unposted(DUE), []);
    assert_eq!(owed(&g.work).unwrap(), []);
    verbs::undo(&mut g.work, me(), NOW, &dropped.batch).unwrap();
    assert_eq!(g.posted(ROOM, DUE), [[(one, TARGET)]]);
}

#[test]
fn a_node_told_of_can_still_be_undone() {
    let mut g = graph();
    let claim = Claim {
        target_date: Some(TARGET),
        ..Claim::default()
    };
    let added = verbs::add(&mut g.work, me(), NOW, "a node", None, None, claim).unwrap();
    assert_eq!(g.posted(ROOM, DUE).len(), 1);
    verbs::undo(&mut g.work, me(), NOW, &added.batch).unwrap();
    assert_eq!(g.posted(ROOM, DUE), NONE);
}

struct List;

impl Names for List {
    fn refuse(&self, said: &[&str]) -> anyhow::Result<()> {
        anyhow::ensure!(
            !said.iter().any(|s| s.contains("Zorblat")),
            "refused: names a client"
        );
        Ok(())
    }
}

#[test]
fn an_owner_listed_since_is_left_out_and_the_others_are_told() {
    let mut g = graph();
    let listed = g.add("Zorblat", Some(TARGET), None);
    let other = g.add("noor", Some(TARGET), None);
    // Owed before the name was listed.
    assert_eq!(g.owed(ROOM, DUE)[0].nodes.len(), 2);
    g.work = Work::open_in(g.data.path(), Box::new(List)).unwrap();
    let left = g.unposted(DUE);
    assert_eq!(left[0].nodes.len(), 1);
    assert_eq!(left[0].nodes[0].node, other);
    let refused = look(&mut g.work, ROOM, None, &[], DUE).unwrap();
    assert_eq!(refused, [(listed, "refused: names a client".to_string())]);
    assert_eq!(g.unposted(DUE), left);
}

#[test]
fn a_listed_room_is_not_written() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    g.work = Work::open_in(g.data.path(), Box::new(List)).unwrap();
    let why = look(&mut g.work, "Zorblat", None, &[], DUE).unwrap_err();
    assert_eq!(why.to_string(), "refused: names a client");
    let sql = "SELECT count(*) FROM work_late_posts";
    let rows: i64 = g.work.conn().query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn another_room_takes_over_only_what_is_owed_in_its_own_vault() {
    let mut g = graph();
    g.work = g.work.in_vault("one".into());
    g.add("sam", Some(TARGET), None);
    let first = g.owed(ROOM, DUE);
    assert_eq!(first[0].owed.vault, "one");
    g.work = crate::open(g.data.path()).unwrap().in_vault("two".into());
    assert_eq!(g.owed("bakery", DUE), first);
    g.work = crate::open(g.data.path()).unwrap().in_vault("one".into());
    assert_eq!(g.owed("bakery", DUE)[0].owed.room, "bakery");
}

#[test]
fn two_looks_with_no_post_between_them_owe_one_post() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let two = g.add("noor", Some(DUE), None);
    assert_eq!(g.owed(ROOM, TARGET + 1).len(), 1);
    let both = vec![(one, TARGET), (two, DUE)];
    assert_eq!(g.posted(ROOM, DUE + 1), [both]);
}

#[test]
fn a_post_that_may_be_made_already_is_left_as_it_is() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    let two = g.add("noor", Some(DUE), None);
    let first = g.owed(ROOM, TARGET + 1).remove(0);
    look(
        &mut g.work,
        ROOM,
        None,
        std::slice::from_ref(&first.owed.id),
        DUE + 1,
    )
    .unwrap();
    let owed = g.unposted(DUE + 1);
    assert_eq!(owed.len(), 2);
    assert_eq!(owed[0], first);
    assert_eq!(owed[1].nodes.len(), 1);
    assert_eq!(owed[1].nodes[0].node, two);
}

const HOUR: i64 = 3_600_000;

/// Every room is open but `lane-sam-gone` and one that is no room name.
fn open(room: &str) -> bool {
    room.is_ascii() && room != "lane-sam-gone"
}

const RING: Ring = Ring {
    shape: "lane-{owner}",
    open: &open,
};

/// Looks, and posts all that is owed: of each post, its room and its nodes.
fn told(g: &mut Graph, named: &str, ring: Option<&Ring>, at: i64) -> Vec<(String, Vec<String>)> {
    assert_eq!(look(&mut g.work, named, ring, &[], at).unwrap(), []);
    let mut posts = Vec::new();
    for post in g.unposted(at) {
        set_late_posted(&g.work, &post.owed.id, at).unwrap();
        let nodes = post.nodes.into_iter().map(|n| n.node).collect();
        posts.push((post.owed.room, nodes));
    }
    posts.sort();
    posts
}

fn rung(g: &mut Graph, at: i64) -> Vec<(String, Vec<String>)> {
    told(g, ROOM, Some(&RING), at)
}

fn post(room: &str, nodes: &[&String]) -> (String, Vec<String>) {
    (
        room.to_string(),
        nodes.iter().map(|n| n.to_string()).collect(),
    )
}

#[test]
fn the_owner_is_rung_first_and_the_named_room_an_hour_later_if_still_late() {
    let mut g = graph();
    let one = g.add("Sam Baker", Some(TARGET), None);
    let two = g.add("noor", Some(TARGET), None);
    let three = g.add("noor", Some(TARGET + 1), None);
    let at = TARGET + 2;
    assert_eq!(
        rung(&mut g, at),
        [
            post("lane-noor", &[&two, &three]),
            post("lane-sam-baker", &[&one]),
        ]
    );
    assert_eq!(rung(&mut g, at + HOUR - 1), []);
    g.drop_it(&two);
    g.move_to(&three, DUE);
    assert_eq!(rung(&mut g, at + HOUR), [post(ROOM, &[&one])]);
    assert_eq!(rung(&mut g, at + 3 * HOUR), []);
}

#[test]
fn an_owner_with_no_room_is_told_of_in_the_named_one_at_once() {
    let mut g = graph();
    let gone = g.add("sam gone", Some(TARGET), None);
    let odd = g.add("Zoë", Some(TARGET + 1), None);
    let none = g.add(" ", Some(TARGET + 2), None);
    assert_eq!(rung(&mut g, DUE), [post(ROOM, &[&gone, &odd, &none])]);
    assert_eq!(rung(&mut g, DUE + HOUR), []);
}

#[test]
fn a_post_still_owed_to_the_named_room_does_not_ring_the_owner_again() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    assert_eq!(rung(&mut g, TARGET + 1), [post("lane-sam", &[&one])]);
    let ring = Ring {
        shape: "lane-{owner}",
        open: &|_| true,
    };
    // Owed to the named room and never made, while something else turns late.
    look(&mut g.work, ROOM, Some(&ring), &[], TARGET + 1 + HOUR).unwrap();
    let none = g.add(" ", Some(TARGET + 1), None);
    assert_eq!(
        rung(&mut g, TARGET + 2 + HOUR),
        [post(ROOM, &[&one, &none])]
    );
}

#[test]
fn an_owner_rung_is_followed_up_when_the_shape_is_changed_or_taken_out() {
    let other = Ring {
        shape: "desk-{owner}",
        open: &open,
    };
    for ring in [None, Some(&other)] {
        let mut g = graph();
        let one = g.add("sam", Some(TARGET), None);
        assert_eq!(rung(&mut g, TARGET + 1), [post("lane-sam", &[&one])]);
        assert_eq!(
            told(&mut g, ROOM, ring, TARGET + 1 + HOUR),
            [post(ROOM, &[&one])]
        );
    }
}

#[test]
fn what_the_named_room_was_told_is_not_told_again_in_a_room_shaped_like_an_owners() {
    let mut g = graph();
    g.add(" ", Some(TARGET), None);
    assert_eq!(
        told(&mut g, "lane-chiefs", Some(&RING), TARGET + 1).len(),
        1
    );
    assert_eq!(told(&mut g, "bakery", Some(&RING), TARGET + 1 + HOUR), []);
}

#[test]
fn a_post_owed_to_a_room_since_removed_goes_to_the_named_one() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    let gone = Ring {
        shape: "lane-{owner}",
        open: &|_| false,
    };
    assert_eq!(
        told(&mut g, ROOM, Some(&gone), TARGET + 2),
        [post(ROOM, &[&one])]
    );
}

#[test]
fn an_owner_listed_after_being_rung_is_said_to_be_left_out() {
    let mut g = graph();
    let listed = g.add("Zorblat", Some(TARGET), None);
    assert_eq!(rung(&mut g, TARGET + 1).len(), 1);
    g.work = Work::open_in(g.data.path(), Box::new(List)).unwrap();
    let refused = look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1 + HOUR).unwrap();
    assert_eq!(refused, [(listed, "refused: names a client".to_string())]);
}

#[test]
fn an_owners_room_with_a_listed_name_is_not_written() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    g.work = Work::open_in(g.data.path(), Box::new(List)).unwrap();
    let listed = Ring {
        shape: "Zorblat-{owner}",
        open: &open,
    };
    assert_eq!(
        told(&mut g, ROOM, Some(&listed), TARGET + 1),
        [post(ROOM, &[&one])]
    );
}

#[test]
fn a_post_owed_to_an_owner_stays_theirs_until_the_node_is_anothers() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    let first = owed(&g.work).unwrap();
    // Something else turns late: the owner's post is left as it is.
    g.add(" ", Some(TARGET + 1), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 2).unwrap();
    assert!(owed(&g.work).unwrap().contains(&first[0]));
    let v = g.version(&one);
    let claim = Claim {
        owner: Some("noor"),
        ..Claim::default()
    };
    verbs::lock(&mut g.work, me(), NOW, &one, v, claim, "the proof").unwrap();
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 3).unwrap();
    let rooms: Vec<String> = owed(&g.work).unwrap().into_iter().map(|o| o.room).collect();
    assert_eq!(rooms, [ROOM]);
}

#[test]
fn the_owners_hour_counts_from_when_they_were_told() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    let made = TARGET + HOUR;
    set_late_posted(&g.work, &owed(&g.work).unwrap()[0].id, made).unwrap();
    assert_eq!(rung(&mut g, made + HOUR - 1), []);
    assert_eq!(rung(&mut g, made + HOUR), [post(ROOM, &[&one])]);
}

#[test]
fn an_owners_post_never_made_is_forgotten_as_the_named_room_takes_it_over() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1 + HOUR).unwrap();
    let rooms: Vec<String> = owed(&g.work).unwrap().into_iter().map(|o| o.room).collect();
    assert_eq!(rooms, [ROOM]);
}

#[test]
fn what_an_owed_post_carries_to_the_named_room_is_asked_about_again() {
    let mut g = graph();
    let dropped = g.add("sam", Some(TARGET), None);
    let listed = g.add("Zorblat", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    let batch = g.drop_it(&dropped).batch;
    g.work = Work::open_in(g.data.path(), Box::new(List)).unwrap();
    let refused = look(&mut g.work, ROOM, None, &[], TARGET + 2).unwrap();
    assert_eq!(refused, [(listed, "refused: names a client".to_string())]);
    assert_eq!(owed(&g.work).unwrap(), []);
    verbs::undo(&mut g.work, me(), NOW, &batch).unwrap();
    look(&mut g.work, ROOM, None, &[], TARGET + 3).unwrap();
    let again = g.unposted(TARGET + 3);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].nodes.len(), 1);
    assert_eq!(again[0].nodes[0].node, dropped);
}

#[test]
fn the_named_rooms_owed_post_keeps_its_id_while_only_owners_are_rung() {
    let mut g = graph();
    g.add(" ", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 1).unwrap();
    let first = owed(&g.work).unwrap().remove(0);
    g.add("sam", Some(TARGET + 1), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET + 2).unwrap();
    let now = owed(&g.work).unwrap();
    assert_eq!(now.len(), 2);
    assert!(now.contains(&first));
}

#[test]
fn an_owners_room_that_is_now_the_named_one_is_not_told_twice() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    assert_eq!(rung(&mut g, TARGET + 1), [post("lane-sam", &[&one])]);
    assert_eq!(told(&mut g, "lane-sam", Some(&RING), TARGET + 1 + HOUR), []);
}

/// How many of `MIGRATIONS` brain 0.14.0 has: it refuses a file that has had more.
const RELEASED: usize = 6;

#[test]
fn a_graph_told_of_dates_ahead_still_opens_in_0_14() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET - 1).len(), 1);
    let path = g.data.path().join(FILE);
    let released = &MIGRATIONS[..RELEASED];
    let older = db::open_current(&path, released, Duration::from_secs(5)).unwrap();
    // As 0.14 asks it: the row of a date told of ahead is no date a node holds.
    let late: i64 = older
        .query_row(
            "SELECT count(*) FROM work_late t
               JOIN work_nodes n ON n.id = t.node AND t.date IN (n.target_date, n.due)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(late, 0);
}

#[test]
fn a_date_within_a_day_is_told_of_once_ahead_of_it() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    g.named();
    assert_eq!(g.posted(ROOM, TARGET - DAY - 1), NONE);
    let owed = g.owed(ROOM, TARGET - DAY);
    let node = &owed[0].nodes[0];
    assert_eq!(
        (node.soon, node.date, node.owner.as_str()),
        (true, TARGET, "sam")
    );
    assert_eq!(g.posted(ROOM, TARGET - DAY), [[(id, TARGET)]]);
    assert_eq!(g.posted(ROOM, TARGET - 1), NONE);
}

#[test]
fn a_due_date_is_told_of_ahead_too() {
    let mut g = graph();
    let id = g.add("sam", None, Some(TARGET));
    g.named();
    assert_eq!(g.posted(ROOM, TARGET - DAY - 1), NONE);
    assert_eq!(g.posted(ROOM, TARGET - DAY), [[(id, TARGET)]]);
}

#[test]
fn a_node_told_of_ahead_can_still_be_undone() {
    let mut g = graph();
    let claim = Claim {
        target_date: Some(TARGET),
        ..Claim::default()
    };
    let added = verbs::add(&mut g.work, me(), NOW, "a node", None, None, claim).unwrap();
    assert_eq!(g.posted(ROOM, TARGET - 1).len(), 1);
    verbs::undo(&mut g.work, me(), NOW, &added.batch).unwrap();
    assert_eq!(g.posted(ROOM, TARGET - 1), NONE);
}

#[test]
fn a_notice_ahead_left_out_of_the_post_made_is_told_if_its_node_opens_again() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let two = g.add("noor", Some(TARGET), None);
    assert_eq!(g.owed(ROOM, TARGET - 3)[0].nodes.len(), 2);
    let dropped = g.drop_it(&one);
    assert_eq!(g.posted(ROOM, TARGET - 2), [[(two, TARGET)]]);
    verbs::undo(&mut g.work, me(), NOW, &dropped.batch).unwrap();
    assert_eq!(g.posted(ROOM, TARGET - 1), [[(one, TARGET)]]);
}

#[test]
fn a_notice_never_made_is_forgotten_by_the_look_after_its_date() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, None, &[], TARGET - 1).unwrap();
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id, TARGET)]]);
}

#[test]
fn a_notice_ahead_owed_to_a_room_since_removed_goes_to_the_named_one() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    look(&mut g.work, ROOM, Some(&RING), &[], TARGET - 2).unwrap();
    let gone = Ring {
        shape: "lane-{owner}",
        open: &|_| false,
    };
    assert_eq!(
        told(&mut g, ROOM, Some(&gone), TARGET - 1),
        [post(ROOM, &[&one])]
    );
}

#[test]
fn a_date_told_of_ahead_is_still_told_of_once_it_passes() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET - 1), [[(id.clone(), TARGET)]]);
    assert!(!g.owed(ROOM, TARGET + 1)[0].nodes[0].soon);
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id, TARGET)]]);
    assert_eq!(g.posted(ROOM, TARGET + 2), NONE);
}

#[test]
fn a_date_is_not_passed_at_its_own_instant() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    assert!(g.owed(ROOM, TARGET)[0].nodes[0].soon);
}

#[test]
fn a_date_already_past_is_told_of_as_late_alone() {
    let mut g = graph();
    g.add("sam", Some(TARGET), None);
    let owed = g.owed(ROOM, TARGET + 1);
    assert_eq!(owed.len(), 1);
    assert_eq!(owed[0].nodes.len(), 1);
    assert!(!owed[0].nodes[0].soon);
}

#[test]
fn a_date_that_moves_is_told_of_ahead_again() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET - 1), [[(id.clone(), TARGET)]]);
    g.move_to(&id, DUE);
    assert_eq!(g.posted(ROOM, DUE - DAY - 1), NONE);
    assert_eq!(g.posted(ROOM, DUE - 1), [[(id, DUE)]]);
}

fn refresh(g: &mut Graph, id: &str, fields: Refresh) {
    let v = g.version(id);
    verbs::refresh(&mut g.work, me(), NOW, id, v, fields).unwrap();
}

#[test]
fn a_due_date_moved_by_refresh_is_told_of_ahead_and_again_once_late() {
    let mut g = graph();
    let id = g.add("sam", None, Some(TARGET));
    assert_eq!(g.posted(ROOM, TARGET - 1), [[(id.clone(), TARGET)]]);
    let moved = Refresh {
        due: Some(DUE),
        ..Refresh::default()
    };
    refresh(&mut g, &id, moved);
    assert_eq!(g.posted(ROOM, DUE - DAY - 1), NONE);
    assert_eq!(g.posted(ROOM, DUE - 1), [[(id.clone(), DUE)]]);
    assert_eq!(g.posted(ROOM, DUE + 1), [[(id, DUE)]]);
}

#[test]
fn a_node_given_to_another_owner_is_not_told_of_ahead_again() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET - 2).len(), 1);
    let given = Refresh {
        owner: Some("noor"),
        ..Refresh::default()
    };
    refresh(&mut g, &id, given);
    assert_eq!(g.posted(ROOM, TARGET - 1), NONE);
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id, TARGET)]]);
}

#[test]
fn a_date_moved_back_to_one_told_of_is_not_told_of_again() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    assert_eq!(g.posted(ROOM, TARGET - 2).len(), 1);
    g.move_to(&id, DUE);
    g.move_to(&id, TARGET);
    assert_eq!(g.posted(ROOM, TARGET - 1), NONE);
}

#[test]
fn a_node_done_or_dropped_is_not_told_of_ahead() {
    let mut g = graph();
    let by_target = g.add("sam", Some(TARGET), None);
    let by_due = g.add("sam", None, Some(TARGET));
    let done = g.add("sam", Some(TARGET), None);
    g.drop_it(&by_target);
    g.drop_it(&by_due);
    let v = g.version(&done);
    verbs::lock(
        &mut g.work,
        me(),
        NOW,
        &done,
        v,
        Claim::default(),
        "the proof",
    )
    .unwrap();
    verbs::done(&mut g.work, me(), NOW, &done, v + 1, "hand:s1").unwrap();
    assert_eq!(g.posted(ROOM, TARGET - 1), NONE);
}

#[test]
fn a_notice_not_made_before_its_date_gives_way_to_the_late_one() {
    let mut g = graph();
    let id = g.add("sam", Some(TARGET), None);
    assert_eq!(g.owed(ROOM, TARGET - 1).len(), 1);
    // Let go even by a caller that has not looked again.
    assert_eq!(g.unposted(TARGET + 1), []);
    assert_eq!(owed(&g.work).unwrap(), []);
    assert_eq!(g.posted(ROOM, TARGET + 1), [[(id, TARGET)]]);
}

#[test]
fn what_is_late_and_what_is_near_are_one_post() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let two = g.add("noor", Some(TARGET + DAY / 2), None);
    g.named();
    let owed = g.owed(ROOM, TARGET + 1);
    assert_eq!(owed.len(), 1);
    let told: Vec<(&String, bool)> = owed[0].nodes.iter().map(|n| (&n.node, n.soon)).collect();
    assert_eq!(told, [(&one, false), (&two, true)]);
}

#[test]
fn an_owner_told_of_a_date_ahead_is_not_followed_by_the_named_room() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let at = TARGET - DAY;
    assert_eq!(rung(&mut g, at), [post("lane-sam", &[&one])]);
    assert_eq!(rung(&mut g, at + HOUR), []);
    assert_eq!(rung(&mut g, at + 3 * HOUR), []);
}

#[test]
fn a_date_ahead_with_no_owners_room_is_told_of_in_the_named_one_once() {
    let mut g = graph();
    let one = g.add("sam gone", Some(TARGET), None);
    let at = TARGET - DAY;
    assert_eq!(rung(&mut g, at), [post(ROOM, &[&one])]);
    assert_eq!(rung(&mut g, at + HOUR), []);
}

#[test]
fn a_notice_ahead_never_made_in_the_owners_room_goes_to_the_named_one() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    let at = TARGET - DAY;
    look(&mut g.work, ROOM, Some(&RING), &[], at).unwrap();
    assert_eq!(rung(&mut g, at + HOUR), [post(ROOM, &[&one])]);
}

#[test]
fn an_owners_notice_ahead_does_not_go_on_once_the_date_has_passed() {
    let mut g = graph();
    let one = g.add("sam", Some(TARGET), None);
    assert_eq!(rung(&mut g, TARGET - 1), [post("lane-sam", &[&one])]);
    assert_eq!(rung(&mut g, TARGET + 1), [post("lane-sam", &[&one])]);
    assert_eq!(rung(&mut g, TARGET - 1 + HOUR), []);
    assert_eq!(rung(&mut g, TARGET + 1 + HOUR), [post(ROOM, &[&one])]);
}
