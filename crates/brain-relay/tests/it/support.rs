//! A log object over an in memory SQLite, and signed requests to it. Every call runs inside one
//! transaction that is rolled back on a store failure, as the Worker's shell runs it.

use std::cell::{Cell, RefCell};

use brain_relay::sql::{Result, Row, Value};
use brain_relay::testing::SqliteSql;
use brain_relay::{Route, Sql, StoreError, Then, What, handle};
use brain_wire::{
    AccessWrite, Commit, Entry, Head, Id, Listed, Method, Request, Right, SIGNATURE_HEADER, SUITE,
    TeamKeys, Wire, sign_request,
};
use ed25519_dalek::SigningKey;
use rusqlite::Connection;

pub const ORG: Id = Id([1; 16]);
pub const FOLDER: Id = Id([2; 16]);
/// The recovery kit of a log whose test names none.
pub const KIT: u8 = 250;
pub const NOW: u64 = 1_800_000_000_000;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

pub fn public(n: u8) -> [u8; 32] {
    key(n).verifying_key().to_bytes()
}

pub fn listed(n: u8, right: Right) -> Listed {
    Listed {
        key: public(n),
        right,
        not_after: None,
    }
}

pub fn write(replaces: u64, epoch: u32, keys: &[Listed]) -> AccessWrite {
    AccessWrite {
        replaces,
        epoch,
        keys: keys.to_vec(),
    }
}

/// An `Sql` that fails on its nth write.
struct Failing<'a> {
    inner: SqliteSql<'a>,
    writes_left: &'a Cell<u32>,
}

impl Sql for Failing<'_> {
    fn exec(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        let writes = ["INSERT", "UPDATE", "DELETE"];
        if writes.iter().any(|w| sql.starts_with(w)) {
            let left = self.writes_left.get();
            if left == 0 {
                return Err(StoreError("disk".into()));
            }
            self.writes_left.set(left - 1);
        }
        self.inner.exec(sql, args)
    }
}

pub struct Log {
    pub conn: Connection,
    pub id: Id,
    pub now: u64,
    /// What the team object says before this log's first commit, for a folder.
    pub team: RefCell<Option<TeamKeys>>,
    /// How many writes succeed before the storage fails.
    pub writes_left: Cell<u32>,
    pub nonce: Cell<u64>,
    pub head: Cell<Head>,
}

impl Log {
    pub fn new(id: Id) -> Log {
        Log {
            conn: Connection::open_in_memory().unwrap(),
            id,
            now: NOW,
            team: RefCell::new(Some(TeamKeys {
                number: 0,
                version: 0,
                admins: vec![public(1)],
                recovery: public(KIT),
            })),
            writes_left: Cell::new(u32::MAX),
            nonce: Cell::new(0),
            head: Cell::new(Head::default()),
        }
    }

    pub fn atomically<T>(&self, f: impl FnOnce(&dyn Sql) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN").unwrap();
        let db = Failing {
            inner: SqliteSql(&self.conn),
            writes_left: &self.writes_left,
        };
        let out = f(&db);
        let end = if out.is_ok() { "COMMIT" } else { "ROLLBACK" };
        self.conn.execute_batch(end).unwrap();
        out
    }

    /// Writes the log as made, with this access list, as its first commit leaves it.
    pub fn seed(&self, keys: &[Listed]) {
        self.atomically(|db| brain_relay::record_blobs(db, &[]))
            .unwrap();
        self.conn
            .execute(
                "INSERT INTO log VALUES(1, ?1, ?2, 1, 1, 0, zeroblob(32))",
                [ORG.hex(), self.id.hex()],
            )
            .unwrap();
        for listed in keys {
            self.conn
                .execute(
                    "INSERT INTO access VALUES(?1, ?2, ?3)",
                    rusqlite::params![
                        listed.key,
                        listed.right.to_bytes(),
                        listed.not_after.map(|end| end as i64)
                    ],
                )
                .unwrap();
        }
    }

    /// A request signed by key `n` at the relay's time.
    pub fn request(&self, n: u8, method: Method, tail: &str, body: Vec<u8>) -> Request {
        self.nonce.set(self.nonce.get() + 1);
        let mut nonce = [n; 16];
        nonce[..8].copy_from_slice(&self.nonce.get().to_be_bytes());
        let mut req = Request {
            method,
            path: format!("/v1/o/{}/l/{}{tail}", ORG.hex(), self.id.hex()),
            headers: Vec::new(),
            body,
        };
        let signature = sign_request(&key(n), &req, self.now, nonce);
        req.headers.push((SIGNATURE_HEADER.into(), signature));
        req
    }

    pub fn serve(&self, what: What, req: &Request) -> Result<Then> {
        let route = Route {
            org: ORG,
            log: self.id,
            what,
        };
        let team = self.team.borrow();
        self.atomically(|db| handle(db, self.now, &route, req, team.as_ref()))
    }

    pub fn call(&self, n: u8, what: What, method: Method, tail: &str, body: Vec<u8>) -> Then {
        self.serve(what, &self.request(n, method, tail, body))
            .unwrap()
    }

    /// An entry signed by `author` that follows `head`.
    pub fn entry(&self, author: u8, epoch: u32, head: Head, payload: &[u8]) -> Entry {
        let mut entry = Entry {
            suite: SUITE,
            org: ORG,
            log: self.id,
            seq: head.seq + 1,
            prev: head.hash,
            epoch,
            author: public(author),
            blobs: Vec::new(),
            payload: payload.to_vec(),
            signature: [0; 64],
        };
        entry.sign(&key(author));
        entry
    }

    /// `count` entries by `author` that follow the head last accepted.
    pub fn entries(&self, author: u8, epoch: u32, count: usize) -> Vec<Entry> {
        let mut head = self.head.get();
        (0..count)
            .map(|_| {
                let entry = self.entry(author, epoch, head, b"sealed");
                head.extend(&entry).unwrap();
                entry
            })
            .collect()
    }

    /// Posts a commit signed by `n` and, when it is taken, follows the head.
    pub fn commit(&self, n: u8, entries: Vec<Entry>, access: Option<AccessWrite>) -> u16 {
        let body = Commit {
            entries: entries.clone(),
            access,
        }
        .to_bytes();
        let then = self.call(n, What::PostEntries, Method::Post, "/entries", body);
        let status = status(&then);
        if status == 200 {
            for entry in entries {
                let mut head = self.head.get();
                if head.extend(&entry).is_ok() {
                    self.head.set(head);
                }
            }
        }
        status
    }

    /// `Removed` after entry `until_seq`, with that entry's hash: the one held, or the one
    /// `entries(1, 1, ..)` will write there.
    pub fn removed(&self, until_seq: u64) -> Right {
        let held: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT bytes FROM entries WHERE seq = ?1",
                [until_seq as i64],
                |row| row.get(0),
            )
            .ok();
        let ahead = until_seq.saturating_sub(self.head.get().seq) as usize;
        let hash = match held {
            Some(bytes) => Entry::from_bytes(&bytes).unwrap().hash(),
            None => self
                .entries(1, 1, ahead)
                .last()
                .map_or([0; 32], Entry::hash),
        };
        Right::Removed { until_seq, hash }
    }

    /// The first commit: one entry by `admin` and the list it makes, with a recovery kit.
    pub fn make(&self, admin: u8, others: &[Listed]) {
        let mut keys = vec![listed(admin, Right::Admin)];
        keys.extend_from_slice(others);
        let kit = keys
            .iter()
            .find(|l| l.right == Right::Recover)
            .map(|l| l.key);
        if kit.is_none() {
            keys.push(listed(KIT, Right::Recover));
        }
        if let Some(team) = self.team.borrow_mut().as_mut() {
            team.recovery = kit.unwrap_or(public(KIT));
        }
        let entries = self.entries(admin, 1, 1);
        assert_eq!(self.commit(admin, entries, Some(write(0, 1, &keys))), 200);
    }

    pub fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.conn.query_row(&sql, [], |r| r.get(0)).unwrap_or(0)
    }

    /// Every row of every table, to see that nothing changed.
    pub fn rows(&self) -> i64 {
        [
            "log", "entries", "access", "blobs", "nonces", "removed", "outbox", "cut", "seen",
            "readers", "refused", "receipts", "joins", "owners", "lowered", "recovery", "spent",
            "room", "size", "arrivals",
        ]
        .iter()
        .map(|t| self.count(t))
        .sum()
    }
}

pub fn status(then: &Then) -> u16 {
    match then {
        Then::Reply(reply) => reply.status,
        _ => 200,
    }
}

pub fn body(then: Then) -> Vec<u8> {
    match then {
        Then::Reply(reply) => reply.body,
        other => panic!("no reply: {other:?}"),
    }
}
