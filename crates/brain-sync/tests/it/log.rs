//! What `pull` refuses before it reads a roster: a history the relay changed, and every answer
//! that is not a page. And what a computer revoked from a folder reads a batch at a time, against
//! a relay that serves what a test wrote. The other roster cases run against a relay in `brain`'s
//! tests.

use std::collections::HashMap;
use std::sync::Mutex;

use brain_seal::{
    Act, ActorKind, Canonical, Change, Changes, Clear, Device, DeviceSeed, EpochKey, FileCtx,
    FolderOp, Held, Member, Op, Payload, Position, Proposable, Sealed, SignedChanges, SignedOp,
    TeamOp, seal_file, seal_payload,
};
use brain_sync::state::State;
use brain_sync::testing::{FakeTransport, MOST, Most, pull_within};
use brain_sync::{Access, Keys, Offline, Pulled, SyncError, Transport, pull};
use brain_wire::{
    Code, Entry, Got, Head, Id, Method, Page, Request, Response, SIGNATURE_HEADER, SUITE,
    TICKET_HEADER, Wire, verify_request,
};
use sha2::{Digest, Sha256};

use crate::support::{LOG, at, open};

pub(crate) const ORG: Id = Id([9; 16]);
pub(crate) const PLANS: Id = Id([7; 16]);
pub(crate) const PERSON: [u8; 16] = [1; 16];

fn keys() -> Keys {
    Keys {
        seed: DeviceSeed::from_bytes(&[5; 32]),
        org: ORG,
        genesis: [0; 32],
        inviter: [0; 32],
        machine: [0; 32],
        relay: "https://relay.invalid".into(),
    }
}

fn access() -> Access {
    Access {
        key: DeviceSeed::from_bytes(&[5; 32]).access(ORG.0),
        ticket: "a ticket".into(),
    }
}

/// `n` entries of `LOG` that chain from the start, each with `tag` in its payload.
fn chain(n: u64, tag: u8) -> Vec<Entry> {
    let mut head = Head::default();
    (1..=n)
        .map(|seq| {
            let mut entry = Entry {
                suite: SUITE,
                org: ORG,
                log: LOG,
                seq,
                prev: head.hash,
                epoch: 1,
                author: access().key.verifying_key().to_bytes(),
                blobs: Vec::new(),
                payload: vec![tag],
                signature: [0; 64],
            };
            entry.sign(&access().key);
            head.extend(&entry).unwrap();
            entry
        })
        .collect()
}

fn head_of(entries: &[Entry]) -> Head {
    let last = entries.last().unwrap();
    Head {
        seq: last.seq,
        hash: last.hash(),
    }
}

fn page(entries: &[Entry], more: bool) -> Result<Response, Offline> {
    let page = Page {
        entries: entries.to_vec(),
        more,
    };
    Ok(Response {
        status: 200,
        body: page.to_bytes(),
    })
}

fn refusal(status: u16, code: Code) -> Result<Response, Offline> {
    Ok(Response {
        status,
        body: code.to_bytes(),
    })
}

fn answering(replies: Vec<Result<Response, Offline>>) -> FakeTransport {
    let transport = FakeTransport::default();
    *transport.replies.lock().unwrap() = replies;
    transport
}

fn paths(transport: &FakeTransport) -> Vec<String> {
    let sent = transport.sent.lock().unwrap();
    sent.iter().map(|r| r.path.clone()).collect()
}

fn entries_path(after: u64) -> String {
    format!("/v1/o/{}/l/{}/entries?after={after}", ORG.hex(), LOG.hex())
}

#[test]
fn an_older_head_or_a_changed_entry_at_a_seen_sequence_is_forked_and_writes_nothing() {
    let seen = chain(3, 1);
    let cases = [
        ("an older head", page(&seen[..2], false)),
        ("nothing at all", page(&[], false)),
        (
            "another entry at a seen sequence",
            page(&chain(4, 2), false),
        ),
    ];
    for (name, reply) in cases {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        state.raise_high_water(LOG, head_of(&seen)).unwrap();
        let transport = answering(vec![reply]);

        let pulled = pull(&state, &transport, &access(), LOG, &keys());

        assert_eq!(pulled.unwrap_err(), SyncError::Forked, "{name}");
        assert_eq!(state.high_water(LOG).unwrap(), Some(head_of(&seen)));
        assert!(state.control(LOG).unwrap().is_empty());
    }
}

#[test]
fn a_reply_that_is_no_log_is_refused_and_forked_only_where_it_touches_what_was_seen() {
    let good = chain(3, 1);
    let mut other_log = good.clone();
    other_log[1].log = ORG;
    let cases = [
        ("a gap", vec![good[0].clone(), good[2].clone()]),
        ("a break", vec![good[0].clone(), chain(2, 2).remove(1)]),
        ("a start past one", good[1..].to_vec()),
        ("another log's entry", other_log),
    ];
    for (name, entries) in cases {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        let transport = answering(vec![page(&entries, false)]);
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(400), "{name}");

        state.raise_high_water(LOG, head_of(&good[..2])).unwrap();
        state.set_cursor(LOG, 0).unwrap();
        let transport = answering(vec![page(&entries, false)]);
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Forked, "{name}");
    }
    // Past the entry after the high water, nothing that was seen is touched.
    let mut far = chain(4, 1);
    far[3].log = ORG;
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.raise_high_water(LOG, head_of(&good[..2])).unwrap();
    let transport = answering(vec![page(&far, false)]);
    let pulled = pull(&state, &transport, &access(), LOG, &keys());
    assert_eq!(pulled.unwrap_err(), SyncError::Refused(400));
}

#[test]
fn a_relay_whose_pages_never_move_on_is_left() {
    let good = chain(2, 1);
    let cases = [
        vec![page(&good, true), page(&good, true)],
        vec![page(&[], true)],
    ];
    for replies in cases {
        let dir = tempfile::tempdir().unwrap();
        let transport = answering(replies);
        let state = open(dir.path());
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(400));
    }
    // An empty page says nothing of the log, so it is no change to what was seen.
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.raise_high_water(LOG, head_of(&good)).unwrap();
    let transport = answering(vec![page(&[], true)]);
    let pulled = pull(&state, &transport, &access(), LOG, &keys());
    assert_eq!(pulled.unwrap_err(), SyncError::Refused(400));
}

#[test]
fn pages_are_read_from_where_the_last_one_ended() {
    let good = chain(3, 1);
    let dir = tempfile::tempdir().unwrap();
    let transport = answering(vec![page(&good[..2], true), Err(Offline)]);

    let pulled = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

    assert_eq!(pulled.unwrap_err(), SyncError::Offline);
    assert_eq!(paths(&transport), [entries_path(0), entries_path(2)]);
}

#[test]
fn a_pull_reads_the_high_water_entry_again() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let seen = chain(3, 1);
    state.raise_high_water(LOG, head_of(&seen)).unwrap();
    state.set_cursor(LOG, 3).unwrap();
    let transport = answering(vec![Err(Offline)]);

    let pulled = pull(&state, &transport, &access(), LOG, &keys());

    assert_eq!(pulled.unwrap_err(), SyncError::Offline);
    assert_eq!(paths(&transport), [entries_path(2)]);
}

#[test]
fn each_answer_that_is_no_page_has_its_own_error() {
    let cases = [
        (Err(Offline), SyncError::Offline),
        (refusal(503, Code::Bad), SyncError::Offline),
        (refusal(401, Code::Clock), SyncError::ClockWrong),
        (refusal(401, Code::Ticket), SyncError::TicketExpired),
        (refusal(401, Code::Bad), SyncError::Refused(401)),
        (refusal(403, Code::Unlisted), SyncError::Refused(403)),
        (refusal(429, Code::Rate), SyncError::Refused(429)),
    ];
    for (reply, error) in cases {
        let dir = tempfile::tempdir().unwrap();
        let transport = answering(vec![reply]);

        let pulled = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

        assert_eq!(pulled.unwrap_err(), error);
    }
}

#[test]
fn the_same_refusal_five_times_stops() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, at(dir.path(), "")).unwrap();
    let transport = answering((0..5).map(|_| refusal(403, Code::Unlisted)).collect());

    for _ in 0..7 {
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(403));
    }

    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    assert_eq!(paths(&transport).len(), 5, "a stopped log sends nothing");
}

#[test]
fn a_refusal_that_passes_never_stops_the_log() {
    for status in [404, 429] {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        state.set_folder(LOG, at(dir.path(), "")).unwrap();
        let transport = answering((0..6).map(|_| refusal(status, Code::Unlisted)).collect());

        for _ in 0..6 {
            let pulled = pull(&state, &transport, &access(), LOG, &keys());
            assert_eq!(pulled.unwrap_err(), SyncError::Refused(status));
        }

        assert_eq!(state.stopped(LOG).unwrap(), None, "{status}");
        assert_eq!(paths(&transport).len(), 6);
    }
}

#[test]
fn a_request_is_signed_and_carries_the_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let transport = answering(vec![Err(Offline)]);

    let _ = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

    let sent = transport.sent.lock().unwrap();
    let header = |name: &str| {
        let found = sent[0].headers.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.clone())
    };
    assert_eq!(header(TICKET_HEADER).as_deref(), Some("a ticket"));
    let time = header(SIGNATURE_HEADER).unwrap();
    let time: u64 = time.split('.').nth(1).unwrap().parse().unwrap();
    let (key, _) = verify_request(&sent[0], time).unwrap();
    assert_eq!(key, access().key.verifying_key().to_bytes());
}

#[test]
fn a_sync_db_that_fails_is_not_an_unreachable_relay() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, at(dir.path(), "")).unwrap();
    let other = rusqlite::Connection::open(dir.path().join("sync.db")).unwrap();
    other.execute("DROP TABLE refusals", []).unwrap();

    let pulled = pull(&state, &answering(vec![]), &access(), LOG, &keys());

    let SyncError::Store(said) = pulled.unwrap_err() else {
        panic!("not a store error");
    };
    assert!(said.contains("refusals"), "{said}");
}

#[test]
fn an_empty_log_holds_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let transport = answering(vec![page(&[], false)]);

    let pulled = pull(&state, &transport, &access(), LOG, &keys()).unwrap();

    assert!(!pulled.held);
    assert_eq!(pulled.cursor, 0);
    assert!(pulled.applied.is_empty());
    assert_eq!(state.high_water(LOG).unwrap(), None);
}

/// Serves the entries and the blobs it was handed and takes whatever is posted.
#[derive(Default)]
pub(crate) struct Relay {
    logs: Mutex<HashMap<Id, Vec<Entry>>>,
    blobs: Mutex<Vec<Vec<u8>>>,
}

impl Transport for Relay {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        // `/v1/o/<org>/l/<log>/<what>`
        let mut parts = req.path.split('/').skip(5);
        let log = Id::parse(parts.next().unwrap()).unwrap();
        let what = parts.next().unwrap();
        let logs = self.logs.lock().unwrap();
        let entries = logs.get(&log).map_or(&[][..], Vec::as_slice);
        let body = match (req.method, what.split_once("?after=")) {
            (Method::Get, Some(("entries", after))) => {
                let after: u64 = after.parse().unwrap();
                let entries = entries.iter().filter(|e| e.seq > after).cloned().collect();
                Page {
                    entries,
                    more: false,
                }
                .to_bytes()
            }
            // The reader takes only those it asked for.
            _ if req.path.ends_with("/b/get") => Got {
                blobs: self.blobs.lock().unwrap().clone(),
                omitted: Vec::new(),
            }
            .to_bytes(),
            _ => Vec::new(),
        };
        Ok(Response { status: 200, body })
    }
}

impl Relay {
    pub(crate) fn serve(&self, log: &Log) {
        let entries = log.entries.clone();
        self.logs.lock().unwrap().insert(log.id, entries);
        self.blobs.lock().unwrap().extend(log.blobs.clone());
    }
}

pub(crate) struct Pc {
    pub id: [u8; 16],
    pub keys: Keys,
    pub access: Access,
    pub state: State,
    /// Where `sync.db` is, removed with the computer.
    _dir: tempfile::TempDir,
}

impl Pc {
    pub(crate) fn new(n: u8) -> Pc {
        let seed = DeviceSeed::from_bytes(&[n; 32]);
        let dir = tempfile::tempdir().unwrap();
        Pc {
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
            state: open(dir.path()),
            _dir: dir,
        }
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

    pub(crate) fn pull(&self, relay: &Relay, log: Id) -> Result<Pulled, SyncError> {
        pull(&self.state, relay, &self.access, log, &self.keys)
    }

    /// Pulls `log` and takes it as applied.
    pub(crate) fn read(&self, relay: &Relay, log: Id) {
        let pulled = self.pull(relay, log).unwrap();
        self.state.written(log, &[], Some(pulled.cursor)).unwrap();
    }

    pub(crate) fn head(&self, log: Id) -> Option<Head> {
        self.state.high_water(log).unwrap()
    }
}

/// A log as a test writes it, with the key of its epoch.
pub(crate) struct Log {
    pub id: Id,
    pub entries: Vec<Entry>,
    /// The sealed file of each put.
    blobs: Vec<Vec<u8>>,
    key: EpochKey,
    epoch: u32,
}

impl Log {
    pub(crate) fn new(id: Id) -> Log {
        Log {
            id,
            entries: Vec::new(),
            blobs: Vec::new(),
            key: EpochKey::random(),
            epoch: 1,
        }
    }

    /// The next entry, sent by `by`, whose sealed part is `body` given its place.
    pub(crate) fn entry(
        &mut self,
        by: &Pc,
        blobs: Vec<[u8; 32]>,
        clear: Clear,
        body: impl FnOnce(&Position) -> Vec<u8>,
    ) {
        let last = self.entries.last();
        let mut entry = Entry {
            suite: SUITE,
            org: ORG,
            log: self.id,
            seq: last.map_or(1, |e| e.seq + 1),
            prev: last.map_or([0; 32], Entry::hash),
            epoch: self.epoch,
            author: by.device().access,
            blobs,
            payload: Vec::new(),
            signature: [0; 64],
        };
        let position = Position {
            org: ORG.0,
            log: self.id.0,
            seq: entry.seq,
            prev: entry.prev,
            epoch: entry.epoch,
        };
        entry.payload = Payload {
            sealed: seal_payload(&self.key, &entry.header_bytes(), &body(&position)),
            clear,
        }
        .to_bytes();
        entry.sign(&by.access.key);
        self.entries.push(entry);
    }

    fn signed(&mut self, by: &Pc, op: Op, clear: Clear) {
        let identity = by.keys.seed.identity(ORG.0);
        self.entry(by, Vec::new(), clear.clone(), |at| {
            Sealed::Op(SignedOp::new(op, by.id, &identity, at, &clear)).to_bytes()
        });
    }

    /// An operation whose key goes to `to`.
    pub(crate) fn op(&mut self, by: &Pc, op: Op, to: &[&Pc]) {
        let to: Vec<_> = to.iter().map(|pc| pc.device().wrap).collect();
        let clear = Clear::new(ORG.0, self.id.0, self.epoch, &self.key, None, &to).unwrap();
        self.signed(by, op, clear);
    }

    /// A `NewEpoch` to `to`.
    pub(crate) fn rotate(&mut self, by: &Pc, to: &[&Pc]) {
        let from = self.epoch;
        let old = std::mem::replace(&mut self.key, EpochKey::random());
        self.epoch += 1;
        let epoch = self.epoch;
        let op = match self.id == ORG {
            true => Op::Team(TeamOp::NewEpoch { epoch }),
            false => Op::Folder(FolderOp::NewEpoch { epoch }),
        };
        let to: Vec<_> = to.iter().map(|pc| pc.device().wrap).collect();
        let back = Some((from, &old));
        let clear = Clear::new(ORG.0, self.id.0, epoch, &self.key, back, &to).unwrap();
        self.signed(by, op, clear);
    }

    /// A batch of one delete of file `file`, which fetches no blob.
    pub(crate) fn delete(&mut self, by: &Pc, file: u8) {
        let act = Act::Delete {
            file: [file; 16],
            base: 1,
        };
        self.change(by, act, Vec::new());
    }

    /// A batch of one put of `body` as the new file `file`.
    pub(crate) fn put(&mut self, by: &Pc, file: u8, body: &[u8]) {
        let ctx = FileCtx {
            org: ORG.0,
            log: self.id.0,
            epoch: self.epoch,
            file_id: [file; 16],
        };
        let sealed = seal_file(&self.key, &ctx, body);
        let blob = Sha256::digest(&sealed).into();
        self.blobs.push(sealed);
        let act = Act::Put {
            file: [file; 16],
            base: None,
            blob,
            path: format!("{file}.md"),
        };
        self.change(by, act, vec![blob]);
    }

    fn change(&mut self, by: &Pc, act: Act, blobs: Vec<[u8; 32]>) {
        let changes = Changes {
            device: by.id,
            at_ms: 1,
            changes: vec![Change {
                actor: ActorKind::Agent,
                act,
            }],
        };
        let identity = by.keys.seed.identity(ORG.0);
        self.entry(by, blobs, Clear::default(), |at| {
            let signed = SignedChanges::new(changes, &identity, at, &Clear::default());
            Sealed::Changes(signed).to_bytes()
        });
    }
}

/// A folder's first entry, `by` it, listing `members`.
pub(crate) fn create(log: &mut Log, by: &Pc, name: &str, members: Vec<(&Pc, Held)>) {
    let to: Vec<&Pc> = members.iter().map(|(pc, _)| *pc).collect();
    let op = Op::Folder(FolderOp::Create {
        name: name.into(),
        members: members
            .iter()
            .map(|(pc, right)| pc.member(*right))
            .collect(),
    });
    log.op(by, op, &to);
}

/// The team's first entry, by an owner's first computer.
fn genesis(team: &mut Log, first: &Pc, kit: &Pc) {
    let genesis = Op::Team(TeamOp::Genesis {
        person: PERSON,
        name: "Ada".into(),
        recovery: kit.device(),
        first: first.device(),
    });
    team.op(first, genesis, &[kit, first]);
}

/// The team's adding of `pc` as that owner's further computer.
fn add(team: &mut Log, by: &Pc, pc: &Pc) {
    let add = Op::Team(TeamOp::Change(Proposable::AddDevice {
        person: PERSON,
        name: "Ada".into(),
        device: pc.device(),
    }));
    team.op(by, add, &[pc]);
}

/// A folder of an owner's two computers from which the second is revoked and a new key begun, and
/// to which it is granted again where `again`, with a change after each step and a put while it is
/// out. Returns the relay
/// that serves it and the team, the team log's hash and the folder's length.
fn revoked(again: bool) -> (Relay, [u8; 32], usize) {
    let (mut first, second, kit) = (Pc::new(1), Pc::new(2), Pc::new(3));
    let mut team = Log::new(ORG);
    genesis(&mut team, &first, &kit);
    add(&mut team, &first, &second);
    first.keys.genesis = team.entries[0].hash();

    let mut plans = Log::new(PLANS);
    let members = vec![
        (&first, Held::Admin),
        (&second, Held::Write),
        (&kit, Held::Recover),
    ];
    create(&mut plans, &first, "plans", members);
    plans.delete(&first, 1);
    let revoke = Op::Folder(FolderOp::Revoke { device: second.id });
    plans.op(&first, revoke, &[]);
    plans.rotate(&first, &[&first, &kit]);
    plans.delete(&first, 2);
    plans.put(&first, 4, b"a note");
    if again {
        let member = second.member(Held::Write);
        plans.op(&first, Op::Folder(FolderOp::Grant { member }), &[&second]);
    }
    plans.delete(&first, 3);

    let relay = Relay::default();
    relay.serve(&team);
    relay.serve(&plans);
    (relay, team.entries[0].hash(), plans.entries.len())
}

/// The high water, the control entries kept, the changes applied and the cursor.
type Kept = (Option<Head>, Vec<u64>, Vec<u64>, u64);

/// What the second computer of `revoked` has of the folder once it has read it, for the first
/// time, `size` entries at a time.
fn read_in(relay: &Relay, genesis: [u8; 32], size: usize) -> Result<Kept, SyncError> {
    let most = Most {
        entries: size,
        ..MOST
    };
    read_within(relay, genesis, most)
}

/// `read_in`, held to the bounds of `most`.
fn read_within(relay: &Relay, genesis: [u8; 32], most: Most) -> Result<Kept, SyncError> {
    let mut pc = Pc::new(2);
    pc.keys.genesis = genesis;
    pc.read(relay, ORG);
    read_on(&pc, relay, PLANS, most)
}

/// What `pc` has of `log` once it has read on to its end, held to the bounds of `most`.
fn read_on(pc: &Pc, relay: &Relay, log: Id, most: Most) -> Result<Kept, SyncError> {
    let mut applied = Vec::new();
    for pulls in 0.. {
        assert!(pulls < 100, "a pull that says more moves on");
        let pulled = pull_within(&pc.state, relay, &pc.access, log, &pc.keys, most)?;
        pc.state.written(log, &[], Some(pulled.cursor)).unwrap();
        applied.extend(pulled.applied.iter().map(|change| change.seq));
        if !pulled.more {
            break;
        }
    }
    let control = pc.state.control(log).unwrap();
    let control = control.iter().map(|entry| entry.seq).collect();
    Ok((
        pc.head(log),
        control,
        applied,
        pc.state.cursor(log).unwrap(),
    ))
}

#[test]
fn a_computer_let_in_again_reads_the_same_at_every_batch_size() {
    let (relay, genesis, entries) = revoked(true);
    let whole = read_in(&relay, genesis, entries).unwrap();
    let (_, control, applied, cursor) = &whole;
    assert_eq!(control, &[1, 3, 4, 7]);
    assert_eq!((applied.as_slice(), *cursor), (&[2, 5, 6, 8][..], 8));
    for size in 1..entries {
        assert_eq!(read_in(&relay, genesis, size), Ok(whole.clone()), "{size}");
    }
}

#[test]
fn a_computer_let_in_again_reads_on_from_what_it_had_read() {
    // A member reads the team log. A partner reads none and pins its folder's first entry.
    for is_partner in [false, true] {
        let (relay, team, _) = revoked(true);
        let later = relay
            .logs
            .lock()
            .unwrap()
            .get_mut(&PLANS)
            .unwrap()
            .split_off(2);
        let mut pc = Pc::new(2);
        if is_partner {
            pc.keys.genesis = relay.logs.lock().unwrap()[&PLANS][0].hash();
        } else {
            pc.keys.genesis = team;
            pc.read(&relay, ORG);
        }
        pc.read(&relay, PLANS);
        relay
            .logs
            .lock()
            .unwrap()
            .get_mut(&PLANS)
            .unwrap()
            .extend(later);

        let one = Most { entries: 1, ..MOST };
        let (_, control, applied, cursor) = read_on(&pc, &relay, PLANS, one).unwrap();

        assert_eq!(control, [1, 3, 4, 7], "partner {is_partner}");
        assert_eq!(
            (applied, cursor),
            (vec![5, 6, 8], 8),
            "partner {is_partner}"
        );
    }
}

/// The team takes no computer back under the id or keys it had, so what its log can ask of a batch
/// is a computer added after a key change, and then removed.
#[test]
fn a_computer_added_after_a_key_change_reads_the_team_log_in_batches_until_removed() {
    let (first, mut second, kit) = (Pc::new(1), Pc::new(2), Pc::new(3));
    let mut team = Log::new(ORG);
    genesis(&mut team, &first, &kit);
    team.rotate(&first, &[&first, &kit]);
    add(&mut team, &first, &second);
    let relay = Relay::default();
    relay.serve(&team);
    second.keys.genesis = team.entries[0].hash();
    let one = Most { entries: 1, ..MOST };

    let (_, control, _, cursor) = read_on(&second, &relay, ORG, one).unwrap();

    assert_eq!((control, cursor), (vec![1, 2, 3], 3));
    let removal = Proposable::RemoveDevice { device: second.id };
    team.op(&first, Op::Team(TeamOp::Change(removal)), &[]);
    team.rotate(&first, &[&first, &kit]);
    relay.serve(&team);
    let read = read_on(&second, &relay, ORG, one);
    assert_eq!(read, Err(SyncError::Removed));
}

#[test]
fn a_computer_that_stays_revoked_is_removed_at_every_batch_size() {
    let (relay, genesis, entries) = revoked(false);
    for size in 1..=entries {
        let read = read_in(&relay, genesis, size);
        assert_eq!(read, Err(SyncError::Removed), "{size}");
    }
}

#[test]
fn a_computer_not_listed_reads_on_no_further_than_the_bounds() {
    let (relay, genesis, entries) = revoked(true);
    let whole = read_in(&relay, genesis, entries);
    // From the revoke to the grant that lists it again it holds three entries. The put lists a
    // blob, so it is not one of them.
    let most = |carried_entries, carried_bytes| Most {
        entries: 1,
        carried_entries,
        carried_bytes,
        ..MOST
    };
    let read = |most| read_within(&relay, genesis, most);
    assert_eq!(read(most(3, MOST.carried_bytes)), whole);
    let too_much = Err(SyncError::Refused(413));
    assert_eq!(read(most(2, MOST.carried_bytes)), too_much);
    assert_eq!(read(most(3, 1)), too_much);
}

/// A batch takes entries while it is under its bytes, so it ends at or past them.
#[test]
fn a_whole_batch_is_never_past_the_bytes_carried() {
    let (relay, genesis, entries) = revoked(true);
    let whole = read_in(&relay, genesis, entries);
    let bytes_of = |n| {
        let logs = relay.logs.lock().unwrap();
        let first = logs[&PLANS][..n].iter();
        first.map(|entry| entry.payload.len()).sum::<usize>()
    };
    let (three, four) = (bytes_of(3), bytes_of(4));
    // One byte short of the first four entries, so they are one batch.
    let most = |carried_bytes| Most {
        bytes: four - 1,
        carried_bytes,
        ..MOST
    };
    let read = |most| read_within(&relay, genesis, most);
    assert_eq!(read(most(four - 1)), whole);
    assert_eq!(read(most(three)), whole);
    assert_eq!(read(most(three - 1)), Err(SyncError::Refused(413)));
}

/// A computer that pins the first entry of `log` and reads no team log.
fn partner(n: u8, log: &Log) -> Pc {
    let mut pc = Pc::new(n);
    pc.keys.genesis = log.entries[0].hash();
    pc
}

/// A folder with one change, a relay that serves it, its owner, and a reader of it.
fn one_change() -> (Relay, Log, Pc, Pc) {
    let first = Pc::new(1);
    let mut plans = Log::new(PLANS);
    let reader = Pc::new(2);
    let members = vec![(&first, Held::Admin), (&reader, Held::Write)];
    create(&mut plans, &first, "plans", members);
    plans.delete(&first, 1);
    let relay = Relay::default();
    relay.serve(&plans);
    let reader = partner(2, &plans);
    (relay, plans, first, reader)
}

/// The cursor, whether there is more, and the changes applied, of a pull of three entries.
fn pull_three(pc: &Pc, relay: &Relay) -> (u64, bool, Vec<u64>) {
    let most = Most { entries: 3, ..MOST };
    let pulled = pull_within(&pc.state, relay, &pc.access, PLANS, &pc.keys, most).unwrap();
    pc.state.written(PLANS, &[], Some(pulled.cursor)).unwrap();
    let applied = pulled.applied.iter().map(|change| change.seq).collect();
    (pulled.cursor, pulled.more, applied)
}

/// A relay whose list lags takes entries of a computer the folder does not list, and here they
/// fill the batch that starts at the cursor, so it takes a further one to pass them.
#[test]
fn a_pull_says_more_where_the_next_one_starts_further_on() {
    let (relay, mut plans, first, reader) = one_change();
    reader.read(&relay, PLANS);
    let unlisted = Pc::new(9);
    plans.delete(&unlisted, 2);
    plans.delete(&unlisted, 2);
    plans.delete(&first, 3);
    relay.serve(&plans);

    assert_eq!(pull_three(&reader, &relay), (2, true, vec![]));
    assert_eq!(pull_three(&reader, &relay), (5, false, vec![5]));
}

/// Else a caller would pull the same batch for as long as the log ends in such entries.
#[test]
fn a_pull_says_no_more_where_the_next_one_would_start_no_further_on() {
    let (relay, mut plans, _, reader) = one_change();
    reader.pull(&relay, PLANS).unwrap();
    reader.state.written(PLANS, &[], Some(1)).unwrap();
    let unlisted = Pc::new(9);
    for _ in 0..5 {
        plans.delete(&unlisted, 2);
    }
    relay.serve(&plans);

    assert_eq!(pull_three(&reader, &relay), (2, false, vec![2]));
}
