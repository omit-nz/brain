//! What a claim asks for beside its date, and how finished work compares with what was guessed.

use std::collections::BTreeMap;

use brain_index::records::{WriteError, Writer};
use brain_work::Work;
use brain_work::guesses::{Kind, guesses};
use brain_work::open::{open_for, show};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Outcome};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
/// A claim whole but for its date, and guessed at two hours.
const TWO_HOURS: Claim = Claim {
    owner: Some("sam"),
    target: Some("the bakery menu"),
    target_date: None,
    done_check: Some("the menu is printed"),
    guess_minutes: Some(120),
    waits_on: None,
    work_kind: None,
};
const KEPT: Claim = Claim {
    owner: None,
    target: None,
    target_date: None,
    done_check: None,
    guess_minutes: None,
    waits_on: None,
    work_kind: None,
};

type Written = Result<Outcome, WriteError>;

struct Graph {
    work: Work,
    now: i64,
    _data: TempDir,
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: crate::open(data.path()).unwrap(),
        now: NOW,
        _data: data,
    }
}

fn me() -> Writer {
    Writer::Agent(Some("s1".into()))
}

fn until(target_date: i64) -> Claim<'static> {
    Claim {
        target_date: Some(target_date),
        ..TWO_HOURS
    }
}

/// Each verb is called at the graph's time, with the version the node is at.
impl Graph {
    fn add(&mut self, claim: Claim) -> String {
        verbs::add(&mut self.work, me(), self.now, "a node", None, None, claim)
            .unwrap()
            .node
    }

    /// A node as a file from before guesses holds it: in `state`, with its own date a day ahead.
    fn old(&mut self, id: &str, state: &str) -> String {
        let blocked = state == "blocked";
        self.work
            .conn()
            .execute(
                "INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check,
                                        blocker_class, blocker_ref, follow_up_at, created_at)
                 VALUES (?1, 'an old node', ?2, 'sam', 'the menu', ?3, 'it is printed', ?4, ?5, ?6,
                         1)",
                rusqlite::params![
                    id,
                    state,
                    NOW + 24 * HOUR,
                    blocked.then_some("tooling_ci"),
                    if blocked { "red" } else { "" },
                    blocked.then_some(NOW + 1),
                ],
            )
            .unwrap();
        id.into()
    }

    fn version(&self, id: &str) -> i64 {
        let sql = "SELECT version FROM work_nodes WHERE id = ?1";
        let conn = self.work.conn();
        conn.query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    fn state(&self, id: &str) -> String {
        let view = show(self.work.conn(), id, self.now).unwrap().unwrap();
        view.node.state
    }

    fn lock(&mut self, id: &str, claim: Claim) -> Written {
        let at = self.version(id);
        verbs::lock(&mut self.work, me(), self.now, id, at, claim)
    }

    fn start(&mut self, id: &str, claim: Claim) -> Written {
        let at = self.version(id);
        verbs::start(&mut self.work, me(), self.now, id, at, claim)
    }

    fn release(&mut self, id: &str) -> Written {
        let at = self.version(id);
        verbs::release(&mut self.work, me(), self.now, id, at)
    }

    fn block(&mut self, id: &str, class: &str) -> Written {
        let at = self.version(id);
        let on = Blocker { class, by: "a key" };
        let ask = FollowUp {
            at_ms: self.now + 1,
            room: "bakery",
        };
        verbs::block(&mut self.work, me(), self.now, id, at, on, ask)
    }

    fn unblock(&mut self, id: &str) -> Written {
        let at = self.version(id);
        verbs::unblock(&mut self.work, me(), self.now, id, at)
    }

    fn done(&mut self, id: &str) -> Written {
        let at = self.version(id);
        verbs::done(&mut self.work, me(), self.now, id, at, "hand:s1")
    }

    fn drop(&mut self, id: &str) -> Written {
        let at = self.version(id);
        verbs::drop_node(&mut self.work, me(), self.now, id, at)
    }

    fn kinds(&self) -> Vec<Kind> {
        guesses(self.work.conn()).unwrap()
    }

    /// `write` is refused and changes nothing about `id`. Gives what it said.
    #[track_caller]
    fn refuses(&mut self, id: &str, write: impl FnOnce(&mut Graph) -> Written) -> String {
        let before = (self.version(id), self.state(id));
        let said = match write(self) {
            Err(WriteError::Refused(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!((self.version(id), self.state(id)), before);
        said
    }
}

type Take = fn(&mut Graph, &str, Claim) -> Written;
const TAKES: [Take; 2] = [|g, id, c| g.lock(id, c), |g, id, c| g.start(id, c)];

#[test]
fn a_claim_on_a_date_with_no_guess_is_refused() {
    let mut g = graph();
    let bare = Claim {
        guess_minutes: None,
        ..until(NOW + 1)
    };
    // The date given with the claim, or held since `add`.
    let given = g.add(KEPT);
    let held = g.add(bare);
    for take in TAKES {
        for (id, claim) in [(&given, bare), (&held, KEPT)] {
            let said = g.refuses(id, |g| take(g, id, claim));
            assert!(said.contains("a guess of the hours"), "{said}");
        }
    }
    g.lock(&given, until(NOW + 1)).unwrap();
}

#[test]
fn a_node_that_holds_a_guess_is_taken_without_giving_it_again() {
    let mut g = graph();
    let id = g.add(until(NOW + HOUR));
    g.lock(&id, KEPT).unwrap();
    g.start(&id, KEPT).unwrap();
    let id = g.add(until(NOW + HOUR));
    g.lock(&id, KEPT).unwrap();
    g.release(&id).unwrap();
    g.start(&id, KEPT).unwrap();
}

#[test]
fn a_date_an_hour_past_the_guess_needs_no_wait_and_a_moment_more_does() {
    let mut g = graph();
    let most = NOW + 3 * HOUR;
    for take in TAKES {
        let id = g.add(KEPT);
        let said = g.refuses(&id, |g| take(g, &id, until(most + 1)));
        assert!(said.contains("both missing"), "{said}");
        take(&mut g, &id, until(most)).unwrap();
    }
}

#[test]
fn moving_the_date_of_a_locked_node_asks_again() {
    let mut g = graph();
    let id = g.add(KEPT);
    g.lock(&id, until(NOW + HOUR)).unwrap();
    let later = Claim {
        target_date: Some(NOW + 24 * HOUR),
        ..KEPT
    };
    g.refuses(&id, |g| g.start(&id, later));
    let waits_on = Some("ci:the long run");
    g.start(&id, Claim { waits_on, ..later }).unwrap();
    // The date is judged by the time it is, so one that has come near needs no wait.
    let id = g.add(until(NOW + 24 * HOUR));
    g.refuses(&id, |g| g.lock(&id, KEPT));
    g.now = NOW + 22 * HOUR;
    g.lock(&id, KEPT).unwrap();
}

#[test]
fn a_wait_says_what_it_is_for_and_who() {
    let mut g = graph();
    let id = g.add(KEPT);
    let claim = |waits_on| Claim {
        waits_on: Some(waits_on),
        ..until(NOW + 24 * HOUR)
    };
    for (wait, missing) in [
        ("", "what it waits for and who are both missing"),
        (" : ", "what it waits for and who are both missing"),
        ("person", "who it waits for is missing"),
        ("lane: ", "who it waits for is missing"),
        ("noor", "which of the four it waits for is missing"),
        (":noor", "which of the four it waits for is missing"),
        ("weather:rain", "which of the four it waits for is missing"),
    ] {
        for take in TAKES {
            let said = g.refuses(&id, |g| take(g, &id, claim(wait)));
            assert!(said.contains(missing), "{wait:?}: {said}");
            assert!(!said.contains("noor"), "{said}");
        }
    }
    for wait in [
        "person:noor",
        "lane:s2",
        "ci:nightly",
        "CI: nightly",
        "client:the florist",
    ] {
        let id = g.add(KEPT);
        g.lock(&id, claim(wait)).unwrap();
        let view = show(g.work.conn(), &id, NOW).unwrap().unwrap();
        assert_eq!(view.waits_on_text, wait);
    }
}

/// Words that name no wait are not stored, even where none is needed, but may be taken off.
#[test]
fn a_wait_that_is_not_whole_is_never_stored() {
    let mut g = graph();
    let claim = |waits_on| Claim {
        waits_on: Some(waits_on),
        ..until(NOW + HOUR)
    };
    let half = verbs::add(&mut g.work, me(), NOW, "a node", None, None, claim("noor"));
    assert!(matches!(half, Err(WriteError::Refused(_))), "{half:?}");
    let id = g.add(claim("person:noor"));
    g.refuses(&id, |g| g.lock(&id, claim("noor")));
    g.lock(&id, claim("")).unwrap();
    let view = show(g.work.conn(), &id, NOW).unwrap().unwrap();
    assert_eq!(view.waits_on_text, "");
}

#[test]
fn a_guess_of_no_time_is_refused() {
    let mut g = graph();
    let id = g.add(KEPT);
    for minutes in [0, -5] {
        let claim = Claim {
            guess_minutes: Some(minutes),
            ..until(NOW + 1)
        };
        let said = g.refuses(&id, |g| g.lock(&id, claim));
        assert!(said.contains("more than no time"), "{said}");
    }
    // As long as can be written is still a guess.
    let guess_minutes = Some(i64::MAX);
    let claim = Claim {
        guess_minutes,
        ..until(i64::MAX)
    };
    g.start(&id, claim).unwrap();
}

#[test]
fn add_asks_for_no_guess_and_no_wait_whatever_its_dates() {
    let mut g = graph();
    let far = NOW + 1_000 * HOUR;
    let claim = Claim {
        target_date: Some(far),
        ..KEPT
    };
    for (due, claim) in [(Some(far), KEPT), (Some(far), claim), (None, claim)] {
        verbs::add(&mut g.work, me(), NOW, "a node", None, due, claim).unwrap();
    }
}

/// Nodes from before guesses: every verb but a claim takes them as they are.
#[test]
fn a_node_with_no_guess_can_be_read_and_finished_but_not_claimed() {
    let mut g = graph();
    for state in ["queued", "locked", "active", "blocked"] {
        g.old(state, state);
    }
    assert_eq!(open_for(g.work.conn(), None, NOW).unwrap().nodes.len(), 4);
    for id in ["queued", "locked"] {
        let said = g.refuses(id, |g| g.start(id, KEPT));
        assert!(said.contains("a guess of the hours"), "{said}");
    }
    let blocked = g.block("active", "tooling_ci").unwrap();
    verbs::undo(&mut g.work, me(), NOW, &blocked.batch).unwrap();
    g.done("active").unwrap();
    g.unblock("blocked").unwrap();
    g.done("blocked").unwrap();
    // Put back as it was claimed, by the undo.
    let released = g.release("locked").unwrap();
    verbs::undo(&mut g.work, me(), NOW, &released.batch).unwrap();
    assert_eq!(g.state("locked"), "locked");
    g.done("locked").unwrap();
    g.drop("queued").unwrap();
}

#[test]
fn undoing_a_claim_takes_its_guess_wait_and_kind_back() {
    let mut g = graph();
    let id = g.add(KEPT);
    let claim = Claim {
        waits_on: Some("lane:s2"),
        work_kind: Some("printing"),
        ..until(NOW + 24 * HOUR)
    };
    let said = |g: &Graph| {
        let view = show(g.work.conn(), &id, NOW).unwrap().unwrap();
        (view.guess_minutes, view.waits_on_text, view.work_kind)
    };
    let locked = g.lock(&id, claim).unwrap();
    assert_eq!(said(&g), (Some(120), "lane:s2".into(), "printing".into()));
    verbs::undo(&mut g.work, me(), NOW, &locked.batch).unwrap();
    assert_eq!(said(&g), (None, String::new(), String::new()));
}

fn kind(name: &str, finished: usize, left_out: usize) -> Kind {
    Kind {
        kind: name.into(),
        finished,
        left_out,
        ..Kind::default()
    }
}

#[test]
fn finished_work_is_compared_with_its_guess_by_kind() {
    let mut g = graph();
    assert_eq!(g.kinds(), []);
    let printing = Claim {
        work_kind: Some("printing"),
        ..until(NOW)
    };
    // Locked an hour before its start, which counts for nothing. Then 1 h of work, 2 h and 4 h
    // blocked on two classes with 1 h between, 1 h more of the first class, and done.
    let a = g.add(printing);
    g.lock(&a, KEPT).unwrap();
    g.now += HOUR;
    g.start(&a, KEPT).unwrap();
    for (work, class, wait) in [
        (1, "tooling_ci", 2),
        (1, "missing_ruling", 4),
        (0, "tooling_ci", 1),
    ] {
        g.now += work * HOUR;
        g.block(&a, class).unwrap();
        g.now += wait * HOUR;
        g.unblock(&a).unwrap();
    }
    g.done(&a).unwrap();
    // Half an hour, never blocked.
    let b = g.add(printing);
    g.start(&b, KEPT).unwrap();
    g.now += HOUR / 2;
    g.done(&b).unwrap();
    // Closed without a start, dropped, and still going.
    let c = g.add(printing);
    g.lock(&c, KEPT).unwrap();
    g.done(&c).unwrap();
    let d = g.add(printing);
    g.start(&d, KEPT).unwrap();
    g.drop(&d).unwrap();
    let e = g.add(printing);
    g.start(&e, KEPT).unwrap();
    // Of no kind, and with no guess.
    let f = g.old("old", "active");
    g.done(&f).unwrap();

    let kinds = g.kinds();
    let printed = Kind {
        guess_ms: 4 * HOUR,
        real_ms: 9 * HOUR + HOUR / 2,
        blocked_ms: BTreeMap::from([
            ("missing_ruling".into(), 4 * HOUR),
            ("tooling_ci".into(), 3 * HOUR),
        ]),
        ..kind("printing", 3, 1)
    };
    assert_eq!(kinds, [kind("", 1, 1), printed]);
    assert_eq!(kinds[0].ratio(), None);
    assert_eq!(kinds[1].ratio(), Some(9.5 / 4.0));
}

/// What was undone was not done: only the moves that stand are counted.
#[test]
fn an_undone_start_or_block_is_not_counted() {
    let mut g = graph();
    let id = g.add(until(NOW));
    let started = g.start(&id, KEPT).unwrap();
    g.now += HOUR;
    verbs::undo(&mut g.work, me(), g.now, &started.batch).unwrap();
    g.start(&id, KEPT).unwrap();
    let blocked = g.block(&id, "tooling_ci").unwrap();
    g.now += HOUR;
    verbs::undo(&mut g.work, me(), g.now, &blocked.batch).unwrap();
    g.done(&id).unwrap();
    let kinds = g.kinds();
    assert_eq!((kinds[0].real_ms, kinds[0].blocked_ms.len()), (HOUR, 0));
}

/// The moves are read in the order they were made, so a clock set back takes no time off.
#[test]
fn a_clock_set_back_counts_no_time_below_none() {
    let mut g = graph();
    let id = g.add(until(NOW));
    g.start(&id, KEPT).unwrap();
    g.block(&id, "tooling_ci").unwrap();
    g.now -= HOUR;
    g.unblock(&id).unwrap();
    g.done(&id).unwrap();
    let kinds = g.kinds();
    assert_eq!((kinds[0].left_out, kinds[0].real_ms), (0, 0));
    assert_eq!(kinds[0].blocked_ms["tooling_ci"], 0);
}
