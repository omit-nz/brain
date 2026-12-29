//! `brain_sync::log` against the relay's own logic, run in process: two computers of one owner
//! and a folder they share.

mod chained;
mod hostile;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::Duration;

use brain_platform::clock::{Clock, SystemClock};
use brain_relay::sql::Sql;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{Then, handle, is_admin, record_blobs, route};
use brain_seal::{
    Act, ActorKind, Anchor, Canonical, Change, Changes, Clear, Device, DeviceSeed, EpochKey,
    FileCtx, Folder, FolderOp, Held, Member, Op, Payload, Position, Proposable, Role, Sealed,
    SignedChanges, SignedOp, Team, TeamOp, seal_file, seal_payload,
};
use brain_sync::testing::{MOST, Most, pull_within, push_within};
use brain_sync::{
    Access, Intent, Keys, Local, Offline, Origin, Place, Pulled, SkipReason, State, SyncError,
    Transport, VaultFolder, pull, push,
};
use brain_wire::{
    AccessState, AccessWrite, Code, Commit, Entry, Got, Head, Id, Listed, MOST_BLOB_BYTES, Method,
    Page, Request, Response, Right, SIGNATURE_HEADER, SUITE, Stored, TICKET_HEADER, Want, Wire,
    sign_request, verify_request,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

/// The folder at `path` on this disk, as one of a vault `v` whose root holds every temporary
/// folder, so that the folders of a test are compared with each other.
pub(crate) fn folder_at(path: &Path) -> VaultFolder<'_> {
    static ROOT: LazyLock<PathBuf> = LazyLock::new(std::env::temp_dir);
    VaultFolder {
        vault: "v",
        root: &ROOT,
        path: path.strip_prefix(&*ROOT).unwrap(),
    }
}

/// What `sync.db` keeps of `folder_at(path)`.
pub(crate) fn place_at(path: &Path) -> Place {
    let at = folder_at(path);
    Place {
        vault: at.vault.into(),
        path: at.path.into(),
    }
}

pub(crate) const ORG: Id = Id([9; 16]);
pub(crate) const FOLDER: Id = Id([7; 16]);
pub(crate) const PERSON: [u8; 16] = [1; 16];

pub(crate) fn now_ms() -> u64 {
    u64::try_from(SystemClock.now().as_millisecond()).unwrap()
}

/// The relay: one database a log, the blobs of R2 in a map, and the faults a test asks for.
#[derive(Default)]
pub(crate) struct Relay {
    pub(crate) logs: Mutex<HashMap<Id, Connection>>,
    pub(crate) blobs: Mutex<MemoryBlobs>,
    /// How far the relay's clock is ahead of the computers'.
    pub(crate) ahead_ms: AtomicI64,
    /// Answered to the next request instead of the relay.
    pub(crate) next: AtomicU16,
    /// Answered to the next commit instead of the relay.
    next_commit: AtomicU16,
    /// A POST with a longer body is answered 413; 0 for none.
    pub(crate) most_bytes: AtomicUsize,
    /// The epoch `GET /access` claims in place of the log's; 0 for none.
    pub(crate) claims_epoch: AtomicU32,
    pub(crate) sent: Mutex<Vec<(Method, String)>>,
    /// Every blob hash asked for.
    pub(crate) wanted: Mutex<Vec<[u8; 32]>>,
    /// Holds each blob request until this many are in flight at once, then a moment more for one
    /// too many.
    gather: AtomicUsize,
    /// How many blob requests are in flight, and the most there have been.
    in_flight: (Mutex<(usize, usize)>, Condvar),
}

fn reply(status: u16, body: Vec<u8>) -> Response {
    Response { status, body }
}

impl Transport for Relay {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        self.sent
            .lock()
            .unwrap()
            .push((req.method, req.path.clone()));
        let mut next = self.next.swap(0, Ordering::SeqCst);
        if next == 0 && req.method == Method::Post && req.path.ends_with("/entries") {
            next = self.next_commit.swap(0, Ordering::SeqCst);
        }
        if next != 0 {
            return Ok(reply(next, Code::Rate.to_bytes()));
        }
        let most = self.most_bytes.load(Ordering::SeqCst);
        if most != 0 && req.method == Method::Post && req.body.len() > most {
            return Ok(reply(413, Code::TooLarge.to_bytes()));
        }
        let gather = self.gather.load(Ordering::SeqCst);
        if gather != 0 && (req.path.ends_with("/b") || req.path.ends_with("/b/get")) {
            let (count, arrived) = &self.in_flight;
            let mut held = count.lock().unwrap();
            held.0 += 1;
            held.1 = held.1.max(held.0);
            arrived.notify_all();
            let (held, _) = arrived
                .wait_timeout_while(held, Duration::from_secs(60), |held| held.1 < gather)
                .unwrap();
            let (mut held, _) = arrived
                .wait_timeout_while(held, Duration::from_millis(200), |held| held.1 <= gather)
                .unwrap();
            held.0 -= 1;
        }
        let now = now_ms().saturating_add_signed(self.ahead_ms.load(Ordering::SeqCst));
        let route = route(&req).expect("a path of the relay's");
        let mut logs = self.logs.lock().unwrap();
        for log in [ORG, route.log] {
            logs.entry(log)
                .or_insert_with(|| Connection::open_in_memory().unwrap());
        }
        let admin = route.log == ORG
            || verify_request(&req, now).is_ok_and(|(key, _)| {
                is_admin(&SqliteSql(&logs[&ORG]), now, &key).unwrap_or(false)
            });
        let conn = &logs[&route.log];
        let db: &dyn Sql = &SqliteSql(conn);
        conn.execute_batch("BEGIN").unwrap();
        let then = handle(db, now, &route, &req, admin).unwrap();
        let answer = match then {
            Then::Reply(response) => response,
            Then::PutBlobs(put) => {
                let mut blobs = self.blobs.lock().unwrap();
                let hashes: Vec<[u8; 32]> = put.iter().map(|b| b.sha256()).collect();
                put.iter().for_each(|b| blobs.put(b).unwrap());
                record_blobs(db, &hashes).unwrap();
                reply(200, Stored { hashes }.to_bytes())
            }
            Then::GetBlobs(keys) => {
                let held = self.blobs.lock().unwrap();
                let (mut blobs, mut size) = (Vec::new(), 0);
                let mut omitted = Want::from_bytes(&req.body).unwrap().hashes;
                self.wanted.lock().unwrap().extend(&omitted);
                for blob in keys.iter().filter_map(|key| held.get(key)) {
                    if size + blob.len() > MOST_BLOB_BYTES {
                        break;
                    }
                    size += blob.len();
                    let hash: [u8; 32] = Sha256::digest(blob).into();
                    omitted.retain(|h| *h != hash);
                    blobs.push(blob.to_vec());
                }
                reply(200, Got { blobs, omitted }.to_bytes())
            }
            Then::Socket => unreachable!("no socket is opened here"),
        };
        conn.execute_batch("COMMIT").unwrap();
        let claimed = self.claims_epoch.load(Ordering::SeqCst);
        let asked = req.method == Method::Get && req.path.ends_with("/access");
        if claimed != 0 && asked && answer.status == 200 {
            let mut state = AccessState::from_bytes(&answer.body).unwrap();
            state.epoch = claimed;
            return Ok(reply(200, state.to_bytes()));
        }
        Ok(answer)
    }
}

fn right(held: Held) -> Right {
    match held {
        Held::Read => Right::Read,
        Held::Write => Right::Write,
        Held::Admin => Right::Admin,
        Held::Recover => Right::Recover,
        // The relay holds the hash of the last entry a removed key reads.
        Held::Removed { until_seq } => Right::Removed {
            until_seq,
            hash: [0; 32],
        },
    }
}

pub(crate) fn listed(list: Vec<brain_seal::Listing>) -> Vec<Listed> {
    list.into_iter()
        .map(|l| Listed {
            key: l.key,
            right: right(l.right),
            not_after: l.not_after,
        })
        .collect()
}

/// One computer: its seed, the client's state and what it presents.
pub(crate) struct Computer {
    pub(crate) id: [u8; 16],
    pub(crate) keys: Keys,
    pub(crate) access: Access,
    pub(crate) state: State,
    pub(crate) _dir: tempfile::TempDir,
}

impl Computer {
    pub(crate) fn new(n: u8) -> Computer {
        let seed = DeviceSeed::from_bytes(&[n; 32]);
        let dir = tempfile::tempdir().unwrap();
        Computer {
            id: [n; 16],
            access: Access {
                key: seed.access(ORG.0),
                ticket: "a ticket".into(),
            },
            keys: Keys {
                seed,
                org: ORG,
                genesis: [0; 32],
                inviter: [0; 32],
                machine: [0; 32],
                relay: "https://relay.invalid".into(),
            },
            state: State::open(&dir.path().join(brain_index::files::SYNC)).unwrap(),
            _dir: dir,
        }
    }

    pub(crate) fn dir(&self) -> &std::path::Path {
        self._dir.path()
    }

    pub(crate) fn device(&self) -> Device {
        Device {
            id: self.id,
            computer: format!("computer {}", self.id[0]),
            identity: self.keys.seed.identity(ORG.0).public(),
            wrap: self.keys.seed.wrap_key(ORG.0).1,
            access: self.access.key.verifying_key().to_bytes(),
        }
    }

    pub(crate) fn member(&self, right: Held) -> Member {
        let d = self.device();
        Member {
            device: d.id,
            computer: d.computer,
            identity: d.identity,
            wrap: d.wrap,
            access: d.access,
            right,
            not_after: None,
        }
    }

    pub(crate) fn pull_log(&self, relay: &Relay, log: Id) -> Result<Pulled, SyncError> {
        pull(&self.state, relay, &self.access, log, &self.keys)
    }

    /// Pulls the team log then the folder's, and takes both as applied.
    pub(crate) fn sync(&self, relay: &Relay) -> Result<Pulled, SyncError> {
        let team = self.pull_log(relay, ORG)?;
        self.state.written(ORG, &[], Some(team.cursor)).unwrap();
        let folder = self.pull_log(relay, FOLDER)?;
        self.state
            .written(FOLDER, &[], Some(folder.cursor))
            .unwrap();
        Ok(folder)
    }

    pub(crate) fn push(
        &self,
        relay: &Relay,
        changes: &[Local],
    ) -> Result<brain_sync::Pushed, SyncError> {
        push(
            &self.state,
            relay,
            &self.access,
            FOLDER,
            &self.keys,
            changes,
            &|_| true,
        )
    }
}

pub(crate) fn put(file: u8, path: &str, body: &str) -> Local {
    Local {
        file: Id([file; 16]),
        base: None,
        path: path.into(),
        body: Some(body.as_bytes().to_vec()),
        moved: false,
        actor: ActorKind::Agent,
    }
}

/// The bodies a pull brought, in log order.
pub(crate) fn bodies(pulled: &Pulled) -> Vec<String> {
    pulled
        .applied
        .iter()
        .filter_map(|a| a.body.as_ref())
        .map(|b| String::from_utf8(b.clone()).unwrap())
        .collect()
}

/// A team of one person with two computers, and a folder both are in.
pub(crate) struct World {
    pub(crate) relay: Relay,
    pub(crate) first: Computer,
    pub(crate) second: Computer,
    /// The recovery kit, which signs but never calls the relay.
    pub(crate) kit: Computer,
    /// The team's epoch 1 key.
    pub(crate) team_key: EpochKey,
    /// The folder's epoch 1 key, for a test that writes what no client would.
    pub(crate) key: EpochKey,
}

impl World {
    pub(crate) fn new() -> World {
        let relay = Relay::default();
        let mut first = Computer::new(1);
        let mut second = Computer::new(2);
        let kit = Computer::new(3);
        let identity = first.keys.seed.identity(ORG.0);

        let team_key = EpochKey::random();
        let position = Position {
            org: ORG.0,
            log: ORG.0,
            seq: 1,
            prev: [0; 32],
            epoch: 1,
        };
        let wraps = [kit.device().wrap, first.device().wrap];
        let clear = Clear::new(ORG.0, ORG.0, 1, &team_key, None, &wraps).unwrap();
        let op = SignedOp::new(
            Op::Team(TeamOp::Genesis {
                person: PERSON,
                name: "owner".into(),
                recovery: kit.device(),
                first: first.device(),
            }),
            first.id,
            &identity,
            &position,
            &clear,
        );
        let genesis = entry(&first, position, Vec::new(), &team_key, clear, |_| {
            Sealed::Op(op)
        });
        first.keys.genesis = genesis.hash();
        second.keys.genesis = genesis.hash();
        let op = opened(&team_key, &genesis);
        let mut team =
            Team::from_genesis(&op.0, &position, &op.1, genesis.hash(), genesis.author).unwrap();
        commit(
            &relay,
            &first,
            vec![genesis.clone()],
            Some((0, 1, listed(team.access_list()))),
        );

        let position = Position {
            org: ORG.0,
            log: ORG.0,
            seq: 2,
            prev: genesis.hash(),
            epoch: 1,
        };
        let clear = Clear::new(ORG.0, ORG.0, 1, &team_key, None, &[second.device().wrap]).unwrap();
        let op = SignedOp::new(
            Op::Team(TeamOp::Change(Proposable::AddDevice {
                person: PERSON,
                name: "owner".into(),
                device: second.device(),
            })),
            first.id,
            &identity,
            &position,
            &clear,
        );
        let added = entry(
            &first,
            position,
            Vec::new(),
            &team_key,
            clear.clone(),
            |_| Sealed::Op(op.clone()),
        );
        team.apply(&op, &position, &clear, added.hash(), added.author)
            .unwrap();
        commit(
            &relay,
            &first,
            vec![added],
            Some((1, 1, listed(team.access_list()))),
        );

        let key = EpochKey::random();
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: 1,
            prev: [0; 32],
            epoch: 1,
        };
        let members = vec![
            first.member(Held::Admin),
            second.member(Held::Write),
            kit.member(Held::Recover),
        ];
        let wraps: Vec<_> = members.iter().map(|m| m.wrap.clone()).collect();
        let clear = Clear::new(ORG.0, FOLDER.0, 1, &key, None, &wraps).unwrap();
        let op = SignedOp::new(
            Op::Folder(FolderOp::Create {
                name: "plans".into(),
                members,
            }),
            first.id,
            &identity,
            &position,
            &clear,
        );
        let create = entry(&first, position, Vec::new(), &key, clear.clone(), |_| {
            Sealed::Op(op.clone())
        });
        let folder = Folder::create(
            &op,
            &position,
            &clear,
            create.hash(),
            create.author,
            &Anchor::Team(&team),
        )
        .unwrap();
        commit(
            &relay,
            &first,
            vec![create],
            Some((0, 1, listed(folder.access_list()))),
        );

        World {
            relay,
            first,
            second,
            kit,
            team_key,
            key,
        }
    }

    fn entries(&self, log: Id) -> Vec<Entry> {
        let page: Page = get(&self.relay, &self.first, log, "entries?after=0");
        page.entries
    }

    fn head(&self) -> Head {
        let last = self.entries(FOLDER).pop().unwrap();
        Head {
            seq: last.seq,
            hash: last.hash(),
        }
    }

    /// Commits, as `by`, one entry of file changes made by hand: `spoil` may change the entry
    /// before it is signed.
    fn write(
        &self,
        by: &Computer,
        changes: Vec<Change>,
        blobs: Vec<[u8; 32]>,
        spoil: impl FnOnce(&mut Entry),
    ) {
        let head = self.head();
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: head.seq + 1,
            prev: head.hash,
            epoch: 1,
        };
        let changes = Changes {
            device: by.id,
            at_ms: now_ms(),
            changes,
        };
        let identity = by.keys.seed.identity(ORG.0);
        let clear = Clear::default();
        let signed = SignedChanges::new(changes, &identity, &position, &clear);
        let mut made = entry(by, position, blobs, &self.key, clear, |_| {
            Sealed::Changes(signed)
        });
        spoil(&mut made);
        made.sign(&by.access.key);
        commit(&self.relay, by, vec![made], None);
    }

    /// The next entry of `log`: `op` signed by `signer`, committed under `author`'s access key.
    pub(crate) fn control(
        &self,
        before: &Entry,
        op: Op,
        signer: &Computer,
        author: &Computer,
        wraps: &[Device],
    ) -> Entry {
        let position = Position {
            org: ORG.0,
            log: before.log.0,
            seq: before.seq + 1,
            prev: before.hash(),
            epoch: 1,
        };
        let key = if before.log == ORG {
            &self.team_key
        } else {
            &self.key
        };
        let clear = if wraps.is_empty() {
            Clear::default()
        } else {
            let wraps: Vec<_> = wraps.iter().map(|d| d.wrap.clone()).collect();
            Clear::new(ORG.0, before.log.0, 1, key, None, &wraps).unwrap()
        };
        let identity = signer.keys.seed.identity(ORG.0);
        let op = SignedOp::new(op, signer.id, &identity, &position, &clear);
        entry(author, position, Vec::new(), key, clear, |_| Sealed::Op(op))
    }

    /// Rotates the folder's key, as the first computer, and writes the new access list.
    fn rotate(&self) {
        let to = [&self.first, &self.second, &self.kit];
        self.new_epoch((1, &self.key), &to);
    }

    /// The epoch after `from`, its key wrapped to `to` alone.
    fn new_epoch(&self, from: (u32, &EpochKey), to: &[&Computer]) -> EpochKey {
        let next = EpochKey::random();
        let epoch = from.0 + 1;
        let head = self.head();
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: head.seq + 1,
            prev: head.hash,
            epoch,
        };
        let wraps: Vec<_> = to.iter().map(|c| c.device().wrap).collect();
        let clear = Clear::new(ORG.0, FOLDER.0, epoch, &next, Some(from), &wraps).unwrap();
        let op = SignedOp::new(
            Op::Folder(FolderOp::NewEpoch { epoch }),
            self.first.id,
            &self.first.keys.seed.identity(ORG.0),
            &position,
            &clear,
        );
        let rotation = entry(&self.first, position, Vec::new(), &next, clear, |_| {
            Sealed::Op(op)
        });
        let now: AccessState = get(&self.relay, &self.first, FOLDER, "access");
        commit(
            &self.relay,
            &self.first,
            vec![rotation],
            Some((now.version, epoch, now.keys)),
        );
        next
    }

    /// Uploads `body` sealed for `file` under `key`, as a put that says nothing yet.
    fn blob(&self, file: u8, body: &str, key: &EpochKey) -> (Change, [u8; 32]) {
        let ctx = FileCtx {
            org: ORG.0,
            log: FOLDER.0,
            epoch: 1,
            file_id: [file; 16],
        };
        let sealed = seal_file(key, &ctx, body.as_bytes());
        let blob: [u8; 32] = Sha256::digest(&sealed).into();
        let _: Stored = post(
            &self.relay,
            &self.first,
            FOLDER,
            "b",
            &brain_wire::Blobs {
                blobs: vec![sealed],
            },
        );
        let act = Act::Put {
            file: [file; 16],
            base: None,
            blob,
            path: format!("{file}.md"),
        };
        let change = Change {
            actor: ActorKind::Agent,
            act,
        };
        (change, blob)
    }
}

/// An entry of `position`'s log signed by `by`, its sealed part under `key`.
fn entry(
    by: &Computer,
    position: Position,
    blobs: Vec<[u8; 32]>,
    key: &EpochKey,
    clear: Clear,
    sealed: impl FnOnce(&Entry) -> Sealed,
) -> Entry {
    let mut entry = Entry {
        suite: SUITE,
        org: Id(position.org),
        log: Id(position.log),
        seq: position.seq,
        prev: position.prev,
        epoch: position.epoch,
        author: by.access.key.verifying_key().to_bytes(),
        blobs,
        payload: Vec::new(),
        signature: [0; 64],
    };
    let plain = sealed(&entry).to_bytes();
    entry.payload = Payload {
        sealed: seal_payload(key, &entry.header_bytes(), &plain),
        clear,
    }
    .to_bytes();
    entry.sign(&by.access.key);
    entry
}

/// The entry after `before`, or the first of `log`: `op` signed and sent by `by` under `key`.
pub(crate) fn signed_entry(
    by: &Computer,
    log: Id,
    before: Option<&Entry>,
    key: &EpochKey,
    op: Op,
    clear: Clear,
) -> Entry {
    let position = Position {
        org: ORG.0,
        log: log.0,
        seq: before.map_or(1, |e| e.seq + 1),
        prev: before.map_or([0; 32], Entry::hash),
        epoch: before.map_or(1, |e| e.epoch),
    };
    let identity = by.keys.seed.identity(ORG.0);
    let op = SignedOp::new(op, by.id, &identity, &position, &clear);
    entry(by, position, Vec::new(), key, clear, |_| Sealed::Op(op))
}

/// The operation and clear part of an entry `entry` made.
pub(crate) fn opened(key: &EpochKey, entry: &Entry) -> (SignedOp, Clear) {
    let payload = Payload::from_bytes(&entry.payload).unwrap();
    let plain = brain_seal::open_payload(key, &entry.header_bytes(), &payload.sealed).unwrap();
    let Sealed::Op(op) = Sealed::from_bytes(&plain).unwrap() else {
        panic!("not an operation");
    };
    (op, payload.clear)
}

pub(crate) fn send(
    relay: &Relay,
    by: &Computer,
    log: Id,
    what: &str,
    method: Method,
    body: Vec<u8>,
) -> Response {
    relay.send(request(by, log, what, method, body)).unwrap()
}

/// A request signed by `by`, sent nowhere yet.
fn request(by: &Computer, log: Id, what: &str, method: Method, body: Vec<u8>) -> Request {
    let mut request = Request {
        method,
        path: format!("/v1/o/{}/l/{}/{what}", ORG.hex(), log.hex()),
        headers: Vec::new(),
        body,
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).unwrap();
    let signature = sign_request(&by.access.key, &request, now_ms(), nonce);
    request.headers = vec![
        (SIGNATURE_HEADER.into(), signature),
        (TICKET_HEADER.into(), by.access.ticket.clone()),
    ];
    request
}

pub(crate) fn get<T: Wire>(relay: &Relay, by: &Computer, log: Id, what: &str) -> T {
    let reply = send(relay, by, log, what, Method::Get, Vec::new());
    assert_eq!(reply.status, 200, "{what}");
    T::from_bytes(&reply.body).unwrap()
}

fn post<T: Wire>(relay: &Relay, by: &Computer, log: Id, what: &str, body: &impl Wire) -> T {
    let reply = send(relay, by, log, what, Method::Post, body.to_bytes());
    assert_eq!(reply.status, 200, "{what}");
    T::from_bytes(&reply.body).unwrap()
}

/// Commits entries of one log, with the access list as `(replaces, epoch, keys)` when given.
pub(crate) fn commit(
    relay: &Relay,
    by: &Computer,
    entries: Vec<Entry>,
    access: Option<(u64, u32, Vec<Listed>)>,
) {
    let log = entries[0].log;
    let commit = Commit {
        entries,
        access: access.map(|(replaces, epoch, keys)| AccessWrite {
            replaces,
            epoch,
            keys,
        }),
    };
    let reply = send(relay, by, log, "entries", Method::Post, commit.to_bytes());
    assert_eq!(reply.status, 200, "a commit");
}

#[test]
fn two_clients_converge_and_a_race_is_rebased() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();

    let made = w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    assert_eq!(made.seqs, [2]);
    assert!(made.left_out.is_empty());
    let late = w.second.push(&w.relay, &[put(2, "b.md", "two")]);
    assert_eq!(late.unwrap_err(), SyncError::Conflict);

    let brought = w.second.sync(&w.relay).unwrap();
    assert_eq!(bodies(&brought), ["one"]);
    assert_eq!(brought.applied[0].device, Id(w.first.id));
    w.second.push(&w.relay, &[put(2, "b.md", "two")]).unwrap();
    // The writer's own change comes back to it too, since it has not applied it yet.
    assert_eq!(bodies(&w.first.sync(&w.relay).unwrap()), ["one", "two"]);
}

#[test]
fn ten_thousand_changes_go_in_at_most_two_hundred_requests() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let changes: Vec<Local> = (0..10_000u32)
        .map(|n| {
            let mut change = put(0, "n.md", "a line");
            change.file = Id(u128::from(n).to_be_bytes());
            change
        })
        .collect();
    w.relay.sent.lock().unwrap().clear();

    let made = w.first.push(&w.relay, &changes).unwrap();

    assert_eq!(made.seqs.len(), 50);
    let sent = w.relay.sent.lock().unwrap().len();
    assert!(sent <= 200, "{sent} requests");
}

#[test]
fn an_entry_that_does_not_open_or_is_not_authorised_applies_nothing_and_later_entries_still_apply()
{
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let (change, blob) = w.blob(1, "hidden", &w.key);
    // Junk under a good signature.
    w.write(&w.second, vec![change.clone()], vec![blob], |e| {
        e.payload = vec![0; 40];
    });
    // A change naming a blob the header does not list.
    w.write(&w.second, vec![change.clone()], Vec::new(), |_| {});
    // A payload replayed at a new position.
    let (good, hash) = w.blob(2, "kept", &w.key);
    w.write(&w.second, vec![good.clone()], vec![hash], |_| {});
    let replayed = w.entries(FOLDER).pop().unwrap().payload;
    w.write(&w.second, vec![change], vec![blob], |e| {
        e.payload = replayed
    });
    let (last, hash) = w.blob(3, "later", &w.key);
    w.write(&w.second, vec![last], vec![hash], |_| {});

    let pulled = w.first.sync(&w.relay).unwrap();

    assert_eq!(bodies(&pulled), ["kept", "later"]);
    let skipped: Vec<_> = pulled.skipped.iter().map(|s| (s.seq, s.why)).collect();
    assert_eq!(
        skipped,
        [
            (2, SkipReason::DoesNotOpen),
            (3, SkipReason::DoesNotOpen),
            (5, SkipReason::DoesNotOpen)
        ]
    );
    assert_eq!(pulled.cursor, 6);
}

#[test]
fn an_entry_whose_author_is_not_its_signers_access_key_applies_nothing() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let (change, blob) = w.blob(1, "hidden", &w.key);
    // The second computer's signed changes, committed under the first's access key.
    let head = w.head();
    let position = Position {
        org: ORG.0,
        log: FOLDER.0,
        seq: head.seq + 1,
        prev: head.hash,
        epoch: 1,
    };
    let changes = Changes {
        device: w.second.id,
        at_ms: now_ms(),
        changes: vec![change],
    };
    let identity = w.second.keys.seed.identity(ORG.0);
    let signed = SignedChanges::new(changes, &identity, &position, &Clear::default());
    let made = entry(
        &w.first,
        position,
        vec![blob],
        &w.key,
        Clear::default(),
        |_| Sealed::Changes(signed),
    );
    commit(&w.relay, &w.first, vec![made], None);

    let pulled = w.first.sync(&w.relay).unwrap();

    assert!(pulled.applied.is_empty());
    assert_eq!(pulled.skipped[0].why, SkipReason::AuthorRefused);
}

#[test]
fn one_change_that_does_not_open_is_named_and_the_others_apply() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let (bad, bad_blob) = w.blob(1, "lost", &EpochKey::random());
    let (good, good_blob) = w.blob(2, "kept", &w.key);
    w.write(
        &w.second,
        vec![bad, good],
        vec![bad_blob, good_blob],
        |_| {},
    );

    let pulled = w.first.sync(&w.relay).unwrap();

    assert_eq!(bodies(&pulled), ["kept"]);
    assert_eq!(pulled.applied.len(), 1);
    assert_eq!(pulled.skipped[0].file, Some(Id([1; 16])));
    assert_eq!(pulled.skipped[0].why, SkipReason::DoesNotOpen);
}

#[test]
fn a_blob_the_relay_will_not_serve_is_retried_and_moves_no_cursor() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    let taken = std::mem::take(&mut w.relay.blobs.lock().unwrap().objects);

    let pulled = w.second.sync(&w.relay);

    assert_eq!(pulled.unwrap_err(), SyncError::Refused(404));
    assert_eq!(w.second.state.cursor(FOLDER).unwrap(), 1);
    w.relay.blobs.lock().unwrap().objects = taken;
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one"]);
}

#[test]
fn a_413_leaves_one_file_out_and_names_it() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    // Above a small blob and a commit of two changes, below the large blob.
    w.relay.most_bytes.store(20_000, Ordering::SeqCst);
    let changes = [
        put(1, "a.md", "small"),
        put(2, "big.md", &"x".repeat(30_000)),
        put(3, "c.md", "small too"),
    ];

    let made = w.first.push(&w.relay, &changes).unwrap();

    assert_eq!(made.left_out, [Id([2; 16])]);
    assert_eq!(made.seqs, [2]);
    assert_eq!(
        bodies(&w.second.sync(&w.relay).unwrap()),
        ["small", "small too"]
    );
}

/// Each blob is small, so it is the commit the relay finds too large.
#[test]
fn a_commit_too_large_is_halved_and_a_change_too_large_alone_is_left_out() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.relay.most_bytes.store(20_000, Ordering::SeqCst);
    let changes = [
        put(1, &"a".repeat(12_000), "one"),
        put(2, &"b".repeat(30_000), "two"),
        put(3, &"c".repeat(12_000), "three"),
    ];

    let made = w.first.push(&w.relay, &changes).unwrap();

    assert_eq!(made.left_out, [Id([2; 16])]);
    assert_eq!(made.seqs, [2, 3]);
    let files = w.first.state.files(FOLDER).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one", "three"]);
}

#[test]
fn a_429_is_returned_for_one_retry_and_the_retry_goes_through() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.relay.next.store(429, Ordering::SeqCst);
    let change = [put(1, "a.md", "one")];

    let refused = w.first.push(&w.relay, &change);

    assert_eq!(refused.unwrap_err(), SyncError::Refused(429));
    assert_eq!(w.first.push(&w.relay, &change).unwrap().seqs, [2]);
}

#[test]
fn a_first_sync_fetches_only_each_files_last_version_and_the_one_before_when_it_does_not_open() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    for body in ["old", "newer"] {
        let (change, blob) = w.blob(1, body, &w.key);
        w.write(&w.first, vec![change], vec![blob], |_| {});
    }
    let (first, blob) = w.blob(2, "before", &w.key);
    w.write(&w.first, vec![first], vec![blob], |_| {});
    let (bad, blob) = w.blob(2, "broken", &EpochKey::random());
    w.write(&w.first, vec![bad], vec![blob], |_| {});

    let pulled = w.second.sync(&w.relay).unwrap();

    assert_eq!(bodies(&pulled), ["newer", "before"]);
    assert_eq!(pulled.applied.len(), 2);
    let superseded = w.entries(FOLDER)[1].blobs[0];
    assert!(!w.relay.wanted.lock().unwrap().contains(&superseded));
    assert_eq!(pulled.skipped.len(), 1);
    assert_eq!(pulled.skipped[0].seq, 5);
}

#[test]
fn a_death_between_pull_and_apply_loses_nothing() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

    let lost = w.second.pull_log(&w.relay, FOLDER).unwrap();

    assert_eq!(w.second.pull_log(&w.relay, FOLDER).unwrap(), lost);
    assert_eq!(bodies(&lost), ["one"]);
}

#[test]
fn a_clock_two_minutes_off_says_clock_wrong() {
    let w = World::new();
    w.relay.ahead_ms.store(120_000, Ordering::SeqCst);

    let pulled = w.first.sync(&w.relay);

    assert_eq!(pulled.unwrap_err(), SyncError::ClockWrong);
}

#[test]
fn a_computer_removed_while_saves_went_on_still_learns_it() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    hostile::let_second_go(&w);
    let (note, blob) = w.blob(1, "one", &w.key);
    w.write(&w.first, vec![note], vec![blob], |_| {});

    let pulled = w.second.pull_log(&w.relay, ORG);

    assert_eq!(pulled.unwrap_err(), SyncError::Removed);
}

/// Raises the relay's epoch of `log` to `last` with writes of the access list alone, one
/// number a write, which is the most it takes.
pub(crate) fn raise_alone(w: &World, log: Id, last: u32) {
    let write = |raised: u32| {
        let now: AccessState = get(&w.relay, &w.first, log, "access");
        let write = Commit {
            entries: Vec::new(),
            access: Some(AccessWrite {
                replaces: now.version,
                epoch: now.epoch + raised,
                keys: now.keys,
            }),
        };
        let body = write.to_bytes();
        let reply = send(&w.relay, &w.first, log, "entries", Method::Post, body);
        (now.epoch + raised, reply.status)
    };
    assert_eq!(write(2).1, 400);
    loop {
        let (epoch, status) = write(1);
        assert_eq!(status, 200);
        if epoch == last {
            return;
        }
    }
}

#[test]
fn an_epoch_the_relay_raised_alone_is_caught_up_by_an_owner() {
    // One stolen computer can make any number of such writes before it is removed.
    for last in [6, 100] {
        let w = World::new();
        w.first.sync(&w.relay).unwrap();
        w.second.sync(&w.relay).unwrap();
        raise_alone(&w, FOLDER, last);

        w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

        let epochs: Vec<u32> = w.entries(FOLDER).iter().map(|e| e.epoch).collect();
        assert_eq!(epochs, [1, last, last]);
        // The other computer reads the catch up from its own wrap.
        assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one"]);
    }
}

/// `log_keys` gives no key for a rotation whose back link is bad. Where a good one later starts
/// the same key, the bad one opens too, and must still not be taken in its place.
#[test]
fn a_new_epoch_whose_back_link_holds_another_key_is_skipped() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let next = EpochKey::random();
    let wraps = [
        w.first.device().wrap,
        w.second.device().wrap,
        w.first.device().wrap,
    ];
    let mut head = w.head();
    let mut rotations = Vec::new();
    for linked in [&EpochKey::random(), &w.key] {
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: head.seq + 1,
            prev: head.hash,
            epoch: 2,
        };
        let clear = Clear::new(ORG.0, FOLDER.0, 2, &next, Some((1, linked)), &wraps).unwrap();
        let op = SignedOp::new(
            Op::Folder(FolderOp::NewEpoch { epoch: 2 }),
            w.first.id,
            &w.first.keys.seed.identity(ORG.0),
            &position,
            &clear,
        );
        let rotation = entry(&w.first, position, Vec::new(), &next, clear, |_| {
            Sealed::Op(op)
        });
        head = Head {
            seq: rotation.seq,
            hash: rotation.hash(),
        };
        rotations.push(rotation);
    }
    let now: AccessState = get(&w.relay, &w.first, FOLDER, "access");
    commit(
        &w.relay,
        &w.first,
        rotations,
        Some((now.version, 2, now.keys)),
    );

    let pulled = w.first.sync(&w.relay).unwrap();

    let skipped: Vec<_> = pulled.skipped.iter().map(|s| (s.seq, s.why)).collect();
    assert_eq!(skipped, [(2, SkipReason::AuthorRefused)]);
}

#[test]
fn a_put_that_a_delete_follows_is_neither_fetched_nor_applied() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let (put, blob) = w.blob(1, "gone", &w.key);
    w.write(&w.first, vec![put], vec![blob], |_| {});
    let delete = Change {
        actor: ActorKind::Agent,
        act: Act::Delete {
            file: [1; 16],
            base: 2,
        },
    };
    w.write(&w.first, vec![delete], Vec::new(), |_| {});

    let pulled = w.second.sync(&w.relay).unwrap();

    assert_eq!(pulled.applied.len(), 1);
    assert!(matches!(pulled.applied[0].change.act, Act::Delete { .. }));
    assert!(w.relay.wanted.lock().unwrap().is_empty());
}

/// The control entries are kept and the file entries between them are not, so what a second pull
/// judges by has gaps.
#[test]
fn a_log_with_a_file_entry_between_two_control_entries_is_pulled_twice() {
    let w = World::new();
    let (put, blob) = w.blob(1, "one", &w.key);
    w.write(&w.first, vec![put], vec![blob], |_| {});
    w.rotate();

    let once = w.second.sync(&w.relay).unwrap();
    let twice = w.second.sync(&w.relay).unwrap();

    assert_eq!(bodies(&once), ["one"]);
    assert_eq!((once.cursor, twice.cursor), (3, 3));
    assert!(twice.applied.is_empty() && twice.skipped.is_empty() && !twice.held);
}

#[test]
fn a_folder_read_before_the_team_log_is_held_and_released_by_it() {
    let w = World::new();
    let (put, blob) = w.blob(1, "waiting", &w.key);
    w.write(&w.first, vec![put], vec![blob], |_| {});

    let held = w.second.pull_log(&w.relay, FOLDER).unwrap();
    assert!(held.held && held.applied.is_empty());
    assert_eq!(held.cursor, 0);

    let released = w.second.sync(&w.relay).unwrap();
    assert!(!released.held);
    assert_eq!(bodies(&released), ["waiting"]);
}

#[test]
fn a_signer_the_folder_does_not_list_applies_nothing() {
    let mut w = World::new();
    let (put, blob) = w.blob(1, "stranger", &w.key);
    w.second.id = [42; 16];
    w.write(&w.second, vec![put], vec![blob], |_| {});

    let pulled = w.first.sync(&w.relay).unwrap();

    assert!(pulled.applied.is_empty());
    let skipped: Vec<_> = pulled.skipped.iter().map(|s| (s.seq, s.why)).collect();
    assert_eq!(skipped, [(2, SkipReason::UnknownSigner)]);
}

/// Serves one log as given, as a relay that checks nothing would.
struct Served(Vec<Entry>);

impl Transport for Served {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let after: usize = req.path.rsplit_once("after=").unwrap().1.parse().unwrap();
        let page = Page {
            entries: self.0[after..].to_vec(),
            more: false,
        };
        Ok(reply(200, page.to_bytes()))
    }
}

fn skipped_in(by: &Computer, log: Id, entries: Vec<Entry>) -> Vec<(u64, SkipReason)> {
    by.state.forget_log(log).unwrap();
    let pulled = pull(&by.state, &Served(entries), &by.access, log, &by.keys).unwrap();
    pulled.skipped.iter().map(|s| (s.seq, s.why)).collect()
}

#[test]
fn a_member_that_may_only_write_changes_no_member() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let mut log = w.entries(FOLDER);
    let revoke = Op::Folder(FolderOp::Revoke { device: w.first.id });
    log.push(w.control(&log[0], revoke, &w.second, &w.second, &[]));

    assert_eq!(
        skipped_in(&w.first, FOLDER, log),
        [(2, SkipReason::AuthorRefused)]
    );
}

/// The kit's `Approve` is the one operation another computer commits, and it must be an owner's.
#[test]
fn an_approval_by_the_recovery_kit_is_taken_only_from_an_owners_computer() {
    let w = World::new();
    let [other, added] = [Computer::new(4), Computer::new(5)];
    let person = [2; 16];
    let add = |device: &Computer| Proposable::AddDevice {
        person,
        name: "another".into(),
        device: device.device(),
    };
    let mut log = w.entries(ORG);
    let ops = [
        (TeamOp::Change(add(&other)), vec![other.device()]),
        (
            TeamOp::Change(Proposable::SetRole {
                person,
                role: Role::Owner,
            }),
            Vec::new(),
        ),
        (
            TeamOp::Propose {
                ops: vec![add(&added)],
            },
            Vec::new(),
        ),
    ];
    for (op, wraps) in ops {
        let next = w.control(
            log.last().unwrap(),
            Op::Team(op),
            &w.first,
            &w.first,
            &wraps,
        );
        log.push(next);
    }
    let approve = Op::Team(TeamOp::Approve {
        proposals: vec![log[4].hash()],
    });

    for (author, skipped) in [
        (&w.first, Vec::new()),
        (&w.kit, vec![(6, SkipReason::AuthorRefused)]),
        (&w.second, vec![(6, SkipReason::AuthorRefused)]),
    ] {
        let mut served = log.clone();
        served.push(w.control(&log[4], approve.clone(), &w.kit, author, &[added.device()]));

        assert_eq!(skipped_in(&w.second, ORG, served), skipped);
    }
}

#[test]
fn a_control_entry_unlike_the_one_kept_is_forked_and_raises_nothing() {
    let w = World::new();
    let mut other = w.entries(ORG).remove(0);
    other.signature = [0; 64];
    w.second.state.put_control(&other).unwrap();

    let pulled = w.second.pull_log(&w.relay, ORG);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
    assert_eq!(w.second.state.high_water(ORG).unwrap(), None);
}

#[test]
fn sync_state_is_a_file_of_its_own() {
    let w = World::new();
    let dir = w.first._dir.path();
    for name in [brain_index::files::BRAIN, brain_index::files::CACHE] {
        let conn = Connection::open(dir.join(name)).unwrap();
        conn.execute_batch("CREATE TABLE kept(n)").unwrap();
    }
    std::fs::write(dir.join("config.toml"), "kept = true\n").unwrap();
    let others = || {
        let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with(brain_index::files::SYNC))
            .map(|name| (name.clone(), std::fs::read(dir.join(name)).unwrap()))
            .collect();
        files.sort();
        files
    };
    let before = others();

    w.first.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

    assert_eq!(others(), before);
    assert_eq!(before.len(), 3);
}

#[test]
fn a_push_records_what_it_committed() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let row = |file: u8| w.first.state.file(FOLDER, Id([file; 16])).unwrap();

    w.first
        .push(&w.relay, &[put(1, "a.md", "one"), put(2, "b.md", "two")])
        .unwrap();

    let made = row(1).unwrap();
    assert_eq!((made.version, made.written), (2, true));
    assert_eq!(made.body.as_deref(), Some(b"one".as_slice()));
    assert_eq!(made.replaces_hash, Some(made.body_hash));
    assert_eq!(made.origin, Origin::Local);

    let moved = Local {
        base: Some(2),
        body: None,
        moved: true,
        ..put(1, "c.md", "")
    };
    let deleted = Local {
        base: Some(2),
        body: None,
        ..put(2, "b.md", "")
    };
    w.first.push(&w.relay, &[moved, deleted]).unwrap();

    let kept = row(1).unwrap();
    assert_eq!((kept.version, kept.path.as_str()), (3, "c.md"));
    assert_eq!(kept.body, made.body);
    assert_eq!(kept.body_hash, made.body_hash);
    assert_eq!(row(2), None);
}

#[test]
fn a_received_note_edited_and_sent_is_edited() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    let state = &w.first.state;
    let row = || state.file(FOLDER, Id([1; 16])).unwrap().unwrap();
    // The row as an apply leaves it for a note another computer wrote.
    let received = Intent {
        file: Id([1; 16]),
        path: "a.md".into(),
        version: row().version,
        body_hash: row().body_hash,
        replaces_hash: row().replaces_hash,
        body: row().body,
        origin: Origin::Received,
    };
    state.forget_file(FOLDER, Id([1; 16])).unwrap();
    state.intend(FOLDER, &[received]).unwrap();
    state.written(FOLDER, &[Id([1; 16])], None).unwrap();

    let moved = Local {
        base: Some(row().version),
        body: None,
        moved: true,
        ..put(1, "b.md", "")
    };
    w.first.push(&w.relay, &[moved]).unwrap();
    assert_eq!(row().origin, Origin::Received);

    let edited = Local {
        base: Some(row().version),
        ..put(1, "b.md", "two")
    };
    // Marked before the commit is sent: a death once the relay has it must not leave the note
    // one a wipe deletes.
    w.relay.next_commit.store(429, Ordering::SeqCst);
    let version = row().version;
    let refused = w.first.push(&w.relay, std::slice::from_ref(&edited));
    assert_eq!(refused.unwrap_err(), SyncError::Refused(429));
    assert_eq!((row().origin, row().version), (Origin::Edited, version));
    assert!(row().written);

    w.first.push(&w.relay, &[edited]).unwrap();
    assert_eq!(row().origin, Origin::Edited);
}

#[test]
fn a_change_left_out_gets_no_row_and_a_push_with_nothing_to_send_ends() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.relay.most_bytes.store(20_000, Ordering::SeqCst);

    let big = w
        .first
        .push(&w.relay, &[put(1, "big.md", &"x".repeat(30_000))])
        .unwrap();
    let never_synced = Local {
        body: None,
        ..put(2, "gone.md", "")
    };
    let none = w.first.push(&w.relay, &[never_synced]).unwrap();

    assert_eq!((big.seqs, big.left_out), (vec![], vec![Id([1; 16])]));
    assert_eq!((none.seqs, none.left_out), (vec![], vec![]));
    assert!(w.first.state.files(FOLDER).unwrap().is_empty());
}

#[test]
fn a_push_past_a_teammates_unapplied_entry_is_a_conflict() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    // Its own entry past the cursor holds nothing back.
    w.first.push(&w.relay, &[put(2, "b.md", "two")]).unwrap();
    // Pulled and never applied.
    w.second.pull_log(&w.relay, FOLDER).unwrap();

    let pushed = w.second.push(&w.relay, &[put(3, "c.md", "three")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert_eq!(w.entries(FOLDER).len(), 3);
}

#[test]
fn a_folder_is_not_written_before_the_team_log_is_read() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    w.second.state.forget_log(ORG).unwrap();

    let pushed = w.second.push(&w.relay, &[put(1, "a.md", "one")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
}

/// A relay that breaks its rules can bring a log to the bound at once. The raises of an honest one
/// after that, as a removal makes, are followed all the same.
#[test]
fn a_log_at_the_epoch_bound_still_follows_the_next_raise() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let bound = u32::MAX / 2;
    w.relay.logs.lock().unwrap()[&FOLDER]
        .execute("UPDATE log SET epoch = ?1", [bound])
        .unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    raise_alone(&w, FOLDER, bound + 1);

    w.first.push(&w.relay, &[put(2, "b.md", "two")]).unwrap();

    let epochs: Vec<u32> = w.entries(FOLDER).iter().map(|e| e.epoch).collect();
    assert_eq!(epochs, [1, bound, bound, bound + 1, bound + 1]);
    // And from there, no further than a short way at once.
    w.relay.claims_epoch.store(bound + 66, Ordering::SeqCst);
    let pushed = w.first.push(&w.relay, &[put(3, "c.md", "three")]);
    assert_eq!(pushed.unwrap_err(), SyncError::Refused(400));
}

#[test]
fn an_epoch_near_the_last_number_is_not_followed() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.relay
        .claims_epoch
        .store(u32::MAX / 2 + 1, Ordering::SeqCst);

    let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Refused(400));
    assert_eq!(w.entries(FOLDER).len(), 1);
}

#[test]
fn a_revoked_computer_learns_it_from_the_folder_and_fetches_and_sends_nothing() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    let log = w.entries(FOLDER);
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let revoke = w.control(log.last().unwrap(), revoke, &w.first, &w.first, &[]);
    let now: AccessState = get(&w.relay, &w.first, FOLDER, "access");
    let gone = w.second.device().access;
    let keys = now
        .keys
        .into_iter()
        .map(|mut listed| {
            if listed.key == gone {
                listed.right = Right::Removed {
                    until_seq: revoke.seq,
                    hash: revoke.hash(),
                };
            }
            listed
        })
        .collect();
    commit(
        &w.relay,
        &w.first,
        vec![revoke],
        Some((now.version, now.epoch, keys)),
    );
    let (later, blob) = w.blob(3, "after the end", &w.key);
    w.write(&w.first, vec![later], vec![blob], |_| {});
    w.relay.sent.lock().unwrap().clear();

    let pulled = w.second.pull_log(&w.relay, FOLDER);

    assert_eq!(pulled.unwrap_err(), SyncError::Removed);
    let pushed = w.second.push(&w.relay, &[put(2, "b.md", "two")]);
    assert_eq!(pushed.unwrap_err(), SyncError::Removed);
    let sent = w.relay.sent.lock().unwrap();
    assert!(sent.iter().all(|(method, _)| *method == Method::Get));
}

/// `count` new notes, each body its own line `repeats` times.
fn notes(count: u16, repeats: usize) -> Vec<Local> {
    (0..count)
        .map(|n| {
            let mut file = [0; 16];
            file[..2].copy_from_slice(&n.to_be_bytes());
            Local {
                file: Id(file),
                ..put(0, &format!("{n}.md"), &format!("note {n} ").repeat(repeats))
            }
        })
        .collect()
}

#[test]
fn a_pull_fetches_its_blobs_side_by_side() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    // Three requests' worth of blobs.
    let changes = notes(1001, 600);
    w.first.push(&w.relay, &changes).unwrap();
    w.relay.gather.store(3, Ordering::SeqCst);

    let pulled = w.second.pull_log(&w.relay, FOLDER).unwrap();

    assert_eq!(bodies(&pulled).len(), 1001);
    assert_eq!(w.relay.in_flight.0.lock().unwrap().1, 3);
    // Too large for one reply each, so what the relay left out was asked for again.
    assert!(w.relay.wanted.lock().unwrap().len() > 1001);
}

#[test]
fn blob_requests_go_no_more_than_twenty_at_a_time_up_or_down() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    // One request's worth more than twenty hold.
    let changes = notes(10_001, 1);
    let peak = || std::mem::take(&mut *w.relay.in_flight.0.lock().unwrap()).1;
    w.relay.gather.store(20, Ordering::SeqCst);

    w.first.push(&w.relay, &changes).unwrap();
    assert_eq!(peak(), 20);

    let pulled = w.second.pull_log(&w.relay, FOLDER).unwrap();
    assert_eq!(bodies(&pulled).len(), 10_001);
    assert_eq!(peak(), 20);
}
