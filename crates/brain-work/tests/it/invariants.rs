//! What the tables refuse, and what the two reads say of the rows they hold. Rows go in by raw
//! SQL, so each refusal is the database's own.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_index::db::{self, Durability, Newer};
use brain_index::records::{BatchId, Writer};
use brain_index::store::Updating;
use brain_work::open::{NodeView, OpenNode, WaitsOn, open_for, show};
use brain_work::{FILE, MIGRATIONS, Work};
use rusqlite::functions::FunctionFlags;
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, ffi, params};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;

/// Text that is there and says nothing.
const BLANK: [&str; 5] = [
    "'  '",
    "char(9)",
    "char(10)",
    "char(13)",
    "' ' || char(13) || char(10)",
];

struct Graph {
    work: Work,
    data: TempDir,
}

fn graph() -> Graph {
    let data = crate::data();
    Graph {
        work: crate::open(data.path()).unwrap(),
        data,
    }
}

impl Graph {
    fn conn(&self) -> &Connection {
        self.work.conn()
    }

    /// A whole node of Sam's in `state`, made at 1,000 with its date ahead of `NOW`.
    fn plant(&mut self, id: &str, state: &str) {
        let blocked = state == "blocked";
        self.conn()
            .execute(
                "INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check,
                                        blocker_class, blocker_ref, follow_up_at, created_at)
                 VALUES (?1, 'the ' || ?1, ?2, 'sam', 'the bakery menu', ?3, 'the menu is printed',
                         ?4, ?5, ?6, 1000)",
                params![
                    id,
                    state,
                    NOW + 1,
                    blocked.then_some("tooling_access"),
                    if blocked { "no key to the oven" } else { "" },
                    blocked.then_some(NOW + 1),
                ],
            )
            .unwrap();
    }

    fn set(&mut self, id: &str, set: &str) -> rusqlite::Result<usize> {
        let sql = format!("UPDATE work_nodes SET {set} WHERE id = ?1");
        self.conn().execute(&sql, [id])
    }

    /// `set` on a node that is whole without it is refused by a CHECK.
    #[track_caller]
    fn refused(&mut self, id: &str, set: &str) {
        let done = self.set(id, set);
        assert!(is_check(&done), "{set}: {done:?}");
    }

    fn edge(&mut self, from: &str, kind: &str, to: &str) {
        self.conn()
            .execute(
                "INSERT INTO work_edges(id, from_node, to_node, kind)
                 VALUES (?1 || ?2 || ?3, ?1, ?3, ?2)",
                [from, kind, to],
            )
            .unwrap();
    }

    fn moved(&mut self, node: &str, at: i64) {
        self.conn()
            .execute(
                "INSERT INTO work_moves(id, node, from_state, to_state, at, batch)
                 VALUES (?1 || ?2, ?1, 'queued', 'locked', ?2, 'b')",
                params![node, at],
            )
            .unwrap();
    }

    fn open(&mut self, owner: Option<&str>) -> Vec<OpenNode> {
        open_for(self.conn(), owner, NOW).unwrap().nodes
    }

    fn view(&mut self, id: &str) -> NodeView {
        show(self.conn(), id, NOW).unwrap().expect("the node")
    }
}

fn broke(done: &rusqlite::Result<usize>, constraint: i32) -> bool {
    matches!(done, Err(rusqlite::Error::SqliteFailure(e, _))
        if e.code == ErrorCode::ConstraintViolation && e.extended_code == constraint)
}

fn is_check(done: &rusqlite::Result<usize>) -> bool {
    broke(done, ffi::SQLITE_CONSTRAINT_CHECK)
}

fn ids(nodes: &[OpenNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.id.as_str()).collect()
}

#[test]
fn locked_without_owner_is_refused_by_the_database() {
    let mut g = graph();
    let bare = g.conn().execute(
        "INSERT INTO work_nodes(id, title, state, created_at) VALUES ('bare', 'bare', 'locked', 1)",
        [],
    );
    assert!(is_check(&bare), "{bare:?}");
    g.plant("n", "queued");
    for missing in ["owner = ''", "target = ''"] {
        for state in ["locked", "active"] {
            g.refused("n", &format!("state = '{state}', {missing}"));
        }
    }
    assert_eq!(g.set("n", "state = 'locked'").unwrap(), 1);
}

#[test]
fn a_claim_needs_no_date_at_the_database() {
    let mut g = graph();
    for state in ["locked", "active", "blocked", "done"] {
        g.plant(state, state);
        assert_eq!(g.set(state, "target_date = NULL").unwrap(), 1, "{state}");
    }
    let open = open_for(g.conn(), Some("sam"), i64::MAX).unwrap().nodes;
    assert_eq!(open.len(), 3);
    assert!(open.iter().all(|n| !n.past_date), "{open:?}");
}

#[test]
fn a_blank_wait_or_one_on_a_node_not_locked_is_refused() {
    let mut g = graph();
    g.plant("locked", "locked");
    for blank in BLANK {
        g.refused("locked", &format!("waits_on = {blank}"));
    }
    g.set("locked", "waits_on = 'the printer proof'").unwrap();
    assert_eq!(g.open(Some("sam"))[0].waits_on_text, "the printer proof");
    assert_eq!(g.view("locked").node.waits_on_text, "the printer proof");
    for state in ["queued", "active", "blocked", "done", "dropped"] {
        g.plant(state, state);
        g.refused(state, "waits_on = 'the printer proof'");
    }
}

#[test]
fn locked_without_done_check_is_refused_by_the_database() {
    let mut g = graph();
    g.plant("n", "queued");
    g.refused("n", "state = 'locked', done_check = ''");
}

#[test]
fn active_without_done_check_is_refused() {
    let mut g = graph();
    g.plant("n", "active");
    g.refused("n", "done_check = ''");
    g.refused("n", "state = 'done', done_check = ''");
}

#[test]
fn whitespace_done_check_is_refused() {
    let mut g = graph();
    g.plant("n", "locked");
    for blank in BLANK {
        g.refused("n", &format!("done_check = {blank}"));
    }
}

#[test]
fn whitespace_owner_target_or_blocker_ref_is_refused() {
    let mut g = graph();
    g.plant("n", "blocked");
    for field in ["owner", "target", "blocker_ref"] {
        for blank in BLANK {
            g.refused("n", &format!("{field} = {blank}"));
        }
    }
}

#[test]
fn a_follow_up_post_of_spaces_is_refused() {
    let mut g = graph();
    g.plant("n", "blocked");
    for blank in BLANK {
        g.refused("n", &format!("follow_up_post = {blank}"));
    }
    g.set("n", "follow_up_post = 'p'").unwrap();
    g.set("n", "follow_up_post = ''").unwrap();
}

#[test]
fn blocked_without_class_or_follow_up_or_ref_is_refused() {
    let mut g = graph();
    g.plant("n", "blocked");
    for missing in [
        "blocker_class = NULL",
        "follow_up_at = NULL",
        "blocker_ref = ''",
    ] {
        g.refused("n", missing);
    }
}

#[test]
fn blocker_fields_left_after_leaving_blocked_are_refused() {
    let mut g = graph();
    g.plant("n", "active");
    for left in [
        "blocker_class = 'dependency'",
        "blocker_ref = 'n2'",
        "follow_up_at = 1",
        "follow_up_post = 'p'",
    ] {
        g.refused("n", left);
    }
}

#[test]
fn a_blank_title_is_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    for blank in ["''"].iter().chain(&BLANK) {
        g.refused("n", &format!("title = {blank}"));
    }
}

#[test]
fn a_node_blocked_on_itself_is_refused() {
    let mut g = graph();
    g.plant("n", "blocked");
    g.refused("n", "blocker_class = 'dependency', blocker_ref = 'n'");
}

#[test]
fn extensions_that_are_not_an_object_are_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    for other in ["[]", "1", "null", "\"words\"", "{", ""] {
        g.refused("n", &format!("extensions = '{other}'"));
    }
    g.set("n", "extensions = '{\"list\": [1]}'").unwrap();
}

#[test]
fn a_version_below_zero_is_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    g.refused("n", "version = -1");
}

#[test]
fn an_external_pool_with_a_cap_is_refused() {
    let g = graph();
    let pool = |kind: &str, cap: i64| {
        g.conn().execute(
            "INSERT INTO work_pools VALUES (?1 || ?2, 'reviewers', ?1, ?2)",
            params![kind, cap],
        )
    };
    let done = pool("external", 1);
    assert!(is_check(&done), "{done:?}");
    pool("external", 0).unwrap();
    pool("human", 1).unwrap();
}

#[test]
fn a_blank_pool_name_room_author_or_batch_is_refused() {
    let mut g = graph();
    g.plant("n", "active");
    g.moved("n", 1);
    g.conn()
        .execute_batch(
            "INSERT INTO work_pools VALUES ('p', 'reviewers', 'human', 3);
             INSERT INTO work_clears VALUES ('n', 'menus', 'noor', 1);",
        )
        .unwrap();
    for field in [
        "work_pools SET name",
        "work_clears SET room",
        "work_clears SET author",
        "work_moves SET batch",
    ] {
        for blank in ["''"].iter().chain(&BLANK) {
            let done = g.conn().execute(&format!("UPDATE {field} = {blank}"), []);
            assert!(is_check(&done), "{field} = {blank}: {done:?}");
        }
    }
}

/// A move of node `n` between the two states, with the class it is said to leave.
fn step(g: &mut Graph, from: &str, to: &str, class: Option<&str>) -> rusqlite::Result<usize> {
    g.conn().execute(
        "INSERT INTO work_moves(id, node, from_state, to_state, blocker_class, at, batch)
         VALUES (?1 || ?2, 'n', ?1, ?2, ?3, 1, 'b')",
        params![from, to, class],
    )
}

#[test]
fn a_move_names_a_blocker_class_only_when_it_leaves_blocked() {
    let mut g = graph();
    g.plant("n", "active");
    for (from, class) in [("blocked", None), ("active", Some("dependency"))] {
        let done = step(&mut g, from, "queued", class);
        assert!(is_check(&done), "{from}, {class:?}: {done:?}");
    }
    step(&mut g, "blocked", "active", Some("dependency")).unwrap();
    step(&mut g, "active", "blocked", None).unwrap();
}

#[test]
fn a_move_to_the_state_it_left_is_refused() {
    let mut g = graph();
    g.plant("n", "active");
    let done = step(&mut g, "active", "active", None);
    assert!(is_check(&done), "{done:?}");
}

#[test]
fn self_edge_is_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    let done = g.conn().execute(
        "INSERT INTO work_edges(id, from_node, to_node, kind) VALUES ('e', 'n', 'n', 'blocks')",
        [],
    );
    assert!(is_check(&done), "{done:?}");
}

#[test]
fn a_value_outside_its_list_is_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    g.plant("m", "queued");
    g.plant("stuck", "blocked");
    g.edge("n", "serves", "m");
    g.moved("n", 1);
    g.conn()
        .execute(
            "INSERT INTO work_pools VALUES ('p', 'reviewers', 'human', 1)",
            [],
        )
        .unwrap();
    for bad in [
        "work_pools SET kind = 'robot'",
        "work_pools SET cap = -1",
        "work_nodes SET tier = 'huge' WHERE id = 'n'",
        "work_nodes SET state = 'paused' WHERE id = 'n'",
        "work_nodes SET blocker_class = 'weather' WHERE id = 'stuck'",
        "work_nodes SET extensions = 'x' WHERE id = 'n'",
        "work_edges SET kind = 'likes'",
        "work_moves SET from_state = 'paused'",
        "work_moves SET to_state = 'paused'",
        // A move out of `blocked`, so only the class itself is wrong.
        "work_moves SET from_state = 'blocked', blocker_class = 'weather'",
    ] {
        let done = g.conn().execute(&format!("UPDATE {bad}"), []);
        assert!(is_check(&done), "{bad}: {done:?}");
    }
}

#[test]
fn a_doubled_or_dangling_edge_is_refused() {
    let mut g = graph();
    g.plant("a", "queued");
    g.plant("b", "queued");
    g.edge("a", "blocks", "b");
    g.edge("a", "serves", "b");
    for (from, to, broken) in [
        ("a", "b", ffi::SQLITE_CONSTRAINT_UNIQUE),
        ("a", "nobody", ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
        ("nobody", "b", ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
    ] {
        let done = g.conn().execute(
            "INSERT INTO work_edges(id, from_node, to_node, kind) VALUES ('e', ?1, ?2, 'blocks')",
            [from, to],
        );
        assert!(broke(&done, broken), "{from} to {to}: {done:?}");
    }
}

#[test]
fn a_row_pointing_at_nothing_is_refused() {
    let mut g = graph();
    g.plant("n", "queued");
    for bad in [
        "UPDATE work_nodes SET pool = 'nobody'",
        "INSERT INTO work_moves(id, node, from_state, to_state, at, batch)
         VALUES ('m', 'nobody', 'queued', 'locked', 1, 'b')",
        "INSERT INTO work_clears VALUES ('nobody', 'menus', 'noor', 1)",
    ] {
        let done = g.conn().execute(bad, []);
        assert!(
            broke(&done, ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
            "{bad}: {done:?}"
        );
    }
}

#[test]
fn a_row_with_no_id_is_refused() {
    let mut g = graph();
    g.plant("a", "queued");
    g.plant("b", "queued");
    for row in [
        "work_pools VALUES (NULL, 'reviewers', 'human', 3)",
        "work_nodes(id, title, created_at) VALUES (NULL, 'the menu', 1)",
        "work_edges VALUES (NULL, 'a', 'b', 'blocks')",
        "work_moves(id, node, from_state, to_state, at, batch)
         VALUES (NULL, 'a', 'queued', 'locked', 1, 'b')",
        "work_clears VALUES (NULL, 'menus', 'noor', 1)",
    ] {
        let done = g.conn().execute(&format!("INSERT INTO {row}"), []);
        assert!(
            broke(&done, ffi::SQLITE_CONSTRAINT_NOTNULL),
            "{row}: {done:?}"
        );
    }
}

#[test]
fn a_value_of_another_type_is_refused() {
    let mut g = graph();
    g.plant("n", "active");
    g.moved("n", 1);
    g.conn()
        .execute_batch(
            "INSERT INTO work_pools VALUES ('p', 'reviewers', 'human', 3);
             INSERT INTO work_clears VALUES ('n', 'menus', 'noor', 1);
             INSERT INTO work_nodes(id, title, created_at) VALUES ('m', 'the menu', 1);
             INSERT INTO work_edges VALUES ('e', 'n', 'm', 'serves');",
        )
        .unwrap();
    for bad in [
        "work_nodes SET target_date = 'soon'",
        "work_nodes SET due = 'soon'",
        "work_nodes SET created_at = 'soon'",
        "work_moves SET at = 'soon'",
        "work_clears SET since = 'soon'",
        "work_pools SET cap = 'some'",
        "work_edges SET id = x'00'",
    ] {
        let done = g.conn().execute(&format!("UPDATE {bad}"), []);
        assert!(
            broke(&done, ffi::SQLITE_CONSTRAINT_DATATYPE),
            "{bad}: {done:?}"
        );
    }
}

#[test]
fn show_prints_the_node_and_its_edges() {
    let mut g = graph();
    g.plant("menu", "blocked");
    g.plant("prices", "active");
    g.plant("opening", "queued");
    g.set("menu", "tier = 'full', due = 7, version = 3")
        .unwrap();
    g.edge("prices", "blocks", "menu");
    g.edge("menu", "serves", "opening");
    g.edge("prices", "serves", "opening");

    let view = g.view("menu");
    assert_eq!(view.node.id, "menu");
    assert_eq!(view.node.version, 3);
    assert_eq!(view.node.title, "the menu");
    assert_eq!(view.node.state, "blocked");
    assert_eq!(view.node.blocker_ref, "no key to the oven");
    assert_eq!(view.tier, "full");
    assert_eq!(view.target, "the bakery menu");
    assert_eq!(view.target_date, Some(NOW + 1));
    assert_eq!(view.due, Some(7));
    assert_eq!(view.done_check, "the menu is printed");
    let mut edges: Vec<[&str; 5]> = view
        .edges
        .iter()
        .map(|e| [&*e.from, &*e.kind, &*e.to, &*e.title, &*e.state])
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        [
            ["menu", "serves", "opening", "the opening", "queued"],
            ["prices", "blocks", "menu", "the prices", "active"],
        ]
    );
    assert_eq!(show(g.conn(), "nobody", NOW).unwrap(), None);
}

#[test]
fn show_follows_the_serves_chain_two_steps_up() {
    let mut g = graph();
    for id in ["step", "menu", "sign", "opening", "paint"] {
        g.plant(id, "queued");
    }
    // Two ways up to the opening, which is still listed once.
    g.edge("step", "serves", "menu");
    g.edge("step", "serves", "sign");
    g.edge("menu", "serves", "opening");
    g.edge("sign", "serves", "opening");
    g.edge("step", "blocks", "paint");
    let view = g.view("step");
    let chain: Vec<[&str; 3]> = view
        .chain
        .iter()
        .map(|n| [&*n.id, &*n.title, &*n.state])
        .collect();
    assert_eq!(
        chain,
        [
            ["menu", "the menu", "queued"],
            ["sign", "the sign", "queued"],
            ["opening", "the opening", "queued"],
        ]
    );
    assert_eq!(g.view("opening").chain, []);
}

#[test]
fn a_serves_cycle_does_not_list_the_node_itself() {
    let mut g = graph();
    g.plant("a", "queued");
    g.plant("b", "queued");
    g.edge("a", "serves", "b");
    g.edge("b", "serves", "a");
    let chain: Vec<String> = g.view("a").chain.into_iter().map(|n| n.id).collect();
    assert_eq!(chain, ["b"]);
}

/// A change another connection makes while `show` reads the edges is in none of what it returns.
#[test]
fn show_reads_one_moment() {
    let mut g = graph();
    g.plant("menu", "queued");
    g.plant("opening", "queued");
    g.edge("menu", "serves", "opening");
    let other = crate::open(g.data.path()).unwrap();
    let other = std::sync::Mutex::new(other);
    let conn = g.conn();
    conn.create_scalar_function("meanwhile", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        let sql = "UPDATE work_nodes SET title = 'moved' WHERE id = 'opening'";
        let changed = other.lock().unwrap().conn().execute(sql, [])?;
        Ok(changed as i64)
    })
    .unwrap();
    // Stands in front of the table for this connection alone.
    conn.execute_batch(
        "CREATE TEMP VIEW work_edges AS SELECT * FROM main.work_edges WHERE meanwhile() = 1",
    )
    .unwrap();
    let view = show(conn, "menu", NOW).unwrap().unwrap();
    assert_eq!(view.edges[0].title, "the opening");
    assert_eq!(view.chain[0].title, "the opening");
    // The change was made, and the read holds nothing open after it.
    let view = show(conn, "opening", NOW).unwrap().unwrap();
    assert_eq!(view.node.title, "moved");
}

#[test]
fn a_failed_show_leaves_no_transaction_open() {
    let mut g = graph();
    g.plant("menu", "queued");
    g.plant("opening", "queued");
    g.edge("menu", "serves", "opening");
    let conn = g.conn();
    conn.create_scalar_function("fails", 0, FunctionFlags::SQLITE_UTF8, |_| {
        Err::<i64, _>(rusqlite::Error::UserFunctionError("no edges today".into()))
    })
    .unwrap();
    // Stands in front of the table for this connection alone.
    conn.execute_batch(
        "CREATE TEMP VIEW work_edges AS SELECT * FROM main.work_edges WHERE fails() = 1",
    )
    .unwrap();
    let err = show(conn, "menu", NOW).unwrap_err();
    assert!(err.to_string().contains("no edges today"), "{err:#}");
    assert!(conn.is_autocommit());
}

#[test]
fn show_reads_inside_a_callers_transaction() {
    let mut g = graph();
    g.plant("n", "queued");
    let tx = g.work.conn().unchecked_transaction().unwrap();
    tx.execute("UPDATE work_nodes SET title = 'mine'", [])
        .unwrap();
    assert_eq!(show(&tx, "n", NOW).unwrap().unwrap().node.title, "mine");
    tx.commit().unwrap();
    assert_eq!(g.view("n").node.title, "mine");
}

#[test]
fn open_for_returns_current_open_rows_only() {
    let mut g = graph();
    for state in ["queued", "locked", "active", "blocked", "done", "dropped"] {
        g.plant(state, state);
    }
    g.plant("noors", "active");
    g.set("noors", "owner = 'noor'").unwrap();
    let mut open = g.open(Some("sam"));
    open.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(ids(&open), ["active", "blocked", "locked", "queued"]);
    g.set("active", "state = 'done'").unwrap();
    assert_eq!(g.open(Some("sam")).len(), 3);
}

#[test]
fn open_with_no_owner_lists_every_owners_nodes() {
    let mut g = graph();
    g.plant("a", "active");
    g.plant("b", "active");
    g.set("b", "owner = 'noor'").unwrap();
    let owners: Vec<String> = g.open(None).into_iter().map(|n| n.owner).collect();
    assert_eq!(owners, ["sam", "noor"]);
}

#[test]
fn last_moved_is_newest_move() {
    let mut g = graph();
    g.plant("n", "locked");
    g.moved("n", 3000);
    g.moved("n", 2000);
    assert_eq!(g.open(Some("sam"))[0].last_moved, 3000);
    assert_eq!(g.view("n").node.last_moved, 3000);
}

#[test]
fn a_node_never_moved_reads_its_created_at() {
    let mut g = graph();
    g.plant("n", "queued");
    assert_eq!(g.open(Some("sam"))[0].last_moved, 1000);
}

#[test]
fn open_sorts_oldest_moved_first_and_counts() {
    let mut g = graph();
    for (id, at) in [("new", 9000), ("old", 2000), ("mid", 5000)] {
        g.plant(id, "locked");
        g.moved(id, at);
    }
    let list = open_for(g.conn(), Some("sam"), NOW).unwrap();
    assert_eq!(ids(&list.nodes), ["old", "mid", "new"]);
    assert_eq!(list.oldest_moved, Some(2000));
    let none = open_for(g.conn(), Some("nobody"), NOW).unwrap();
    assert_eq!((none.nodes.len(), none.oldest_moved), (0, None));
}

#[test]
fn open_shows_a_dropped_blocker() {
    let mut g = graph();
    g.plant("choice", "dropped");
    g.plant("menu", "blocked");
    g.set(
        "menu",
        "blocker_class = 'owner_decision', blocker_ref = 'choice'",
    )
    .unwrap();
    let open = g.open(Some("sam"));
    assert_eq!(ids(&open), ["menu"]);
    assert_eq!(open[0].blocker_class.as_deref(), Some("owner_decision"));
    assert_eq!(open[0].blocker_ref, "choice");
    assert_eq!(open[0].blocker_state.as_deref(), Some("dropped"));
    // A reason that spells a node's id names no node.
    g.set("menu", "blocker_class = 'missing_ruling'").unwrap();
    assert_eq!(g.open(Some("sam"))[0].blocker_state, None);
}

#[test]
fn every_node_class_reads_its_blockers_state() {
    let mut g = graph();
    g.plant("choice", "locked");
    g.plant("menu", "blocked");
    for class in ["owner_decision", "external_wait", "dependency"] {
        g.set(
            "menu",
            &format!("blocker_class = '{class}', blocker_ref = 'choice'"),
        )
        .unwrap();
        let state = g.view("menu").node.blocker_state;
        assert_eq!(state.as_deref(), Some("locked"), "{class}");
    }
}

#[test]
fn open_and_show_say_who_an_armed_node_waits_on() {
    let mut g = graph();
    g.plant("armed", "active");
    g.plant("bare", "active");
    g.conn()
        .execute(
            "INSERT INTO work_clears(node, room, author, since)
             VALUES ('armed', 'menus', 'noor', 1)",
            [],
        )
        .unwrap();
    let noor = WaitsOn {
        room: "menus".into(),
        author: "noor".into(),
    };
    let waits: Vec<Option<WaitsOn>> = g
        .open(Some("sam"))
        .into_iter()
        .map(|n| n.waits_on)
        .collect();
    assert_eq!(waits, [Some(noor.clone()), None]);
    assert_eq!(g.view("armed").node.waits_on, Some(noor));
    assert_eq!(g.view("bare").node.waits_on, None);
}

#[test]
fn open_marks_a_node_past_a_date() {
    let mut g = graph();
    for (id, date) in [
        ("a", (NOW - 1).to_string()),
        ("b", NOW.to_string()),
        ("c", "NULL".into()),
    ] {
        g.plant(id, "queued");
        g.set(id, &format!("target_date = {date}")).unwrap();
    }
    // A promise past its due date is past a date with no target date at all.
    for (id, due) in [("d", NOW - 1), ("e", NOW + 1)] {
        g.plant(id, "queued");
        g.set(id, &format!("target_date = NULL, due = {due}"))
            .unwrap();
    }
    let past: Vec<bool> = g
        .open(Some("sam"))
        .into_iter()
        .map(|n| n.past_date)
        .collect();
    assert_eq!(past, [true, false, false, true, false]);
}

#[test]
fn open_marks_a_blocked_node_with_no_post_or_a_past_follow_up() {
    let mut g = graph();
    for id in ["a", "b", "c", "e"] {
        g.plant(id, "blocked");
    }
    g.plant("d", "active");
    g.set("b", "follow_up_post = 'p'").unwrap();
    g.set("c", &format!("follow_up_at = {}", NOW - 1)).unwrap();
    // Due at its own moment, as a held post is.
    g.set("e", &format!("follow_up_at = {NOW}")).unwrap();
    let marks: Vec<(Option<i64>, bool, bool)> = g
        .open(Some("sam"))
        .into_iter()
        .map(|n| (n.follow_up_at, n.follow_up_scheduled, n.follow_up_due))
        .collect();
    assert_eq!(
        marks,
        [
            (Some(NOW + 1), false, false),
            (Some(NOW + 1), true, false),
            (Some(NOW - 1), false, true),
            (None, false, false),
            (Some(NOW), false, true),
        ]
    );
}

#[test]
fn the_work_store_is_never_made_by_opening_it() {
    let data = TempDir::new().unwrap();
    let err = crate::open(data.path()).err().expect("no file, no work");
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!data.path().join(FILE).exists());
}

const TABLES: [&str; 11] = [
    "batches",
    "changes",
    "work_pools",
    "work_nodes",
    "work_edges",
    "work_moves",
    "work_clears",
    "work_wakes",
    "work_late_posts",
    "work_late",
    "work_soon",
];

/// The columns of each table as `conn` holds them now, less a table no step has made yet.
fn columns(conn: &Connection) -> Vec<(&'static str, String)> {
    TABLES
        .iter()
        .filter_map(|table| {
            let names: Option<String> = conn
                .query_row(
                    "SELECT group_concat(name, ', ') FROM pragma_table_info(?1)",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            Some((*table, names?))
        })
        .collect()
}

/// Every row of `columns`, table by table.
fn told(conn: &Connection, columns: &[(&str, String)]) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    for (table, names) in columns {
        let mut st = conn
            .prepare(&format!("SELECT {names} FROM {table} ORDER BY 1"))
            .unwrap();
        let n = st.column_count();
        let rows: Vec<Vec<Value>> = st
            .query_map([], |r| (0..n).map(|i| r.get(i)).collect())
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(!rows.is_empty(), "{table} holds no row");
        out.extend(rows);
    }
    out
}

/// Whether what `fixture` was told is still as it was once this crate's steps and `later` have
/// run, but for words on a wait of a node not locked, which go. A column `later` adds was told
/// nothing.
fn keeps_what_it_was_told(fixture: &Path, later: &[&str]) -> bool {
    let data = TempDir::new().unwrap();
    let path = data.path().join(FILE);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    let columns = columns(&conn);
    conn.execute_batch("BEGIN; UPDATE work_nodes SET waits_on = '' WHERE state <> 'locked';")
        .unwrap();
    let before = told(&conn, &columns);
    conn.execute_batch("ROLLBACK").unwrap();
    drop(conn);
    let conn = db::open(&path, &[MIGRATIONS, later].concat(), Durability::Full).unwrap();
    told(&conn, &columns) == before
}

#[test]
fn every_work_schema_upgrades_with_what_it_was_told() {
    // Released files hold every step up to one that shipped; the first to ship holds these three.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/work");
    let fixtures: Vec<PathBuf> = (3..=MIGRATIONS.len())
        .map(|n| dir.join(format!("{n}.sql")))
        .collect();
    let adds = "ALTER TABLE work_nodes ADD COLUMN note TEXT NOT NULL DEFAULT '';";
    for fixture in &fixtures {
        for later in [&[][..], &[adds]] {
            assert!(
                keeps_what_it_was_told(fixture, later),
                "{} lost what it was told, with {later:?} after",
                fixture.display()
            );
        }
    }
    // The check goes red when a migration loses what was told.
    let loses = "UPDATE work_nodes SET title = 'lost';";
    assert!(!keeps_what_it_was_told(&fixtures[0], &[adds, loses]));
}

/// How many of `MIGRATIONS` a graph had run before a claim stopped needing a date: the steps up
/// to `0004_late.sql`.
const DATED: usize = 5;

/// A graph in use as those steps leave it, with a row in every table and each claimed state dated.
const IN_USE: &str = "
    INSERT INTO work_pools VALUES ('p', 'reviewers', 'human', 3);
    INSERT INTO work_nodes(id, title, state, pool, owner, target, target_date, due, done_check,
                           extensions, guess_minutes, work_kind, version, created_at)
    VALUES ('oven', 'which oven', 'locked', 'p', 'noor', 'the new oven', 10, 20, 'an answer',
            '{\"page\":2}', 90, 'decision', 3, 1),
           ('flour', 'order the flour', 'done', NULL, 'sam', 'the pantry', 11, NULL, 'it is in',
            '{}', NULL, '', 2, 2);
    UPDATE work_nodes SET waits_on = 'the oven maker' WHERE id = 'oven';
    INSERT INTO work_nodes(id, title, created_at) VALUES ('new', 'a queued one', 4);
    INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check, created_at)
    VALUES ('going', 'an active one', 'active', 'sam', 'the oven', 13, 'it is hot', 5),
           ('gone', 'a dropped one', 'dropped', '', '', NULL, '', 6);
    INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check,
                           blocker_class, blocker_ref, follow_up_at, follow_up_post,
                           follow_up_room, follow_up_vault, adapter_kind, adapter_ref, version,
                           created_at)
    VALUES ('menu', 'print the menu', 'blocked', 'sam', 'the bakery menu', 12, 'it is printed',
            'owner_decision', 'oven', 30, 'held', 'bakery', 'vault', 'shop', '17', 4, 3);
    INSERT INTO work_edges VALUES ('e1', 'oven', 'menu', 'blocks'),
                                  ('e2', 'flour', 'menu', 'serves');
    INSERT INTO batches(id, seq, writer_kind, writer, at, label)
    VALUES ('b1', 1, 'person', '', 1, 'done');
    INSERT INTO changes(batch, record_kind, record, verb, before, after)
    VALUES ('b1', 'work', 'flour', 'done', '{}', '{}');
    INSERT INTO work_moves(id, node, from_state, to_state, at, evidence, batch)
    VALUES ('m1', 'flour', 'locked', 'done', 5, 'hand:s1', 'b1'),
           ('m2', 'menu', 'active', 'blocked', 6, '', 'b1');
    INSERT INTO work_clears VALUES ('oven', 'bakery', 'noor', 7);
    INSERT INTO work_wakes(id, node, blocker, kind, room, vault, at, passed, batch)
    VALUES ('w1', 'menu', 'oven', 'late', 'bakery', 'vault', 8, 10, NULL),
           ('w2', 'menu', 'flour', 'done', 'bakery', 'vault', 9, NULL, 'b1');
    INSERT INTO work_late_posts VALUES ('lp', 'bakery', 'vault', 8, NULL);
    INSERT INTO work_late VALUES ('menu', 12, 'lp');
";

fn strings(conn: &Connection, sql: &str) -> Vec<String> {
    conn.prepare(sql)
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Each column of each table as it is declared, and each index.
fn declared(conn: &Connection) -> (Vec<String>, Vec<String>) {
    let columns = "SELECT t.name || ' ' || c.cid || ' ' || c.name || ' ' || c.type || ' '
                          || c.\"notnull\" || ' ' || ifnull(c.dflt_value, '') || ' ' || c.pk
                     FROM sqlite_master t, pragma_table_info(t.name) c
                    WHERE t.type = 'table' ORDER BY t.name, c.cid";
    let indexes = "SELECT name || ' ' || ifnull(sql, '') FROM sqlite_master
                    WHERE type = 'index' ORDER BY name";
    (strings(conn, columns), strings(conn, indexes))
}

/// A graph in a data folder, made by the steps before the last and then given `rows`.
fn dated(rows: &str) -> (TempDir, PathBuf) {
    let data = TempDir::new().unwrap();
    let path = data.path().join(FILE);
    let conn = db::open(&path, &MIGRATIONS[..DATED], Durability::Full).unwrap();
    conn.execute_batch(rows).unwrap();
    (data, path)
}

/// The nodes' table is made again on a graph that is in use: nothing of it may go.
#[test]
fn a_graph_in_use_loses_nothing_as_its_nodes_table_is_made_again() {
    let (_data, path) = dated(IN_USE);
    let conn = Connection::open(&path).unwrap();
    let names = columns(&conn);
    let before = (told(&conn, &names), declared(&conn));
    drop(conn);
    // Only as far as the step under test: a later one may add to what is declared.
    let conn = &db::open(&path, &MIGRATIONS[..=DATED], Durability::Full).unwrap();
    assert_eq!(columns(conn), names);
    assert_eq!((told(conn, &names), declared(conn)), before);
    assert_eq!(
        strings(conn, "SELECT \"table\" FROM pragma_foreign_key_check"),
        Vec::<String>::new()
    );
    // The step ran: a claim needs no date now.
    let undated = conn.execute("UPDATE work_nodes SET target_date = NULL", []);
    assert_eq!(undated.unwrap(), 6);
    // And what points at a node still holds it.
    let gone = conn.execute("DELETE FROM work_nodes WHERE id = 'menu'", []);
    assert!(broke(&gone, ffi::SQLITE_CONSTRAINT_FOREIGNKEY), "{gone:?}");
}

/// Blank words name no wait, on a locked node as on any.
#[test]
fn blank_wait_words_on_a_locked_node_are_cleared_as_the_graph_upgrades() {
    let (data, _) = dated(
        "INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check,
                                waits_on, created_at)
         VALUES ('n', 'a node', 'locked', 'sam', 'the oven', 10, 'it is hot', '  ', 1)",
    );
    Work::make_in(data.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    let work = crate::open(data.path()).unwrap();
    assert_eq!(
        strings(work.conn(), "SELECT waits_on FROM work_nodes"),
        [""]
    );
}

/// A release logged by the steps before still undoes: the lock comes back with no wait.
#[test]
fn a_release_logged_before_the_upgrade_is_undone_after_it() {
    let (data, _) = dated(
        r#"INSERT INTO work_nodes(id, title, state, owner, target, target_date, done_check,
                                  version, created_at)
           VALUES ('n', 'a node', 'queued', 'sam', 'the oven', 10, 'it is hot', 2, 1);
           INSERT INTO batches(id, seq, writer_kind, writer, at, label)
           VALUES ('b', 1, 'agent', 's1', 1, 'release');
           INSERT INTO changes(batch, record_kind, record, verb, version, before, after)
           SELECT 'b', 'work', 'n', 'release', 1,
                  json_set(node, '$.state', 'locked'), node
             FROM (SELECT json_object(
                       'title', title, 'tier', tier, 'state', state, 'owner', owner,
                       'target', target, 'target_date', target_date, 'due', due,
                       'done_check', done_check, 'blocker_class', NULL, 'blocker_ref', '',
                       'follow_up_at', NULL, 'follow_up_room', '', 'follow_up_vault', '',
                       'created_at', created_at, 'guess_minutes', NULL, 'waits_on_text', '',
                       'work_kind', '', 'waits_on', NULL, 'edges', json('[]')) AS node
                     FROM work_nodes WHERE id = 'n')"#,
    );
    Work::make_in(data.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    let mut work = crate::open(data.path()).unwrap();
    let writer = Writer::Agent(Some("s1".into()));
    brain_work::verbs::undo(&mut work, writer, 2, &BatchId("b".into())).unwrap();
    let sql = "SELECT state || ':' || waits_on FROM work_nodes";
    assert_eq!(strings(work.conn(), sql), ["locked:"]);
}

/// No verb wrote words on a node that is not locked, so a hand did: they go, and the graph opens.
#[test]
fn words_on_a_node_not_locked_are_cleared_as_the_graph_upgrades() {
    let (data, _) = dated(
        "INSERT INTO work_nodes(id, title, waits_on, created_at)
         VALUES ('n', 'a node', 'the oven maker', 1)",
    );
    Work::make_in(data.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    let work = crate::open(data.path()).unwrap();
    let sql = "SELECT waits_on FROM work_nodes
                UNION ALL
               SELECT name FROM sqlite_master WHERE name = 'work_nodes_kept'";
    assert_eq!(strings(work.conn(), sql), [""]);
}

/// How many of `MIGRATIONS` brain 0.14.0 has.
const RELEASED: usize = 6;

/// The step for notices ahead runs on a graph in use. It only adds: every table and index 0.14.0
/// made is as it was, what was told as passed stays so, and 0.14.0 then refuses the graph.
#[test]
fn the_step_for_notices_ahead_only_adds_to_a_graph_in_use() {
    let data = TempDir::new().unwrap();
    let path = data.path().join(FILE);
    let conn = db::open(&path, &MIGRATIONS[..RELEASED], Durability::Full).unwrap();
    conn.execute_batch(
        "INSERT INTO work_nodes(id, title, created_at) VALUES ('n', 'a node', 1);
         INSERT INTO work_late_posts VALUES ('lp', 'bakery', 'vault', 8, 9);
         INSERT INTO work_late VALUES ('n', 12, 'lp');",
    )
    .unwrap();
    let made = schema(&conn);
    drop(conn);
    Work::make_in(data.path(), jiff::Timestamp::UNIX_EPOCH).unwrap();
    let work = crate::open(data.path()).unwrap();
    let now = schema(work.conn());
    assert!(made.iter().all(|table| now.contains(table)), "{now:?}");
    let sql = "SELECT node || ' ' || date || ' ' || post FROM work_late";
    assert_eq!(strings(work.conn(), sql), ["n 12 lp"]);
    let sql = "SELECT node FROM work_soon";
    assert_eq!(strings(work.conn(), sql), Vec::<String>::new());
    // 0.14.0 refuses the graph now, as it does any newer one.
    let older = db::open_current(&path, &MIGRATIONS[..RELEASED], Duration::from_secs(5));
    assert!(older.err().unwrap().downcast_ref::<Newer>().is_some());
}

/// What a file holds, by name: the text each table and index was made with.
fn schema(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A later release copies these tables into `brain.db` whole, so each keeps the text that release
/// makes it with. A change here is a change to that copy: it takes a new step and a new fixture.
#[test]
fn the_tables_are_made_as_the_fixture_has_them() {
    let data = crate::data();
    let made = schema(crate::open(data.path()).unwrap().conn());
    let held = Connection::open_in_memory().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/work/{}.sql", MIGRATIONS.len()));
    held.execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    assert_eq!(made, schema(&held));
}
