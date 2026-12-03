//! A relay on SQLite, with the keys, tickets, signed requests and logs a test needs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::{
    Entry, Key, MEMBERSHIP, Members, Membership, NOTE, Op, Ticket, WorkspaceId, request, ticket,
};
use brain_relay::{Param, Request, Response, Sql, handle};
use ed25519_dalek::SigningKey;
use serde_json::Value;

pub const T0: u64 = 1_800_000_000_000;

pub fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

pub fn pk(k: &SigningKey) -> Key {
    Key(k.verifying_key().to_bytes())
}

pub struct Db(rusqlite::Connection);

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

pub struct Call {
    pub who: SigningKey,
    pub method: &'static str,
    pub suffix: String,
    pub body: Vec<u8>,
    pub recovery: Option<SigningKey>,
    pub ticket: Option<String>,
    pub auth: Option<String>,
    pub skew_ms: i64,
}

impl Call {
    pub fn new(who: &SigningKey, method: &'static str, suffix: &str) -> Call {
        Call {
            who: who.clone(),
            method,
            suffix: suffix.into(),
            body: Vec::new(),
            recovery: None,
            ticket: None,
            auth: None,
            skew_ms: 0,
        }
    }

    pub fn body(mut self, b: Vec<u8>) -> Call {
        self.body = b;
        self
    }

    pub fn recovery(mut self, k: &SigningKey) -> Call {
        self.recovery = Some(k.clone());
        self
    }

    pub fn ticket(mut self, t: &str) -> Call {
        self.ticket = Some(t.into());
        self
    }

    pub fn auth(mut self, a: &str) -> Call {
        self.auth = Some(a.into());
        self
    }

    pub fn skew(mut self, ms: i64) -> Call {
        self.skew_ms = ms;
        self
    }
}

pub struct W {
    pub db: Db,
    pub ticket_key: SigningKey,
    pub now: Cell<u64>,
    pub ws: WorkspaceId,
    pub a: SigningKey,
    pub recovery: SigningKey,
    pub genesis: Entry,
    pub members: RefCell<Members>,
    pub max_bytes: Cell<u64>,
    pub max_computers: Cell<u16>,
    chains: RefCell<HashMap<Key, (u64, [u8; 32])>>,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl W {
    /// A relay that has seen nothing, with the genesis a test may send.
    pub fn new() -> W {
        let a = key(1);
        let recovery = key(100);
        let rec = Membership {
            op: Op::Genesis {
                computer: pk(&a),
                recovery: pk(&recovery),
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
        let mut chains = HashMap::new();
        chains.insert(pk(&a), (1, genesis.hash()));
        W {
            db: Db(rusqlite::Connection::open_in_memory().unwrap()),
            ticket_key: key(200),
            now: Cell::new(T0),
            ws,
            a,
            recovery,
            genesis,
            members: RefCell::new(members),
            max_bytes: Cell::new(200 << 20),
            max_computers: Cell::new(3),
            chains: RefCell::new(chains),
        }
    }

    /// A relay holding the genesis.
    pub fn started() -> W {
        let w = W::new();
        let r = w.send(Call::new(&w.a, "PUT", "").body(w.genesis.to_bytes()));
        assert_eq!(r.status, 200, "{}", text(&r));
        w
    }

    pub fn id_hex(&self) -> String {
        hex(&self.ws.0)
    }

    pub fn ticket_for(&self, ws: WorkspaceId, who: &SigningKey) -> String {
        ticket::sign(
            &self.ticket_key,
            &Ticket {
                workspace: ws,
                computer: pk(who),
                max_bytes: self.max_bytes.get(),
                max_computers: self.max_computers.get(),
                expires: self.now.get() / 1000 + 90 * 86_400,
            },
        )
    }

    pub fn send(&self, c: Call) -> Response {
        self.send_to(&self.id_hex(), c)
    }

    pub fn send_to(&self, id: &str, c: Call) -> Response {
        let path = format!("/v1/w/{id}{}", c.suffix);
        let at = (self.now.get() as i64 + c.skew_ms) as u64;
        let ticket = c.ticket.clone().unwrap_or_else(|| {
            let ws = unhex_id(id);
            self.ticket_for(ws, &c.who)
        });
        let auth = c
            .auth
            .clone()
            .unwrap_or_else(|| request::sign(&c.who, c.method, &path, &c.body, at));
        let recovery = c
            .recovery
            .as_ref()
            .map(|r| request::sign_recovery(r, c.method, &path, &c.body, at));
        handle(
            &self.db,
            &Request {
                method: c.method,
                path_and_query: &path,
                ticket: &ticket,
                auth: &auth,
                recovery: recovery.as_deref(),
                body: &c.body,
            },
            jiff::Timestamp::from_millisecond(self.now.get() as i64).unwrap(),
            &self.ticket_key.verifying_key(),
        )
    }

    /// A request the account service makes, signed with the ticket key.
    pub fn admin(&self, method: &'static str, suffix: &str) -> Response {
        self.admin_with(&self.ticket_key, method, suffix)
    }

    pub fn admin_with(&self, signer: &SigningKey, method: &'static str, suffix: &str) -> Response {
        let path = format!("/v1/w/{}{suffix}", self.id_hex());
        let auth = request::sign_admin(signer, method, &path, b"", self.now.get());
        handle(
            &self.db,
            &Request {
                method,
                path_and_query: &path,
                ticket: "",
                auth: &auth,
                recovery: None,
                body: b"",
            },
            jiff::Timestamp::from_millisecond(self.now.get() as i64).unwrap(),
            &self.ticket_key.verifying_key(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn entry_at(
        &self,
        who: &SigningKey,
        seq: u64,
        prev: [u8; 32],
        kind: u16,
        epoch: u32,
        payload: Vec<u8>,
        clock: u64,
    ) -> Entry {
        let mut e = Entry {
            version: 1,
            workspace: self.ws,
            author: pk(who),
            seq,
            prev,
            clock,
            epoch,
            kind,
            nonce: [9; 24],
            payload,
            signature: [0; 64],
        };
        e.sign(who);
        e
    }

    /// The author's next entry on its own chain, as the relay would take it.
    pub fn entry(&self, who: &SigningKey, kind: u16, epoch: u32, payload: Vec<u8>) -> Entry {
        let k = pk(who);
        let (seq, prev) = self
            .chains
            .borrow()
            .get(&k)
            .copied()
            .unwrap_or((0, [0; 32]));
        let e = self.entry_at(who, seq + 1, prev, kind, epoch, payload, self.now.get());
        self.chains.borrow_mut().insert(k, (seq + 1, e.hash()));
        e
    }

    pub fn note(&self, who: &SigningKey, len: usize) -> Entry {
        let epoch = self.members.borrow().epoch();
        self.entry(who, NOTE, epoch, vec![7; len])
    }

    pub fn head_seq(&self, who: &SigningKey) -> u64 {
        self.chains.borrow().get(&pk(who)).map_or(0, |c| c.0)
    }

    pub fn chain_hash(&self, who: &SigningKey) -> [u8; 32] {
        self.chains.borrow().get(&pk(who)).map_or([0; 32], |c| c.1)
    }

    pub fn body_of(entries: &[Entry]) -> Vec<u8> {
        let list: Vec<String> = entries.iter().map(|e| B64.encode(e.to_bytes())).collect();
        serde_json::to_vec(&serde_json::json!({ "entries": list })).unwrap()
    }

    pub fn post(&self, who: &SigningKey, entries: &[Entry]) -> Response {
        self.send(Call::new(who, "POST", "/entries").body(W::body_of(entries)))
    }

    pub fn get(&self, who: &SigningKey, after: i64) -> Response {
        self.send(Call::new(who, "GET", &format!("/entries?after={after}")))
    }

    /// `by` lists `new`; the mirror follows when the relay agrees.
    pub fn add(&self, by: &SigningKey, new: &SigningKey) -> Response {
        let (head, epoch) = {
            let m = self.members.borrow();
            (m.head(), m.epoch())
        };
        let rec = Membership {
            op: Op::Add { computer: pk(new) },
            prev_membership: head,
            sealed: Vec::new(),
        };
        let e = self.entry(by, MEMBERSHIP, epoch, rec.to_bytes());
        let r = self.post(by, std::slice::from_ref(&e));
        if r.status == 200 {
            self.members.borrow_mut().apply(&e).unwrap();
        }
        r
    }

    pub fn remove(&self, by: &SigningKey, victim: &SigningKey, last_seq: u64) -> Response {
        let (head, epoch) = {
            let m = self.members.borrow();
            (m.head(), m.epoch() + 1)
        };
        let rec = Membership {
            op: Op::Remove {
                author: pk(victim),
                last_seq,
            },
            prev_membership: head,
            sealed: Vec::new(),
        };
        let e = self.entry(by, MEMBERSHIP, epoch, rec.to_bytes());
        let r = self.post(by, std::slice::from_ref(&e));
        if r.status == 200 {
            self.members.borrow_mut().apply(&e).unwrap();
        }
        r
    }

    /// A computer that is not listed commits to join; its request's number.
    pub fn commit(&self, who: &SigningKey) -> i64 {
        let r = self.send(Call::new(who, "POST", "/join").body(b"commitment".to_vec()));
        assert_eq!(r.status, 200, "{}", text(&r));
        val(&r)["n"].as_i64().unwrap()
    }

    pub fn count(&self, table: &str) -> i64 {
        match &self
            .db
            .run(&format!("SELECT COUNT(*) FROM {table}"), &[])
            .unwrap()[0][0]
        {
            Param::Int(i) => *i,
            _ => panic!("no count"),
        }
    }
}

fn unhex_id(id: &str) -> WorkspaceId {
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&id[2 * i..2 * i + 2], 16).unwrap();
    }
    WorkspaceId(out)
}

pub fn text(r: &Response) -> String {
    String::from_utf8_lossy(&r.body).into()
}

pub fn val(r: &Response) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|_| panic!("not json: {}", text(r)))
}

pub fn code(r: &Response) -> String {
    text(r).split('\n').next().unwrap().to_string()
}

/// The entry bytes an `author-head` or other error carries after its code word.
pub fn rest(r: &Response) -> Vec<u8> {
    let at = r
        .body
        .iter()
        .position(|b| *b == b'\n')
        .map_or(r.body.len(), |i| i + 1);
    r.body[at..].to_vec()
}

pub fn entries_of(r: &Response) -> Vec<Entry> {
    val(r)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| Entry::from_bytes(&B64.decode(e["entry"].as_str().unwrap()).unwrap()).unwrap())
        .collect()
}
