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
    FileCtx, Folder, FolderOp, Held, Member, Op, Payload, Position, Proposable, Sealed,
    SignedChanges, SignedOp, Team, TeamOp, seal_file, seal_payload,
};
use brain_sync::{
    Access, Keys, Local, Offline, Pulled, SkipReason, State, SyncError, Transport, pull, push,
};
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

    fn push(&self, relay: &Relay, changes: &[Local]) -> Result<brain_sync::Pushed, SyncError> {
        push(
            &self.state,
            relay,
            &self.access,
            FOLDER,
            &self.keys,
            changes,
        )
    }
}

fn put(file: u8, path: &str, body: &str) -> Local {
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
    assert_eq!(w.first.state.stopped(FOLDER).unwrap(), None);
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
    let team_entries = w.entries(ORG);
    let team_key = brain_seal::log_keys(
        &team_entries
            .iter()
            .map(|e| {
                (
                    e,
                    e.header_bytes(),
                    Payload::from_bytes(&e.payload).unwrap(),
                )
            })
            .collect::<Vec<_>>()
            .iter()
            .map(|(e, header, payload)| brain_seal::Logged {
                position: Position {
                    org: e.org.0,
                    log: e.log.0,
                    seq: e.seq,
                    prev: e.prev,
                    epoch: e.epoch,
                },
                hash: e.hash(),
                header,
                payload,
            })
            .collect::<Vec<_>>(),
        &w.first.keys.seed,
        ORG.0,
        &Anchor::Pinned(w.first.keys.genesis),
    )
    .unwrap()
    .remove(0)
    .1;
    let last = team_entries.last().unwrap();
    let position = Position {
        org: ORG.0,
        log: ORG.0,
        seq: last.seq + 1,
        prev: last.hash(),
        epoch: 1,
    };
    let op = SignedOp::new(
        Op::Team(TeamOp::Change(Proposable::RemoveDevice {
            device: w.second.id,
        })),
        w.first.id,
        &w.first.keys.seed.identity(ORG.0),
        &position,
        &Clear::default(),
    );
    let removal = entry(
        &w.first,
        position,
        Vec::new(),
        &team_key,
        Clear::default(),
        |_| Sealed::Op(op),
    );
    commit(&w.relay, &w.first, vec![removal], None);
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

    let pulled = w.second.pull_log(&w.relay, ORG);

    assert_eq!(pulled.unwrap_err(), SyncError::Removed);
}

#[test]
fn an_epoch_the_relay_raised_alone_is_caught_up_by_an_owner() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.second.sync(&w.relay).unwrap();
    for epoch in 2..=6 {
        let now: AccessState = get(&w.relay, &w.first, FOLDER, "access");
        let write = Commit {
            entries: Vec::new(),
            access: Some(AccessWrite {
                replaces: now.version,
                epoch,
                keys: now.keys,
            }),
        };
        let reply = send(
            &w.relay,
            &w.first,
            FOLDER,
            "entries",
            Method::Post,
            write.to_bytes(),
        );
        assert_eq!(reply.status, 200);
    }

    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

    let epochs: Vec<u32> = w.entries(FOLDER).iter().map(|e| e.epoch).collect();
    assert_eq!(epochs, [1, 6, 6]);
    // The other computer reads the catch up from its own wrap.
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one"]);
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
fn sync_state_is_a_file_of_its_own() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();

    let made: Vec<String> = std::fs::read_dir(w.first._dir.path())
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with(brain_index::files::SYNC))
        .collect();

    assert!(made.is_empty(), "{made:?}");
}
