//! `brain_sync::join` against the relay's own logic, run in process: an owner's computer approves
//! another that asks, over the world `sync_log` builds.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use brain_seal::codes::{Number, commit as commitment_to};
use brain_seal::join::{Asked as JoinAsked, Challenge, Reveal, SignedWelcome, Welcome};
use brain_seal::{
    Anchor, Canonical, Device, DeviceSeed, JoinSeed, Logged, Op, Payload, Position, Proposable,
    Role, Sealed, Team, TeamOp, WrapCtx, WrapKind, log_keys, open_payload, unwrap, wrap,
};
use brain_sync::join::{
    Approved, Approving, Invite, JoinError, Joining, Pending, Polled, Whose, open_requests,
};
use brain_sync::{Access, Keys, Offline, State, Transport, pull};
use brain_wire::{
    AccessState, Entry, JoinChallenge, JoinDone, JoinOpened, JoinRefuse, JoinRequest, JoinReveal,
    JoinState, JoinWelcome, Joins, Method, Page, Request, Response, Wire,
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

/// Whether the relay lists the computer of `seed` on the folder's log.
fn reads_folder(world: &World, seed: [u8; 32]) -> bool {
    let key = DeviceSeed::from_bytes(&seed).access(ORG.0).verifying_key();
    let listed: AccessState = get(&world.relay, &world.first, FOLDER, "access");
    listed.keys.iter().any(|l| l.key == key.to_bytes())
}

#[test]
fn a_second_computer_joins_by_two_codes() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    first.state.set_folder(FOLDER, first.dir()).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let (granted, wait_for_grant) = channel();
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
            // The new computer reads the team, and the folder once the confirm has been
            // followed by its grant.
            wait_for_grant.recv().unwrap();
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
        granted.send(()).unwrap();
    });
    assert!(reads_folder(&world, SEED), "no grant after the confirm");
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

/// Makes Grace, who joins here, a second owner, and returns her computer.
fn second_owner(world: &World) -> Computer {
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let Approved::Welcome(_) = joining(world, SEED, Whose::New("Grace".into())) else {
        panic!("one owner needs no second yes");
    };
    let grace = team(world)
        .people()
        .into_iter()
        .find(|p| p.name == "Grace")
        .unwrap();
    let promote = Proposable::SetRole {
        person: grace.id,
        role: Role::Owner,
    };
    by_hand(world, first, TeamOp::Change(promote), &[]);
    let mut theirs = Computer::new(SEED[0]);
    theirs.id = team(world)
        .computers()
        .into_iter()
        .find(|c| c.person == grace.id)
        .unwrap()
        .device
        .id;
    theirs
}

#[test]
fn with_two_owners_a_join_waits_for_the_second_and_resumes_from_its_bytes() {
    let world = World::new();
    let first = &world.first;
    let theirs = second_owner(&world);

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

/// Joins `SEED` up to the welcome, then does `instead` of proving the finish code.
fn unproved(world: &World, instead: impl FnOnce() + Send) {
    let first = &world.first;
    let invite = invite(world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
            welcomed(&mut joining, relay);
            instead();
        });
        let (approving, code) = answer(world, &spoken, Whose::Existing(PERSON));
        let approved = approving.approve(relay, &first.state, &first.keys, &code);
        assert!(matches!(
            approved,
            Err(JoinError::Mismatch | JoinError::Expired)
        ));
    });
}

#[test]
fn a_wrong_or_missing_done_removes_the_computer_again() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    first.state.set_folder(FOLDER, first.dir()).unwrap();
    let relay = &world.relay;
    // A proof that is none, under the key that opened the request.
    unproved(&world, || {
        let mut new = Computer::new(SEED[0]);
        new.access.key = seed().access(ORG.0);
        let proof = JoinDone { proof: vec![1] }.to_bytes();
        let reply = send(relay, &new, ORG, "join/1/done", Method::Post, proof);
        assert_eq!(reply.status, 200);
    });
    let after = team(&world);
    assert_eq!(after.computers().len(), 2);
    assert_eq!(after.removed().len(), 1);
    // The log's key changed with the removal, and no folder was ever granted.
    assert_eq!(after.epoch(), 2);
    assert!(!reads_folder(&world, SEED));

    // No proof at all: the request ends first.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let relay = &world.relay;
    unproved(&world, || {
        let admin = Computer::new(1);
        let body = JoinRefuse.to_bytes();
        send(relay, &admin, ORG, "join/1/refuse", Method::Post, body);
    });
    assert_eq!(team(&world).computers().len(), 2);

    // A removed computer's person joins again, with new keys.
    let Approved::Welcome(_) = joining(&world, [6; 32], Whose::Existing(PERSON)) else {
        panic!("one owner needs no second yes");
    };
    assert_eq!(team(&world).computers().len(), 3);
}

#[test]
fn a_welcome_the_inviter_did_not_sign_or_for_another_request_is_refused() {
    let world = World::new();
    let first = &world.first;
    let relay = &world.relay;
    let stranger = DeviceSeed::from_bytes(&[9; 32]).identity(ORG.0);
    let inviter = first.keys.seed.identity(ORG.0);
    for (n, key, request, not_the_inviter) in [(1, &stranger, 1, true), (2, &inviter, 7, false)] {
        let invite = invite(&world);
        let (approve, finish, spoken) = pair();
        thread::scope(|scope| {
            scope.spawn(move || {
                let dir = tempfile::tempdir().unwrap();
                let state = State::open(&dir.path().join("sync.db")).unwrap();
                let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
                approve.send(challenged(&mut joining, relay)).unwrap();
                let code = finish.recv().unwrap();
                welcomed(&mut joining, relay);
                let refused = joining.finish(relay, &state, &code);
                match refused {
                    Err(JoinError::NotTheInviter) => assert!(not_the_inviter),
                    Err(JoinError::Refused(_)) => assert!(!not_the_inviter),
                    other => panic!("{:?}", other.map(|_| ())),
                }
                assert_eq!(state.high_water(ORG).unwrap(), None);
            });
            let (_approving, _) = answer(&world, &spoken, Whose::Existing(PERSON));
            let welcome = Welcome {
                team_seq: 2,
                team_hash: [0; 32],
                joiner: seed().identity(ORG.0).public().hash(),
                request,
            };
            let signed = SignedWelcome::sign(welcome, key);
            let ctx = WrapCtx {
                kind: WrapKind::Welcome,
                org: ORG.0,
                log: ORG.0,
                epoch: 0,
            };
            let sealed = wrap(&seed().wrap_key(ORG.0).1, &ctx, &signed.to_bytes()).unwrap();
            let body = JoinWelcome { sealed }.to_bytes();
            let path = format!("join/{n}/welcome");
            let reply = send(relay, first, ORG, &path, Method::Post, body);
            assert_eq!(reply.status, 200);
        });
    }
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

#[test]
fn a_waiting_proposal_is_withdrawn_once_its_request_has_ended() {
    let world = World::new();
    let first = &world.first;
    second_owner(&world);
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let seed = DeviceSeed::from_bytes(&[5; 32]);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        let approved = approving.approve(relay, &first.state, &first.keys, &code);
        let Ok(Approved::Waiting(pending)) = approved else {
            panic!("a second owner was not asked");
        };
        assert_eq!(team(&world).pending().len(), 1);
        let admin = Computer::new(1);
        let path = format!("join/{}/refuse", pending.request);
        let body = JoinRefuse.to_bytes();
        send(relay, &admin, ORG, &path, Method::Post, body);
        let resumed = Approving::resume(relay, &first.state, &first.access, &first.keys, pending);
        assert!(matches!(resumed, Err(JoinError::Expired)));
    });
    assert!(team(&world).pending().is_empty());
    assert_eq!(team(&world).computers().len(), 3);
}

/// The relay as a computer reaches it where its answers are changed on the way.
struct Meddled<'a, F> {
    relay: &'a Relay,
    change: F,
}

impl<F: Fn(&Request, &mut Vec<u8>) + Send + Sync> Transport for Meddled<'_, F> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let mut reply = self.relay.send(req.clone())?;
        if reply.status == 200 {
            (self.change)(&req, &mut reply.body);
        }
        Ok(reply)
    }
}

/// Ends request 1 when dropped, so that a test that fails on the joiner's side does not leave the
/// approver waiting for the relay to end it.
struct Ends<'a>(&'a Relay);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        let admin = Computer::new(1);
        let body = JoinRefuse.to_bytes();
        send(self.0, &admin, ORG, "join/1/refuse", Method::Post, body);
    }
}

/// The context every message of a join is sealed under here.
fn sealed_as(kind: WrapKind) -> WrapCtx {
    WrapCtx {
        kind,
        org: ORG.0,
        log: ORG.0,
        epoch: 0,
    }
}

#[test]
fn a_swapped_reply_key_gives_a_code_mismatch() {
    let world = World::new();
    let first = &world.first;
    let invite = invite(&world);
    let relay = &world.relay;
    let (theirs, swapped) = JoinSeed::random().reply_key(ORG.0);
    let asked: Mutex<Option<Vec<u8>>> = Mutex::default();
    let resealed = AtomicBool::new(false);
    // The approver is shown a key of the relay's own.
    let to_approver = Meddled {
        relay,
        change: |req: &Request, body: &mut Vec<u8>| {
            if req.method == Method::Get && req.path.ends_with("/join") {
                let mut joins = Joins::from_bytes(body).unwrap();
                for join in &mut joins.open {
                    *asked.lock().unwrap() = Some(join.request.reply.clone());
                    join.request.reply = swapped.0.to_vec();
                }
                *body = joins.to_bytes();
            }
        },
    };
    // And the joiner the challenge, sealed again to its own.
    let to_joiner = Meddled {
        relay,
        change: |req: &Request, body: &mut Vec<u8>| {
            if req.method != Method::Get || !req.path.ends_with("/join/1") {
                return;
            }
            let mut held = JoinState::from_bytes(body).unwrap();
            if let Some(challenged) = &mut held.challenged {
                let sealed = &mut challenged.challenge.sealed;
                let ctx = sealed_as(WrapKind::Challenge);
                let plain = unwrap(&theirs, &ctx, sealed).unwrap();
                let real = asked.lock().unwrap().clone().unwrap();
                let real = brain_seal::WrapPublic(Box::new(real.try_into().unwrap()));
                *sealed = wrap(&real, &ctx, &plain).unwrap();
                *body = held.to_bytes();
                resealed.store(true, Ordering::Relaxed);
            }
        },
    };
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ends = Ends(relay);
            let mut joining = Joining::start(&to_joiner, &invite, seed(), "laptop").unwrap();
            let refused = loop {
                match joining.poll(&to_joiner) {
                    Ok(Polled::Waiting) => thread::sleep(Duration::from_millis(10)),
                    other => break other.map(|_| ()),
                }
            };
            assert!(matches!(refused, Err(JoinError::NotTheInviter)));
            let admin = Computer::new(1);
            let joins: Joins = get(relay, &admin, ORG, "join");
            assert!(joins.open[0].reveal.is_none());
        });
        let n = first_open(relay, first);
        let mut approving = Approving::open(&to_approver, &first.access, &first.keys, n).unwrap();
        let waited = approving.challenge(&to_approver, &first.keys);
        assert!(matches!(waited, Err(JoinError::Expired)));
    });
    assert!(resealed.load(Ordering::Relaxed), "nothing was swapped");

    // A joiner that reveals anyway: it committed to its own reply key, and the approver was shown
    // another.
    let world = World::new();
    let approved = by_hand_joiner(&world, |_| {}, true);
    assert!(matches!(approved, Err(JoinError::Mismatch)));
}

#[test]
fn a_join_finished_too_late_adds_nothing() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            // No proof is sent, so this is also how the request ends.
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, relay);
            // By this computer's clock the request ended long ago.
            let late = Meddled {
                relay,
                change: |req: &Request, body: &mut Vec<u8>| {
                    if req.method == Method::Get && req.path.ends_with("/join/1") {
                        let mut held = JoinState::from_bytes(body).unwrap();
                        held.expires_ms = 0;
                        *body = held.to_bytes();
                    }
                },
            };
            let finished = joining.finish(&late, &state, &code);
            assert!(matches!(finished, Err(JoinError::Expired)));
            assert_eq!(state.high_water(ORG).unwrap(), None);
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        let approved = approving.approve(relay, &first.state, &first.keys, &code);
        assert!(matches!(approved, Err(JoinError::Expired)));
    });
    assert_eq!(team(&world).computers().len(), 2);
}

/// Asks to join by hand, because `Joining` draws its own id and keys: `pick` changes the
/// computer's record, and with `swapped` the approver is shown another reply key than the one
/// committed to. Gives what the approver says to it.
fn by_hand_joiner(
    world: &World,
    pick: fn(&mut Device),
    swapped: bool,
) -> Result<Approved, JoinError> {
    let (approve, finish, spoken) = pair();
    let (over, ended) = channel::<()>();
    let relay = &world.relay;
    let first = &world.first;
    thread::scope(|scope| {
        scope.spawn(move || {
            let _finish = finish;
            let new = Computer::new(7);
            let mut device = new.device();
            device.computer = "desk".into();
            pick(&mut device);
            let number = Number::random();
            let (secret, reply) = JoinSeed::random().reply_key(ORG.0);
            let commitment = commitment_to(&device, &reply, None, &number);
            let (secret, shown) = if swapped {
                JoinSeed::random().reply_key(ORG.0)
            } else {
                (secret, reply.clone())
            };
            let request = JoinRequest {
                commitment,
                reply: shown.0.to_vec(),
            };
            let body = request.to_bytes();
            let opened = send(relay, &new, ORG, "join", Method::Post, body);
            let n = JoinOpened::from_bytes(&opened.body).unwrap().n;
            let path = format!("join/{n}");
            let challenged = loop {
                let held: JoinState = get(relay, &new, ORG, &path);
                if let Some(challenged) = held.challenged {
                    break challenged;
                }
                thread::sleep(Duration::from_millis(10));
            };
            let sealed = &challenged.challenge.sealed;
            let plain = unwrap(&secret, &sealed_as(WrapKind::Challenge), sealed).unwrap();
            let challenge = Challenge::from_bytes(&plain).unwrap();
            let reveal = Reveal {
                device,
                old_name: None,
                number,
            };
            let asked = JoinAsked {
                org: ORG.0,
                log: ORG.0,
                request: n,
                commitment,
                reply: shown,
            };
            let opener = new.access.key.verifying_key().to_bytes();
            // A swapped key has no codes to read out: the commitment does not match it.
            if let Ok(codes) = reveal.check(&asked, &opener, &challenge.number) {
                approve.send(codes.approve.text().to_owned()).unwrap();
            }
            let ctx = sealed_as(WrapKind::Reveal);
            let sealed = wrap(&challenge.reply, &ctx, &reveal.to_bytes()).unwrap();
            let body = JoinReveal { sealed }.to_bytes();
            let at = format!("{path}/reveal");
            send(relay, &new, ORG, &at, Method::Post, body);
            // A computer that was let in is welcomed: end the request then, so that the test
            // fails at once instead of waiting for a proof.
            while ended.try_recv() == Err(TryRecvError::Empty) {
                let joins: Joins = get(relay, &Computer::new(1), ORG, "join");
                if joins.open.iter().any(|join| join.welcome.is_some()) {
                    drop(Ends(relay));
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let _over = over;
        let n = first_open(relay, first);
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        approving.whose(Whose::Existing(PERSON));
        approving.challenge(relay, &first.keys)?;
        let code = spoken.approve.recv().unwrap();
        approving.approve(relay, &first.state, &first.keys, &code)
    })
}

#[test]
fn a_joiner_that_picks_a_listed_id_or_key_is_refused() {
    let picks: [fn(&mut Device); 4] = [
        |device| device.id = Computer::new(1).id,
        |device| device.identity = Computer::new(1).device().identity,
        |device| device.wrap = Computer::new(1).device().wrap,
        // The recovery kit's id.
        |device| device.id = Computer::new(3).id,
    ];
    for pick in picks {
        let world = World::new();
        world.first.sync(&world.relay).unwrap();
        let before = team(&world).computers().len();
        let approved = by_hand_joiner(&world, pick, false);
        assert!(
            matches!(approved, Err(JoinError::Refused("the relay refused"))),
            "{:?}",
            approved.map(|_| ())
        );
        assert_eq!(team(&world).computers().len(), before);
    }

    // A listed access key cannot even ask: the relay refuses the request it signs.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let (_, reply) = JoinSeed::random().reply_key(ORG.0);
    let request = JoinRequest {
        commitment: [0; 32],
        reply: reply.0.to_vec(),
    };
    let body = request.to_bytes();
    let asked = send(&world.relay, &world.first, ORG, "join", Method::Post, body);
    assert_ne!(asked.status, 200);
}

/// A wrap is its suite byte, X-Wing's encapsulated key, then the text and its tag.
const WRAPPED: usize = 1 + 1120 + 16;

#[test]
fn every_join_message_is_sealed_with_x_wing() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    let posted: Mutex<Vec<(String, Vec<u8>)>> = Mutex::default();
    let kept = |req: &Request, _: &mut Vec<u8>| {
        if req.method == Method::Post {
            let mut posted = posted.lock().unwrap();
            posted.push((req.path.clone(), req.body.clone()));
        }
    };
    let seen = Meddled {
        relay,
        change: kept,
    };
    thread::scope(|scope| {
        let seen = &seen;
        scope.spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(seen, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, seen)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, seen);
            joining.finish(seen, &state, &code).unwrap();
        });
        let n = first_open(relay, first);
        let mut approving = Approving::open(seen, &first.access, &first.keys, n).unwrap();
        approving.whose(Whose::Existing(PERSON));
        let code = approving.challenge(seen, &first.keys).unwrap();
        spoken.finish.send(code.text().to_owned()).unwrap();
        let code = spoken.approve.recv().unwrap();
        approving
            .approve(seen, &first.state, &first.keys, &code)
            .unwrap();
    });
    let sealed = |step: &str| {
        let posted = posted.lock().unwrap();
        let (_, body) = posted
            .iter()
            .find(|(path, _)| path.ends_with(step))
            .unwrap();
        body.clone()
    };
    let challenge = JoinChallenge::from_bytes(&sealed("/challenge"))
        .unwrap()
        .sealed;
    let reveal = JoinReveal::from_bytes(&sealed("/reveal")).unwrap().sealed;
    let welcome = JoinWelcome::from_bytes(&sealed("/welcome")).unwrap().sealed;

    // The joiner holds the key its welcome is sealed to.
    let (secret, _) = seed().wrap_key(ORG.0);
    let plain = unwrap(&secret, &sealed_as(WrapKind::Welcome), &welcome).unwrap();
    assert_eq!(welcome.len(), WRAPPED + plain.len());

    // The other two are sealed to keys made for this request, so they are held to the length of
    // a message of the same shape.
    let (_, reply) = JoinSeed::random().reply_key(ORG.0);
    let asked = JoinAsked {
        org: ORG.0,
        log: ORG.0,
        request: 1,
        commitment: [0; 32],
        reply: reply.clone(),
    };
    let inviter = first.keys.seed.identity(ORG.0);
    let shape = Challenge::sign(&asked, reply, Number::random(), &inviter);
    assert_eq!(challenge.len(), WRAPPED + shape.to_bytes().len());
    let mut device = Computer::new(SEED[0]).device();
    device.computer = "laptop".into();
    let shape = Reveal {
        device,
        old_name: None,
        number: Number::random(),
    };
    assert_eq!(reveal.len(), WRAPPED + shape.to_bytes().len());
}
