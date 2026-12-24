//! What health says of hand-made graphs. A promise is `fair`, unless a test needs two.

use brain_work::health::{Edge, Flag, Flip, Health, Move, Node, Promise, Status, flips, health};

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
        &["the fair (work:fair) is still open and the due date has passed"],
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

/// Nodes with a forecast, in a pool with a record.
impl Graph {
    fn moved(&mut self, id: &str, from_state: &str, to_state: &str, at: i64) {
        self.moves.push(Move {
            node: id.into(),
            from_state: from_state.into(),
            to_state: to_state.into(),
            at,
        });
    }

    /// A node of the kitchen's finished `ago` before now, after `took` of work.
    fn finished(&mut self, tier: &str, ago: i64, took: i64) -> String {
        let id = format!("done-{:03}", self.nodes.len());
        let node = self.node(&id, "done", None);
        node.pool = Some("kitchen".into());
        node.tier = tier.into();
        self.moved(&id, "queued", "locked", NOW - ago - took - DAY);
        self.moved(&id, "locked", "active", NOW - ago - took);
        self.moved(&id, "active", "done", NOW - ago);
        id
    }

    /// Ten nodes that took `took` each, long enough ago to say nothing of the last week.
    fn calibrate(&mut self, took: i64) {
        for _ in 0..10 {
            self.finished("brief", 9 * DAY, took);
        }
    }

    /// A node of the kitchen's that nobody has started.
    fn waiting(&mut self, id: &str) -> &mut Node {
        let node = self.node(id, "queued", None);
        node.pool = Some("kitchen".into());
        node
    }

    /// `fair`, which adds nothing to what it waits for.
    fn with_bare_fair() -> Graph {
        let mut g = Graph::default();
        g.node("fair", "active", Some(NOW)).due = Some(NOW);
        g
    }

    /// Due then it is not At risk, and due a moment before it is.
    #[track_caller]
    fn finishes_in(&mut self, left: i64) {
        self.at("fair").due = Some(NOW + left);
        assert_ne!(self.fair().status, Status::AtRisk, "later than {left}");
        self.at("fair").due = Some(NOW + left - 1);
        assert_eq!(self.fair().status, Status::AtRisk, "sooner than {left}");
    }

    /// As `finishes_in`, of the finish with what is left of the work multiplied.
    #[track_caller]
    fn finishes_with_buffer_in(&mut self, left: i64) {
        self.at("fair").due = Some(NOW + left);
        assert_eq!(self.fair().status, Status::OnTrack, "later than {left}");
        self.at("fair").due = Some(NOW + left - 1);
        assert_eq!(self.fair().status, Status::Watch, "sooner than {left}");
    }
}

#[test]
fn under_ten_samples_a_node_is_judged_by_its_owners_date() {
    let mut g = Graph::with_fair();
    g.waiting("cake").target_date = PAST;
    g.edge("cake", "fair");
    for _ in 0..9 {
        g.finished("brief", 9 * DAY, DAY);
    }
    // None of these is one more: another tier, given up, never worked on, in another pool.
    g.finished("full", 9 * DAY, DAY);
    let id = g.finished("brief", 9 * DAY, DAY);
    g.at(&id).state = "dropped".into();
    let id = g.finished("brief", 9 * DAY, DAY);
    g.moves.retain(|m| m.node != id);
    g.moved(&id, "locked", "done", NOW - 9 * DAY);
    let id = g.finished("brief", 9 * DAY, DAY);
    g.at(&id).pool = Some("choir".into());
    g.says(
        Status::AtRisk,
        &["the cake (work:cake) is late by the owner's date"],
    );
    g.finished("brief", 9 * DAY, DAY);
    g.says(Status::OnTrack, &[]);
    g.at("cake").target_date = None;
    g.says(Status::OnTrack, &[]);
}

#[test]
fn work_in_no_pool_is_never_forecast() {
    let mut g = Graph::with_fair();
    g.waiting("cake").pool = None;
    g.edge("cake", "fair");
    for _ in 0..40 {
        let id = g.finished("brief", 9 * DAY, DAY);
        g.at(&id).pool = None;
    }
    assert_eq!(g.fair().status, Status::NeedsDate);
}

#[test]
fn from_ten_samples_the_forecast_is_the_pools_p90_over_every_tier() {
    let mut g = Graph::with_bare_fair();
    g.waiting("cake");
    g.edge("cake", "fair");
    for days in 1..=10 {
        g.finished("brief", 9 * DAY, days * DAY);
    }
    g.finishes_in(9 * DAY);
    for _ in 0..10 {
        g.finished("full", 9 * DAY, 20 * DAY);
    }
    g.finishes_in(20 * DAY);
}

#[test]
fn from_thirty_samples_it_is_the_tiers_own_p80() {
    let mut g = Graph::with_bare_fair();
    g.waiting("cake");
    g.edge("cake", "fair");
    for days in 1..=29 {
        g.finished("brief", 9 * DAY, days * DAY);
    }
    g.finishes_in(27 * DAY);
    g.finished("brief", 9 * DAY, 30 * DAY);
    g.finishes_in(24 * DAY);
    for _ in 0..40 {
        g.finished("full", 9 * DAY, 90 * DAY);
    }
    g.finishes_in(24 * DAY);
}

#[test]
fn it_is_the_larger_p80_of_the_last_ten_days_and_the_last_twenty() {
    for (recent, older, larger) in [(2, 3, 3), (3, 2, 3)] {
        let mut g = Graph::with_bare_fair();
        g.waiting("cake");
        g.edge("cake", "fair");
        for _ in 0..10 {
            g.finished("brief", 9 * DAY, recent * DAY);
        }
        for _ in 0..40 {
            g.finished("brief", 15 * DAY, older * DAY);
        }
        // Too long ago for either.
        for _ in 0..90 {
            g.finished("brief", 21 * DAY, 9 * DAY);
        }
        g.finishes_in(larger * DAY);
    }
}

#[test]
fn a_window_with_no_sample_is_left_out_and_with_neither_it_is_the_pools_p90() {
    let mut g = Graph::with_bare_fair();
    g.waiting("cake");
    g.edge("cake", "fair");
    for days in 1..=30 {
        g.finished("brief", 25 * DAY, days * DAY);
    }
    g.finishes_in(27 * DAY);
    g.finished("brief", 15 * DAY, 4 * DAY);
    g.finishes_in(4 * DAY);
}

/// Waiting is another node's time, or an outage, and not work.
#[test]
fn a_sample_is_only_the_time_spent_active() {
    let mut g = Graph::with_bare_fair();
    g.waiting("cake");
    g.edge("cake", "fair");
    for _ in 0..10 {
        let id = g.finished("brief", 9 * DAY, 8 * DAY);
        g.moved(&id, "active", "blocked", NOW - 16 * DAY);
        g.moved(&id, "blocked", "active", NOW - 10 * DAY);
    }
    g.finishes_in(2 * DAY);
}

#[test]
fn what_is_left_is_the_forecast_less_the_time_active() {
    let mut g = Graph::with_bare_fair();
    g.calibrate(4 * DAY);
    g.waiting("cake").state = "active".into();
    g.edge("cake", "fair");
    g.moved("cake", "locked", "active", NOW - DAY);
    g.finishes_in(3 * DAY);
    g.finishes_with_buffer_in(4 * DAY + DAY / 2);
    // Two days of work around five blocked.
    g.moves.retain(|m| m.node != "cake");
    g.moved("cake", "locked", "active", NOW - 7 * DAY);
    g.moved("cake", "active", "blocked", NOW - 6 * DAY);
    g.moved("cake", "blocked", "active", NOW - DAY);
    g.finishes_in(2 * DAY);
}

#[test]
fn a_node_past_its_forecast_is_flagged_on_its_own() {
    let mut g = Graph::with_fair();
    g.calibrate(4 * DAY);
    g.waiting("cake").state = "active".into();
    g.edge("cake", "fair");
    g.moved("cake", "locked", "active", NOW - 4 * DAY);
    assert_eq!(g.read().over_forecast, []);
    g.moves.last_mut().unwrap().at -= 1;
    g.says(Status::OnTrack, &[]);
    let flag = Flag {
        node: "cake".into(),
        cause: "the cake (work:cake) has been worked on for longer than its forecast".into(),
    };
    assert_eq!(g.read().over_forecast, [flag]);
    // It has nothing left, and not less than nothing.
    g.waiting("icing");
    g.edge("cake", "icing");
    g.edge("icing", "fair");
    g.at("fair").target_date = Some(NOW);
    g.finishes_in(4 * DAY);
}

/// Five days to the date and three of work are eight, and nine and a half with the work
/// multiplied: a date never is.
#[test]
fn work_after_a_dated_node_starts_at_its_date() {
    let mut g = Graph::with_bare_fair();
    g.calibrate(3 * DAY);
    g.node("flour", "locked", Some(NOW + 5 * DAY));
    g.waiting("cake");
    g.edge("flour", "cake");
    g.edge("cake", "fair");
    g.finishes_in(8 * DAY);
    g.finishes_with_buffer_in(9 * DAY + DAY / 2);
}

#[test]
fn the_finish_is_the_longest_path() {
    let mut g = Graph::with_bare_fair();
    g.calibrate(2 * DAY);
    for id in ["cake", "icing", "candles", "stall"] {
        g.waiting(id);
    }
    g.edge("cake", "icing");
    g.edge("cake", "candles");
    g.edge("icing", "candles");
    g.edge("icing", "fair");
    g.edge("candles", "fair");
    g.edge("stall", "fair");
    g.finishes_in(6 * DAY);
    // What is given up takes no time, and what waited behind it still counts.
    g.at("icing").state = "dropped".into();
    g.finishes_in(4 * DAY);
    // The promise's own work comes after all of it.
    g.at("fair").pool = Some("kitchen".into());
    g.finishes_in(6 * DAY);
}

#[test]
fn work_done_long_ago_does_not_bring_the_finish_before_now() {
    let mut g = Graph::with_bare_fair();
    g.calibrate(2 * DAY);
    let long_ago = g.finished("brief", 40 * DAY, DAY);
    g.at(&long_ago).target_date = Some(NOW - 40 * DAY);
    g.waiting("cake");
    g.edge(&long_ago, "cake");
    g.edge("cake", "fair");
    g.finishes_in(2 * DAY);
}

/// The node with the most left is what there is to do something about.
#[test]
fn a_late_finish_names_the_node_that_adds_most() {
    let mut g = Graph::with_fair();
    g.calibrate(2 * DAY);
    g.at("fair").due = Some(NOW + 6 * DAY);
    g.at("fair").target_date = Some(NOW);
    g.node("flour", "locked", Some(NOW + 5 * DAY));
    g.waiting("cake");
    g.edge("flour", "cake");
    g.edge("cake", "fair");
    g.says(
        Status::AtRisk,
        &["the flour (work:flour) takes it past the due date, by the owner's date"],
    );
    g.at("flour").target_date = Some(NOW + DAY);
    g.at("fair").due = Some(NOW + 2 * DAY);
    g.says(
        Status::AtRisk,
        &["the cake (work:cake) takes it past the due date, by its forecast"],
    );
}

/// A date is never multiplied, so a dated node is not what a promise is watched for.
#[test]
fn a_promise_that_a_slow_node_would_make_late_is_watched() {
    let mut g = Graph::with_fair();
    g.calibrate(2 * DAY);
    g.at("fair").due = Some(NOW + 7 * DAY);
    g.at("fair").target_date = Some(NOW);
    g.node("flour", "locked", Some(NOW + 5 * DAY));
    g.waiting("cake");
    g.edge("flour", "cake");
    g.edge("cake", "fair");
    g.says(
        Status::Watch,
        &["the cake (work:cake) would take it past the due date if it ran half as long again"],
    );
    g.node("bunting", "queued", None);
    g.edge("bunting", "fair");
    assert_eq!(g.fair().status, Status::NeedsDate);
}

const CAKE_DRIFTS: &str =
    "the cake (work:cake) is in a pool whose finished work is running past its forecasts";

impl Graph {
    /// `fair` due tomorrow behind a `cake` of two days, in a kitchen that has finished `count`
    /// nodes of two days each before the last week.
    fn with_a_kitchen(count: usize) -> Graph {
        let mut g = Graph::with_bare_fair();
        g.at("fair").due = Some(NOW + DAY);
        g.waiting("cake");
        g.edge("cake", "fair");
        for _ in 0..count {
            g.finished("brief", 8 * DAY, 2 * DAY);
        }
        g
    }

    /// Work finished in the last week, the later the further on in `took`.
    fn last_week(&mut self, took: &[i64]) {
        for (i, took) in took.iter().enumerate() {
            self.finished("brief", 6 * DAY - i as i64 * HOUR, *took);
        }
    }
}

#[test]
fn a_pool_that_has_slowed_down_is_recalibrating_and_not_red() {
    for count in [10, 30] {
        let mut g = Graph::with_a_kitchen(count);
        assert_eq!(g.fair().status, Status::AtRisk);
        g.last_week(&[5 * DAY, 5 * DAY]);
        g.says(Status::Recalibrating, &[CAKE_DRIFTS]);
        // Not for a date gone by either.
        g.node("flour", "locked", PAST);
        g.edge("flour", "fair");
        g.says(Status::Recalibrating, &[CAKE_DRIFTS]);
    }
}

#[test]
fn a_pool_drifts_when_more_than_two_in_five_ran_over() {
    let (as_said, over) = (2 * DAY, 2 * DAY + 1);
    let mut g = Graph::with_a_kitchen(30);
    g.last_week(&[over, over, as_said, as_said, as_said]);
    assert_eq!(g.fair().status, Status::AtRisk);
    let mut g = Graph::with_a_kitchen(30);
    g.last_week(&[over, over, over, as_said, as_said, as_said, as_said]);
    assert_eq!(g.fair().status, Status::Recalibrating);
}

/// Each is held to what was forecast when it finished, not to what is forecast now.
#[test]
fn a_forecast_that_has_caught_up_does_not_hide_what_ran_over_it() {
    let mut g = Graph::with_a_kitchen(10);
    g.last_week(&[5 * DAY, 5 * DAY, 5 * DAY]);
    g.at("fair").due = Some(NOW + 9 * DAY);
    g.says(Status::Recalibrating, &[CAKE_DRIFTS]);
    // In whatever order the moves are read.
    g.moves.reverse();
    g.says(Status::Recalibrating, &[CAKE_DRIFTS]);
}

#[test]
fn work_over_its_forecast_before_the_last_week_is_no_drift() {
    let mut g = Graph::with_a_kitchen(30);
    for _ in 0..5 {
        g.finished("brief", 7 * DAY + 1, 5 * DAY);
    }
    assert_eq!(g.fair().status, Status::AtRisk);
}

/// There was nothing for them to run over.
#[test]
fn work_finished_with_no_forecast_is_not_counted() {
    let mut g = Graph::with_a_kitchen(3);
    g.at("fair").due = Some(NOW + 9 * DAY);
    g.last_week(&[DAY, 9 * DAY, 9 * DAY, 9 * DAY]);
    assert_eq!(g.fair().status, Status::NeedsDate);
}

#[test]
fn only_a_promise_with_open_work_in_the_pool_is_recalibrating() {
    let mut g = Graph::with_a_kitchen(10);
    g.last_week(&[5 * DAY, 5 * DAY]);
    g.at("cake").pool = Some("choir".into());
    g.at("cake").target_date = PAST;
    assert_eq!(g.fair().status, Status::AtRisk);
    g.at("cake").pool = Some("kitchen".into());
    g.at("cake").state = "dropped".into();
    g.says(Status::OnTrack, &[]);
    g.at("fair").pool = Some("kitchen".into());
    assert_eq!(g.fair().status, Status::Recalibrating);
}

fn flip(promises: &[&str], line: &str) -> Flip {
    Flip {
        promises: strings(promises),
        line: line.into(),
    }
}

#[test]
fn a_promise_that_turns_at_risk_is_posted_once() {
    let mut g = Graph::with_fair();
    g.node("tent", "active", Some(NOW));
    g.edge("tent", "fair");
    let before = g.read();
    g.at("tent").target_date = PAST;
    g.block("tent", "tooling_ci", "the oven is broken");
    let after = g.read();
    let line = "At risk: the fair (work:fair). \
                the tent (work:tent) is late by the owner's date: tooling";
    assert_eq!(flips(&before, &after), [flip(&["fair"], line)]);
    assert_eq!(flips(&after, &after), []);
    assert_eq!(flips(&after, &before), []);
    assert_eq!(flips(&before, &before), []);
}

#[test]
fn only_at_risk_is_posted() {
    let mut g = Graph::with_fair();
    let before = g.read();
    g.at("fair").target_date = None;
    assert_eq!(g.fair().status, Status::NeedsDate);
    assert_eq!(flips(&before, &g.read()), []);
}

#[test]
fn a_promise_first_read_at_risk_is_posted() {
    let mut g = Graph::with_fair();
    g.at("fair").target_date = PAST;
    let before = Graph::default().read();
    assert_eq!(flips(&before, &g.read()).len(), 1);
}

/// However many nodes slip, and whatever they hold up, one cause is one post.
#[test]
fn a_burst_with_one_cause_is_one_line() {
    let mut g = Graph::with_fair();
    g.node("lunch", "locked", Some(NOW)).due = Some(NOW + DAY);
    g.node("raffle", "locked", Some(NOW)).due = Some(NOW + DAY);
    for id in ["flour", "cake", "icing"] {
        g.node(id, "locked", Some(NOW));
    }
    g.edge("flour", "cake");
    g.edge("flour", "icing");
    g.edge("cake", "fair");
    g.edge("icing", "fair");
    g.edge("cake", "lunch");
    let before = g.read();
    for id in ["flour", "cake", "icing", "raffle"] {
        g.at(id).target_date = PAST;
    }
    // Said of one of the two alone, and no part of the cause.
    g.block("icing", "tooling_ci", "the oven is broken");
    assert_eq!(
        flips(&before, &g.read()),
        [
            flip(
                &["fair", "lunch"],
                "At risk: the fair (work:fair), the lunch (work:lunch). \
                 the flour (work:flour) is late by the owner's date",
            ),
            flip(
                &["raffle"],
                "At risk: the raffle (work:raffle). \
                 the raffle (work:raffle) is late by the owner's date",
            ),
        ]
    );
}
