//! A log object over an in memory SQLite, and signed requests to it. Every call runs inside one
//! transaction that is rolled back on a store failure, as the Worker's shell runs it.

use std::cell::Cell;

use brain_relay::sql::Result;
use brain_relay::testing::SqliteSql;
use brain_relay::{Route, Sql, Then, What, handle};
use brain_wire::{Id, Listed, Method, Request, Right, SIGNATURE_HEADER, Wire, sign_request};
use ed25519_dalek::SigningKey;
use rusqlite::Connection;

pub const ORG: Id = Id([1; 16]);
pub const FOLDER: Id = Id([2; 16]);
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

pub struct Log {
    pub conn: Connection,
    pub id: Id,
    pub now: u64,
    pub team_admin: bool,
    nonce: Cell<u64>,
}

impl Log {
    pub fn new(id: Id) -> Log {
        Log {
            conn: Connection::open_in_memory().unwrap(),
            id,
            now: NOW,
            team_admin: true,
            nonce: Cell::new(0),
        }
    }

    pub fn atomically<T>(&self, f: impl FnOnce(&dyn Sql) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN").unwrap();
        let out = f(&SqliteSql(&self.conn));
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
                "INSERT INTO log VALUES(1, ?1, 1, 1, 0, zeroblob(32))",
                [self.id.hex()],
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
        self.atomically(|db| handle(db, self.now, &route, req, self.team_admin))
    }

    pub fn call(&self, n: u8, what: What, method: Method, tail: &str, body: Vec<u8>) -> Then {
        self.serve(what, &self.request(n, method, tail, body))
            .unwrap()
    }

    pub fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.conn.query_row(&sql, [], |r| r.get(0)).unwrap_or(0)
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
