//! What the tables refuse, and what the two reads say of the rows they hold. Rows go in by raw
//! SQL, so each refusal is the database's own.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::db::{self, Durability, Migrations};
use brain_index::files;
use brain_index::store::Updating;
use brain_work::open::{NodeView, OpenNode, WaitsOn, open_for, show};
use brain_work::{BRAIN_WORK_MIGRATIONS, Work};
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, ffi, params};
use tempfile::TempDir;

const NOW: i64 = 1_800_000_000_000;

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

impl Graph {
    fn conn(&mut self) -> &Connection {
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

fn is_check(done: &rusqlite::Result<usize>) -> bool {
    matches!(done, Err(rusqlite::Error::SqliteFailure(e, _))
        if e.code == ErrorCode::ConstraintViolation
            && e.extended_code == ffi::SQLITE_CONSTRAINT_CHECK)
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
    for missing in ["owner = ''", "target = ''", "target_date = NULL"] {
        for state in ["locked", "active"] {
            g.refused("n", &format!("state = '{state}', {missing}"));
        }
    }
    assert_eq!(g.set("n", "state = 'locked'").unwrap(), 1);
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
    for blank in ["' '", "char(9)", "char(10)", "' ' || char(13) || char(10)"] {
        g.refused("n", &format!("done_check = {blank}"));
    }
}

#[test]
fn whitespace_owner_target_or_blocker_ref_is_refused() {
    let mut g = graph();
    g.plant("n", "blocked");
    for field in ["owner", "target", "blocker_ref"] {
        for blank in ["'  '", "char(9)", "char(10)"] {
            g.refused("n", &format!("{field} = {blank}"));
        }
    }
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
fn open_for_returns_current_open_rows_only() {
    let mut g = graph();
    for state in ["queued", "locked", "active", "blocked", "done", "dropped"] {
        g.plant(state, state);
    }
    g.plant("robins", "active");
    g.set("robins", "owner = 'robin'").unwrap();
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
    g.set("b", "owner = 'robin'").unwrap();
    let owners: Vec<String> = g.open(None).into_iter().map(|n| n.owner).collect();
    assert_eq!(owners, ["sam", "robin"]);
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
fn open_and_show_say_who_an_armed_node_waits_on() {
    let mut g = graph();
    g.plant("armed", "active");
    g.plant("bare", "active");
    g.conn()
        .execute(
            "INSERT INTO work_clears(node, room, author, since)
             VALUES ('armed', 'menus', 'robin', 1)",
            [],
        )
        .unwrap();
    let robin = WaitsOn {
        room: "menus".into(),
        author: "robin".into(),
    };
    let waits: Vec<Option<WaitsOn>> = g
        .open(Some("sam"))
        .into_iter()
        .map(|n| n.waits_on)
        .collect();
    assert_eq!(waits, [Some(robin.clone()), None]);
    assert_eq!(g.view("armed").node.waits_on, Some(robin));
    assert_eq!(g.view("bare").node.waits_on, None);
}

#[test]
fn open_marks_a_node_past_its_target_date() {
    let mut g = graph();
    for (id, date) in [
        ("a", (NOW - 1).to_string()),
        ("b", NOW.to_string()),
        ("c", "NULL".into()),
    ] {
        g.plant(id, "queued");
        g.set(id, &format!("target_date = {date}")).unwrap();
    }
    let past: Vec<bool> = g
        .open(Some("sam"))
        .into_iter()
        .map(|n| n.past_date)
        .collect();
    assert_eq!(past, [true, false, false]);
}

#[test]
fn open_marks_a_blocked_node_with_no_post_or_a_past_follow_up() {
    let mut g = graph();
    for id in ["a", "b", "c"] {
        g.plant(id, "blocked");
    }
    g.plant("d", "active");
    g.set("b", "follow_up_post = 'p'").unwrap();
    g.set("c", &format!("follow_up_at = {}", NOW - 1)).unwrap();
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
        ]
    );
}

#[test]
fn the_work_store_is_never_made_by_opening_it() {
    let data = TempDir::new().unwrap();
    let err = Work::open_in(data.path()).err().expect("no store, no work");
    assert!(err.downcast_ref::<Updating>().is_some(), "{err:#}");
    assert!(!data.path().join(files::BRAIN).exists());
}

/// Every row of the five tables, whole.
fn told(path: &Path) -> Vec<Vec<Value>> {
    let conn = Connection::open(path).unwrap();
    let mut out = Vec::new();
    for table in [
        "work_pools",
        "work_nodes",
        "work_edges",
        "work_moves",
        "work_clears",
    ] {
        let mut st = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1"))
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

/// Whether what `fixture` was told is still as it was once `migrations` have run.
fn keeps_what_it_was_told(fixture: &Path, migrations: &Migrations) -> bool {
    let data = TempDir::new().unwrap();
    let path = data.path().join(files::BRAIN);
    Connection::open(&path)
        .unwrap()
        .execute_batch(&fs::read_to_string(fixture).unwrap())
        .unwrap();
    let before = told(&path);
    drop(db::open(&path, migrations, Durability::Full).unwrap());
    told(&path) == before
}

#[test]
fn every_work_schema_upgrades_with_what_it_was_told() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/work");
    let steps = BRAIN_WORK_MIGRATIONS.steps;
    let fixtures: Vec<PathBuf> = (1..=steps.len())
        .map(|n| dir.join(format!("{n}.sql")))
        .collect();
    for fixture in &fixtures {
        assert!(
            keeps_what_it_was_told(fixture, BRAIN_WORK_MIGRATIONS),
            "{} lost what it was told",
            fixture.display()
        );
    }
    // The check goes red when a migration loses what was told.
    let mut losing = steps.to_vec();
    losing.push(("9999_lose_owners", "UPDATE work_nodes SET title = '';"));
    let losing = Migrations {
        namespace: BRAIN_WORK_MIGRATIONS.namespace,
        steps: &losing,
    };
    assert!(!keeps_what_it_was_told(&fixtures[0], &losing));
}
