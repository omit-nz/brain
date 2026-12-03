//! omit's relay on a loopback address: the real `brain_relay::handle` over SQLite, behind the
//! HTTP the client speaks. Nothing of the relay is mocked; only its host and its clock are. A test
//! can also rewrite what the relay answers, to be a relay that lies, and read every request it saw.

use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use brain_log::{
    Entry, Key, MEMBERSHIP, Members, Membership, NOTE, Op, Ticket, WorkspaceId, request, ticket,
};
use brain_platform::clock::Clock;
use brain_relay::{Param, Request, Sql, handle};
use brain_sync::relay::{Relay, RelayError};
use ed25519_dalek::SigningKey;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::support::{read_http, write_http};

pub const T0: u64 = 1_800_000_000_000;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

pub fn pk(k: &SigningKey) -> Key {
    Key(k.verifying_key().to_bytes())
}

/// The time every party reads, moved by the test.
pub struct Wall(AtomicU64);

impl Wall {
    pub fn new() -> Arc<Wall> {
        Arc::new(Wall(AtomicU64::new(T0)))
    }

    pub fn advance_secs(&self, secs: u64) {
        self.0.fetch_add(secs * 1000, Ordering::SeqCst);
    }
}

impl Clock for Wall {
    fn now(&self) -> Timestamp {
        Timestamp::from_millisecond(self.0.load(Ordering::SeqCst) as i64).unwrap()
    }

    fn today(&self) -> Date {
        self.now().to_zoned(TimeZone::UTC).date()
    }
}

struct Db(rusqlite::Connection);

impl Sql for Db {
    fn run(&self, sql: &str, params: &[Param]) -> anyhow::Result<Vec<Vec<Param>>> {
        use rusqlite::types::{Value, ValueRef};
        let mut stmt = self.0.prepare(sql)?;
        let n = stmt.column_count();
        let values = params.iter().map(|p| match p {
            Param::Text(t) => Value::Text(t.clone()),
            Param::Int(i) => Value::Integer(*i),
            Param::Blob(b) => Value::Blob(b.clone()),
            Param::Null => Value::Null,
        });
        let mut rows = stmt.query(rusqlite::params_from_iter(values))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(
                (0..n)
                    .map(|i| match row.get_ref(i).unwrap() {
                        ValueRef::Integer(v) => Param::Int(v),
                        ValueRef::Text(t) => Param::Text(String::from_utf8_lossy(t).into()),
                        ValueRef::Blob(b) => Param::Blob(b.to_vec()),
                        _ => Param::Null,
                    })
                    .collect(),
            );
        }
        Ok(out)
    }
}

/// One request the relay saw: who signed it, where it went and what it carried.
#[derive(Debug, Clone)]
pub struct Seen {
    pub who: Key,
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}

/// Replaces an answer: given the method, the path and the answer's body, the body to send
/// instead, or `None` to leave it.
pub type Rewrite = Box<dyn FnMut(&str, &str, &[u8]) -> Option<Vec<u8>> + Send>;

pub struct Space {
    pub url: String,
    pub wall: Arc<Wall>,
    pub ticket_key: SigningKey,
    seen: Arc<Mutex<Vec<Seen>>>,
    rewrite: Arc<Mutex<Option<Rewrite>>>,
}

impl Space {
    pub fn start() -> Space {
        let wall = Wall::new();
        let ticket_key = key(200);
        let trusted = ticket_key.verifying_key();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let rewrite: Arc<Mutex<Option<Rewrite>>> = Arc::new(Mutex::new(None));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (w, log, hook) = (wall.clone(), seen.clone(), rewrite.clone());
        std::thread::spawn(move || {
            let db = Db(rusqlite::Connection::open_in_memory().unwrap());
            for mut stream in listener.incoming().flatten() {
                let raw = read_http(&mut stream);
                let auth = raw.header("brain-auth");
                let ticket = raw.header("brain-ticket");
                let recovery = raw.header("brain-recovery");
                let who = request::verify(
                    &auth,
                    &raw.method,
                    &raw.path,
                    &raw.body,
                    w.now().as_millisecond() as u64,
                )
                .unwrap_or(Key([0; 32]));
                log.lock().unwrap().push(Seen {
                    who,
                    method: raw.method.clone(),
                    path: raw.path.clone(),
                    body: raw.body.clone(),
                });
                let reply = handle(
                    &db,
                    &Request {
                        method: &raw.method,
                        path_and_query: &raw.path,
                        ticket: &ticket,
                        auth: &auth,
                        recovery: (!recovery.is_empty()).then_some(recovery.as_str()),
                        body: &raw.body,
                    },
                    w.now(),
                    &trusted,
                );
                let mut body = reply.body;
                if let Some(f) = hook.lock().unwrap().as_mut()
                    && let Some(b) = f(&raw.method, &raw.path, &body)
                {
                    body = b;
                }
                write_http(&mut stream, reply.status, &body);
            }
        });
        Space {
            url,
            wall,
            ticket_key,
            seen,
            rewrite,
        }
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// From now on, what the relay answers goes through `f` first.
    pub fn lie(&self, f: Rewrite) {
        *self.rewrite.lock().unwrap() = Some(f);
    }

    pub fn ticket_for(&self, ws: WorkspaceId, who: &SigningKey, expires: u64) -> String {
        ticket::sign(
            &self.ticket_key,
            &Ticket {
                workspace: ws,
                computer: pk(who),
                max_bytes: 200 << 20,
                max_computers: 5,
                expires,
            },
        )
    }

    /// A client for `who` in the space `ws`, with a ticket that is good for a long time.
    pub fn relay(&self, ws: WorkspaceId, who: &SigningKey) -> Relay {
        self.relay_on(ws, who, self.wall.clone())
    }

    pub fn relay_on(&self, ws: WorkspaceId, who: &SigningKey, clock: Arc<dyn Clock>) -> Relay {
        let expires = T0 / 1000 + 90 * 86_400;
        Relay::new(
            &self.url,
            ws,
            self.ticket_for(ws, who, expires),
            who.clone(),
            clock,
        )
    }

    /// A new space with one computer, `a`, its genesis stored on the relay.
    pub fn found(&self, a: SigningKey, recovery: &SigningKey) -> Founded {
        let rec = Membership {
            op: Op::Genesis {
                computer: pk(&a),
                recovery: pk(recovery),
            },
            prev_membership: [0; 32],
            sealed: Vec::new(),
        };
        let mut genesis = Entry {
            version: 1,
            workspace: WorkspaceId([0; 16]),
            author: pk(&a),
            seq: 1,
            prev: [0; 32],
            clock: T0,
            epoch: 0,
            kind: MEMBERSHIP,
            nonce: [0; 24],
            payload: rec.to_bytes(),
            signature: [0; 64],
        };
        genesis.sign(&a);
        let (ws, members) = Members::from_genesis(&genesis).unwrap();
        self.relay(ws, &a).create(&genesis).unwrap();
        Founded {
            ws,
            a,
            members,
            seq: 1,
            prev: genesis.hash(),
        }
    }
}

/// A space and the log of its first computer, which lists the others.
pub struct Founded {
    pub ws: WorkspaceId,
    pub a: SigningKey,
    members: Members,
    seq: u64,
    prev: [u8; 32],
}

impl Founded {
    pub fn relay(&self, space: &Space) -> Relay {
        space.relay(self.ws, &self.a)
    }

    /// The same space seen by another listed computer, with a log of its own that is still empty.
    pub fn as_author(&self, key: SigningKey) -> Founded {
        Founded {
            ws: self.ws,
            a: key,
            members: self.members.clone(),
            seq: 0,
            prev: [0; 32],
        }
    }

    pub fn listed(&self, k: &Key) -> bool {
        self.members.is_listed(k)
    }

    /// `a` adds `new` to the space.
    pub fn add(&mut self, space: &Space, new: Key) -> Result<(), RelayError> {
        let rec = Membership {
            op: Op::Add { computer: new },
            prev_membership: self.members.head(),
            sealed: Vec::new(),
        };
        let e = self.append(space, MEMBERSHIP, self.members.epoch(), rec.to_bytes())?;
        self.members.apply(&e).unwrap();
        Ok(())
    }

    /// `a` removes `victim`, which wrote up to `last_seq`.
    pub fn remove(&mut self, space: &Space, victim: Key, last_seq: u64) -> Result<(), RelayError> {
        let rec = Membership {
            op: Op::Remove {
                author: victim,
                last_seq,
            },
            prev_membership: self.members.head(),
            sealed: Vec::new(),
        };
        let e = self.append(space, MEMBERSHIP, self.members.epoch() + 1, rec.to_bytes())?;
        self.members.apply(&e).unwrap();
        Ok(())
    }

    /// `a` writes a note entry holding `payload`, which the relay cannot read anyway.
    pub fn note(&mut self, space: &Space, payload: Vec<u8>) -> Result<Entry, RelayError> {
        self.append(space, NOTE, self.members.epoch(), payload)
    }

    fn append(
        &mut self,
        space: &Space,
        kind: u16,
        epoch: u32,
        payload: Vec<u8>,
    ) -> Result<Entry, RelayError> {
        let mut e = Entry {
            version: 1,
            workspace: self.ws,
            author: pk(&self.a),
            seq: self.seq + 1,
            prev: self.prev,
            clock: space.wall.now().as_millisecond() as u64,
            epoch,
            kind,
            nonce: [9; 24],
            payload,
            signature: [0; 64],
        };
        e.sign(&self.a);
        self.relay(space).post_entries(std::slice::from_ref(&e))?;
        (self.seq, self.prev) = (e.seq, e.hash());
        Ok(e)
    }
}
