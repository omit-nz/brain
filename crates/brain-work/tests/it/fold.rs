//! `work.db` of brain 0.14.1 folded into `brain.db`. `fixtures/work_db/6.sql` is a graph that
//! release wrote.

use std::fs;

use brain_index::files;
use brain_index::look::Refused;
use brain_index::records::{BatchId, Writer};
use brain_index::upgrade::{ExtraFold, ready_with};
use brain_note::Vault;
use brain_work::verbs::{self, Claim};
use brain_work::{BRAIN_WORK_MIGRATIONS, LEGACY, Work};
use rusqlite::Connection;
use tempfile::TempDir;

const GRAPH: &str = include_str!("../fixtures/work_db/6.sql");
const BATCH: &str = "0194f000-0000-7000-8000-000000000008";
const FITTING: &str = "0194f000-0000-7000-8000-000000000003";

/// A node as 0.14.1 wrote it into its log.
const BODY_0_14_1: &str = "
    SELECT json_object(
        'title', n.title, 'tier', n.tier, 'state', n.state, 'owner', n.owner,
        'target', n.target, 'target_date', n.target_date, 'due', n.due,
        'done_check', n.done_check, 'blocker_class', n.blocker_class,
        'blocker_ref', n.blocker_ref, 'follow_up_at', n.follow_up_at,
        'follow_up_room', n.follow_up_room, 'follow_up_vault', n.follow_up_vault,
        'created_at', n.created_at, 'guess_minutes', n.guess_minutes,
        'waits_on_text', n.waits_on, 'work_kind', n.work_kind,
        'waits_on', json((SELECT json_object('room', c.room, 'author', c.author, 'since', c.since)
                            FROM work_clears c WHERE c.node = n.id)),
        'edges', json((SELECT json_group_array(
                              json_object('id', e.id, 'from', e.from_node,
                                          'to', e.to_node, 'kind', e.kind)
                              ORDER BY e.id)
                         FROM work_edges e WHERE e.from_node = n.id OR e.to_node = n.id)))
      FROM work_nodes n WHERE n.id = ?1";

const TABLES: [&str; 10] = [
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
];

struct Folder {
    data: TempDir,
    notes: TempDir,
}

impl Folder {
    fn new() -> Folder {
        Folder {
            data: TempDir::new().unwrap(),
            notes: TempDir::new().unwrap(),
        }
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        self.data.path().join(name)
    }

    fn open(&self, name: &str) -> Connection {
        Connection::open(self.at(name)).unwrap()
    }

    /// `work.db` as 0.14.1 left it, closed.
    fn released(&self) -> Connection {
        let conn = self.open(files::WORK);
        conn.execute_batch(GRAPH).unwrap();
        conn
    }

    fn start(&self) -> anyhow::Result<()> {
        let vault = Vault::open(self.notes.path()).unwrap();
        let work = ExtraFold {
            migrations: BRAIN_WORK_MIGRATIONS,
            carry_on_rebuild: None,
            legacy: Some(LEGACY),
        };
        let now = "2027-01-02T00:00:00Z".parse().unwrap();
        ready_with(self.data.path(), &vault, now, &[work], &[])?;
        Ok(())
    }
}

/// Every row of `table`, its columns by name, in an order of its own values.
fn rows(conn: &Connection, table: &str) -> Vec<String> {
    let mut columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info(?1)")
        .unwrap()
        .query_map([table], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    columns.sort();
    let pairs: Vec<String> = columns.iter().map(|c| format!("'{c}', {c}")).collect();
    let sql = format!(
        "SELECT json_object({}) FROM {table} ORDER BY 1",
        pairs.join(", ")
    );
    let mut st = conn.prepare(&sql).unwrap();
    let rows = st.query_map([], |r| r.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

#[test]
fn the_graph_of_0_14_1_is_taken_whole_and_its_name_is_left_refusing() {
    let f = Folder::new();
    let old = f.released();
    let held: Vec<Vec<String>> = TABLES.iter().map(|t| rows(&old, t)).collect();
    drop(old);
    fs::create_dir(f.at(files::WORK_COPIES)).unwrap();

    f.start().unwrap();

    let brain = f.open(files::BRAIN);
    for (table, held) in TABLES.iter().zip(held) {
        assert!(!held.is_empty(), "{table}");
        assert_eq!(rows(&brain, table), held, "{table}");
    }
    let rung = "SELECT count(*) FROM meta WHERE key LIKE 'late-rung:%'";
    let rung: i64 = brain.query_row(rung, [], |r| r.get(0)).unwrap();
    assert_eq!(rung, 1, "which late posts went to an owner");
    let left: String = f
        .open(files::WORK)
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, "999");
    assert!(!f.at(files::WORK_COPIES).exists());
}

/// A batch 0.14.1 logged is taken back here, and what the log does not move stays.
#[test]
fn a_batch_0_14_1_wrote_is_undone() {
    let f = Folder::new();
    let old = f.released();
    let after: String = old.query_row(BODY_0_14_1, [FITTING], |r| r.get(0)).unwrap();
    old.execute(
        "UPDATE changes SET after = ?1, before = json_set(
             ?1, '$.state', 'active', '$.blocker_class', NULL, '$.blocker_ref', '',
             '$.follow_up_at', NULL, '$.follow_up_room', '', '$.follow_up_vault', '')",
        [&after],
    )
    .unwrap();
    drop(old);
    f.start().unwrap();

    let mut work = Work::open_in(f.data.path()).unwrap();
    let batch = BatchId(BATCH.to_string());
    verbs::undo(work.conn(), Writer::Person, 1_792_000_000_000, &batch).unwrap();

    let node: (String, i64, String, String) = work
        .conn()
        .query_row(
            "SELECT state, guess_minutes, work_kind, follow_up_room FROM work_nodes WHERE id = ?1",
            [FITTING],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(node, ("active".into(), 240, "fitting".into(), "".into()));
}

/// A `brain.db` made before `work.db` was folded may hold a graph of its own.
#[test]
fn a_graph_brain_db_already_holds_is_not_replaced() {
    let f = Folder::new();
    f.start().unwrap();
    f.open(files::BRAIN)
        .execute("DELETE FROM meta WHERE key = ?1", ["folded:work.db"])
        .unwrap();
    let mut work = Work::open_in(f.data.path()).unwrap();
    verbs::add(
        work.conn(),
        Writer::Person,
        1,
        "Call the mill",
        None,
        None,
        Claim::default(),
    )
    .unwrap();
    drop(work);
    drop(f.released());

    f.start().unwrap();

    let titles: Vec<String> = f
        .open(files::BRAIN)
        .prepare("SELECT title FROM work_nodes")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(titles, ["Call the mill"]);
    assert!(f.at(files::LEGACY_ARCHIVE).join("work.db.1").exists());
    let said = notices(&f);
    assert!(said.contains("was not merged"), "{said}");
    assert!(!said.contains("ran again"), "{said}");
}

/// The notices `brain.db` holds that name `work.db`.
fn notices(f: &Folder) -> String {
    f.open(files::BRAIN)
        .query_row(
            "SELECT coalesce(group_concat(value, ' '), '') FROM meta WHERE value LIKE '%work.db%'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn an_empty_graph_left_unmerged_is_not_spoken_of() {
    let f = Folder::new();
    f.start().unwrap();
    f.open(files::BRAIN)
        .execute("DELETE FROM meta WHERE key = ?1", ["folded:work.db"])
        .unwrap();
    let mut work = Work::open_in(f.data.path()).unwrap();
    verbs::add(
        work.conn(),
        Writer::Person,
        1,
        "Call the mill",
        None,
        None,
        Claim::default(),
    )
    .unwrap();
    drop(work);
    let old = f.released();
    old.execute_batch(
        "PRAGMA foreign_keys = OFF;
         DELETE FROM work_edges; DELETE FROM work_clears; DELETE FROM work_wakes;
         DELETE FROM work_late; DELETE FROM work_late_posts; DELETE FROM work_moves;
         DELETE FROM work_nodes;",
    )
    .unwrap();
    drop(old);

    f.start().unwrap();

    assert_eq!(notices(&f), "");
}

#[test]
fn a_graph_that_is_not_healthy_is_refused_by_name() {
    type Plant = fn(&Folder);
    let cases: [(&str, Plant); 3] = [
        ("record-gone in work.db", |f| {
            fs::write(f.at(files::WORK), b"").unwrap();
            fs::create_dir(f.at(files::WORK_COPIES)).unwrap();
            fs::write(f.at(files::WORK_COPIES).join("1.2026-12-01.db"), b"").unwrap();
        }),
        ("steps-newer in work.db", |f| {
            let conn = f.released();
            conn.execute(
                "UPDATE meta SET value = '7' WHERE key = 'schema_version'",
                [],
            )
            .unwrap();
        }),
        ("table-missing in work.db", |f| {
            f.released().execute_batch("DROP TABLE work_late").unwrap();
        }),
    ];
    for (fault, plant) in cases {
        let f = Folder::new();
        plant(&f);
        let err = f.start().expect_err(fault);
        assert!(err.is::<Refused>(), "{fault}: {err:#}");
        assert!(format!("{err:#}").contains(fault), "{fault}: {err:#}");
        assert!(!f.at(files::BRAIN).exists(), "{fault}");
    }
}

/// An empty graph, as 0.14.1 makes at each start, keeps nothing back.
#[test]
fn a_graph_with_no_node_is_folded() {
    let f = Folder::new();
    let conn = f.released();
    for table in TABLES.iter().rev() {
        conn.execute_batch(&format!("DELETE FROM {table}")).unwrap();
    }
    drop(conn);
    f.start().unwrap();
    assert!(rows(&f.open(files::BRAIN), "work_nodes").is_empty());
}

#[test]
fn a_lost_brain_db_gets_the_graph_back_from_the_archive() {
    let f = Folder::new();
    let old = f.released();
    let held: Vec<Vec<String>> = TABLES.iter().map(|t| rows(&old, t)).collect();
    drop(old);
    f.start().unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(f.at(&format!("{}{end}", files::BRAIN)));
    }
    // Its daily copies would bring it back first; the archive is what is tried here.
    let _ = fs::remove_dir_all(f.at(files::BRAIN_COPIES));

    f.start().unwrap();

    let brain = f.open(files::BRAIN);
    for (table, held) in TABLES.iter().zip(held) {
        assert_eq!(rows(&brain, table), held, "{table}");
    }
}

/// A run cut after the fold and before the stub leaves `work.db` as it was.
#[test]
fn a_run_cut_before_the_stub_takes_the_graph_once_and_says_nothing() {
    let f = Folder::new();
    drop(f.released());
    let whole = fs::read(f.at(files::WORK)).unwrap();
    f.start().unwrap();
    let held = rows(&f.open(files::BRAIN), "work_nodes");
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(f.at(&format!("{}{end}", files::WORK)));
    }
    fs::write(f.at(files::WORK), whole).unwrap();
    fs::remove_file(f.at(files::BRAIN_MADE)).unwrap();

    f.start().unwrap();

    assert_eq!(rows(&f.open(files::BRAIN), "work_nodes"), held);
    assert_eq!(notices(&f), "");
}

/// A graph left unmerged is left once, and stops no sharing: it says nothing of it.
#[test]
fn a_graph_left_unmerged_is_left_once_and_keeps_sharing() {
    let f = Folder::new();
    f.start().unwrap();
    let brain = f.open(files::BRAIN);
    brain
        .execute("DELETE FROM meta WHERE key = ?1", ["folded:work.db"])
        .unwrap();
    brain
        .execute("UPDATE vaults SET shared_folder = 'team'", [])
        .unwrap();
    let mut work = Work::open_in(f.data.path()).unwrap();
    verbs::add(
        work.conn(),
        Writer::Person,
        1,
        "Call the mill",
        None,
        None,
        Claim::default(),
    )
    .unwrap();
    drop(work);
    drop(f.released());
    let whole = fs::read(f.at(files::WORK)).unwrap();

    f.start().unwrap();

    let shared = || -> Option<String> {
        brain
            .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(shared().as_deref(), Some("team"));

    // As a run cut before its stub leaves it.
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(f.at(&format!("{}{end}", files::WORK)));
    }
    fs::write(f.at(files::WORK), whole).unwrap();
    f.start().unwrap();

    let said = notices(&f);
    assert!(!said.contains("ran again"), "{said}");
    assert_eq!(shared().as_deref(), Some("team"));
}

#[test]
fn an_unreadable_work_db_loses_nothing_kept_from_being_read() {
    let f = Folder::new();
    f.start().unwrap();
    f.open(files::BRAIN)
        .execute("UPDATE vaults SET shared_folder = 'team'", [])
        .unwrap();
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(f.at(&format!("{}{end}", files::WORK)));
    }
    let junk = [
        b"SQLite format 3\0".to_vec(),
        b"not a database ".repeat(400),
    ]
    .concat();
    fs::write(f.at(files::WORK), junk).unwrap();

    f.start().unwrap();

    let brain = f.open(files::BRAIN);
    let count = |sql: &str| -> i64 { brain.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        count("SELECT count(*) FROM session_meta WHERE key = 'paused'"),
        0
    );
    assert_eq!(
        count("SELECT count(*) FROM meta WHERE key = 'notice.fence_loss'"),
        0
    );
    assert_eq!(
        count("SELECT count(*) FROM vaults WHERE shared_folder = 'team'"),
        1
    );
}

/// A `brain.db` made before `work.db` was folded, beside one that holds no node.
#[test]
fn an_empty_graph_first_folded_after_the_upgrade_keeps_sharing() {
    let f = Folder::new();
    f.start().unwrap();
    let brain = f.open(files::BRAIN);
    brain
        .execute("DELETE FROM meta WHERE key = ?1", ["folded:work.db"])
        .unwrap();
    brain
        .execute("UPDATE vaults SET shared_folder = 'team'", [])
        .unwrap();
    let old = f.released();
    old.execute_batch(
        "PRAGMA foreign_keys = OFF;
         DELETE FROM work_edges; DELETE FROM work_clears; DELETE FROM work_wakes;
         DELETE FROM work_late; DELETE FROM work_late_posts; DELETE FROM work_moves;
         DELETE FROM work_nodes; DELETE FROM changes; DELETE FROM batches;",
    )
    .unwrap();
    drop(old);

    f.start().unwrap();

    let shared: Option<String> = brain
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared.as_deref(), Some("team"));
}

/// An earlier release ran again: what it was told since may be a no.
#[test]
fn a_work_db_made_after_the_upgrade_turns_sharing_off() {
    let f = Folder::new();
    f.start().unwrap();
    let brain = f.open(files::BRAIN);
    brain
        .execute("UPDATE vaults SET shared_folder = 'team'", [])
        .unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(f.at(&format!("{}{end}", files::WORK)));
    }
    drop(f.released());

    f.start().unwrap();

    let shared: Option<String> = brain
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared, None);
    let said = notices(&f);
    assert!(said.contains("ran again"), "{said}");
}

/// A look that reads `work.db` twice, once for itself and once for the graph set aside.
#[test]
fn a_cut_work_db_beside_a_graph_set_aside_is_folded() {
    let f = Folder::new();
    let writing = f.open("writing.db");
    writing.execute_batch(GRAPH).unwrap();
    writing
        .execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE bulk(x);
             PRAGMA cache_size = 1;
             BEGIN;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 50)
             INSERT INTO bulk SELECT zeroblob(5000) FROM n;",
        )
        .unwrap();
    for end in ["", "-journal"] {
        let from = f.at(&format!("writing.db{end}"));
        fs::copy(from, f.at(&format!("{}{end}", files::WORK))).unwrap();
    }
    drop(writing);
    fs::remove_file(f.at("writing.db")).unwrap();
    fs::write(f.at("work.db.unreadable-1"), b"").unwrap();

    f.start().unwrap();

    let nodes: i64 = f
        .open(files::BRAIN)
        .query_row("SELECT count(*) FROM work_nodes", [], |r| r.get(0))
        .unwrap();
    assert!(nodes > 0);
}

/// The posts about passed dates are not on main yet. What 0.14.1 told stays told: its own question
/// for a date no post tells of, asked of `brain.db`, finds only what it never told.
#[test]
fn a_date_0_14_1_told_is_not_told_again() {
    const UNTOLD_BY_0_14_1: &str = "
        SELECT p.node, p.date
          FROM (SELECT id AS node, target_date AS date FROM work_nodes
                 WHERE state NOT IN ('done', 'dropped') AND target_date < ?1
                UNION
                SELECT id, due FROM work_nodes
                 WHERE state NOT IN ('done', 'dropped') AND due < ?1) p
         WHERE NOT EXISTS (SELECT 1 FROM work_late t WHERE t.node = p.node AND t.date = p.date)";
    let f = Folder::new();
    drop(f.released());

    f.start().unwrap();

    let untold: Vec<(String, i64)> = f
        .open(files::BRAIN)
        .prepare(UNTOLD_BY_0_14_1)
        .unwrap()
        .query_map([i64::MAX], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let never_told = "0194f000-0000-7000-8000-000000000002".to_string();
    assert_eq!(untold, [(never_told, 1_800_000_000_000)]);
}
