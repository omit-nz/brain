//! What a program's answer does to the node it is about, and that nothing else closes one.
//! Every name here is made up.

use brain_index::records::{WriteError, Writer};
use brain_work::Work;
use brain_work::asks::{Answer, Due, Settled, due, settle};
use brain_work::open::{closed_by, open_for, show};
use brain_work::verbs::{self, Blocker, Claim, ClosesOn, FollowUp, New, Outcome};
use rusqlite::Connection;
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_999;
const LATER: i64 = NOW + 60_000;
const EVERY: i64 = 300_000;
const CLAIM: Claim = Claim {
    owner: Some("sam"),
    target: Some("the flour order"),
    target_date: Some(NOW + 86_400_000),
    done_check: Some("the flour is in the store room"),
};

struct Graph {
    work: Work,
    _data: TempDir,
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: Work::open_in(data.path()).unwrap(),
        _data: data,
    }
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn done(read: &str) -> Result<Answer, String> {
    Ok(Answer::Done(read.into()))
}

fn never(read: &str) -> Result<Answer, String> {
    Ok(Answer::Never(read.into()))
}

fn refusal<T: std::fmt::Debug>(wrote: Result<T, WriteError>) -> String {
    match wrote {
        Err(WriteError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

impl Graph {
    fn conn(&mut self) -> &mut Connection {
        self.work.conn()
    }

    fn try_add(&mut self, kind: &str, reference: &str) -> Result<Outcome, WriteError> {
        let new = New {
            title: "the flour arrives",
            closes_on: Some(ClosesOn { kind, reference }),
            claim: CLAIM,
            ..New::default()
        };
        verbs::add(self.conn(), me(), NOW, new)
    }

    /// A locked node that closes on the shop's `reference`.
    fn asks(&mut self, reference: &str) -> String {
        let id = self.try_add("shop", reference).unwrap().node;
        verbs::lock(self.conn(), me(), NOW, &id, 0, Claim::default()).unwrap();
        id
    }

    /// An active node that closes by hand.
    fn plain(&mut self) -> String {
        let new = New {
            title: "bake",
            claim: CLAIM,
            ..New::default()
        };
        let id = verbs::add(self.conn(), me(), NOW, new).unwrap().node;
        verbs::start(self.conn(), me(), NOW, &id, 0, Claim::default()).unwrap();
        id
    }

    fn version(&mut self, id: &str) -> i64 {
        let sql = "SELECT version FROM work_nodes WHERE id = ?1";
        self.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    fn state(&mut self, id: &str) -> String {
        let sql = "SELECT state FROM work_nodes WHERE id = ?1";
        self.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    fn evidence(&mut self, id: &str, to: &str) -> String {
        let sql = "SELECT evidence FROM work_moves WHERE node = ?1 AND to_state = ?2";
        self.conn().query_row(sql, [id, to], |r| r.get(0)).unwrap()
    }

    fn trouble(&mut self, id: &str) -> String {
        let view = show(self.conn(), id, NOW).unwrap().unwrap();
        view.node.asks.unwrap().trouble
    }

    fn due(&mut self) -> Vec<Due> {
        due(self.conn(), LATER, EVERY).unwrap()
    }

    /// Settles the one node that is due.
    fn settle(&mut self, answer: Result<Answer, String>) -> Settled {
        let due = self.due();
        assert_eq!(due.len(), 1, "{due:?}");
        settle(self.conn(), LATER, &due[0], answer).unwrap()
    }

    fn block_on(&mut self, id: &str, by: &str) {
        let at = self.version(id);
        let on = Blocker {
            class: "dependency",
            by,
        };
        let ask_again = FollowUp {
            at_ms: LATER + 1,
            room: "bakery",
        };
        verbs::block(self.conn(), me(), NOW, id, at, on, ask_again).unwrap();
    }
}

#[test]
fn a_program_that_says_done_closes_the_node_with_what_it_read() {
    let mut g = graph();
    let flour = g.asks("17");
    let bake = g.plain();
    g.block_on(&bake, &flour);
    let settled = g.settle(done("signed for at 9"));
    assert!(settled.closed.is_some() && settled.trouble.is_none());
    assert_eq!(g.state(&flour), "done");
    assert_eq!(g.state(&bake), "active");
    let evidence = "adapter:shop:17 said done: signed for at 9";
    assert_eq!(g.evidence(&flour, "done"), evidence);
    assert_eq!(
        closed_by(g.conn(), &flour).unwrap().unwrap(),
        "closed when brain asked: shop:17 said done: signed for at 9"
    );
    assert_eq!(g.due(), []);
}

#[test]
fn a_program_that_says_never_drops_the_node_and_the_waiting_one_shows_it() {
    let mut g = graph();
    let flour = g.asks("17");
    let bake = g.plain();
    g.block_on(&bake, &flour);
    g.settle(never("the shop closed"));
    assert_eq!(g.state(&flour), "dropped");
    let evidence = "adapter:shop:17 said never: the shop closed";
    assert_eq!(g.evidence(&flour, "dropped"), evidence);
    let open = open_for(g.conn(), Some("sam"), LATER).unwrap().nodes;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, bake);
    assert_eq!(open[0].blocker_state.as_deref(), Some("dropped"));
}

#[test]
fn not_yet_and_could_not_tell_close_nothing_and_are_told_apart() {
    let mut g = graph();
    let flour = g.asks("17");
    let version = g.version(&flour);
    let view = show(g.conn(), &flour, NOW).unwrap().unwrap();
    assert_eq!(view.node.asks.unwrap().asked_at, None);

    let ask = g.due().remove(0);
    let told = settle(g.conn(), LATER, &ask, Err("it hung".into())).unwrap();
    assert_eq!(told.trouble.as_deref(), Some("could not tell: it hung"));
    let open = open_for(g.conn(), None, LATER).unwrap().nodes;
    let asks = open[0].asks.clone().unwrap();
    assert_eq!(asks.trouble, "could not tell: it hung");
    assert_eq!(asks.asked_at, Some(LATER));

    // Said once while it stays so.
    let again = LATER + EVERY;
    let ask = due(g.conn(), again, EVERY).unwrap().remove(0);
    let told = settle(g.conn(), again, &ask, Err("it hung".into())).unwrap();
    assert_eq!(told.trouble, None);
    assert_eq!(g.trouble(&flour), "could not tell: it hung");

    settle(g.conn(), again, &ask, Ok(Answer::NotYet)).unwrap();
    assert_eq!(g.trouble(&flour), "");
    // Asking is no change of the node: a version a session read still holds.
    assert_eq!(
        (g.state(&flour), g.version(&flour)),
        ("locked".into(), version)
    );
}

#[test]
fn a_node_is_asked_about_again_only_after_a_while() {
    let mut g = graph();
    let flour = g.asks("17");
    g.settle(Ok(Answer::NotYet));
    assert_eq!(g.due(), []);
    assert_eq!(due(g.conn(), LATER + EVERY - 1, EVERY).unwrap(), []);
    assert_eq!(due(g.conn(), LATER + EVERY, EVERY).unwrap()[0].node, flour);
    // The clock was put back.
    assert_eq!(due(g.conn(), LATER - 1, EVERY).unwrap()[0].node, flour);
}

#[test]
fn only_a_node_that_may_close_is_asked_about() {
    let mut g = graph();
    let flour = g.try_add("shop", "17").unwrap().node;
    assert_eq!(g.due(), []);
    verbs::start(g.conn(), me(), NOW, &flour, 0, Claim::default()).unwrap();
    assert_eq!(g.due().len(), 1);
    let bake = g.plain();
    g.block_on(&flour, &bake);
    assert_eq!(g.due(), []);
}

#[test]
fn no_hand_evidence_or_post_closes_a_node_that_asks() {
    let mut g = graph();
    let flour = g.asks("17");
    let version = g.version(&flour);
    let writers = [me(), Writer::Person, Writer::Daemon, Writer::Import];
    for writer in writers {
        for evidence in [
            "hand:s1",
            "hand:person",
            "adapter:shop:17",
            "adapter:shop:17 said done: signed for at 9",
            "room:post-1",
        ] {
            let conn = g.conn();
            let closed = verbs::done(conn, writer.clone(), LATER, &flour, version, evidence);
            let said = refusal(closed);
            assert!(said.contains("closes on shop:17"), "{said}");
        }
    }
    let waits = verbs::wait_for(g.conn(), me(), NOW, &flour, version, "bakery", "noor");
    assert!(refusal(waits).contains("closes on shop:17"));
    assert_eq!(
        (g.state(&flour), g.version(&flour)),
        ("locked".into(), version)
    );
}

#[test]
fn undo_is_no_way_round_the_asking() {
    let mut g = graph();
    let added = g.try_add("shop", "17").unwrap();
    let flour = added.node.clone();
    let locked = verbs::lock(g.conn(), me(), NOW, &flour, 0, Claim::default()).unwrap();
    verbs::undo(g.conn(), me(), NOW, &locked.batch).unwrap();
    let version = g.version(&flour);
    verbs::start(g.conn(), me(), NOW, &flour, version, Claim::default()).unwrap();
    // Once the node has moved, what made it cannot be taken back to make it anew without the ask.
    assert!(verbs::undo(g.conn(), me(), NOW, &added.batch).is_err());

    let closed = g.settle(done("signed for at 9")).closed.unwrap();
    assert!(verbs::undo(g.conn(), me(), LATER, &closed.batch).is_err());
    verbs::undo(g.conn(), Writer::Person, LATER, &closed.batch).unwrap();
    assert_eq!(g.state(&flour), "active");
    let version = g.version(&flour);
    let by_hand = verbs::done(
        g.conn(),
        Writer::Person,
        LATER,
        &flour,
        version,
        "hand:person",
    );
    assert!(refusal(by_hand).contains("closes on shop:17"));
    assert_eq!(due(g.conn(), LATER + EVERY, EVERY).unwrap().len(), 1);
}

#[test]
fn one_reference_is_held_by_one_open_node() {
    let mut g = graph();
    let first = g.asks("17");
    let said = refusal(g.try_add(" shop ", " 17\n"));
    assert!(said.contains(&first) && said.contains("shop:17"), "{said}");
    g.asks("18");
    g.try_add("till", "17").unwrap();
    // The table holds it too, for a writer past the verbs.
    let raw = "INSERT INTO work_nodes(id, title, adapter_kind, adapter_ref, created_at)
               VALUES ('n', 'a node', 'shop', '17', 1)";
    assert!(g.conn().execute(raw, []).is_err());

    let ask = g.due().into_iter().find(|d| d.node == first).unwrap();
    let closed = settle(g.conn(), LATER, &ask, done("signed for")).unwrap();
    let second = g.asks("17");
    // The first cannot come back while the second is open.
    let batch = closed.closed.unwrap().batch;
    let said = refusal(verbs::undo(g.conn(), Writer::Person, LATER, &batch));
    assert!(said.contains(&second), "{said}");
}

#[test]
fn nodes_that_ask_nothing_never_clash() {
    let mut g = graph();
    let (a, b) = (g.plain(), g.plain());
    for id in [a, b] {
        let version = g.version(&id);
        verbs::done(g.conn(), me(), NOW, &id, version, "hand:s1").unwrap();
    }
}

#[test]
fn a_done_that_cannot_close_yet_stays_open_and_says_why() {
    let mut g = graph();
    let flour = g.asks("17");
    let bake = g.plain();
    let version = g.version(&bake);
    verbs::link(g.conn(), me(), NOW, &bake, version, "serves", &flour).unwrap();
    let settled = g.settle(done("signed for at 9"));
    assert!(settled.closed.is_none());
    let trouble = settled.trouble.unwrap();
    assert!(trouble.starts_with("it is settled, but ") && trouble.contains(&bake));
    assert_eq!(g.trouble(&flour), trouble);
    assert_eq!(g.state(&flour), "locked");
}

#[test]
fn a_node_changed_while_its_program_ran_stays_as_it_is() {
    let mut g = graph();
    let flour = g.asks("17");
    let ask = g.due().remove(0);
    let version = g.version(&flour);
    verbs::release(g.conn(), me(), NOW, &flour, version).unwrap();
    let late = settle(g.conn(), LATER, &ask, done("signed for at 9"));
    assert!(matches!(late, Err(WriteError::Stale { .. })), "{late:?}");
    settle(g.conn(), LATER, &ask, Err("it hung".into())).unwrap();
    assert_eq!(
        (g.state(&flour), g.trouble(&flour)),
        ("queued".into(), String::new())
    );
}

#[test]
fn what_is_asked_is_a_word_and_a_plain_reference() {
    let mut g = graph();
    for (kind, reference) in [
        ("", "17"),
        ("the shop", "17"),
        ("shop:a", "17"),
        ("shop", " "),
        ("shop", "--all"),
        ("shop", "17\n18"),
        ("shop", "17\0"),
    ] {
        refusal(g.try_add(kind, reference));
    }
    g.try_add("shop", "orders/17:b $(x)").unwrap();
}
