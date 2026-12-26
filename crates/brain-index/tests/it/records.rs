//! The write door over a table of its own: what makes a batch, what refuses one, and what an undo
//! takes back.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use brain_index::db::{self, Durability};
use brain_index::records::{
    self, Applier, Batch, BatchId, Change, RecordState, WriteError, Writer,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

/// A file the door's tables are made in, as the crate that owns its records makes one.
const MIGRATIONS: &[&str] = &[
    "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    records::TABLES,
];

const NOW: i64 = 1_790_000_000_000;

/// Writes `fixture_records`, and keeps what the door told it.
#[derive(Default)]
struct Records {
    refuse_apply_of: Option<&'static str>,
    refuse_check: bool,
    /// The kind and record `invert` answers with, in place of the change's own.
    invert_to: Option<(&'static str, &'static str)>,
    /// The version `apply` puts a removed record back at, in place of one above its last.
    put_back_at: Option<i64>,
    /// `apply` says it put a removed record back and does not.
    puts_nothing_back: bool,
    /// What `invert` gets wrong.
    invert_wrong: Option<fn(&mut Change)>,
    /// Where `handles` meets another thread, then gives it time to write.
    meet: Option<Arc<Barrier>>,
    applied: Vec<(Batch, Change)>,
}

impl Applier for Records {
    fn handles(&self, record_kind: &str) -> bool {
        if let Some(meet) = &self.meet {
            meet.wait();
            thread::sleep(Duration::from_millis(100));
        }
        record_kind == "fixture"
    }

    fn current(
        &self,
        tx: &Transaction,
        record_kind: &str,
        record: &str,
    ) -> Result<Option<RecordState>, WriteError> {
        assert_eq!(record_kind, "fixture");
        Ok(tx
            .query_row(
                "SELECT version, body FROM fixture_records WHERE id = ?1",
                [record],
                |r| {
                    Ok(RecordState {
                        version: r.get(0)?,
                        body: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    fn apply(
        &mut self,
        tx: &Transaction,
        batch: &Batch,
        change: &Change,
    ) -> Result<(), WriteError> {
        if self.refuse_apply_of == Some(change.record.as_str()) {
            return Err(WriteError::Refused("apply says no".into()));
        }
        let Change {
            record,
            expect_version,
            before,
            after,
            ..
        } = change;
        let insert = "INSERT INTO fixture_records(id, version, body) VALUES (?1, ?2, ?3)";
        let changed = match (expect_version, after) {
            (None, body) => tx.execute(insert, params![record, 1, body])?,
            (Some(_), Some(_)) if before.is_none() && self.puts_nothing_back => 1,
            (Some(version), Some(body)) if before.is_none() => {
                let back = self.put_back_at.unwrap_or(version + 1);
                tx.execute(insert, params![record, back, body])?
            }
            (Some(version), Some(body)) => tx.execute(
                "UPDATE fixture_records SET version = version + 1, body = ?3
                 WHERE id = ?1 AND version = ?2",
                params![record, version, body],
            )?,
            (Some(version), None) => tx.execute(
                "DELETE FROM fixture_records WHERE id = ?1 AND version = ?2",
                params![record, version],
            )?,
        };
        assert_eq!(changed, 1, "the door checked the version");
        self.applied.push((batch.clone(), change.clone()));
        Ok(())
    }

    fn check(&self, _: &Transaction) -> Result<(), WriteError> {
        if self.refuse_check {
            return Err(WriteError::Refused("check says no".into()));
        }
        Ok(())
    }

    fn invert(&self, change: &Change) -> Change {
        let (record_kind, record) = match self.invert_to {
            Some((kind, record)) => (kind.into(), record.into()),
            None => (change.record_kind.clone(), change.record.clone()),
        };
        let mut inverse = Change {
            record_kind,
            record,
            verb: format!("un{}", change.verb),
            before: change.after.clone(),
            after: change.before.clone(),
            ..change.clone()
        };
        if let Some(wrong) = self.invert_wrong {
            wrong(&mut inverse);
        }
        inverse
    }
}

fn open(path: &Path) -> Connection {
    db::open(path, MIGRATIONS, Durability::Full).unwrap()
}

fn fresh() -> (tempfile::TempDir, PathBuf, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("records.db");
    let conn = open(&path);
    conn.execute_batch(
        "CREATE TABLE fixture_records(
             id TEXT PRIMARY KEY, version INTEGER NOT NULL, body TEXT NOT NULL);",
    )
    .unwrap();
    (dir, path, conn)
}

fn create(record: &str, body: &str) -> Change {
    Change {
        record_kind: "fixture".into(),
        record: record.into(),
        verb: "add".into(),
        expect_version: None,
        before: None,
        after: Some(body.into()),
    }
}

fn set(record: &str, version: i64, before: &str, after: &str) -> Change {
    Change {
        verb: "set".into(),
        expect_version: Some(version),
        before: Some(before.into()),
        ..create(record, after)
    }
}

fn write_as(
    conn: &mut Connection,
    writer: Writer,
    changes: Vec<Change>,
) -> Result<BatchId, WriteError> {
    records::write(
        conn,
        &mut Records::default(),
        NOW,
        writer,
        "a write",
        |_| Ok(changes),
    )
}

fn write(conn: &mut Connection, changes: Vec<Change>) -> Result<BatchId, WriteError> {
    write_as(conn, Writer::Person, changes)
}

fn undo(conn: &mut Connection, batch: &BatchId, by: Writer) -> Result<BatchId, WriteError> {
    records::undo(conn, &mut Records::default(), NOW, batch, by)
}

fn agent(session: &str) -> Writer {
    Writer::Agent(Some(session.into()))
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// The version and body of `record`, or none when it is gone.
fn held(conn: &Connection, record: &str) -> Option<(i64, String)> {
    conn.query_row(
        "SELECT version, body FROM fixture_records WHERE id = ?1",
        [record],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .unwrap()
}

/// The record, verb, before and after of each change of `batch`, in write order.
fn logged(
    conn: &Connection,
    batch: &BatchId,
) -> Vec<(String, String, Option<String>, Option<String>)> {
    conn.prepare("SELECT record, verb, before, after FROM changes WHERE batch = ?1 ORDER BY id")
        .unwrap()
        .query_map([&batch.0], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn refused(result: Result<BatchId, WriteError>) -> String {
    match result {
        Err(WriteError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn write_makes_one_batch_with_its_changes() {
    let (_dir, _, mut conn) = fresh();
    let id = write_as(
        &mut conn,
        agent("s1"),
        vec![create("a", "one"), create("b", "two")],
    )
    .unwrap();
    assert_eq!(id.0.parse::<Uuid>().unwrap().get_version_num(), 7);
    let batch = conn
        .query_row(
            "SELECT id, seq, writer_kind, writer, at, label, request, undoes FROM batches",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        batch,
        (
            id.0.clone(),
            1,
            "agent".into(),
            "s1".into(),
            NOW,
            "a write".into(),
            None,
            None
        )
    );
    assert_eq!(count(&conn, "batches"), 1);
    assert_eq!(
        logged(&conn, &id),
        [
            ("a".into(), "add".into(), None, Some("one".into())),
            ("b".into(), "add".into(), None, Some("two".into())),
        ]
    );
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
}

#[test]
fn stale_expect_version_is_refused_and_writes_nothing() {
    let (_dir, _, mut conn) = fresh();
    conn.execute("INSERT INTO fixture_records VALUES ('a', 3, 'now')", [])
        .unwrap();
    let err = write(
        &mut conn,
        vec![create("b", "new"), set("a", 2, "old", "mine")],
    )
    .unwrap_err();
    let WriteError::Stale {
        record_kind,
        record,
        current,
    } = err
    else {
        panic!("{err:?}");
    };
    assert_eq!((&*record_kind, &*record), ("fixture", "a"));
    assert_eq!(
        current,
        Some(RecordState {
            version: 3,
            body: "now".into()
        })
    );
    assert_eq!(count(&conn, "batches"), 0);
    assert_eq!(count(&conn, "changes"), 0);
    assert_eq!(held(&conn, "b"), None);

    // A version named for a record that is not there is stale too.
    let err = write(&mut conn, vec![set("gone", 1, "x", "y")]).unwrap_err();
    assert!(matches!(err, WriteError::Stale { current: None, .. }));
}

#[test]
fn no_expect_version_on_an_existing_record_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let err = write(&mut conn, vec![create("a", "two")]).unwrap_err();
    assert!(
        matches!(&err, WriteError::Stale { current: Some(c), .. } if c.version == 1),
        "{err:?}"
    );
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
}

#[test]
fn two_changes_to_one_record_are_checked_in_turn() {
    let (_dir, _, mut conn) = fresh();
    write(
        &mut conn,
        vec![create("a", "one"), set("a", 1, "one", "two")],
    )
    .unwrap();
    assert_eq!(held(&conn, "a"), Some((2, "two".into())));

    // Both naming the version the first found: the second is stale.
    let err = write(
        &mut conn,
        vec![set("a", 2, "two", "three"), set("a", 2, "two", "four")],
    )
    .unwrap_err();
    assert!(
        matches!(&err, WriteError::Stale { current: Some(c), .. } if c.version == 3),
        "{err:?}"
    );
    assert_eq!(held(&conn, "a"), Some((2, "two".into())));
}

#[test]
fn two_connections_racing_one_record_give_one_winner() {
    let (_dir, path, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let start = Barrier::new(2);
    let results: Vec<Result<BatchId, WriteError>> = thread::scope(|s| {
        let racers = ["left", "right"].map(|body| {
            let (start, path) = (&start, &path);
            s.spawn(move || {
                let mut conn = open(path);
                start.wait();
                records::write(
                    &mut conn,
                    &mut Records::default(),
                    NOW,
                    Writer::Person,
                    "a race",
                    |tx| {
                        // Long enough that a write which did not hold the lock while it read
                        // would read beside the other.
                        Records::default().current(tx, "fixture", "a")?;
                        thread::sleep(Duration::from_millis(100));
                        Ok(vec![set("a", 1, "one", body)])
                    },
                )
            })
        });
        racers.map(|r| r.join().unwrap()).into_iter().collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let lost = results.into_iter().find_map(Result::err).unwrap();
    assert!(
        matches!(&lost, WriteError::Stale { current: Some(c), .. } if c.version == 2),
        "{lost:?}"
    );
    assert_eq!(count(&conn, "batches"), 2);
}

#[test]
fn an_empty_write_is_refused() {
    let (_dir, _, mut conn) = fresh();
    refused(write(&mut conn, Vec::new()));
    assert_eq!(count(&conn, "batches"), 0);
}

#[test]
fn write_of_another_kinds_record_is_refused() {
    let (_dir, _, mut conn) = fresh();
    let other = Change {
        record_kind: "other".into(),
        ..create("b", "two")
    };
    let mut applier = Records::default();
    let result = records::write(&mut conn, &mut applier, NOW, Writer::Person, "x", |_| {
        Ok(vec![create("a", "one"), other])
    });
    assert!(refused(result).contains("other"));
    assert!(applier.applied.iter().all(|(_, c)| c.record != "b"));
    assert_eq!(count(&conn, "batches"), 0);
    assert_eq!(count(&conn, "fixture_records"), 0);
}

#[test]
fn a_refusal_from_apply_or_check_writes_nothing() {
    for mut applier in [
        Records {
            refuse_apply_of: Some("b"),
            ..Records::default()
        },
        Records {
            refuse_check: true,
            ..Records::default()
        },
    ] {
        let (_dir, _, mut conn) = fresh();
        let result = records::write(&mut conn, &mut applier, NOW, Writer::Person, "x", |_| {
            Ok(vec![create("a", "one"), create("b", "two")])
        });
        assert!(refused(result).ends_with("says no"));
        assert!(!applier.applied.is_empty(), "the first change was applied");
        for table in ["batches", "changes", "fixture_records"] {
            assert_eq!(count(&conn, table), 0, "{table}");
        }
    }
}

#[test]
fn undo_writes_inverse_batch_in_reverse_order() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one"), create("b", "two")]).unwrap();
    let batch = write(
        &mut conn,
        vec![set("a", 1, "one", "uno"), set("b", 1, "two", "dos")],
    )
    .unwrap();
    let undone = undo(&mut conn, &batch, Writer::Person).unwrap();
    assert_eq!(
        logged(&conn, &undone),
        [
            (
                "b".into(),
                "unset".into(),
                Some("dos".into()),
                Some("two".into())
            ),
            (
                "a".into(),
                "unset".into(),
                Some("uno".into()),
                Some("one".into())
            ),
        ]
    );
    let undoes: Option<String> = conn
        .query_row(
            "SELECT undoes FROM batches WHERE id = ?1",
            [&undone.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(undoes, Some(batch.0.clone()));
    // The words come back; the version goes on.
    assert_eq!(held(&conn, "a"), Some((3, "one".into())));
    assert_eq!(held(&conn, "b"), Some((3, "two".into())));
    assert_eq!(logged(&conn, &batch).len(), 2, "the log keeps the batch");
}

#[test]
fn a_two_change_batch_undoes() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let batch = write(
        &mut conn,
        vec![set("a", 1, "one", "two"), set("a", 2, "two", "three")],
    )
    .unwrap();
    undo(&mut conn, &batch, Writer::Person).unwrap();
    assert_eq!(held(&conn, "a"), Some((5, "one".into())));
}

#[test]
fn undo_of_a_create_removes_the_record() {
    let (_dir, _, mut conn) = fresh();
    let batch = write(
        &mut conn,
        vec![create("a", "one"), set("a", 1, "one", "two")],
    )
    .unwrap();
    let undone = undo(&mut conn, &batch, Writer::Person).unwrap();
    assert_eq!(held(&conn, "a"), None);
    assert_eq!(
        logged(&conn, &undone).last().unwrap(),
        &("a".into(), "unadd".into(), Some("one".into()), None)
    );
}

#[test]
fn undo_is_refused_when_a_later_batch_touched_the_record() {
    let (_dir, _, mut conn) = fresh();
    let first = write(&mut conn, vec![create("a", "one"), create("b", "two")]).unwrap();
    let elsewhere = write(&mut conn, vec![create("c", "three")]).unwrap();
    write(&mut conn, vec![set("b", 1, "two", "dos")]).unwrap();
    let err = undo(&mut conn, &first, Writer::Person).unwrap_err();
    assert!(
        matches!(&err, WriteError::LaterBatchTouched { record_kind, record }
            if (&**record_kind, &**record) == ("fixture", "b")),
        "{err:?}"
    );
    assert_eq!(count(&conn, "batches"), 3);
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
    // A later batch of other records is in nobody's way.
    undo(&mut conn, &elsewhere, Writer::Person).unwrap();
    // An undo is itself a later batch, so nothing is undone twice.
    let again = undo(&mut conn, &elsewhere, Writer::Person).unwrap_err();
    assert!(matches!(again, WriteError::LaterBatchTouched { .. }));
}

#[test]
fn a_refused_write_says_what_stands() {
    let (_dir, _, mut conn) = fresh();
    conn.execute("INSERT INTO fixture_records VALUES ('a', 3, 'now')", [])
        .unwrap();
    let stale = write(&mut conn, vec![set("a", 2, "old", "mine")]).unwrap_err();
    assert_eq!(
        stale.to_string(),
        "fixture a has changed since; it is now at version 3: now"
    );
    let gone = write(&mut conn, vec![set("gone", 1, "x", "y")]).unwrap_err();
    assert_eq!(gone.to_string(), "there is no fixture record gone");
    let first = write(&mut conn, vec![create("b", "two")]).unwrap();
    write(&mut conn, vec![set("b", 1, "two", "dos")]).unwrap();
    let blocked = undo(&mut conn, &first, Writer::Person).unwrap_err();
    assert_eq!(blocked.to_string(), "a later batch changed fixture b");
}

#[test]
fn a_failed_write_says_what_was_tried_and_why_it_failed() {
    let failed = WriteError::Failed(anyhow::anyhow!("inner").context("outer"));
    assert_eq!(failed.to_string(), "outer: inner");
}

#[test]
fn a_later_batch_on_another_kinds_record_of_the_same_id_does_not_refuse_undo() {
    let (_dir, _, mut conn) = fresh();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    conn.execute_batch(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label)
         VALUES ('later', 2, 'person', '', 0, 'x');
         INSERT INTO changes(batch, record_kind, record, verb)
         VALUES ('later', 'other', 'a', 'add');",
    )
    .unwrap();
    undo(&mut conn, &batch, Writer::Person).unwrap();
    assert_eq!(held(&conn, "a"), None);
}

#[test]
fn an_undo_racing_a_write_holds_the_lock() {
    let (_dir, path, mut conn) = fresh();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    let meet = Arc::new(Barrier::new(2));
    let mut applier = Records {
        meet: Some(meet.clone()),
        ..Records::default()
    };
    let (undone, written) = thread::scope(|s| {
        let writer = s.spawn(|| {
            let mut conn = open(&path);
            meet.wait();
            write(&mut conn, vec![set("a", 1, "one", "two")])
        });
        let undone = records::undo(&mut conn, &mut applier, NOW, &batch, Writer::Person);
        (undone, writer.join().unwrap())
    });
    assert!(undone.is_ok(), "{undone:?}");
    assert!(
        matches!(written, Err(WriteError::Stale { current: None, .. })),
        "{written:?}"
    );
}

#[test]
fn undo_of_an_unknown_batch_is_refused() {
    let (_dir, _, mut conn) = fresh();
    let none = BatchId("none".into());
    let why = refused(undo(&mut conn, &none, Writer::Person));
    assert_eq!(why, "there is no batch none");
    assert_eq!(count(&conn, "batches"), 0);
}

/// `write` stamps every batch with the same time here; the clock going back is worse.
#[test]
fn a_later_batch_in_the_same_millisecond_still_refuses_undo() {
    for later in [NOW, NOW - 1000] {
        let (_dir, _, mut conn) = fresh();
        let first = write(&mut conn, vec![create("a", "one")]).unwrap();
        records::write(
            &mut conn,
            &mut Records::default(),
            later,
            Writer::Person,
            "later",
            |_| Ok(vec![set("a", 1, "one", "two")]),
        )
        .unwrap();
        let err = undo(&mut conn, &first, Writer::Person).unwrap_err();
        assert!(matches!(err, WriteError::LaterBatchTouched { .. }));
    }
}

#[test]
fn agent_may_undo_only_its_own_batch() {
    let (_dir, _, mut conn) = fresh();
    let own = write_as(&mut conn, agent("s1"), vec![create("a", "one")]).unwrap();
    let others = [
        write_as(&mut conn, agent("s2"), vec![create("b", "x")]).unwrap(),
        write_as(&mut conn, Writer::Person, vec![create("c", "x")]).unwrap(),
        // A bridge named as the session is still not the session.
        write_as(
            &mut conn,
            Writer::Bridge("s1".into()),
            vec![create("d", "x")],
        )
        .unwrap(),
    ];
    for other in &others {
        refused(undo(&mut conn, other, agent("s1")));
    }
    assert_eq!(count(&conn, "batches"), 4);
    undo(&mut conn, &own, agent("s1")).unwrap();
    assert_eq!(held(&conn, "a"), None);
}

#[test]
fn an_agent_with_no_session_undoes_nothing() {
    let (_dir, _, mut conn) = fresh();
    let own = write_as(&mut conn, Writer::Agent(None), vec![create("a", "one")]).unwrap();
    refused(undo(&mut conn, &own, Writer::Agent(None)));
    // An empty session id is no session, and neither is one of spaces.
    refused(undo(&mut conn, &own, agent("")));
    let spaces = write_as(&mut conn, agent("  "), vec![create("b", "two")]).unwrap();
    refused(undo(&mut conn, &spaces, agent("  ")));
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
}

#[test]
fn a_bridge_with_no_name_undoes_nothing() {
    let (_dir, _, mut conn) = fresh();
    let bridge = |name: &str| Writer::Bridge(name.into());
    let unnamed = write_as(&mut conn, bridge(""), vec![create("a", "one")]).unwrap();
    refused(undo(&mut conn, &unnamed, bridge("")));
    let spaces = write_as(&mut conn, bridge(" \t"), vec![create("c", "three")]).unwrap();
    refused(undo(&mut conn, &spaces, bridge(" \t")));
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
    let named = write_as(&mut conn, bridge("forms"), vec![create("b", "two")]).unwrap();
    undo(&mut conn, &named, bridge("forms")).unwrap();
    assert_eq!(held(&conn, "b"), None);
}

#[test]
fn person_may_undo_any_batch() {
    let (_dir, _, mut conn) = fresh();
    for (i, writer) in [
        Writer::Person,
        agent("s1"),
        Writer::Agent(None),
        Writer::Bridge("forms".into()),
        Writer::Import,
        Writer::Daemon,
    ]
    .into_iter()
    .enumerate()
    {
        let record = i.to_string();
        let batch = write_as(&mut conn, writer, vec![create(&record, "x")]).unwrap();
        undo(&mut conn, &batch, Writer::Person).unwrap();
        assert_eq!(held(&conn, &record), None);
    }
}

#[test]
fn an_undo_batch_cannot_be_undone() {
    let (_dir, _, mut conn) = fresh();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    let undone = undo(&mut conn, &batch, Writer::Person).unwrap();
    refused(undo(&mut conn, &undone, Writer::Person));
    assert_eq!(held(&conn, "a"), None);
    assert_eq!(count(&conn, "batches"), 2);
}

#[test]
fn undo_of_another_kinds_batch_is_refused() {
    let (_dir, _, mut conn) = fresh();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    conn.execute("UPDATE changes SET record_kind = 'other'", [])
        .unwrap();
    let mut applier = Records::default();
    let result = records::undo(&mut conn, &mut applier, NOW, &batch, Writer::Person);
    assert!(refused(result).contains("other"));
    assert!(applier.applied.is_empty());
    assert_eq!(count(&conn, "batches"), 1);
}

#[test]
fn a_refusal_from_check_stops_an_undo() {
    let (_dir, _, mut conn) = fresh();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    let mut applier = Records {
        refuse_check: true,
        ..Records::default()
    };
    let result = records::undo(&mut conn, &mut applier, NOW, &batch, Writer::Person);
    assert_eq!(refused(result), "check says no");
    assert_eq!(count(&conn, "batches"), 1);
    assert_eq!(count(&conn, "changes"), 1);
    assert_eq!(held(&conn, "a"), Some((1, "one".into())));
}

#[test]
fn apply_is_told_its_batch_and_the_batch_undone() {
    let (_dir, _, mut conn) = fresh();
    let mut applier = Records::default();
    let made = records::write(&mut conn, &mut applier, NOW, Writer::Person, "x", |_| {
        Ok(vec![create("a", "one")])
    })
    .unwrap();
    let undone = records::undo(&mut conn, &mut applier, NOW, &made, Writer::Person).unwrap();
    let [(first, _), (second, inverse)] = &applier.applied[..] else {
        panic!("{:?}", applier.applied);
    };
    assert_eq!((&first.id, &first.undoes), (&made, &None));
    assert_eq!((&second.id, &second.undoes), (&undone, &Some(made.clone())));
    // The door names the version an inverse is made against.
    assert_eq!(inverse.expect_version, Some(1));
}

#[test]
fn undo_of_a_batch_with_no_changes_is_refused() {
    let (_dir, _, mut conn) = fresh();
    conn.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label)
         VALUES ('empty', 1, 'person', '', 0, 'x')",
        [],
    )
    .unwrap();
    let why = refused(undo(&mut conn, &BatchId("empty".into()), Writer::Person));
    assert_eq!(why, "batch empty has no changes to undo");
    assert_eq!(count(&conn, "batches"), 1);
}

#[test]
fn an_inverse_of_another_record_or_kind_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("b", "two")]).unwrap();
    let batch = write(&mut conn, vec![create("a", "one")]).unwrap();
    for elsewhere in [("fixture", "b"), ("other", "a")] {
        let mut applier = Records {
            invert_to: Some(elsewhere),
            ..Records::default()
        };
        let result = records::undo(&mut conn, &mut applier, NOW, &batch, Writer::Person);
        let why = refused(result);
        assert!(why.contains("the inverse of a change to a"), "{why}");
        assert!(applier.applied.is_empty(), "{elsewhere:?}");
    }
    assert_eq!(count(&conn, "batches"), 2);
    assert_eq!(count(&conn, "fixture_records"), 2);
}

/// Only a write past the door can leave a record so.
#[test]
fn undo_is_refused_when_the_record_is_not_there_or_gone_as_its_change_left_it() {
    let (_dir, _, mut conn) = fresh();
    let made = write(&mut conn, vec![create("a", "one")]).unwrap();
    conn.execute("DELETE FROM fixture_records", []).unwrap();
    let why = refused(undo(&mut conn, &made, Writer::Person));
    assert_eq!(why, format!("a is gone, which batch {} left there", made.0));
    assert_eq!(held(&conn, "a"), None);

    write(&mut conn, vec![create("b", "two")]).unwrap();
    let remove = Change {
        after: None,
        ..set("b", 1, "two", "")
    };
    let removed = write(&mut conn, vec![remove]).unwrap();
    conn.execute("INSERT INTO fixture_records VALUES ('b', 7, 'new')", [])
        .unwrap();
    let why = refused(undo(&mut conn, &removed, Writer::Person));
    assert_eq!(
        why,
        format!("b is there, which batch {} removed", removed.0)
    );
    assert_eq!(held(&conn, "b"), Some((7, "new".into())));
    assert_eq!(count(&conn, "batches"), 3);

    // Left as the batch left it, the removal is taken back.
    conn.execute("DELETE FROM fixture_records", []).unwrap();
    undo(&mut conn, &removed, Writer::Person).unwrap();
    assert_eq!(held(&conn, "b"), Some((2, "two".into())));
}

fn remove(record: &str, version: i64, before: &str) -> Change {
    Change {
        verb: "remove".into(),
        after: None,
        ..set(record, version, before, "")
    }
}

/// A version is never restored: who still holds the one from before the removal is stale.
#[test]
fn a_stale_write_after_an_undone_removal_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let batch = write(
        &mut conn,
        vec![set("a", 1, "one", "two"), remove("a", 2, "two")],
    )
    .unwrap();
    undo(&mut conn, &batch, Writer::Person).unwrap();
    // Put back above 2, then its first change taken back.
    assert_eq!(held(&conn, "a"), Some((4, "one".into())));
    for old in [1, 2, 3] {
        let err = write(&mut conn, vec![set("a", old, "one", "mine")]).unwrap_err();
        assert!(
            matches!(&err, WriteError::Stale { current: Some(c), .. } if c.version == 4),
            "{old}: {err:?}"
        );
    }
}

#[test]
fn an_undo_that_puts_a_record_back_at_an_old_version_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    write(&mut conn, vec![set("a", 1, "one", "two")]).unwrap();
    let removed = write(&mut conn, vec![remove("a", 2, "two")]).unwrap();
    for old in [1, 2] {
        let mut applier = Records {
            put_back_at: Some(old),
            ..Records::default()
        };
        let result = records::undo(&mut conn, &mut applier, NOW, &removed, Writer::Person);
        let why = refused(result);
        assert!(why.contains(&format!("back at version {old}")), "{why}");
    }
    assert_eq!(held(&conn, "a"), None);
    assert_eq!(count(&conn, "batches"), 3);
}

#[test]
fn an_undo_that_leaves_a_removed_record_gone_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let removed = write(&mut conn, vec![remove("a", 1, "one")]).unwrap();
    let mut applier = Records {
        puts_nothing_back: true,
        ..Records::default()
    };
    let result = records::undo(&mut conn, &mut applier, NOW, &removed, Writer::Person);
    assert_eq!(refused(result), "a is still gone after its undo");
    assert_eq!(count(&conn, "batches"), 2);
}

#[test]
fn an_inverse_that_does_not_turn_its_change_round_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let batch = write(&mut conn, vec![set("a", 1, "one", "two")]).unwrap();
    let wrongs: [fn(&mut Change); 3] = [
        |c| c.before = Some("other".into()),
        |c| c.before = None,
        |c| c.after = None,
    ];
    for wrong in wrongs {
        let mut applier = Records {
            invert_wrong: Some(wrong),
            ..Records::default()
        };
        let result = records::undo(&mut conn, &mut applier, NOW, &batch, Writer::Person);
        let why = refused(result);
        assert!(why.contains("does not turn it round"), "{why}");
        assert!(applier.applied.is_empty());
    }
    assert_eq!(held(&conn, "a"), Some((2, "two".into())));
}

/// Each would make an undo that fails, or that removes a record the change did not make.
#[test]
fn a_change_that_undo_could_not_take_back_is_refused() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    let bad = [
        Change {
            before: Some("zero".into()),
            ..create("b", "two")
        },
        Change {
            after: None,
            ..create("b", "")
        },
        Change {
            before: None,
            ..set("a", 1, "", "two")
        },
        Change {
            before: None,
            ..remove("a", 1, "")
        },
    ];
    for change in bad {
        let mut applier = Records::default();
        let said = format!("{change:?}");
        let result = records::write(&mut conn, &mut applier, NOW, Writer::Person, "x", |_| {
            Ok(vec![change])
        });
        assert!(
            matches!(&result, Err(WriteError::Refused(why)) if why.contains("could not be undone")),
            "{said}: {result:?}"
        );
        assert!(applier.applied.is_empty(), "{said}");
    }
    assert_eq!(count(&conn, "batches"), 1);
}

#[test]
fn a_batch_with_no_id_is_refused_by_the_database() {
    let (_dir, _, conn) = fresh();
    let done = conn.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label)
         VALUES (NULL, 1, 'person', '', 0, 'x')",
        [],
    );
    let Err(rusqlite::Error::SqliteFailure(e, _)) = done else {
        panic!("{done:?}");
    };
    assert_eq!(e.extended_code, rusqlite::ffi::SQLITE_CONSTRAINT_NOTNULL);
}

#[test]
fn a_log_value_of_another_type_is_refused_by_the_database() {
    let (_dir, _, mut conn) = fresh();
    write(&mut conn, vec![create("a", "one")]).unwrap();
    for bad in ["batches SET at = 'soon'", "changes SET before = x'00'"] {
        let done = conn.execute(&format!("UPDATE {bad}"), []);
        let Err(rusqlite::Error::SqliteFailure(e, _)) = done else {
            panic!("{bad}: {done:?}");
        };
        assert_eq!(e.extended_code, rusqlite::ffi::SQLITE_CONSTRAINT_DATATYPE);
    }
}

fn undo_row(conn: &Connection, id: &str, seq: i64, undoes: &str) -> Option<i32> {
    let done = conn.execute(
        "INSERT INTO batches(id, seq, writer_kind, writer, at, label, undoes)
         VALUES (?1, ?2, 'person', '', 0, 'undo', ?3)",
        params![id, seq, undoes],
    );
    match done {
        Err(rusqlite::Error::SqliteFailure(e, _)) => Some(e.extended_code),
        done => {
            done.unwrap();
            None
        }
    }
}

#[test]
fn two_batches_that_undo_one_are_refused_by_the_database() {
    let (_dir, _, mut conn) = fresh();
    let first = write(&mut conn, vec![create("a", "one")]).unwrap();
    let second = write(&mut conn, vec![create("b", "two")]).unwrap();
    assert_eq!(undo_row(&conn, "u1", 3, &first.0), None);
    assert_eq!(
        undo_row(&conn, "u2", 4, &first.0),
        Some(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
    );
    assert_eq!(undo_row(&conn, "u2", 4, &second.0), None);
}

#[test]
fn a_batch_that_undoes_itself_is_refused_by_the_database() {
    let (_dir, _, conn) = fresh();
    assert_eq!(
        undo_row(&conn, "u", 1, "u"),
        Some(rusqlite::ffi::SQLITE_CONSTRAINT_CHECK)
    );
}

/// Two kinds that may share an id, each record kept under both.
struct TwoKinds(Records);

impl TwoKinds {
    fn keyed(change: &Change) -> Change {
        Change {
            record: format!("{}/{}", change.record_kind, change.record),
            ..change.clone()
        }
    }
}

impl Applier for TwoKinds {
    fn handles(&self, record_kind: &str) -> bool {
        ["cup", "plate"].contains(&record_kind)
    }

    fn current(
        &self,
        tx: &Transaction,
        record_kind: &str,
        record: &str,
    ) -> Result<Option<RecordState>, WriteError> {
        self.0
            .current(tx, "fixture", &format!("{record_kind}/{record}"))
    }

    fn apply(
        &mut self,
        tx: &Transaction,
        batch: &Batch,
        change: &Change,
    ) -> Result<(), WriteError> {
        self.0.apply(tx, batch, &TwoKinds::keyed(change))
    }

    fn check(&self, tx: &Transaction) -> Result<(), WriteError> {
        self.0.check(tx)
    }

    fn invert(&self, change: &Change) -> Change {
        self.0.invert(change)
    }
}

#[test]
fn records_of_two_kinds_with_one_id_are_kept_apart() {
    let (_dir, _, mut conn) = fresh();
    let mut applier = TwoKinds(Records::default());
    let of = |kind: &str, change: Change| Change {
        record_kind: kind.into(),
        ..change
    };
    let mut write = |conn: &mut Connection, changes: Vec<Change>| {
        records::write(conn, &mut applier, NOW, Writer::Person, "x", |_| {
            Ok(changes)
        })
        .unwrap()
    };
    write(
        &mut conn,
        vec![
            of("cup", create("a", "one")),
            of("cup", set("a", 1, "one", "two")),
        ],
    );
    let plate = write(&mut conn, vec![of("plate", create("a", "flat"))]);
    assert_eq!(held(&conn, "plate/a"), Some((1, "flat".into())));
    records::undo(&mut conn, &mut applier, NOW, &plate, Writer::Person).unwrap();
    assert_eq!(held(&conn, "plate/a"), None);
    assert_eq!(held(&conn, "cup/a"), Some((2, "two".into())));
}
