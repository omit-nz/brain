//! `brain_sync::log` against the relay's own logic, run in process: two computers of one owner
//! and a folder they share.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicUsize, Ordering};

use brain_platform::clock::{Clock, SystemClock};
use brain_relay::sql::Sql;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{Then, handle, is_admin, record_blobs, route};
use brain_seal::{
    Act, ActorKind, Anchor, Canonical, Change, Changes, Clear, Device, DeviceSeed, EpochKey,
    FileCtx, Folder, FolderOp, Held, Member, Op, Payload, Position, Proposable, Role, Sealed,
    SignedChanges, SignedOp, Team, TeamOp, seal_file, seal_payload,
};
use brain_sync::{Access, Keys, Offline, Pulled, SkipReason, State, SyncError, Transport, pull};
use brain_wire::{
    AccessState, AccessWrite, Code, Commit, Entry, Got, Head, Id, Listed, MOST_BLOB_BYTES, Method,
    Page, Request, Response, Right, SIGNATURE_HEADER, SUITE, Stored, TICKET_HEADER, Want, Wire,
    sign_request, verify_request,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const ORG: Id = Id([9; 16]);
const FOLDER: Id = Id([7; 16]);
const PERSON: [u8; 16] = [1; 16];

fn now_ms() -> u64 {
    u64::try_from(SystemClock.now().as_millisecond()).unwrap()
}

/// The relay: one database a log, the blobs of R2 in a map, and the faults a test asks for.
#[derive(Default)]
struct Relay {
    logs: Mutex<HashMap<Id, Connection>>,
    blobs: Mutex<MemoryBlobs>,
    /// How far the relay's clock is ahead of the computers'.
    ahead_ms: AtomicI64,
    /// Answered to the next request instead of the relay.
    next: AtomicU16,
    /// A POST with a longer body is answered 413; 0 for none.
    most_bytes: AtomicUsize,
    sent: Mutex<Vec<(Method, String)>>,
    /// Every blob hash asked for.
    wanted: Mutex<Vec<[u8; 32]>>,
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
        let next = self.next.swap(0, Ordering::SeqCst);
        if next != 0 {
            return Ok(reply(next, Code::Rate.to_bytes()));
        }
        let most = self.most_bytes.load(Ordering::SeqCst);
        if most != 0 && req.method == Method::Post && req.body.len() > most {
            return Ok(reply(413, Code::TooLarge.to_bytes()));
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

fn listed(list: Vec<brain_seal::Listing>) -> Vec<Listed> {
    list.into_iter()
        .map(|l| Listed {
            key: l.key,
            right: right(l.right),
            not_after: l.not_after,
        })
        .collect()
}

/// One computer: its seed, the client's state and what it presents.
struct Computer {
    id: [u8; 16],
    keys: Keys,
    access: Access,
    state: State,
    _dir: tempfile::TempDir,
}

impl Computer {
    fn new(n: u8) -> Computer {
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

    fn device(&self) -> Device {
        Device {
            id: self.id,
            computer: format!("computer {}", self.id[0]),
            identity: self.keys.seed.identity(ORG.0).public(),
            wrap: self.keys.seed.wrap_key(ORG.0).1,
            access: self.access.key.verifying_key().to_bytes(),
        }
    }

    fn member(&self, right: Held) -> Member {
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

    fn pull_log(&self, relay: &Relay, log: Id) -> Result<Pulled, SyncError> {
        pull(&self.state, relay, &self.access, log, &self.keys)
    }

    /// Pulls the team log then the folder's, and takes both as applied.
    fn sync(&self, relay: &Relay) -> Result<Pulled, SyncError> {
        let team = self.pull_log(relay, ORG)?;
        self.state.written(ORG, &[], Some(team.cursor)).unwrap();
        let folder = self.pull_log(relay, FOLDER)?;
        self.state
            .written(FOLDER, &[], Some(folder.cursor))
            .unwrap();
        Ok(folder)
    }
}

/// The bodies a pull brought, in log order.
fn bodies(pulled: &Pulled) -> Vec<String> {
    pulled
        .applied
        .iter()
        .filter_map(|a| a.body.as_ref())
        .map(|b| String::from_utf8(b.clone()).unwrap())
        .collect()
}

/// A team of one person with two computers, and a folder both are in.
struct World {
    relay: Relay,
    first: Computer,
    second: Computer,
    /// The recovery kit, which signs but never calls the relay.
    kit: Computer,
    /// The team's epoch 1 key.
    team_key: EpochKey,
    /// The folder's epoch 1 key, for a test that writes what no client would.
    key: EpochKey,
}

impl World {
    fn new() -> World {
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
        let mut team = Team::from_genesis(&op.0, &position, &op.1, genesis.hash()).unwrap();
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
        team.apply(&op, &position, &clear, added.hash()).unwrap();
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
        let folder =
            Folder::create(&op, &position, &clear, create.hash(), &Anchor::Team(&team)).unwrap();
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
    fn control(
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
        let next = EpochKey::random();
        let head = self.head();
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: head.seq + 1,
            prev: head.hash,
            epoch: 2,
        };
        let wraps = [
            self.first.device().wrap,
            self.second.device().wrap,
            self.kit.device().wrap,
        ];
        let clear = Clear::new(ORG.0, FOLDER.0, 2, &next, Some((1, &self.key)), &wraps).unwrap();
        let op = SignedOp::new(
            Op::Folder(FolderOp::NewEpoch { epoch: 2 }),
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
            Some((now.version, 2, now.keys)),
        );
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

/// The operation and clear part of an entry `entry` made.
fn opened(key: &EpochKey, entry: &Entry) -> (SignedOp, Clear) {
    let payload = Payload::from_bytes(&entry.payload).unwrap();
    let plain = brain_seal::open_payload(key, &entry.header_bytes(), &payload.sealed).unwrap();
    let Sealed::Op(op) = Sealed::from_bytes(&plain).unwrap() else {
        panic!("not an operation");
    };
    (op, payload.clear)
}

fn send(
    relay: &Relay,
    by: &Computer,
    log: Id,
    what: &str,
    method: Method,
    body: Vec<u8>,
) -> Response {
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
    relay.send(request).unwrap()
}

fn get<T: Wire>(relay: &Relay, by: &Computer, log: Id, what: &str) -> T {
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
fn commit(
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
fn a_clock_two_minutes_off_says_clock_wrong() {
    let w = World::new();
    w.relay.ahead_ms.store(120_000, Ordering::SeqCst);

    let pulled = w.first.sync(&w.relay);

    assert_eq!(pulled.unwrap_err(), SyncError::ClockWrong);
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
