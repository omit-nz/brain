//! `brain_sync::join` against the relay's own logic, run in process: an owner's computer approves
//! another that asks, over the world `sync_log` builds.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use brain_seal::{
    Anchor, Canonical, Device, DeviceSeed, Logged, Op, Payload, Position, Proposable, Role, Sealed,
    Team, TeamOp, log_keys, open_payload,
};
use brain_sync::join::{
    Approved, Approving, Invite, JoinError, Joining, Pending, Polled, Whose, open_requests,
};
use brain_sync::{Access, Keys, Offline, State, Transport, pull};
use brain_wire::{
    AccessState, Entry, JoinDone, JoinRefuse, Joins, Method, Page, Request, Response, Wire,
};

use crate::sync_log::{
    Computer, FOLDER, ORG, PERSON, Relay, World, commit, get, listed, opened, send,
};

/// The relay as the joining computer reaches it, keeping what it asked for.
struct Asked<'a> {
    relay: &'a Relay,
    paths: Mutex<Vec<String>>,
}

impl Transport for Asked<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        self.paths.lock().unwrap().push(req.path.clone());
        self.relay.send(req)
    }
}

fn invite(world: &World) -> Invite {
    Invite {
        relay: world.first.keys.relay.clone(),
        org: ORG,
        log: None,
        ticket: "a ticket".into(),
        inviter: world.first.keys.seed.identity(ORG.0).public().hash(),
        genesis: world.first.keys.genesis,
    }
}

const SEED: [u8; 32] = [4; 32];

fn seed() -> DeviceSeed {
    DeviceSeed::from_bytes(&SEED)
}

/// The number of the one open request, once there is one.
fn first_open(relay: &Relay, by: &Computer) -> u64 {
    loop {
        let open = open_requests(relay, &by.access, &by.keys).unwrap();
        if let Some(join) = open.iter().find(|join| !join.answered) {
            return join.n;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Polls until the approver has answered, and gives the code to type there.
fn challenged(joining: &mut Joining, relay: &dyn Transport) -> String {
    loop {
        if let Polled::Challenged { approve_code } = joining.poll(relay).unwrap() {
            return approve_code.text().to_owned();
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn welcomed(joining: &mut Joining, relay: &dyn Transport) {
    while !matches!(joining.poll(relay).unwrap(), Polled::Welcomed) {
        thread::sleep(Duration::from_millis(10));
    }
}

/// What passes between the two people: the codes each reads out.
struct Spoken {
    approve: Receiver<String>,
    finish: Sender<String>,
}

fn pair() -> (Sender<String>, Receiver<String>, Spoken) {
    let (approve_out, approve) = channel();
    let (finish, finish_in) = channel();
    (approve_out, finish_in, Spoken { approve, finish })
}

/// The approver's side up to the two codes.
fn answer(world: &World, spoken: &Spoken, whose: Whose) -> (Approving, String) {
    let first = &world.first;
    let n = first_open(&world.relay, first);
    let mut approving = Approving::open(&world.relay, &first.access, &first.keys, n).unwrap();
    approving.whose(whose);
    let finish = approving.challenge(&world.relay, &first.keys).unwrap();
    spoken.finish.send(finish.text().to_owned()).unwrap();
    (approving, spoken.approve.recv().unwrap())
}

/// The team as the whole log the relay holds says it is, read with the first computer's key.
fn team(world: &World) -> Team {
    let page: Page = get(&world.relay, &world.first, ORG, "entries?after=0");
    let read: Vec<(Vec<u8>, Payload)> = page
        .entries
        .iter()
        .map(|e| (e.header_bytes(), Payload::from_bytes(&e.payload).unwrap()))
        .collect();
    let logged: Vec<Logged> = page
        .entries
        .iter()
        .zip(&read)
        .map(|(entry, (header, payload))| Logged {
            position: position(entry),
            hash: entry.hash(),
            header,
            payload,
        })
        .collect();
    let seed = &world.first.keys.seed;
    let anchor = Anchor::Pinned(world.first.keys.genesis);
    let keys = log_keys(&logged, seed, ORG.0, &anchor).unwrap();
    let mut team: Option<Team> = None;
    for held in &logged {
        let at = held.position;
        let (_, key) = keys.iter().find(|(epoch, _)| *epoch == at.epoch).unwrap();
        let plain = open_payload(key, held.header, &held.payload.sealed).unwrap();
        let Sealed::Op(op) = Sealed::from_bytes(&plain).unwrap() else {
            panic!("a team log holds no file");
        };
        let clear = &held.payload.clear;
        match &mut team {
            None => team = Some(Team::from_genesis(&op, &at, clear, held.hash).unwrap()),
            Some(team) => team.apply(&op, &at, clear, held.hash).unwrap(),
        }
    }
    team.unwrap()
}

fn position(entry: &Entry) -> Position {
    Position {
        org: entry.org.0,
        log: entry.log.0,
        seq: entry.seq,
        prev: entry.prev,
        epoch: entry.epoch,
    }
}

#[test]
fn a_second_computer_joins_by_two_codes() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    first.state.set_folder(FOLDER, first.dir()).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let transport = Asked {
                relay,
                paths: Mutex::default(),
            };
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(&transport, &invite, seed(), "Laptop").unwrap();
            approve.send(challenged(&mut joining, &transport)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, &transport);
            let welcome = joining.finish(&transport, &state, &code).unwrap();
            // Nothing is pulled before the finish code.
            let paths = transport.paths.lock().unwrap();
            assert!(paths.iter().all(|path| path.contains("/join")), "{paths:?}");
            assert!(state.control(ORG).unwrap().is_empty());
            assert_eq!(
                state.high_water(ORG).unwrap().unwrap().seq,
                welcome.team_seq
            );
            // The new computer reads the team and the folder it was granted.
            let keys = Keys {
                seed: seed(),
                org: ORG,
                genesis: invite.genesis,
                inviter: invite.inviter,
                machine: [0; 32],
                relay: invite.relay.clone(),
            };
            let access = Access {
                key: seed().access(ORG.0),
                ticket: invite.ticket.clone(),
            };
            for log in [ORG, FOLDER] {
                let pulled = pull(&state, relay, &access, log, &keys).unwrap();
                assert!(pulled.skipped.is_empty(), "{:?}", pulled.skipped);
            }
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        let approved = approving
            .approve(relay, &first.state, &first.keys, &code)
            .unwrap();
        assert!(matches!(approved, Approved::Welcome(_)));
    });
    let team = team(&world);
    assert_eq!(team.computers().len(), 3);
    assert_eq!(team.people().len(), 1);
    let new = team
        .computers()
        .into_iter()
        .find(|c| c.device.computer == "laptop")
        .unwrap();
    assert!(new.confirmed);
}

/// Writes one team operation by hand, as `by`, with the access list it leaves.
fn by_hand(world: &World, by: &Computer, op: TeamOp, wraps: &[Device]) {
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let before = page.entries.last().unwrap();
    let mut after = team(world);
    let made = world.control(before, Op::Team(op), by, by, wraps);
    let (signed, clear) = opened(&world.team_key, &made);
    after
        .apply(&signed, &position(&made), &clear, made.hash())
        .unwrap();
    let now: AccessState = get(&world.relay, by, ORG, "access");
    let access = Some((now.version, now.epoch, listed(after.access_list())));
    commit(&world.relay, by, vec![made], access);
}

/// Another computer asks with `seed` and does its side to the end, while the owner's side is
/// `approving`, which has the codes.
fn joining(world: &World, seed: [u8; 32], whose: Whose) -> Approved {
    let invite = invite(world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    let first = &world.first;
    thread::scope(|scope| {
        scope.spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let seed = DeviceSeed::from_bytes(&seed);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, relay);
            joining.finish(relay, &state, &code).unwrap();
        });
        let (approving, code) = answer(world, &spoken, whose);
        approving
            .approve(relay, &first.state, &first.keys, &code)
            .unwrap()
    })
}

#[test]
fn with_two_owners_a_join_waits_for_the_second_and_resumes_from_its_bytes() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let Approved::Welcome(_) = joining(&world, SEED, Whose::New("Grace".into())) else {
        panic!("one owner needs no second yes");
    };
    let grace = team(&world)
        .people()
        .into_iter()
        .find(|p| p.name == "Grace")
        .unwrap();
    let promote = Proposable::SetRole {
        person: grace.id,
        role: Role::Owner,
    };
    by_hand(&world, first, TeamOp::Change(promote), &[]);
    let mut theirs = Computer::new(SEED[0]);
    theirs.id = team(&world)
        .computers()
        .into_iter()
        .find(|c| c.person == grace.id)
        .unwrap()
        .device
        .id;

    const THIRD: [u8; 32] = [5; 32];
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let seed = DeviceSeed::from_bytes(&THIRD);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, relay);
            joining.finish(relay, &state, &code).unwrap();
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        let approved = approving
            .approve(relay, &first.state, &first.keys, &code)
            .unwrap();
        let Approved::Waiting(pending) = approved else {
            panic!("a second owner was not asked");
        };
        assert_eq!(team(&world).computers().len(), 3);
        let kept = pending.to_bytes();
        let resume = || {
            let pending = Pending::from_bytes(&kept).unwrap();
            Approving::resume(relay, &first.state, &first.access, &first.keys, pending)
        };
        assert!(matches!(resume(), Err(JoinError::Refused(_))));

        let proposal = team(&world).pending().remove(0);
        let Proposable::AddDevice { device, .. } = proposal.ops[0].clone() else {
            panic!("not the computer");
        };
        let yes = TeamOp::Approve {
            proposals: vec![proposal.hash],
        };
        by_hand(&world, &theirs, yes, &[device]);
        resume().unwrap();
    });
    let team = team(&world);
    assert_eq!(team.computers().len(), 4);
    // Both that joined are confirmed; the world's second computer never was.
    let joined: Vec<bool> = team
        .computers()
        .into_iter()
        .filter(|c| c.device.computer == "desk")
        .map(|c| c.confirmed)
        .collect();
    assert_eq!(joined, [true, true]);
}

#[test]
fn a_wrong_or_missing_done_removes_the_computer_again() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
            welcomed(&mut joining, relay);
            // A proof that is none, under the key that opened the request.
            let proof = JoinDone { proof: vec![1] };
            let mut new = Computer::new(4);
            new.access.key = seed().access(ORG.0);
            let reply = send(
                relay,
                &new,
                ORG,
                "join/1/done",
                Method::Post,
                proof.to_bytes(),
            );
            assert_eq!(reply.status, 200);
        });
        let (approving, code) = answer(&world, &spoken, Whose::New("Grace".into()));
        let approved = approving.approve(relay, &first.state, &first.keys, &code);
        assert!(matches!(approved, Err(JoinError::Mismatch)));
    });
    let team = team(&world);
    assert_eq!(team.computers().len(), 2);
    assert_eq!(team.removed().len(), 1);
    // The log's key changed with the removal.
    assert_eq!(team.epoch(), 2);
}

#[test]
fn a_wrong_approve_code_ends_the_request_and_adds_nothing() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
        });
        let (approving, code) = answer(&world, &spoken, Whose::New("Grace".into()));
        let wrong = if code.starts_with('A') { "B" } else { "A" };
        let wrong = format!("{wrong}{}", &code[1..]);
        let approved = approving.approve(relay, &first.state, &first.keys, &wrong);
        assert!(matches!(approved, Err(JoinError::Mismatch)));
    });
    assert_eq!(team(&world).computers().len(), 2);
}

#[test]
fn a_challenge_the_inviter_did_not_sign_gets_no_reveal_and_the_wait_ends_with_the_request() {
    let world = World::new();
    let first = &world.first;
    let mut invite = invite(&world);
    invite.inviter[0] ^= 1;
    let relay = &world.relay;
    let admin = Computer::new(1);
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            let refused = loop {
                match joining.poll(relay) {
                    Ok(Polled::Waiting) => thread::sleep(Duration::from_millis(10)),
                    other => break other.map(|_| ()),
                }
            };
            assert!(matches!(refused, Err(JoinError::NotTheInviter)));
            let joins: Joins = get(relay, &admin, ORG, "join");
            assert!(joins.open[0].reveal.is_none());
            // The request ending is what ends the approver's wait.
            let body = JoinRefuse.to_bytes();
            send(relay, &admin, ORG, "join/1/refuse", Method::Post, body);
        });
        let n = first_open(relay, first);
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        let waited = approving.challenge(relay, &first.keys);
        assert!(matches!(waited, Err(JoinError::Expired)));
    });
}

#[test]
fn the_sixth_open_request_is_refused() {
    let world = World::new();
    let invite = invite(&world);
    for n in 0..5 {
        let seed = DeviceSeed::from_bytes(&[20 + n; 32]);
        assert!(Joining::start(&world.relay, &invite, seed, "laptop").is_ok());
    }
    let sixth = Joining::start(&world.relay, &invite, seed(), "laptop");
    assert!(matches!(sixth, Err(JoinError::Refused(_))));
}
