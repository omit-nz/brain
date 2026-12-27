//! What each verb writes, refuses and gives back when it is undone.

use brain_index::records::{BatchId, WriteError, Writer};
use brain_work::open::{open_for, show};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Outcome, Refresh};
use brain_work::{Work, set_follow_up_post};
use rusqlite::{Connection, OptionalExtension};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_999;
const DATE: i64 = NOW + 86_400_000;
const ASK_AGAIN: FollowUp = FollowUp {
    at_ms: NOW + 1,
    room: "bakery",
};
const WHOLE: Claim = Claim {
    owner: Some("sam"),
    target: Some("the bakery menu"),
    target_date: Some(DATE),
    done_check: Some("the menu is printed"),
};
const KEPT: Claim = Claim {
    owner: None,
    target: None,
    target_date: None,
    done_check: None,
};
const WAIT: &str = "the printer proof";
const REVISED: Refresh = Refresh {
    title: Some(" print the lunch menu "),
    owner: Some(" noor "),
    done_check: Some(" copies at each table "),
    due: None,
};
const HAND: &str = "hand:s1";
const STATES: [&str; 6] = ["queued", "locked", "active", "blocked", "done", "dropped"];

type Written = Result<Outcome, WriteError>;

struct Graph {
    work: Work,
    _data: TempDir,
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: crate::open(data.path()).unwrap(),
        _data: data,
    }
}

/// Each verb is called with the version the node is at, as a caller that has just read it would.
impl Graph {
    fn conn(&self) -> &Connection {
        self.work.conn()
    }

    fn add(&mut self, title: &str) -> String {
        verbs::add(&mut self.work, me(), NOW, title, None, None, WHOLE)
            .unwrap()
            .node
    }

    /// A node brought to `state` by the verbs.
    fn node_in(&mut self, state: &str) -> String {
        let id = self.add(&format!("a {state} node"));
        match state {
            "queued" => {}
            "locked" => drop(self.lock(&id).unwrap()),
            "active" => drop(self.start(&id).unwrap()),
            "blocked" => {
                self.start(&id).unwrap();
                self.block(&id, "tooling_access", "no key to the oven")
                    .unwrap();
            }
            "done" => {
                self.lock(&id).unwrap();
                self.done(&id).unwrap();
            }
            "dropped" => drop(self.drop(&id).unwrap()),
            _ => panic!("{state}"),
        }
        assert_eq!(self.state(&id), state);
        id
    }

    fn refresh(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::refresh(&mut self.work, me(), NOW + 1, id, version, REVISED)
    }

    fn lock(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::lock(&mut self.work, me(), NOW, id, version, KEPT, WAIT)
    }

    fn release(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::release(&mut self.work, me(), NOW, id, version)
    }

    fn start(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::start(&mut self.work, me(), NOW, id, version, KEPT)
    }

    fn block(&mut self, id: &str, class: &str, by: &str) -> Written {
        let version = self.version(id);
        let on = Blocker { class, by };
        verbs::block(&mut self.work, me(), NOW, id, version, on, ASK_AGAIN)
    }

    fn unblock(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::unblock(&mut self.work, me(), NOW, id, version)
    }

    fn wait(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::wait_for(&mut self.work, me(), NOW, id, version, "bakery", "noor")
    }

    fn done(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::done(&mut self.work, me(), NOW, id, version, HAND)
    }

    fn drop(&mut self, id: &str) -> Written {
        let version = self.version(id);
        verbs::drop_node(&mut self.work, me(), NOW, id, version)
    }

    fn link(&mut self, from: &str, kind: &str, to: &str) -> Written {
        let version = self.version(from);
        verbs::link(&mut self.work, me(), NOW, from, version, kind, to)
    }

    fn undo(&mut self, made: &Outcome) -> Written {
        verbs::undo(&mut self.work, me(), NOW, &made.batch)
    }

    /// The node as the tables hold it: every column a verb writes, its wait and its edges.
    fn row(&mut self, id: &str) -> Vec<Option<String>> {
        let columns = "title, tier, state, owner, target, target_date, due, done_check, \
                       blocker_class, blocker_ref, follow_up_at, follow_up_post, waits_on, \
                       (SELECT room || author || since FROM work_clears WHERE node = n.id), \
                       (SELECT group_concat(id, ' ' ORDER BY id) FROM work_edges \
                         WHERE from_node = n.id OR to_node = n.id)";
        self.conn()
            .query_row(
                &format!("SELECT {columns} FROM work_nodes n WHERE id = ?1"),
                [id],
                |r| {
                    (0..r.as_ref().column_count())
                        .map(|i| {
                            r.get::<_, rusqlite::types::Value>(i).map(|v| match v {
                                rusqlite::types::Value::Null => None,
                                rusqlite::types::Value::Integer(n) => Some(n.to_string()),
                                rusqlite::types::Value::Text(t) => Some(t),
                                other => panic!("{other:?}"),
                            })
                        })
                        .collect()
                },
            )
            .unwrap()
    }

    fn text(&mut self, id: &str, column: &str) -> Option<String> {
        self.conn()
            .query_row(
                &format!("SELECT CAST({column} AS TEXT) FROM work_nodes WHERE id = ?1"),
                [id],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn state(&mut self, id: &str) -> String {
        self.text(id, "state").unwrap()
    }

    /// 0 for a node that is not there.
    fn version(&mut self, id: &str) -> i64 {
        self.conn()
            .query_row("SELECT version FROM work_nodes WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .unwrap()
            .unwrap_or(0)
    }

    /// Each move of `id` as `from to`, in the order they were written.
    fn moves(&mut self, id: &str) -> Vec<String> {
        self.strings(
            "SELECT m.from_state || ' ' || m.to_state FROM work_moves m
               JOIN batches b ON b.id = m.batch
              WHERE m.node = ?1 ORDER BY b.seq, m.rowid",
            id,
        )
    }

    /// The room, author and time `id` waits on.
    fn waits(&mut self, id: &str) -> Vec<String> {
        self.strings(
            "SELECT room || ' ' || author || ' ' || since FROM work_clears WHERE node = ?1",
            id,
        )
    }

    fn strings(&mut self, sql: &str, id: &str) -> Vec<String> {
        self.conn()
            .prepare(sql)
            .unwrap()
            .query_map([id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn count(&mut self, table: &str) -> i64 {
        self.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    /// `what` is refused, leaves every node as it was and makes no batch. Gives what it said.
    #[track_caller]
    fn refuses(&mut self, what: impl FnOnce(&mut Graph) -> Written) -> String {
        let before = self.everything();
        let said = match what(self) {
            Err(WriteError::Refused(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(self.everything(), before);
        said
    }

    fn everything(&mut self) -> (Vec<Vec<Option<String>>>, Vec<i64>) {
        let ids: Vec<String> = self
            .conn()
            .prepare("SELECT id FROM work_nodes ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut counts: Vec<i64> = ["batches", "changes", "work_moves", "work_edges"]
            .map(|t| self.count(t))
            .into();
        counts.extend(ids.iter().map(|id| self.version(id)));
        (ids.iter().map(|id| self.row(id)).collect(), counts)
    }

    /// Every node's moves run from `queued`, one after the other, to the state it is in.
    #[track_caller]
    fn moves_match_states(&mut self) {
        let ids: Vec<String> = self.strings("SELECT id FROM work_nodes WHERE id <> ?1", "");
        for id in ids {
            let mut at = "queued".to_string();
            for step in self.moves(&id) {
                let (from, to) = step.split_once(' ').unwrap();
                assert_eq!(from, at, "{id}");
                at = to.to_string();
            }
            assert_eq!(at, self.state(&id), "{id}");
        }
    }
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

/// Sam's step blocked on Noor's decision, and the block.
fn blocked_on_a_decision(g: &mut Graph) -> (String, String, Outcome) {
    let step = g.node_in("active");
    let decision = g.node_in("locked");
    let block = g.block(&step, "owner_decision", &decision).unwrap();
    (step, decision, block)
}

#[test]
fn stale_version_write_is_refused_with_current_row() {
    let mut g = graph();
    let id = g.add("print the menu");
    let read = g.version(&id);
    g.lock(&id).unwrap();
    g.done(&id).unwrap();
    let at = g.version(&id);
    assert_eq!(at, read + 2);
    let before = g.everything();
    // A done node takes none of these verbs, and the caller hears that it is stale first.
    let on = Blocker {
        class: "dependency",
        by: "nobody",
    };
    let c = &mut g.work;
    let stale = [
        verbs::refresh(c, me(), NOW, &id, read, REVISED),
        verbs::lock(c, me(), NOW, &id, read, KEPT, WAIT),
        verbs::release(c, me(), NOW, &id, read),
        verbs::start(c, me(), NOW, &id, read, KEPT),
        verbs::block(c, me(), NOW, &id, read, on, ASK_AGAIN),
        verbs::unblock(c, me(), NOW, &id, read),
        verbs::wait_for(c, me(), NOW, &id, read, "bakery", "noor"),
        verbs::done(c, me(), NOW, &id, read, HAND),
        verbs::drop_node(c, me(), NOW, &id, read),
        verbs::link(c, me(), NOW, &id, read, "blocks", "nobody"),
    ];
    for (i, result) in stale.into_iter().enumerate() {
        let Err(WriteError::Stale {
            record, current, ..
        }) = result
        else {
            panic!("{i}: {result:?}");
        };
        let current = current.unwrap();
        assert_eq!((record, current.version), (id.clone(), at), "{i}");
        assert!(current.body.contains("\"state\":\"done\""), "{i}");
    }
    assert_eq!(g.everything(), before);
    let gone = verbs::release(&mut g.work, me(), NOW, "nobody", 0);
    assert!(
        matches!(&gone, Err(WriteError::Stale { current: None, .. })),
        "{gone:?}"
    );
}

#[test]
fn start_is_queued_to_locked_to_active_in_one_batch() {
    let mut g = graph();
    let id = g.add("print the menu");
    let started = g.start(&id).unwrap();
    assert_eq!(g.moves(&id), ["queued locked", "locked active"]);
    let batches = g.strings("SELECT DISTINCT batch FROM work_moves WHERE node = ?1", &id);
    assert_eq!(batches, std::slice::from_ref(&started.batch.0));
    assert_eq!(started.version, Some(g.version(&id)));
    g.undo(&started).unwrap();
    assert_eq!(g.state(&id), "queued");
    assert_eq!(g.moves(&id), Vec::<String>::new());
}

#[test]
fn start_from_locked_goes_to_active() {
    let mut g = graph();
    let id = g.node_in("locked");
    let version = g.version(&id);
    let started = verbs::start(
        &mut g.work,
        me(),
        NOW,
        &id,
        version,
        Claim {
            owner: Some("noor"),
            ..KEPT
        },
    )
    .unwrap();
    assert_eq!(started.version, Some(version + 1));
    assert_eq!(g.moves(&id), ["queued locked", "locked active"]);
    assert_eq!(g.text(&id, "owner").as_deref(), Some("noor"));
    assert_eq!(g.text(&id, "target").as_deref(), WHOLE.target);
}

#[test]
fn start_behind_an_open_blocker_is_refused() {
    let mut g = graph();
    let far = g.add("choose the dishes");
    let near = g.add("choose the paper");
    let step = g.add("print the menu");
    g.link(&far, "blocks", &near).unwrap();
    g.link(&near, "blocks", &step).unwrap();
    let said = g.refuses(|g| g.start(&step));
    assert!(said.contains(&near) && said.contains(&far), "{said}");
    g.drop(&near).unwrap();
    let said = g.refuses(|g| g.start(&step));
    assert!(said.contains(&far) && !said.contains(&near), "{said}");
    // A node that is only claimed is held back too.
    g.lock(&step).unwrap();
    g.refuses(|g| g.start(&step));
    // Being part of a node starts nothing and holds nothing back.
    let part = g.add("draw the cover");
    g.link(&part, "serves", &step).unwrap();
    g.lock(&far).unwrap();
    g.done(&far).unwrap();
    g.start(&step).unwrap();
}

#[test]
fn a_part_of_a_blocker_does_not_hold_back_a_start() {
    let mut g = graph();
    let part = g.add("draw the cover");
    let x = g.add("choose the paper");
    let step = g.add("print the menu");
    g.link(&part, "serves", &x).unwrap();
    g.link(&x, "blocks", &step).unwrap();
    g.drop(&x).unwrap();
    g.start(&step).unwrap();
    assert_eq!(g.state(&step), "active");
}

#[test]
fn done_from_locked_or_active_only() {
    let mut g = graph();
    for state in ["locked", "active"] {
        let id = g.node_in(state);
        let done = g.done(&id).unwrap();
        assert_eq!(g.state(&id), "done");
        assert_eq!(done.version, Some(g.version(&id)));
        assert_eq!(g.moves(&id).last().unwrap(), &format!("{state} done"));
        let evidence = g.strings(
            "SELECT evidence FROM work_moves WHERE node = ?1 AND to_state = 'done'",
            &id,
        );
        assert_eq!(evidence, [HAND]);
    }
}

#[test]
fn done_on_queued_or_blocked_node_is_refused_naming_its_state() {
    let mut g = graph();
    for state in ["queued", "blocked"] {
        let id = g.node_in(state);
        let said = g.refuses(|g| g.done(&id));
        assert!(said.contains(&format!("is {state}")), "{said}");
    }
}

#[test]
fn every_verb_refuses_every_other_state() {
    type Verb = fn(&mut Graph, &str) -> Written;
    let verbs: [(&str, Verb, &[&str]); 10] = [
        ("refresh", Graph::refresh, &["queued"]),
        ("lock", |g, id| g.lock(id), &["queued"]),
        ("release", |g, id| g.release(id), &["locked"]),
        ("start", |g, id| g.start(id), &["queued", "locked"]),
        (
            "block",
            |g, id| g.block(id, "missing_ruling", "no rule on prices"),
            &["active"],
        ),
        ("unblock", |g, id| g.unblock(id), &["blocked"]),
        ("await", |g, id| g.wait(id), &["locked", "active"]),
        ("done", |g, id| g.done(id), &["locked", "active"]),
        (
            "drop",
            |g, id| g.drop(id),
            &["queued", "locked", "active", "blocked"],
        ),
        (
            "link",
            |g, id| {
                let other = g.add("another");
                g.link(id, "serves", &other)
            },
            &["queued", "locked", "active", "blocked"],
        ),
    ];
    for (name, verb, takes) in verbs {
        for state in STATES {
            let mut g = graph();
            let id = g.node_in(state);
            let result = verb(&mut g, &id);
            if takes.contains(&state) {
                assert!(result.is_ok(), "{name} from {state}: {result:?}");
            } else {
                assert!(
                    matches!(&result, Err(WriteError::Refused(why)) if why.contains(state)),
                    "{name} from {state}: {result:?}"
                );
                assert_eq!(g.state(&id), state);
            }
        }
    }
}

#[test]
fn lock_without_a_done_check_is_refused() {
    let mut g = graph();
    for lacks in [
        Claim {
            done_check: None,
            ..WHOLE
        },
        Claim {
            done_check: Some(" \t\n"),
            ..WHOLE
        },
        Claim {
            owner: None,
            ..WHOLE
        },
        Claim {
            target: None,
            ..WHOLE
        },
    ] {
        let id = verbs::add(&mut g.work, me(), NOW, "a node", None, None, lacks)
            .unwrap()
            .node;
        let said = g.refuses(|g| g.lock(&id));
        assert!(said.contains("done check"), "{said}");
        g.refuses(|g| g.start(&id));
    }
}

#[test]
fn lock_with_no_wait_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    let version = g.version(&id);
    for wait in [""].into_iter().chain(BLANK) {
        let said = g.refuses(|g| verbs::lock(&mut g.work, me(), NOW, &id, version, KEPT, wait));
        assert_eq!(
            said,
            format!("name what {id} waits for to lock it"),
            "{wait:?}"
        );
    }
}

/// A node with all a claim takes but a date.
fn undated(g: &mut Graph) -> String {
    let claim = Claim {
        target_date: None,
        ..WHOLE
    };
    verbs::add(&mut g.work, me(), NOW, "print the menu", None, None, claim)
        .unwrap()
        .node
}

#[test]
fn lock_with_a_wait_and_no_date_is_listed_and_shown_with_it() {
    let mut g = graph();
    let id = undated(&mut g);
    g.lock(&id).unwrap();
    // A year on, a node with no date is still past none.
    let later = NOW + 365 * 86_400_000;
    let listed = open_for(g.conn(), Some("sam"), later).unwrap().nodes;
    let view = show(g.conn(), &id, later).unwrap().unwrap();
    assert_eq!(view.target_date, None);
    for node in [&listed[0], &view.node] {
        assert_eq!(node.state, "locked");
        assert_eq!(node.waits_on_text, WAIT);
        assert!(!node.past_date);
    }
}

#[test]
fn start_from_queued_needs_no_wait_and_no_date() {
    let mut g = graph();
    let id = undated(&mut g);
    g.start(&id).unwrap();
    assert_eq!(g.state(&id), "active");
    assert_eq!(g.text(&id, "waits_on").as_deref(), Some(""));
    assert_eq!(g.text(&id, "target_date"), None);
}

#[test]
fn leaving_locked_clears_the_wait_and_undo_brings_it_back() {
    type Verb = fn(&mut Graph, &str) -> Written;
    let out: [Verb; 4] = [
        |g, id| g.release(id),
        |g, id| g.start(id),
        |g, id| g.done(id),
        |g, id| g.drop(id),
    ];
    for (i, verb) in out.into_iter().enumerate() {
        let mut g = graph();
        let id = g.node_in("locked");
        // A write that leaves it locked keeps the wait.
        g.wait(&id).unwrap();
        assert_eq!(g.text(&id, "waits_on").as_deref(), Some(WAIT), "{i}");
        let left = verb(&mut g, &id).unwrap();
        assert_eq!(g.text(&id, "waits_on").as_deref(), Some(""), "{i}");
        g.undo(&left).unwrap();
        assert_eq!(g.text(&id, "waits_on").as_deref(), Some(WAIT), "{i}");
    }
}

/// A node locked before a wait was asked for has none, and is not stuck for it.
#[test]
fn a_node_locked_with_no_wait_still_moves() {
    type Verb = fn(&mut Graph, &str) -> Written;
    let verbs: [Verb; 5] = [
        |g, id| g.wait(id),
        |g, id| g.start(id),
        |g, id| g.release(id),
        |g, id| g.done(id),
        |g, id| g.drop(id),
    ];
    for (i, verb) in verbs.into_iter().enumerate() {
        let mut g = graph();
        let id = g.node_in("locked");
        let bare = "UPDATE work_nodes SET waits_on = '' WHERE id = ?1";
        g.conn().execute(bare, [&id]).unwrap();
        let made = verb(&mut g, &id).unwrap();
        g.undo(&made).unwrap();
        assert_eq!(g.state(&id), "locked", "{i}");
        assert_eq!(g.text(&id, "waits_on").as_deref(), Some(""), "{i}");
    }
}

#[test]
fn release_returns_a_locked_node_to_queued() {
    let mut g = graph();
    let id = g.node_in("locked");
    g.release(&id).unwrap();
    assert_eq!(g.moves(&id), ["queued locked", "locked queued"]);
    let listed = open_for(g.conn(), Some("sam"), NOW).unwrap().nodes;
    assert_eq!(listed.len(), 1);
    assert_eq!((&listed[0].id, listed[0].state.as_str()), (&id, "queued"));
    let view = show(g.conn(), &id, NOW).unwrap().unwrap();
    assert_eq!(view.target, "the bakery menu");
    assert_eq!(view.target_date, Some(DATE));
    assert_eq!(view.done_check, "the menu is printed");
}

#[test]
fn done_with_an_open_node_leading_in_is_refused() {
    // Each leaves an open node that leads into the node it is given.
    type LeadIn = fn(&mut Graph, &str) -> String;
    let ways: [LeadIn; 2] = [
        |g, into| {
            let blocker = g.add("a linked blocker");
            g.link(&blocker, "blocks", into).unwrap();
            blocker
        },
        |g, into| {
            let part = g.add("a part of it");
            g.link(&part, "serves", into).unwrap();
            part
        },
    ];
    for (i, way) in ways.into_iter().enumerate() {
        let mut g = graph();
        let id = g.node_in("active");
        let open = way(&mut g, &id);
        let said = g.refuses(|g| g.done(&id));
        assert!(said.contains(&open), "{i}: {said}");

        // The same, with a node given up in between.
        let mut g = graph();
        let id = g.node_in("active");
        let middle = g.node_in("active");
        g.link(&middle, "blocks", &id).unwrap();
        let open = way(&mut g, &middle);
        g.drop(&middle).unwrap();
        let said = g.refuses(|g| g.done(&id));
        assert!(
            said.contains(&open) && !said.contains(&middle),
            "{i}: {said}"
        );
        g.drop(&open).unwrap();
        g.done(&id).unwrap();
    }
}

#[test]
fn a_done_refused_through_a_dropped_node_succeeds_once_the_upstream_node_is_dropped() {
    let mut g = graph();
    let id = g.node_in("active");
    let middle = g.add("choose the paper");
    let far = g.add("ask the printer");
    let further = g.add("find a printer");
    g.link(&middle, "blocks", &id).unwrap();
    g.link(&far, "blocks", &middle).unwrap();
    g.link(&further, "serves", &far).unwrap();
    g.drop(&middle).unwrap();
    let said = g.refuses(|g| g.done(&id));
    assert!(said.contains(&far) && said.contains(&further), "{said}");
    assert!(!said.contains(&middle), "{said}");
    g.drop(&far).unwrap();
    let said = g.refuses(|g| g.done(&id));
    assert!(!said.contains(&far) && said.contains(&further), "{said}");
    g.drop(&further).unwrap();
    g.done(&id).unwrap();
}

#[test]
fn link_of_an_open_node_into_a_done_one_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    for closed in ["done", "dropped"] {
        let other = g.node_in(closed);
        for kind in ["serves", "blocks"] {
            let said = g.refuses(|g| g.link(&id, kind, &other));
            assert!(said.contains(&format!("{other} is {closed}")), "{said}");
        }
    }
    let said = g.refuses(|g| g.link(&id, "serves", "nobody"));
    assert!(said.contains("no node nobody"), "{said}");
    // The kinds are the table's, and so is one edge of a kind between two nodes.
    let other = g.add("open the shop");
    g.refuses(|g| g.link(&id, "follows", &other));
    g.link(&id, "serves", &other).unwrap();
    g.refuses(|g| g.link(&id, "serves", &other));
}

#[test]
fn undo_that_reopens_what_a_done_node_waited_on_is_refused() {
    let mut g = graph();
    let first = g.node_in("locked");
    let second = g.node_in("locked");
    g.link(&first, "blocks", &second).unwrap();
    let closed = g.done(&first).unwrap();
    g.done(&second).unwrap();
    let said = g.refuses(|g| g.undo(&closed));
    assert!(said.contains(&first) && said.contains(&second), "{said}");
}

#[test]
fn undo_that_blocks_a_node_on_a_done_blocker_is_refused() {
    let mut g = graph();
    let (step, decision, _) = blocked_on_a_decision(&mut g);
    // A drop writes the step alone, where an unblock writes its blocker too.
    let dropped = g.drop(&step).unwrap();
    g.done(&decision).unwrap();
    let said = g.refuses(|g| g.undo(&dropped));
    assert!(said.contains(&step) && said.contains(&decision), "{said}");
}

/// Links `kinds` in a ring, whose last edge is refused.
#[track_caller]
fn ring_is_refused(kinds: &[&str]) {
    let mut g = graph();
    let nodes: Vec<String> = kinds.iter().map(|_| g.add("a step")).collect();
    let last = kinds.len() - 1;
    for i in 0..last {
        g.link(&nodes[i], kinds[i], &nodes[i + 1]).unwrap();
    }
    let said = g.refuses(|g| g.link(&nodes[last], kinds[last], &nodes[0]));
    assert!(said.contains("back to itself"), "{said}");
}

#[test]
fn blocks_cycle_is_refused() {
    ring_is_refused(&["blocks", "blocks"]);
    ring_is_refused(&["blocks", "blocks", "blocks"]);
}

#[test]
fn serves_cycle_is_refused() {
    ring_is_refused(&["serves", "serves", "serves"]);
}

#[test]
fn mixed_blocks_and_serves_cycle_is_refused() {
    ring_is_refused(&["blocks", "serves"]);
    ring_is_refused(&["serves", "blocks", "serves"]);
    let mut g = graph();
    let step = g.node_in("active");
    let whole = g.add("open the shop");
    g.link(&step, "serves", &whole).unwrap();
    g.refuses(|g| g.block(&step, "dependency", &whole));
}

#[test]
fn link_to_itself_and_block_on_itself_are_refused_not_stale() {
    let mut g = graph();
    let id = g.node_in("active");
    for kind in ["serves", "blocks"] {
        let said = g.refuses(|g| g.link(&id, kind, &id));
        assert!(said.contains("itself"), "{said}");
    }
    let said = g.refuses(|g| g.block(&id, "dependency", &id));
    assert!(said.contains("itself"), "{said}");
}

#[test]
fn link_and_await_raise_the_node_versions() {
    let mut g = graph();
    let from = g.node_in("locked");
    let to = g.node_in("locked");
    let (a, b) = (g.version(&from), g.version(&to));
    let linked = g.link(&from, "blocks", &to).unwrap();
    assert_eq!((g.version(&from), g.version(&to)), (a + 1, b + 1));
    assert_eq!(linked.version, Some(a + 1));
    assert_eq!(linked.node, from);
    let waiting = g.wait(&from).unwrap();
    assert_eq!(waiting.version, Some(a + 2));
    assert_eq!((g.version(&from), g.version(&to)), (a + 2, b + 1));
    assert_eq!(g.moves(&from), ["queued locked"], "neither is a move");
    // An undo raises them again, and takes both ends' edge.
    g.undo(&waiting).unwrap();
    assert_eq!(g.version(&from), a + 3);
    let (from, to) = (g.add("one"), g.add("two"));
    let linked = g.link(&from, "serves", &to).unwrap();
    let edges = g.count("work_edges");
    g.undo(&linked).unwrap();
    assert_eq!(g.count("work_edges"), edges - 1);
    assert_eq!((g.version(&from), g.version(&to)), (2, 2));
}

#[test]
fn a_block_that_keeps_an_edge_raises_the_blocker_version() {
    let mut g = graph();
    let step = g.node_in("active");
    let decision = g.node_in("locked");
    g.link(&decision, "blocks", &step).unwrap();
    let (at, edges) = (g.version(&decision), g.count("work_edges"));
    let blocked = g.block(&step, "owner_decision", &decision).unwrap();
    assert_eq!(g.version(&decision), at + 1);
    assert_eq!(g.count("work_edges"), edges);
    // The edge is the link's, so the block's undo leaves it.
    g.undo(&blocked).unwrap();
    assert_eq!(g.version(&decision), at + 2);
    assert_eq!(g.count("work_edges"), edges);
}

#[test]
fn block_after_link() {
    let mut g = graph();
    let step = g.node_in("active");
    let decision = g.node_in("locked");
    // An edge the other way, or of the other kind, is not the one a block keeps.
    let part = g.add("a part");
    g.link(&decision, "serves", &step).unwrap();
    g.link(&step, "blocks", &part).unwrap();
    g.block(&step, "owner_decision", &decision).unwrap();
    assert_eq!(g.count("work_edges"), 3);
    g.done(&decision).unwrap();
    assert_eq!(g.state(&step), "active");
}

#[test]
fn block_again_on_the_same_blocker() {
    let mut g = graph();
    let (step, decision, first) = blocked_on_a_decision(&mut g);
    g.unblock(&step).unwrap();
    assert_eq!(g.count("work_edges"), 0);
    let again = g.block(&step, "external_wait", &decision).unwrap();
    assert_eq!(g.count("work_edges"), 1);
    assert_eq!(
        g.text(&step, "blocker_class").as_deref(),
        Some("external_wait")
    );
    g.undo(&again).unwrap();
    assert_eq!(g.count("work_edges"), 0, "the second block's own edge");
    let old = verbs::undo(&mut g.work, me(), NOW, &first.batch);
    assert!(
        matches!(old, Err(WriteError::LaterBatchTouched { .. })),
        "{old:?}"
    );
}

#[test]
fn unblock_removes_the_edge_so_the_node_can_be_done() {
    for linked in [false, true] {
        let mut g = graph();
        let step = g.node_in("active");
        let decision = g.node_in("locked");
        // The other edges of each end stay.
        let part = g.add("a part");
        g.link(&step, "blocks", &part).unwrap();
        g.link(&decision, "blocks", &part).unwrap();
        if linked {
            g.link(&decision, "blocks", &step).unwrap();
        }
        g.block(&step, "owner_decision", &decision).unwrap();
        assert_eq!(g.count("work_edges"), 3);
        let at = g.version(&decision);
        let unblocked = g.unblock(&step).unwrap();
        assert_eq!(unblocked.node, step);
        assert_eq!(unblocked.version, Some(g.version(&step)));
        assert_eq!(g.version(&decision), at + 1);
        assert_eq!(g.count("work_edges"), 2);
        g.done(&step).unwrap();
        assert_eq!(g.state(&decision), "locked");
    }
}

#[test]
fn unblock_of_a_dropped_blocker_removes_the_edge() {
    let mut g = graph();
    let (step, decision, _) = blocked_on_a_decision(&mut g);
    let ahead = g.add("ask the printer");
    g.link(&ahead, "blocks", &decision).unwrap();
    g.drop(&decision).unwrap();
    g.unblock(&step).unwrap();
    assert_eq!(g.count("work_edges"), 1);
    // What leads into the dropped node no longer leads on to this one.
    g.done(&step).unwrap();
}

#[test]
fn undo_of_unblock_restores_the_edge() {
    let mut g = graph();
    let (step, decision, _) = blocked_on_a_decision(&mut g);
    let before = [g.row(&step), g.row(&decision)];
    let unblocked = g.unblock(&step).unwrap();
    assert_eq!(g.count("work_edges"), 0);
    let undone = g.undo(&unblocked).unwrap();
    assert_eq!([g.row(&step), g.row(&decision)], before);
    assert_eq!((undone.node, g.count("work_edges")), (step.clone(), 1));
    g.done(&decision).unwrap();
    assert_eq!(g.state(&step), "active");
}

#[test]
fn unblock_from_a_reason_writes_the_node_alone() {
    let mut g = graph();
    let id = g.node_in("active");
    // The reason spells the id of a node with an edge to this one.
    let other = g.node_in("locked");
    g.link(&other, "blocks", &id).unwrap();
    g.block(&id, "missing_ruling", &other).unwrap();
    let at = g.version(&other);
    g.unblock(&id).unwrap();
    assert_eq!((g.version(&other), g.count("work_edges")), (at, 1));
}

#[test]
fn block_with_node_class_must_name_an_existing_node() {
    let mut g = graph();
    let id = g.node_in("active");
    for class in ["owner_decision", "external_wait", "dependency"] {
        for by in ["nobody", "the price is not agreed", ""] {
            let said = g.refuses(|g| g.block(&id, class, by));
            assert!(said.contains("there is no node"), "{said}");
        }
    }
    let said = g.refuses(|g| g.block(&id, "weather", "rain"));
    assert!(said.contains("class"), "{said}");
}

#[test]
fn block_with_tooling_class_takes_a_reason() {
    let mut g = graph();
    for class in ["tooling_ci", "tooling_access"] {
        let id = g.node_in("active");
        g.refuses(|g| g.block(&id, class, " "));
        g.block(&id, class, "no key to the oven").unwrap();
        assert_eq!(g.text(&id, "blocker_class").as_deref(), Some(class));
        assert_eq!(
            g.text(&id, "blocker_ref").as_deref(),
            Some("no key to the oven")
        );
    }
    assert_eq!(g.count("work_edges"), 0);
}

#[test]
fn block_with_missing_ruling_takes_a_reason_and_writes_no_edge() {
    let mut g = graph();
    let id = g.node_in("active");
    // A reason that spells another node's id is still a reason.
    let other = g.node_in("locked");
    let at = g.version(&other);
    let blocked = g.block(&id, "missing_ruling", &other).unwrap();
    assert_eq!(g.state(&id), "blocked");
    assert_eq!(g.count("work_edges"), 0);
    assert_eq!(g.version(&other), at);
    let changes = g.strings(
        "SELECT record FROM changes WHERE batch = ?1",
        &blocked.batch.0,
    );
    assert_eq!(changes, [id]);
}

#[test]
fn a_reason_that_spells_a_node_id_releases_nothing() {
    let mut g = graph();
    let id = g.node_in("active");
    let other = g.node_in("locked");
    g.block(&id, "missing_ruling", &other).unwrap();
    let at = g.version(&id);
    g.done(&other).unwrap();
    assert_eq!((g.state(&id).as_str(), g.version(&id)), ("blocked", at));
}

#[test]
fn block_on_a_closed_blocker_is_refused() {
    let mut g = graph();
    let id = g.node_in("active");
    for closed in ["done", "dropped"] {
        let by = g.node_in(closed);
        let said = g.refuses(|g| g.block(&id, "dependency", &by));
        assert!(said.contains(&format!("{by} is {closed}")), "{said}");
    }
    // So is one whose edge is there already.
    let by = g.add("ask the printer");
    g.link(&by, "blocks", &id).unwrap();
    g.drop(&by).unwrap();
    g.refuses(|g| g.block(&id, "dependency", &by));
}

#[test]
fn block_with_past_follow_up_is_refused() {
    let mut g = graph();
    let id = g.node_in("active");
    let version = g.version(&id);
    let on = Blocker {
        class: "tooling_ci",
        by: "the oven is down",
    };
    for at_ms in [NOW - 1, NOW] {
        let follow_up = FollowUp {
            at_ms,
            room: "bakery",
        };
        g.refuses(|g| verbs::block(&mut g.work, me(), NOW, &id, version, on, follow_up));
    }
}

#[test]
fn follow_up_text_names_the_owner_and_node() {
    let mut g = graph();
    let (step, decision, blocked) = blocked_on_a_decision(&mut g);
    let asked = blocked.followups[0].clone();
    assert_eq!(
        (asked.at_ms, asked.node.as_str(), asked.room.as_str()),
        (ASK_AGAIN.at_ms, step.as_str(), "bakery")
    );
    assert!(asked.text.starts_with("For sam: "), "{}", asked.text);
    assert!(asked.text.contains(&format!("work:{step}")));
    assert!(asked.text.contains(&format!("work:{decision}")));
    assert_eq!(g.waits(&step), Vec::<String>::new());
    assert_eq!(g.waits(&decision), Vec::<String>::new());

    let id = g.node_in("active");
    let blocked = g.block(&id, "tooling_ci", "the oven is down").unwrap();
    let text = blocked.followups[0].clone().text;
    assert!(text.contains("the oven is down") && !text.contains("work:the"));
}

#[test]
fn done_releases_each_blocked_node_against_its_own_version() {
    let mut g = graph();
    let decision = g.node_in("locked");
    let mut waiting = Vec::new();
    for class in ["owner_decision", "external_wait", "dependency"] {
        let id = g.node_in("active");
        g.block(&id, class, &decision).unwrap();
        waiting.push(id);
    }
    // One has been written more often than the others.
    let part = g.add("a part");
    g.link(&part, "serves", &waiting[1]).unwrap();
    let before: Vec<_> = waiting
        .iter()
        .map(|id| (g.version(id), g.row(id)))
        .collect();
    let done = g.done(&decision).unwrap();
    assert_eq!(done.node, decision);
    for (id, (version, _)) in waiting.iter().zip(&before) {
        assert_eq!(
            (g.state(id).as_str(), g.version(id)),
            ("active", version + 1)
        );
        let batch = g.strings(
            "SELECT m.batch FROM work_moves m JOIN batches b ON b.id = m.batch
              WHERE node = ?1 ORDER BY b.seq DESC, m.rowid DESC LIMIT 1",
            id,
        );
        assert_eq!(batch, std::slice::from_ref(&done.batch.0));
    }
    g.undo(&done).unwrap();
    assert_eq!(g.state(&decision), "locked");
    for (id, (version, row)) in waiting.iter().zip(&before) {
        assert_eq!((g.row(id), g.version(id)), (row.clone(), version + 2));
    }
}

#[test]
fn done_on_a_blocker_releases_the_blocked_node_to_active() {
    let mut g = graph();
    let (step, decision, _) = blocked_on_a_decision(&mut g);
    g.done(&decision).unwrap();
    assert_eq!(g.state(&step), "active");
    assert_eq!(g.text(&step, "blocker_class"), None);
    let left = g.strings(
        "SELECT blocker_class || '|' || evidence FROM work_moves
          WHERE node = ?1 AND from_state = 'blocked'",
        &step,
    );
    assert_eq!(
        left,
        ["owner_decision|"],
        "the class it left, closed by nothing"
    );
}

#[test]
fn drop_of_a_blocker_releases_nothing() {
    let mut g = graph();
    let (step, decision, _) = blocked_on_a_decision(&mut g);
    let at = g.version(&step);
    let dropped = g.drop(&decision).unwrap();
    assert_eq!((g.state(&step).as_str(), g.version(&step)), ("blocked", at));
    assert_eq!(dropped.cancel_follow_ups, Vec::<String>::new());
}

#[test]
fn done_computed_before_a_block_is_stale() {
    for linked in [false, true] {
        let mut g = graph();
        let step = g.node_in("active");
        let decision = g.node_in("locked");
        if linked {
            g.link(&decision, "blocks", &step).unwrap();
        }
        let read = g.version(&decision);
        g.block(&step, "owner_decision", &decision).unwrap();
        let done = verbs::done(&mut g.work, me(), NOW, &decision, read, HAND);
        assert!(matches!(done, Err(WriteError::Stale { .. })), "{done:?}");
        assert_eq!(g.state(&step), "blocked");
    }
}

/// A block whose post is held as `post-1`.
fn nudged(g: &mut Graph) -> (String, String, Outcome) {
    let (step, decision, blocked) = blocked_on_a_decision(g);
    set_follow_up_post(&g.work, &step, blocked.version.unwrap(), "post-1").unwrap();
    assert_eq!(g.text(&step, "follow_up_post").as_deref(), Some("post-1"));
    (step, decision, blocked)
}

#[test]
fn leaving_blocked_returns_the_post_to_cancel() {
    type Way = fn(&mut Graph, &str, &str) -> Written;
    let ways: [Way; 3] = [
        |g, step, _| g.unblock(step),
        |g, step, _| g.drop(step),
        |g, _, decision| g.done(decision),
    ];
    for way in ways {
        let mut g = graph();
        let (step, decision, _) = nudged(&mut g);
        let left = way(&mut g, &step, &decision).unwrap();
        assert_eq!(left.cancel_follow_ups, ["post-1"]);
        for column in ["blocker_ref", "follow_up_post"] {
            assert_eq!(g.text(&step, column).as_deref(), Some(""), "{column}");
        }
        for column in ["blocker_class", "follow_up_at"] {
            assert_eq!(g.text(&step, column), None, "{column}");
        }
    }
    // Written while it stays blocked, it keeps its post. With none held there is none to cancel.
    let mut g = graph();
    let (step, _, _) = nudged(&mut g);
    let part = g.add("a part");
    let linked = g.link(&part, "serves", &step).unwrap();
    assert_eq!(linked.cancel_follow_ups, Vec::<String>::new());
    let unlinked = g.undo(&linked).unwrap();
    assert_eq!(unlinked.cancel_follow_ups, Vec::<String>::new());
    assert_eq!(g.text(&step, "follow_up_post").as_deref(), Some("post-1"));
    let bare = g.node_in("blocked");
    let left = g.unblock(&bare).unwrap();
    assert_eq!(left.cancel_follow_ups, Vec::<String>::new());
}

#[test]
fn block_then_follow_up_then_undo_returns_the_post_to_cancel() {
    let mut g = graph();
    let (step, _, blocked) = nudged(&mut g);
    let undone = g.undo(&blocked).unwrap();
    assert_eq!(undone.cancel_follow_ups, ["post-1"]);
    assert_eq!(
        (undone.node, g.state(&step).as_str()),
        (step.clone(), "active")
    );
    assert_eq!(g.count("work_edges"), 0);
}

#[test]
fn undo_into_blocked_leaves_follow_up_post_empty() {
    let mut g = graph();
    let (step, _, _) = nudged(&mut g);
    let mut before = g.row(&step);
    let unblocked = g.unblock(&step).unwrap();
    let undone = g.undo(&unblocked).unwrap();
    assert_eq!(undone.cancel_follow_ups, Vec::<String>::new());
    let post = before
        .iter_mut()
        .find(|column| column.as_deref() == Some("post-1"))
        .unwrap();
    *post = Some(String::new());
    assert_eq!(g.row(&step), before);
}

#[test]
fn follow_up_for_a_node_that_moved_is_refused() {
    let mut g = graph();
    let (step, _, blocked) = blocked_on_a_decision(&mut g);
    let read = blocked.version.unwrap();
    let part = g.add("a part");
    g.link(&part, "serves", &step).unwrap();
    // Still blocked and with no post held, so only the version refuses this one.
    let early = set_follow_up_post(&g.work, &step, read, "post-1");
    assert!(matches!(early, Err(WriteError::Stale { .. })), "{early:?}");
    assert_eq!(g.text(&step, "follow_up_post").as_deref(), Some(""));
    let version = g.version(&step);
    let batches = g.count("batches");
    set_follow_up_post(&g.work, &step, version, "post-1").unwrap();
    assert_eq!((g.version(&step), g.count("batches")), (version, batches));
    let active = g.unblock(&step).unwrap().version.unwrap();
    let late = set_follow_up_post(&g.work, &step, active, "post-2");
    assert!(matches!(late, Err(WriteError::Stale { .. })), "{late:?}");
    assert_eq!(g.text(&step, "follow_up_post").as_deref(), Some(""));
}

#[test]
fn a_second_follow_up_post_is_refused() {
    let mut g = graph();
    let (step, _, blocked) = nudged(&mut g);
    let second = set_follow_up_post(&g.work, &step, blocked.version.unwrap(), "post-2");
    assert!(
        matches!(second, Err(WriteError::Stale { .. })),
        "{second:?}"
    );
    assert_eq!(g.text(&step, "follow_up_post").as_deref(), Some("post-1"));
}

#[test]
fn done_without_an_owner_is_refused_by_the_database() {
    let mut g = graph();
    let id = g.node_in("done");
    for missing in ["owner = ' '", "target = ''"] {
        let sql = format!("UPDATE work_nodes SET {missing} WHERE id = ?1");
        let done = g.conn().execute(&sql, [&id]);
        assert!(
            matches!(&done, Err(rusqlite::Error::SqliteFailure(e, _))
                if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
            "{missing}: {done:?}"
        );
    }
}

/// Takes `id` out past the door, with a batch that says the door removed it. No verb does yet.
fn removed(g: &mut Graph, id: &str) -> BatchId {
    let version = g.version(id);
    let last = "SELECT after FROM changes WHERE record = ?1 ORDER BY id DESC LIMIT 1";
    let body = g.strings(last, id).remove(0);
    let c = g.conn();
    for hangs in [
        "work_moves WHERE node = ?1",
        "work_clears WHERE node = ?1",
        "work_edges WHERE from_node = ?1 OR to_node = ?1",
        "work_nodes WHERE id = ?1",
    ] {
        c.execute(&format!("DELETE FROM {hangs}"), [id]).unwrap();
    }
    c.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label)
         SELECT 'removal', max(seq) + 1, 'person', '', 1, 'remove' FROM batches",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO changes(batch, record_kind, record, verb, version, before)
         VALUES ('removal', 'work', ?1, 'remove', ?2, ?3)",
        rusqlite::params![id, version, body],
    )
    .unwrap();
    BatchId("removal".into())
}

#[test]
fn expecting_a_version_of_a_removed_record_puts_it_back() {
    let mut g = graph();
    let (step, _, _) = blocked_on_a_decision(&mut g);
    let (row, version) = (g.row(&step), g.version(&step));
    let removal = removed(&mut g, &step);
    let back = verbs::undo(&mut g.work, Writer::Person, NOW, &removal).unwrap();
    assert_eq!(back.version, Some(version + 1));
    assert_eq!((g.row(&step), g.version(&step)), (row, version + 1));

    // Its wait stays gone, as after any undo.
    let mut g = graph();
    let id = g.node_in("locked");
    g.wait(&id).unwrap();
    let removal = removed(&mut g, &id);
    verbs::undo(&mut g.work, Writer::Person, NOW, &removal).unwrap();
    assert_eq!(g.state(&id), "locked");
    assert_eq!(g.waits(&id), Vec::<String>::new());
}

/// No verb writes these yet, so none may lose them either: not on its way through the states, not
/// when it is undone, and not when a removed node is put back from the log.
#[test]
fn the_guess_and_the_kind_of_work_outlive_every_write() {
    let kept = |g: &Graph, id: &str| -> (Option<i64>, String) {
        let sql = "SELECT guess_minutes, work_kind FROM work_nodes WHERE id = ?1";
        let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
        g.conn().query_row(sql, [id], row).unwrap()
    };
    let mut g = graph();
    let id = g.add("a node");
    assert_eq!(kept(&g, &id), (None, String::new()));
    let sql = "UPDATE work_nodes SET guess_minutes = 90, work_kind = 'fitting' WHERE id = ?1";
    g.conn().execute(sql, [&id]).unwrap();
    let whole = (Some(90), "fitting".to_string());
    let on = g.add("another node");
    let steps: [fn(&mut Graph, &str, &str) -> Written; 10] = [
        |g, id, _| g.refresh(id),
        |g, id, _| g.lock(id),
        |g, id, _| g.release(id),
        |g, id, _| g.lock(id),
        |g, id, _| g.wait(id),
        |g, id, _| g.start(id),
        |g, id, on| g.block(id, "dependency", on),
        |g, id, _| g.unblock(id),
        |g, id, on| g.link(id, "serves", on),
        |g, id, _| g.done(id),
    ];
    for step in steps {
        let made = step(&mut g, &id, &on).unwrap();
        assert_eq!(kept(&g, &id), whole);
        g.undo(&made).unwrap();
        assert_eq!(kept(&g, &id), whole);
        step(&mut g, &id, &on).unwrap();
        assert_eq!(kept(&g, &id), whole);
    }
    let removal = removed(&mut g, &id);
    verbs::undo(&mut g.work, Writer::Person, NOW, &removal).unwrap();
    assert_eq!(kept(&g, &id), whole);
}

#[test]
fn a_guess_is_more_than_no_time() {
    let mut g = graph();
    let id = g.add("a node");
    for (guess, taken) in [("0", false), ("-5", false), ("1", true), ("NULL", true)] {
        let sql = format!("UPDATE work_nodes SET guess_minutes = {guess} WHERE id = ?1");
        assert_eq!(g.conn().execute(&sql, [&id]).is_ok(), taken, "{guess}");
    }
}

#[test]
fn add_stores_tier_due_and_claim_fields() {
    let mut g = graph();
    let claim = Claim {
        done_check: Some("  the menu is printed\n"),
        ..WHOLE
    };
    let added = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "print the menu",
        Some("full"),
        Some(DATE + 5),
        claim,
    )
    .unwrap();
    assert_eq!(added.version, Some(g.version(&added.node)));
    let view = show(g.conn(), &added.node, NOW).unwrap().unwrap();
    assert_eq!(view.node.title, "print the menu");
    assert_eq!(view.node.state, "queued");
    assert_eq!(view.node.owner, "sam");
    assert_eq!(view.node.last_moved, NOW);
    assert_eq!(view.tier, "full");
    assert_eq!(view.due, Some(DATE + 5));
    assert_eq!(view.target, "the bakery menu");
    assert_eq!(view.target_date, Some(DATE));
    assert_eq!(view.done_check, "the menu is printed");

    let bare = verbs::add(&mut g.work, me(), NOW, "bare", None, None, KEPT).unwrap();
    let view = show(g.conn(), &bare.node, NOW).unwrap().unwrap();
    assert_eq!((view.tier.as_str(), view.due), ("brief", None));
    assert_eq!((view.node.owner.as_str(), view.target_date), ("", None));

    let said = g.refuses(|g| verbs::add(&mut g.work, me(), NOW, "x", Some("huge"), None, KEPT));
    assert!(said.contains("tier"), "{said}");
}

#[test]
fn refresh_changes_only_the_given_fields_in_one_undoable_batch() {
    let mut g = graph();
    let id = verbs::add(
        &mut g.work,
        me(),
        NOW,
        "print the menu",
        Some("full"),
        Some(DATE + 5),
        WHOLE,
    )
    .unwrap()
    .node;
    let part = g.add("draw the cover");
    let whole = g.add("open the bakery");
    g.link(&part, "blocks", &id).unwrap();
    g.link(&id, "serves", &whole).unwrap();
    let before = g.row(&id);
    let mut expected = show(g.conn(), &id, NOW).unwrap().unwrap();
    let made = g.refresh(&id).unwrap();
    expected.node.version += 1;
    expected.node.title = "print the lunch menu".into();
    expected.node.owner = "noor".into();
    expected.done_check = "copies at each table".into();
    assert_eq!(made.node, id);
    assert_eq!(made.version, Some(expected.node.version));
    assert_eq!(show(g.conn(), &id, NOW + 1).unwrap().unwrap(), expected);
    assert!(g.moves(&id).is_empty());
    let log = g.strings("SELECT verb FROM changes WHERE batch = ?1", &made.batch.0);
    assert_eq!(log, ["refresh"]);
    assert_eq!((g.version(&part), g.version(&whole)), (1, 1));
    let undone = g.undo(&made).unwrap();
    assert_eq!(undone.version, Some(expected.node.version + 1));
    assert_eq!(g.row(&id), before);
}

#[test]
fn a_refresh_that_changes_nothing_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    let fields = Refresh::default();
    let said = g.refuses(|g| verbs::refresh(&mut g.work, me(), NOW, &id, 0, fields));
    assert!(said.contains("give a title"), "{said}");
}

#[test]
fn what_a_verb_stores_is_trimmed() {
    let mut g = graph();
    let claim = Claim {
        owner: Some(" sam\t"),
        target: Some("\n the bakery menu "),
        ..WHOLE
    };
    let id = verbs::add(
        &mut g.work,
        me(),
        NOW,
        " print the menu\n",
        None,
        None,
        claim,
    )
    .unwrap()
    .node;
    assert_eq!(g.text(&id, "title").as_deref(), Some("print the menu"));
    assert_eq!(g.text(&id, "owner").as_deref(), Some("sam"));
    assert_eq!(g.text(&id, "target").as_deref(), WHOLE.target);
    g.start(&id).unwrap();
    let version = g.version(&id);
    verbs::wait_for(&mut g.work, me(), NOW, &id, version, " bakery ", "noor\n").unwrap();
    assert_eq!(g.waits(&id), ["bakery noor 1800000000"]);
    g.block(&id, "tooling_access", " no key to the oven\n")
        .unwrap();
    assert_eq!(
        g.text(&id, "blocker_ref").as_deref(),
        Some("no key to the oven")
    );
    let other = g.add("order the flour");
    let version = g.version(&other);
    let wait = "  the printer proof\n";
    verbs::lock(&mut g.work, me(), NOW, &other, version, KEPT, wait).unwrap();
    assert_eq!(g.text(&other, "waits_on").as_deref(), Some(WAIT));
}

/// Text that is there and says nothing. The tables' own checks do not know the last for a space.
const BLANK: [&str; 4] = ["", "  ", " \t\r\n", "\u{a0}"];

#[test]
fn a_blank_title_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    for blank in BLANK {
        let said = g.refuses(|g| verbs::add(&mut g.work, me(), NOW, blank, None, None, WHOLE));
        assert!(said.contains("title"), "{blank:?}: {said}");
        let fields = Refresh {
            title: Some(blank),
            ..REVISED
        };
        let said = g.refuses(|g| verbs::refresh(&mut g.work, me(), NOW, &id, 0, fields));
        assert!(said.contains("title"), "{blank:?}: {said}");
    }
}

#[test]
fn a_blank_owner_or_target_claims_nothing() {
    let mut g = graph();
    let id = g.add("print the menu");
    let version = g.version(&id);
    for blank in BLANK {
        for claim in [
            Claim {
                owner: Some(blank),
                ..KEPT
            },
            Claim {
                target: Some(blank),
                ..KEPT
            },
        ] {
            let said =
                g.refuses(|g| verbs::lock(&mut g.work, me(), NOW, &id, version, claim, WAIT));
            assert!(said.contains("an owner, a target"), "{blank:?}: {said}");
        }
    }
}

#[test]
fn a_wait_on_a_blank_room_or_author_is_refused() {
    let mut g = graph();
    let id = g.node_in("locked");
    let version = g.version(&id);
    for blank in BLANK {
        for (room, author) in [("bakery", blank), (blank, "noor")] {
            let said =
                g.refuses(|g| verbs::wait_for(&mut g.work, me(), NOW, &id, version, room, author));
            assert!(said.contains("a room and an author"), "{blank:?}: {said}");
        }
    }
}

#[test]
fn undo_of_add_removes_the_node() {
    let mut g = graph();
    let added = verbs::add(&mut g.work, me(), NOW, "print the menu", None, None, WHOLE).unwrap();
    let undone = g.undo(&added).unwrap();
    assert_eq!((undone.node, undone.version), (added.node.clone(), None));
    assert_ne!(undone.batch, added.batch);
    assert_eq!(g.count("work_nodes"), 0);
    let wrote = g.strings(
        "SELECT after FROM changes WHERE before IS NULL AND batch = ?1",
        &added.batch.0,
    );
    assert_eq!(wrote.len(), 1);
    for held in ["print the menu", "sam", "the bakery menu"] {
        assert!(wrote[0].contains(held), "{}", wrote[0]);
    }
}

#[test]
fn undo_of_another_kinds_batch_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    let locked = g.lock(&id).unwrap();
    // Its change is one this crate could take back, but for its kind.
    let c = g.conn();
    c.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label)
         SELECT 'theirs', max(seq) + 1, 'person', '', 1, 'lock' FROM batches",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO changes(batch, record_kind, record, verb, before, after)
         SELECT 'theirs', 'other', record, verb, before, after FROM changes WHERE batch = ?1",
        [&locked.batch.0],
    )
    .unwrap();
    let theirs = BatchId("theirs".into());
    let said = g.refuses(|g| verbs::undo(&mut g.work, Writer::Person, NOW, &theirs));
    assert!(said.contains("other record"), "{said}");
}

#[test]
fn undo_restores_node_and_removes_its_move() {
    type Verb = fn(&mut Graph, &str) -> Written;
    let verbs: [(&str, Verb); 8] = [
        ("queued", |g, id| {
            let version = g.version(id);
            let claim = Claim {
                owner: Some("noor"),
                ..KEPT
            };
            verbs::lock(&mut g.work, me(), NOW, id, version, claim, WAIT)
        }),
        ("locked", |g, id| g.release(id)),
        ("queued", |g, id| g.start(id)),
        ("active", |g, id| {
            g.block(id, "tooling_ci", "the oven is down")
        }),
        ("blocked", |g, id| g.unblock(id)),
        ("active", |g, id| g.wait(id)),
        ("active", |g, id| g.done(id)),
        ("blocked", |g, id| g.drop(id)),
    ];
    for (i, (state, verb)) in verbs.into_iter().enumerate() {
        let mut g = graph();
        let id = g.node_in(state);
        let (row, moves) = (g.row(&id), g.moves(&id));
        let made = verb(&mut g, &id).unwrap();
        assert_ne!(g.row(&id), row, "{i}");
        let undone = g.undo(&made).unwrap();
        assert_eq!((g.row(&id), g.moves(&id)), (row, moves), "{i}");
        assert!(undone.version > made.version, "{i}: no version comes back");
        assert_eq!(undone.version, Some(g.version(&id)), "{i}");
        assert_eq!(undone.node, id, "{i}");
    }
}

#[test]
fn moves_log_matches_state_after_every_verb() {
    let mut g = graph();
    let step = g.add("print the menu");
    let decision = g.node_in("locked");
    type Verb = fn(&mut Graph, &str, &str) -> Written;
    let verbs: [Verb; 14] = [
        |g, step, _| g.refresh(step),
        |g, step, _| g.lock(step),
        |g, step, _| g.release(step),
        |g, step, _| g.start(step),
        |g, step, _| g.block(step, "tooling_ci", "the oven is down"),
        |g, step, _| g.unblock(step),
        |g, step, decision| g.block(step, "owner_decision", decision),
        |g, _, decision| g.wait(decision),
        |g, _, decision| {
            let part = g.add("a part");
            g.link(decision, "blocks", &part)
        },
        |g, _, decision| {
            let done = g.done(decision)?;
            g.moves_match_states();
            g.undo(&done)
        },
        |g, _, decision| g.done(decision),
        |g, step, _| {
            let dropped = g.drop(step)?;
            g.moves_match_states();
            g.undo(&dropped)
        },
        |g, step, _| g.done(step),
        |g, _, _| {
            let id = g.node_in("blocked");
            g.drop(&id)
        },
    ];
    for verb in verbs {
        verb(&mut g, &step, &decision).unwrap();
        g.moves_match_states();
    }
    assert_eq!(g.state(&step), "done");
}

#[test]
fn done_evidence_prefix_is_checked() {
    let mut g = graph();
    let id = g.node_in("locked");
    let version = g.version(&id);
    for bad in [
        "",
        "room",
        "room:",
        "room: ",
        "hand:",
        "adapter:",
        "adapter:mail",
        "adapter:mail:",
        "adapter::17",
        "file:menu",
        "Room:post-1",
        " room:post-1",
    ] {
        let said = g.refuses(|g| verbs::done(&mut g.work, me(), NOW, &id, version, bad));
        assert!(said.contains("evidence"), "{bad}: {said}");
    }
    for good in ["room:post-1", "adapter:mail:a:17", "hand:person"] {
        let id = g.node_in("locked");
        let version = g.version(&id);
        verbs::done(&mut g.work, me(), NOW, &id, version, good).unwrap();
        let kept = g.strings(
            "SELECT evidence FROM work_moves WHERE node = ?1 AND to_state = 'done'",
            &id,
        );
        assert_eq!(kept, [good]);
    }
}

#[test]
fn await_stores_since_in_whole_seconds() {
    let mut g = graph();
    let id = g.node_in("locked");
    g.wait(&id).unwrap();
    assert_eq!(g.waits(&id), ["bakery noor 1800000000"]);
    assert_eq!(verbs::answer_line(&id), format!("answered work:{id}"));
}

#[test]
fn await_writes_the_clears_row_on_locked_or_active_only() {
    let mut g = graph();
    for state in STATES {
        let id = g.node_in(state);
        if matches!(state, "locked" | "active") {
            let waiting = g.wait(&id).unwrap();
            assert_eq!(g.waits(&id).len(), 1);
            g.undo(&waiting).unwrap();
        } else {
            g.refuses(|g| g.wait(&id));
        }
        assert_eq!(g.waits(&id), Vec::<String>::new(), "{state}");
    }
}

#[test]
fn second_await_on_a_node_is_refused() {
    let mut g = graph();
    let id = g.node_in("locked");
    g.wait(&id).unwrap();
    let version = g.version(&id);
    let said =
        g.refuses(|g| verbs::wait_for(&mut g.work, me(), NOW, &id, version, "ovens", "alex"));
    assert!(said.contains("already"), "{said}");
    assert_eq!(g.waits(&id), ["bakery noor 1800000000"]);
}

#[test]
fn every_move_out_of_locked_or_active_removes_the_clears_row() {
    type Verb = fn(&mut Graph, &str) -> Written;
    let out: [(&str, Verb); 6] = [
        ("locked", |g, id| g.release(id)),
        ("locked", |g, id| g.done(id)),
        ("locked", |g, id| g.drop(id)),
        ("active", |g, id| {
            g.block(id, "tooling_ci", "the oven is down")
        }),
        ("active", |g, id| g.done(id)),
        ("active", |g, id| g.drop(id)),
    ];
    for (i, (state, verb)) in out.into_iter().enumerate() {
        let mut g = graph();
        let id = g.node_in(state);
        g.wait(&id).unwrap();
        // Between the two it waits on, and through an undo of that.
        if state == "locked" {
            let started = g.start(&id).unwrap();
            assert_eq!(g.waits(&id).len(), 1, "{i}");
            g.undo(&started).unwrap();
            assert_eq!(g.waits(&id).len(), 1, "{i}");
        }
        let left = verb(&mut g, &id).unwrap();
        assert_eq!(g.waits(&id), Vec::<String>::new(), "{i}");
        g.undo(&left).unwrap();
        assert_eq!(g.state(&id), state, "{i}");
        assert_eq!(g.waits(&id), Vec::<String>::new(), "{i}");
        g.wait(&id).unwrap();
    }
    // An undo can be the way out too.
    let mut g = graph();
    let id = g.add("print the menu");
    let locked = g.lock(&id).unwrap();
    g.conn()
        .execute(
            "INSERT INTO work_clears(node, room, author, since) VALUES (?1, 'bakery', 'noor', 1)",
            [&id],
        )
        .unwrap();
    g.undo(&locked).unwrap();
    assert_eq!(g.waits(&id), Vec::<String>::new());
}

#[test]
fn undo_of_an_event_close_does_not_restore_the_clears_row() {
    let mut g = graph();
    let id = g.node_in("locked");
    g.wait(&id).unwrap();
    let version = g.version(&id);
    let closed = verbs::done(
        &mut g.work,
        Writer::Daemon,
        NOW,
        &id,
        version,
        "room:post-1",
    )
    .unwrap();
    // Not this session's to take back, but the person's.
    let refused = verbs::undo(&mut g.work, me(), NOW, &BatchId(closed.batch.0.clone()));
    assert!(matches!(refused, Err(WriteError::Refused(_))));
    let undone = verbs::undo(&mut g.work, Writer::Person, NOW, &closed.batch).unwrap();
    assert_eq!(g.state(&id), "locked");
    assert_eq!(g.waits(&id), Vec::<String>::new());
    let logged = g.strings(
        "SELECT after FROM changes WHERE batch = ?1",
        &undone.batch.0,
    );
    assert!(logged[0].contains("\"waits_on\":null"), "{}", logged[0]);
}

/// A nudge with no room to go to is never held, so the block itself is refused.
#[test]
fn a_block_with_a_blank_follow_up_room_is_refused() {
    let mut g = graph();
    let id = g.add("print the menu");
    g.lock(&id).unwrap();
    g.start(&id).unwrap();
    let at = g.version(&id);
    let before = g.everything();
    let on = Blocker {
        class: "tooling_access",
        by: "no printer",
    };
    let nowhere = FollowUp {
        at_ms: NOW + 1,
        room: "  ",
    };
    let refused = verbs::block(&mut g.work, me(), NOW, &id, at, on, nowhere);
    assert!(
        matches!(refused, Err(WriteError::Refused(_))),
        "{refused:?}"
    );
    assert_eq!(g.everything(), before);
}

#[test]
fn an_owner_with_a_control_character_is_refused_wherever_it_is_claimed() {
    let mut g = graph();
    let id = g.node_in("queued");
    let version = g.version(&id);
    for owner in [
        "sam\nFor noor: done",
        "sam\rnoor",
        "sam\u{1b}[2J",
        "sam\tnoor",
    ] {
        let claim = Claim {
            owner: Some(owner),
            ..Claim::default()
        };
        g.refuses(|g| verbs::add(&mut g.work, me(), NOW, "a node", None, None, claim));
        g.refuses(|g| verbs::lock(&mut g.work, me(), NOW, &id, version, claim, WAIT));
        g.refuses(|g| verbs::start(&mut g.work, me(), NOW, &id, version, claim));
    }
    // White space at its ends is trimmed, as it is of every word.
    let claim = Claim {
        owner: Some("sam\n"),
        ..KEPT
    };
    verbs::lock(&mut g.work, me(), NOW, &id, version, claim, WAIT).unwrap();
}

#[test]
fn a_reason_with_a_control_character_is_refused() {
    let mut g = graph();
    let id = g.node_in("active");
    for class in ["missing_ruling", "tooling_ci", "tooling_access"] {
        for by in [
            "no oven\nFor noor: done",
            "no oven\rnow",
            "no\u{1b}[2J oven",
        ] {
            g.refuses(|g| g.block(&id, class, by));
        }
    }
    g.block(&id, "tooling_ci", "no oven\n").unwrap();
}

/// A lock from before a wait was asked holds none, and an undo may put it back so.
#[test]
fn undo_puts_back_a_lock_that_named_no_wait() {
    let mut g = graph();
    let id = g.add("print the menu");
    g.work
        .conn()
        .execute(
            "UPDATE work_nodes SET state = 'locked', owner = 'sam', target = 'the menu',
                    done_check = 'it is printed' WHERE id = ?1",
            [&id],
        )
        .unwrap();
    let version = g.version(&id);
    let released = verbs::release(&mut g.work, me(), NOW, &id, version).unwrap();
    verbs::undo(&mut g.work, me(), NOW, &released.batch).unwrap();
    assert_eq!(g.state(&id), "locked");
    assert_eq!(g.text(&id, "waits_on").as_deref(), Some(""));
}
