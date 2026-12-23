//! An object an older relay made, met by this one.

use std::cell::Cell;

use brain_relay::sql::{Result, Row, Value};
use brain_relay::testing::SqliteSql;
use brain_relay::{Sql, StoreError, What, cut, pending, record_blobs, take_report};
use brain_wire::{Arrival, Arrivals, Cut, Head, JoinRequest, Joins, Method, Report, Right, Wire};
use rusqlite::Connection;

use crate::support::{FOLDER, Log, NOW, ORG, body, listed, public, status, write};

const ADMIN: u8 = 1;
const JOINER: u8 = 7;

/// What no relay has changed since the first.
const SINCE_THE_FIRST: [&str; 6] = [
    "CREATE TABLE entries(seq INTEGER PRIMARY KEY, bytes BLOB NOT NULL)",
    "CREATE TABLE access(key BLOB PRIMARY KEY, rights BLOB NOT NULL, not_after INTEGER)",
    "CREATE TABLE blobs(id BLOB PRIMARY KEY)",
    "CREATE TABLE nonces(nonce BLOB PRIMARY KEY, at INTEGER NOT NULL)",
    "CREATE TABLE cut(key BLOB PRIMARY KEY, head_seq INTEGER NOT NULL, \
     version INTEGER NOT NULL, restored INTEGER NOT NULL, at INTEGER NOT NULL)",
    "CREATE TABLE outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, \
     dest TEXT NOT NULL, body BLOB NOT NULL)",
];

/// The first relay's keys may be null, its `log` may hold two rows, and names no organisation.
const FIRST: [&str; 5] = [
    "CREATE TABLE log(one INTEGER PRIMARY KEY, id TEXT NOT NULL, \
     epoch INTEGER NOT NULL, access_version INTEGER NOT NULL, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL)",
    "CREATE TABLE removed(key BLOB, until_seq INTEGER, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE refused(key BLOB, until_seq INTEGER, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE seen(log TEXT PRIMARY KEY, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL, access_version INTEGER NOT NULL)",
    "CREATE TABLE readers(log TEXT, key BLOB, rights BLOB NOT NULL, \
     not_after INTEGER, PRIMARY KEY(log, key))",
];

const NO_ORG: &str = "CREATE TABLE log(one INTEGER PRIMARY KEY CHECK(one = 1), id TEXT NOT NULL, \
     epoch INTEGER NOT NULL, access_version INTEGER NOT NULL, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL)";

const WITH_ORG: &str = "CREATE TABLE log(one INTEGER PRIMARY KEY CHECK(one = 1), \
     org TEXT NOT NULL, id TEXT NOT NULL, \
     epoch INTEGER NOT NULL, access_version INTEGER NOT NULL, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL)";

const STRICT: [&str; 4] = [
    "CREATE TABLE removed(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE refused(key BLOB NOT NULL, until_seq INTEGER NOT NULL, at INTEGER NOT NULL, \
     PRIMARY KEY(key, until_seq))",
    "CREATE TABLE seen(log TEXT NOT NULL PRIMARY KEY, head_seq INTEGER NOT NULL, \
     head_hash BLOB NOT NULL, access_version INTEGER NOT NULL)",
    "CREATE TABLE readers(log TEXT NOT NULL, key BLOB NOT NULL, rights BLOB NOT NULL, \
     not_after INTEGER, PRIMARY KEY(log, key))",
];

const READERS_KEY: &str = "CREATE INDEX readers_key ON readers(key)";

/// Made before the join routes by one older relay, and by no other.
const RECEIPTS: &str =
    "CREATE TABLE receipts(key BLOB PRIMARY KEY, arrived INTEGER NOT NULL, body BLOB NOT NULL)";

/// Every shape an object was made in before this one, oldest first.
fn shapes() -> Vec<(&'static str, Vec<&'static str>)> {
    let with = |rest: &[&'static str]| [&SINCE_THE_FIRST[..], rest].concat();
    let strict = |rest: &[&'static str]| with(&[&STRICT[..], rest].concat());
    vec![
        ("the first", with(&FIRST)),
        ("strict keys", strict(&[NO_ORG])),
        ("no joins", strict(&[WITH_ORG, READERS_KEY])),
        ("receipts", strict(&[WITH_ORG, READERS_KEY, RECEIPTS])),
    ]
}

/// A team log with a row in every table an older relay wrote.
fn team() -> Log {
    let log = Log::new(ORG);
    log.make(ADMIN, &[listed(2, Right::Write), listed(3, Right::Read)]);
    let folder = Report {
        log: FOLDER,
        head: Head {
            seq: 4,
            hash: [4; 32],
        },
        access_version: 1,
        readers: vec![listed(2, Right::Write), listed(3, Right::Read)],
    };
    log.atomically(|db| take_report(db, &folder)).unwrap();
    let keys = [
        listed(ADMIN, Right::Admin),
        listed(2, log.removed(1)),
        listed(3, Right::Read),
    ];
    let entries = log.entries(ADMIN, 1, 1);
    assert_eq!(log.commit(ADMIN, entries, Some(write(1, 2, &keys))), 200);
    let order = Cut {
        key: public(9),
        restore: false,
        version: 1,
    };
    log.atomically(|db| cut(db, NOW, &order)).unwrap();
    log.atomically(|db| record_blobs(db, &[[8; 32]])).unwrap();
    let refused = "INSERT INTO refused VALUES(zeroblob(32), 1, 5)";
    log.conn.execute(refused, []).unwrap();
    log
}

/// An object made in `shape`, holding what `from` holds as far as the shape has room for it.
fn made_in(shape: &[&str], from: &Log) -> Log {
    let old = Log::new(ORG);
    old.head.set(from.head.get());
    // Its nonces are held too, so the next is a new one.
    old.nonce.set(from.nonce.get());
    for sql in shape {
        old.conn.execute(sql, []).unwrap();
    }
    for (table, _) in schema(&old.conn) {
        let (names, _) = rows(&old.conn, &table);
        // An index has no rows, and `team` holds no receipt.
        if names.is_empty() || table == "receipts" {
            continue;
        }
        let marks = vec!["?"; names.len()].join(", ");
        let names = names.join(", ");
        let sql = format!("INSERT INTO {table}({names}) VALUES({marks})");
        let held = SqliteSql(&from.conn)
            .exec(&format!("SELECT {names} FROM {table}"), &[])
            .unwrap();
        assert!(!held.is_empty(), "{table} is tested with a row");
        for row in held {
            SqliteSql(&old.conn).exec(&sql, &row).unwrap();
        }
    }
    old
}

/// What the object is made of: each table and index and the text that makes it.
fn schema(conn: &Connection) -> Vec<(String, String)> {
    let sql = "SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL \
               AND name NOT LIKE 'sqlite_%' ORDER BY name";
    let mut found = conn.prepare(sql).unwrap();
    let found = found.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
    found.unwrap().map(|row| row.unwrap()).collect()
}

/// The columns and the rows of `table`; no columns for an index.
fn rows(conn: &Connection, table: &str) -> (Vec<String>, Vec<Row>) {
    let sql = "SELECT name FROM pragma_table_info(?1)";
    let mut names = conn.prepare(sql).unwrap();
    let names = names.query_map([table], |r| r.get(0)).unwrap();
    let names: Vec<String> = names.map(|name| name.unwrap()).collect();
    let held = match names.is_empty() {
        true => Vec::new(),
        false => SqliteSql(conn)
            .exec(&format!("SELECT * FROM {table} ORDER BY 1, 2"), &[])
            .or_else(|_| SqliteSql(conn).exec(&format!("SELECT * FROM {table} ORDER BY 1"), &[]))
            .unwrap(),
    };
    (names, held)
}

/// Everything the object holds.
fn all(conn: &Connection) -> Vec<(String, String, Vec<Row>)> {
    let each = |(name, sql): (String, String)| {
        let held = rows(conn, &name).1;
        (name, sql, held)
    };
    schema(conn).into_iter().map(each).collect()
}

/// Without what each key sent today and when entries arrived, which no older relay counted.
fn current(log: &Log) -> Vec<(String, String, Vec<Row>)> {
    let mut all = all(&log.conn);
    all.iter_mut()
        .filter(|(name, ..)| name == "spent" || name == "arrivals")
        .for_each(|(_, _, held)| held.clear());
    all
}

fn list(log: &Log) -> usize {
    let then = log.call(ADMIN, What::GetJoinList, Method::Get, "/join", Vec::new());
    assert_eq!(status(&then), 200);
    Joins::from_bytes(&body(then)).unwrap().open.len()
}

#[test]
fn a_team_made_by_an_older_relay_takes_a_join() {
    for (shape, sql) in shapes() {
        let log = made_in(&sql, &team());
        let request = JoinRequest {
            commitment: [3; 32],
            reply: vec![4; 1216],
        };
        let request = log.request(JOINER, Method::Post, "/join", request.to_bytes());

        let opened = log.serve(What::PostJoin, &request);

        assert_eq!(opened.map(|then| status(&then)), Ok(200), "{shape}");
        assert_eq!(list(&log), 1, "{shape}");
        let entries = log.entries(ADMIN, 2, 1);
        assert_eq!(log.commit(ADMIN, entries, None), 200, "{shape}");
    }
}

#[test]
fn an_older_object_becomes_what_a_new_one_is_once_and_keeps_every_row() {
    let team = team();
    for (shape, sql) in shapes() {
        let log = made_in(&sql, &team);
        if shape == "receipts" {
            let kept = "INSERT INTO receipts VALUES(zeroblob(32), 6, x'06')";
            log.conn.execute(kept, []).unwrap();
        }

        // A read that writes nothing of its own is enough.
        log.atomically(pending).unwrap();

        // Kept, and counted among what the object holds.
        let gone = log.conn.execute("DELETE FROM receipts", []).unwrap();
        assert_eq!(gone, usize::from(shape == "receipts"));
        assert_eq!(current(&log), current(&team), "{shape}");
        let version = |log: &Log| -> i64 {
            let sql = "PRAGMA schema_version";
            log.conn.query_row(sql, [], |r| r.get(0)).unwrap()
        };
        let (before, held) = (version(&log), all(&log.conn));
        log.atomically(pending).unwrap();
        assert_eq!((version(&log), all(&log.conn)), (before, held), "{shape}");
    }
}

/// Time 0 is before any the relay kept, so that no entry of then passes for a new one.
#[test]
fn entries_an_older_relay_took_have_a_time_before_all_others() {
    for (shape, sql) in shapes() {
        let log = made_in(&sql, &team());
        let told = |after| {
            let path = format!("/arrivals?after={after}");
            let then = log.call(ADMIN, What::GetArrivals, Method::Get, &path, Vec::new());
            Arrivals::from_bytes(&body(then)).unwrap().arrivals
        };
        let head = log.head.get().seq;
        let arrival = |first, last, at_ms| Arrival { first, last, at_ms };
        assert_eq!(told(0), [arrival(1, head, 0)], "{shape}");
        let entries = log.entries(ADMIN, 2, 1);
        let keys = [listed(ADMIN, Right::Admin), listed(4, Right::Read)];
        assert_eq!(log.commit(ADMIN, entries, Some(write(2, 2, &keys))), 200);
        assert_eq!(told(head), [arrival(head + 1, head + 1, NOW)], "{shape}");
    }
}

/// An older relay could make the tables for a request it then refused.
#[test]
fn an_older_object_with_no_log_in_it_still_takes_a_first_commit() {
    for (shape, sql) in shapes() {
        let log = Log::new(ORG);
        for sql in sql {
            log.conn.execute(sql, []).unwrap();
        }
        log.make(ADMIN, &[]);
        assert_eq!(list(&log), 0, "{shape}");
    }
}

/// Fails at the statement after `left` more.
struct Stops<'a> {
    inner: SqliteSql<'a>,
    left: Cell<usize>,
}

impl Sql for Stops<'_> {
    fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        let Some(left) = self.left.get().checked_sub(1) else {
            return Err(StoreError("disk".into()));
        };
        self.left.set(left);
        self.inner.exec(sql, args)
    }
}

#[test]
fn a_request_that_dies_at_any_statement_leaves_an_older_object_as_it_was() {
    let team = team();
    for (shape, sql) in shapes() {
        let log = made_in(&sql, &team);
        let before = all(&log.conn);
        let mut died = 0;
        loop {
            let done = log.atomically(|_| {
                let db = Stops {
                    inner: SqliteSql(&log.conn),
                    left: Cell::new(died),
                };
                pending(&db)
            });
            if done.is_ok() {
                break;
            }
            assert_eq!(all(&log.conn), before, "{shape}, statement {died}");
            died += 1;
        }
        assert!(died > 2, "{shape}: it died part way too");
        assert_eq!(current(&log), current(&team), "{shape}");
    }
}
