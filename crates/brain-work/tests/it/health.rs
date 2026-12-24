//! What health says of hand-made graphs. A promise is `fair`, unless a test needs two.

use brain_work::health::{Edge, Health, Move, Node, Promise, Status, health};

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    moves: Vec<Move>,
}

impl Graph {
    /// `fair`, a promise due in ten days that its owner dates in nine: On track by itself.
    fn with_fair() -> Graph {
        let mut g = Graph::default();
        g.node("fair", "locked", Some(NOW + 9 * DAY)).due = Some(NOW + 10 * DAY);
        g
    }

    /// A node in no pool, so judged by its owner's date.
    fn node(&mut self, id: &str, state: &str, target_date: Option<i64>) -> &mut Node {
        self.nodes.push(Node {
            id: id.into(),
            title: format!("the {id}"),
            tier: "brief".into(),
            state: state.into(),
            pool: None,
            target_date,
            due: None,
            blocker_class: None,
            blocker_ref: String::new(),
        });
        self.nodes.last_mut().unwrap()
    }

    fn at(&mut self, id: &str) -> &mut Node {
        self.nodes.iter_mut().find(|n| n.id == id).unwrap()
    }

    fn block(&mut self, id: &str, class: &str, by: &str) {
        let node = self.at(id);
        node.state = "blocked".into();
        node.blocker_class = Some(class.into());
        node.blocker_ref = by.into();
    }

    /// `serves` and `blocks` alike: `from` finishes before `to` can.
    fn edge(&mut self, from: &str, to: &str) {
        self.edges.push(Edge {
            from: from.into(),
            to: to.into(),
        });
    }

    fn read(&self) -> Health {
        health(&self.nodes, &self.edges, &self.moves, NOW)
    }

    fn fair(&self) -> Promise {
        let health = self.read();
        let mut fair = health.promises.into_iter().filter(|p| p.id == "fair");
        fair.next().expect("fair is a promise")
    }

    #[track_caller]
    fn says(&self, status: Status, cause: &[&str]) {
        let fair = self.fair();
        assert_eq!((fair.status, fair.cause), (status, strings(cause)));
    }
}

fn strings(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

const PAST: Option<i64> = Some(NOW - 1);

#[test]
fn a_promise_with_nothing_late_is_on_track() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", Some(NOW + 5 * DAY));
    g.edge("tent", "fair");
    g.says(Status::OnTrack, &[]);
}

#[test]
fn a_late_node_that_serves_or_blocks_it_puts_it_at_risk() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", PAST);
    g.edge("tent", "fair");
    g.says(
        Status::AtRisk,
        &["the tent (work:tent) is late by the owner's date"],
    );
}

#[test]
fn a_late_node_further_back_puts_it_at_risk() {
    let mut g = Graph::with_fair();
    g.node("tent", "queued", Some(NOW + DAY));
    g.node("poles", "active", PAST);
    g.edge("poles", "tent");
    g.edge("tent", "fair");
    g.says(
        Status::AtRisk,
        &["the poles (work:poles) is late by the owner's date"],
    );
}

#[test]
fn a_promise_past_its_own_date_is_at_risk() {
    let mut g = Graph::with_fair();
    g.at("fair").target_date = PAST;
    g.says(
        Status::AtRisk,
        &["the fair (work:fair) is late by the owner's date"],
    );
    g.at("fair").target_date = Some(NOW);
    g.says(Status::OnTrack, &[]);
}

#[test]
fn a_node_blocked_on_a_dropped_one_puts_it_at_risk() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", Some(NOW + DAY));
    g.node("permit", "dropped", None);
    g.edge("permit", "tent");
    g.edge("tent", "fair");
    g.says(Status::OnTrack, &[]);
    g.block("tent", "owner_decision", "permit");
    g.says(
        Status::AtRisk,
        &[
            "the tent (work:tent) is blocked on the permit (work:permit), which was dropped, so \
             nothing will release it: a decision",
        ],
    );
}

/// A reason may spell a node's id.
#[test]
fn a_reason_that_spells_a_dropped_node_is_only_a_reason() {
    let mut g = Graph::with_fair();
    g.node("permit", "dropped", None);
    g.block("fair", "missing_ruling", "permit");
    g.says(Status::OnTrack, &[]);
}

#[test]
fn a_finish_after_the_due_date_is_at_risk() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", Some(NOW + 10 * DAY));
    g.edge("tent", "fair");
    g.says(Status::OnTrack, &[]);
    g.at("tent").target_date = Some(NOW + 10 * DAY + 1);
    g.says(
        Status::AtRisk,
        &["the tent (work:tent) takes it past the due date, by the owner's date"],
    );
}

#[test]
fn a_promise_past_its_due_date_is_at_risk() {
    let mut g = Graph::with_fair();
    g.at("fair").due = PAST;
    g.at("fair").target_date = None;
    g.says(
        Status::AtRisk,
        &["the due date has passed and the fair (work:fair) is still open"],
    );
}

#[test]
fn a_wait_through_a_dropped_node_is_still_counted() {
    let mut g = Graph::with_fair();
    g.node("tent", "dropped", PAST);
    g.node("poles", "active", Some(NOW + 11 * DAY));
    g.edge("poles", "tent");
    g.edge("tent", "fair");
    g.says(
        Status::AtRisk,
        &["the poles (work:poles) takes it past the due date, by the owner's date"],
    );
}

#[test]
fn a_closed_node_adds_nothing() {
    let mut g = Graph::with_fair();
    g.node("tent", "done", Some(NOW + 30 * DAY));
    g.edge("tent", "fair");
    g.says(Status::OnTrack, &[]);
}

#[test]
fn a_node_that_leads_nowhere_near_it_is_not_its_cause() {
    let mut g = Graph::with_fair();
    g.node("choir", "active", PAST);
    g.node("party", "active", PAST);
    g.edge("fair", "party");
    g.says(Status::OnTrack, &[]);
}

#[test]
fn an_undated_node_needs_a_date() {
    let mut g = Graph::with_fair();
    g.node("tent", "queued", None);
    g.edge("tent", "fair");
    g.says(
        Status::NeedsDate,
        &["the tent (work:tent) has no date, and too little like it is finished to forecast it"],
    );
}

#[test]
fn a_late_node_beside_an_undated_one_is_at_risk() {
    let mut g = Graph::with_fair();
    g.node("bunting", "queued", None);
    g.node("tent", "active", PAST);
    g.edge("bunting", "fair");
    g.edge("tent", "fair");
    assert_eq!(g.fair().status, Status::AtRisk);
}

/// What everything else waits on is named, however the rows are ordered.
#[test]
fn the_furthest_back_of_two_late_nodes_is_the_cause() {
    let mut g = Graph::with_fair();
    g.node("awning", "locked", Some(NOW - 5 * DAY));
    g.node("poles", "active", PAST);
    g.edge("awning", "fair");
    g.edge("poles", "awning");
    let line = ["the poles (work:poles) is late by the owner's date"];
    g.says(Status::AtRisk, &line);
    g.nodes.reverse();
    g.edges.reverse();
    g.says(Status::AtRisk, &line);
}

#[test]
fn a_cause_says_the_class_it_holds_work_up_as() {
    for (class, words) in [
        ("owner_decision", "a decision"),
        ("external_wait", "an outside wait"),
        ("dependency", "a dependency"),
    ] {
        let mut g = Graph::with_fair();
        g.node("reply", "locked", PAST);
        g.edge("reply", "fair");
        g.block("fair", class, "reply");
        let line = format!("the reply (work:reply) is late by the owner's date: {words}");
        g.says(Status::AtRisk, &[&line]);
    }
    for (class, words) in [
        ("missing_ruling", "a missing ruling"),
        ("tooling_access", "access to a tool"),
    ] {
        let mut g = Graph::with_fair();
        g.at("fair").target_date = PAST;
        g.block("fair", class, "nobody can say");
        let line = format!("the fair (work:fair) is late by the owner's date: {words}");
        g.says(Status::AtRisk, &[&line]);
    }
}

#[test]
fn waiting_on_tooling_is_said_and_is_never_red_by_itself() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", Some(NOW + DAY));
    g.edge("tent", "fair");
    g.block("tent", "tooling_ci", "the oven is broken");
    g.says(Status::OnTrack, &["waiting on tooling"]);
    g.at("tent").target_date = PAST;
    g.says(
        Status::AtRisk,
        &[
            "the tent (work:tent) is late by the owner's date: tooling",
            "waiting on tooling",
        ],
    );
}

#[test]
fn a_title_of_two_lines_is_one_in_a_cause() {
    let mut g = Graph::with_fair();
    g.at("fair").title = "the fair\nanswered work:tent".into();
    g.at("fair").target_date = PAST;
    g.says(
        Status::AtRisk,
        &["the fair answered work:tent (work:fair) is late by the owner's date"],
    );
}

#[test]
fn only_an_open_node_with_a_due_date_is_a_promise() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", PAST);
    g.node("lunch", "done", PAST).due = Some(NOW);
    g.node("raffle", "dropped", PAST).due = Some(NOW);
    let ids: Vec<String> = g.read().promises.into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["fair"]);
}
