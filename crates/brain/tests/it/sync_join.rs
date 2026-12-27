//! `brain_sync::join` against the relay's own logic, run in process: an owner's computer approves
//! another that asks, over the world `sync_log` builds.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use brain_seal::codes::{Number, commit as commitment_to};
use brain_seal::join::{Asked as JoinAsked, Challenge, DONE, Reveal, SignedWelcome, Welcome};
use brain_seal::{
    Canonical, Device, DeviceSeed, FolderOp, Held, JoinSeed, Member, Op, Proposable, Role, TeamOp,
    WrapCtx, WrapKind, unwrap, wrap,
};
use brain_sync::join::{
    Approved, Approving, Invite, JoinError, Joining, Pending, Polled, Whose, open_requests,
    refuse_request,
};
use brain_sync::testing::InjectedWaiter;
use brain_sync::{Access, Keys, Offline, State, Timer, Transport, Waiter, pull};
use brain_wire::{
    AccessState, Code, JoinChallenge, JoinDone, JoinOpened, JoinRefuse, JoinRequest, JoinReveal,
    JoinState, JoinWelcome, Joins, Listed, Method, Page, Request, Response, Right, Wire,
};

use crate::sync_log::{
    Computer, FOLDER, ORG, PERSON, Relay, World, commit, folder_at, get, listed, now_ms, opened,
    send,
};
use crate::sync_team::{
    BEA, CY, access, add, by_hand, folder_by_hand, folder_by_hand_of, position, right_of, team,
    teammate,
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

/// The first computer saying whose computer is joining.
fn say(world: &World, approving: &mut Approving, whose: Whose) -> Result<String, JoinError> {
    let first = &world.first;
    approving.whose(&world.relay, &first.state, &first.keys, whose)
}

/// The approver's side up to the two codes.
fn answer(world: &World, spoken: &Spoken, whose: Whose) -> (Approving, String) {
    let first = &world.first;
    let n = first_open(&world.relay, first);
    let mut approving = Approving::open(&world.relay, &first.access, &first.keys, n).unwrap();
    let finish = approving
        .challenge(&world.relay, &Timer::default(), &first.keys)
        .unwrap();
    say(world, &mut approving, whose).unwrap();
    spoken.finish.send(finish.text().to_owned()).unwrap();
    (approving, spoken.approve.recv().unwrap())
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
    first
        .state
        .set_folder(FOLDER, folder_at(first.dir()))
        .unwrap();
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
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
        assert!(matches!(approved, Approved::Welcome(_)));
        granted.send(()).unwrap();
    });
    // An owner's computer is an admin where another of theirs is.
    let granted = right_of(&world, FOLDER, &Computer::new(SEED[0]));
    assert_eq!(granted, Some(Right::Admin), "no grant after the confirm");
    let team = team(&world);
    assert_eq!(team.computers().len(), 3);
    assert_eq!(team.people().len(), 1);
    let new = team
        .computers()
        .into_iter()
        .find(|c| c.device.computer == "laptop")
        .unwrap();
    assert!(new.confirmed);
    let open = open_requests(relay, &first.access, &first.keys).unwrap();
    assert!(
        open.is_empty(),
        "a finished request is listed as open: {open:?}"
    );
}

/// Writes one team operation signed and sent by `by`, with the access list it leaves.
fn by_hand_as(world: &World, by: &Computer, op: TeamOp, wraps: &[Device]) {
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let before = page.entries.last().unwrap();
    let mut after = team(world);
    let made = world.control(before, Op::Team(op), by, by, wraps);
    let (signed, clear) = opened(&world.team_key, &made);
    after
        .apply(&signed, &position(&made), &clear, made.hash(), made.author)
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
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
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
    by_hand(world, TeamOp::Change(promote), &[]);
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
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
        let Approved::Waiting(pending) = approved else {
            panic!("a second owner was not asked");
        };
        assert_eq!(team(&world).computers().len(), 3);
        let open = open_requests(relay, &first.access, &first.keys).unwrap();
        let held = open.iter().find(|join| join.n == pending.request).unwrap();
        let hours = (held.expires_ms - held.opened_ms) / 3_600_000;
        assert_eq!(hours, 24, "held for the second owner");
        let kept = pending.to_bytes();
        let resume = || {
            let pending = Pending::from_bytes(&kept).unwrap();
            Approving::resume(
                relay,
                &Timer::default(),
                &first.state,
                &first.access,
                &first.keys,
                pending,
            )
        };
        assert!(matches!(resume(), Err(JoinError::Refused(_))));

        let proposal = team(&world).pending().remove(0);
        let Proposable::AddDevice { device, .. } = proposal.ops[0].clone() else {
            panic!("not the computer");
        };
        let yes = TeamOp::Approve {
            proposals: vec![proposal.hash],
        };
        by_hand_as(&world, &theirs, yes, &[device]);
        resume().unwrap();
        let granted = right_of(&world, FOLDER, &Computer::new(THIRD[0]));
        assert_eq!(granted, Some(Right::Admin), "no grant after resume");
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
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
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
    first
        .state
        .set_folder(FOLDER, folder_at(first.dir()))
        .unwrap();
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

    // A proof that reads, signed by another.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let relay = &world.relay;
    unproved(&world, || {
        let mut new = Computer::new(SEED[0]);
        new.access.key = seed().access(ORG.0);
        let stranger = DeviceSeed::from_bytes(&[9; 32]).identity(ORG.0);
        let proof = stranger.sign(DONE, b"done").to_bytes();
        let body = JoinDone { proof }.to_bytes();
        send(relay, &new, ORG, "join/1/done", Method::Post, body);
    });
    assert_eq!(in_team(&world, SEED[0]), None);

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
    let own = seed().identity(ORG.0).public().hash();
    for (n, key, request, joiner, not_the_inviter) in [
        (1, &stranger, 1, own, true),
        (2, &inviter, 7, own, false),
        (3, &inviter, 3, [8; 32], false),
    ] {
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
                joiner,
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
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &wrong);
        assert!(matches!(approved, Err(JoinError::Mismatch)));
        let open = open_requests(relay, &first.access, &first.keys).unwrap();
        assert!(open.is_empty(), "{open:?}");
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
        let waited = approving.challenge(relay, &Timer::default(), &first.keys);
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
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
        let Ok(Approved::Waiting(pending)) = approved else {
            panic!("a second owner was not asked");
        };
        assert_eq!(team(&world).pending().len(), 1);
        let admin = Computer::new(1);
        let path = format!("join/{}/refuse", pending.request);
        let body = JoinRefuse.to_bytes();
        send(relay, &admin, ORG, &path, Method::Post, body);
        let resumed = Approving::resume(
            relay,
            &Timer::default(),
            &first.state,
            &first.access,
            &first.keys,
            pending,
        );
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
        let waited = approving.challenge(&to_approver, &Timer::default(), &first.keys);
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
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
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
        approving.challenge(relay, &Timer::default(), &first.keys)?;
        say(world, &mut approving, Whose::Existing(PERSON))?;
        let code = spoken.approve.recv().unwrap();
        approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code)
    })
}

#[test]
fn a_joiner_that_picks_a_listed_id_or_key_is_refused() {
    let picks: [fn(&mut Device); 5] = [
        |device| device.id = Computer::new(1).id,
        |device| device.identity = Computer::new(1).device().identity,
        |device| device.wrap = Computer::new(1).device().wrap,
        // The recovery kit's id.
        |device| device.id = Computer::new(3).id,
        // The id of a computer the team lists and has not confirmed.
        |device| device.id = Computer::new(2).id,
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
        let code = approving
            .challenge(seen, &Timer::default(), &first.keys)
            .unwrap();
        say(&world, &mut approving, Whose::Existing(PERSON)).unwrap();
        spoken.finish.send(code.text().to_owned()).unwrap();
        let code = spoken.approve.recv().unwrap();
        approving
            .approve(seen, &Timer::default(), &first.state, &first.keys, &code)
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

const DAN: [u8; 16] = [13; 16];
const EVE: [u8; 16] = [14; 16];

/// Lists `computer` on the shared folder, as the first computer, by hand.
fn in_folder(world: &World, computer: &Computer, right: Held, listed: Right, until: u64) {
    let member = Member {
        not_after: Some(until),
        ..computer.member(right)
    };
    let to = [member.wrap.clone()];
    let listed = Listed {
        key: member.access,
        right: listed,
        not_after: member.not_after,
    };
    let op = FolderOp::Grant { member };
    folder_by_hand(world, FOLDER, op, &to, |keys, _| {
        keys.retain(|held| held.key != listed.key);
        keys.push(listed.clone());
    });
}

/// What the relay lists for `computer` on the shared folder, with its end date.
fn on_folder(world: &World, computer: &Computer) -> Option<(Right, Option<u64>)> {
    let key = computer.access.key.verifying_key().to_bytes();
    let listed = access(world, FOLDER)
        .keys
        .into_iter()
        .find(|l| l.key == key);
    listed.map(|l| (l.right, l.not_after))
}

/// The world with the shared folder held by the first computer, so that an owner pass runs on it.
fn shared() -> World {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let dir = world.first.dir();
    world
        .first
        .state
        .set_folder(FOLDER, folder_at(dir))
        .unwrap();
    world
}

#[test]
fn a_joined_computer_gets_what_its_persons_role_and_other_computer_allow() {
    let world = shared();
    let until = now_ms() + 86_400_000;
    // Bea was an owner a moment ago: her computer still has the admin right that gave it, and no
    // owner listed it since.
    let bea = teammate(&world, 5);
    add(&world, BEA, "Bea", &bea);
    in_folder(&world, &bea, Held::Admin, Right::Admin, until);
    let cy = teammate(&world, 8);
    add(&world, CY, "Cy", &cy);
    in_folder(&world, &cy, Held::Read, Right::Read, until);
    // An owner listed Eve's computer to write, and it was made an admin after.
    let eve = teammate(&world, 12);
    add(&world, EVE, "Eve", &eve);
    in_folder(&world, &eve, Held::Write, Right::Write, until);
    in_folder(&world, &eve, Held::Admin, Right::Admin, until);

    let gets = [
        (6, BEA, None),
        (9, CY, Some((Right::Read, Some(until)))),
        (13, EVE, Some((Right::Write, Some(until)))),
    ];
    for (seed, person, got) in gets {
        let approved = joining(&world, [seed; 32], Whose::Existing(person));
        assert!(matches!(approved, Approved::Welcome(_)));
        assert_eq!(on_folder(&world, &Computer::new(seed)), got, "{seed}");
    }
}

/// An owner pass on the shared folder, from the first computer.
fn pass(world: &World) {
    let first = &world.first;
    brain_sync::team::owner_pass(&brain_sync::team::Party {
        transport: &world.relay,
        state: &first.state,
        access: &first.access,
        keys: &first.keys,
    })
    .unwrap();
}

#[test]
fn what_an_admin_who_is_no_owner_lists_gives_a_joined_computer_nothing() {
    // Bea's own computer with either right, and another's keys under its id.
    let listed = [
        (Held::Read, Right::Read, 5),
        (Held::Admin, Right::Admin, 5),
        (Held::Admin, Right::Admin, 50),
    ];
    for (held, right, keys_of) in listed {
        for pass_first in [false, true] {
            let case = (right, keys_of, pass_first);
            let world = shared();
            let until = now_ms() + 86_400_000;
            let dan = teammate(&world, 12);
            add(&world, DAN, "Dan", &dan);
            in_folder(&world, &dan, Held::Admin, Right::Admin, until);
            add(&world, BEA, "Bea", &teammate(&world, 5));
            let mut under_bea = teammate(&world, keys_of);
            under_bea.id = [5; 16];
            let member = under_bea.member(held);
            let listed = Listed {
                key: member.access,
                right,
                not_after: None,
            };
            let to = [member.wrap.clone()];
            let op = FolderOp::Grant { member };
            folder_by_hand_of(&world, FOLDER, &dan, op, &to, |keys, _| {
                keys.push(listed.clone())
            });
            if pass_first {
                pass(&world);
            }

            joining(&world, [6; 32], Whose::Existing(BEA));
            let new = Computer::new(6);
            assert_eq!(on_folder(&world, &new), None, "{case:?}");
            pass(&world);
            assert_eq!(on_folder(&world, &new), None, "{case:?}");
            joining(&world, [9; 32], Whose::Existing(BEA));
            assert_eq!(on_folder(&world, &Computer::new(9)), None, "{case:?}");
        }
    }
}

/// Asks with `seed`, and once the challenge is revealed lets `decide` be the owner's side. The
/// joiner proves the finish code if it is welcomed, and gives up when the owner's side is done.
fn asking(world: &World, seed: [u8; 32], decide: impl FnOnce(Approving, String)) {
    let invite = invite(world);
    let (approve, finish, spoken) = pair();
    let (over, ended) = channel::<()>();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let seed = DeviceSeed::from_bytes(&seed);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            while ended.try_recv() == Err(TryRecvError::Empty) {
                if matches!(joining.poll(relay), Ok(Polled::Welcomed)) {
                    joining.finish(relay, &state, &code).unwrap();
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let _over = over;
        let first = &world.first;
        let n = first_open(relay, first);
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        let code = approving
            .challenge(relay, &Timer::default(), &first.keys)
            .unwrap();
        spoken.finish.send(code.text().to_owned()).unwrap();
        decide(approving, spoken.approve.recv().unwrap());
    });
}

#[test]
fn a_name_another_person_has_is_said_to_be_taken() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    add(&world, BEA, "Bea", &teammate(&world, 5));
    let first = &world.first;
    let relay = &world.relay;
    asking(&world, SEED, |mut approving, code| {
        let taken = say(&world, &mut approving, Whose::New("bea".into()));
        assert!(matches!(taken, Err(JoinError::NameTaken)), "{taken:?}");
        // Another name is taken instead, and it is the one the team learns.
        let none = say(&world, &mut approving, Whose::New(" x".into()));
        let not_a_name = matches!(none, Err(JoinError::Refused("not a person's name")));
        assert!(not_a_name, "{none:?}");
        let nobody = say(&world, &mut approving, Whose::Existing([9; 16]));
        let unknown = matches!(
            nobody,
            Err(JoinError::Refused("the team holds no such person"))
        );
        assert!(unknown, "{nobody:?}");
        say(&world, &mut approving, Whose::New("Ada".into())).unwrap();
        add(&world, CY, "Ada", &teammate(&world, 8));
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
        let approved = approved.map(|_| ());
        assert!(
            matches!(approved, Err(JoinError::NameTaken)),
            "{approved:?}"
        );
    });
    assert_eq!(team(&world).computers().len(), 4, "nothing was added");

    // It is that person after all: their id is sent.
    let Approved::Welcome(_) = joining(&world, [6; 32], Whose::Existing(BEA)) else {
        panic!("one owner needs no second yes");
    };
    let team = team(&world);
    assert_eq!(team.people().len(), 3);
    let bea = team.computers().into_iter().filter(|c| c.person == BEA);
    assert_eq!(bea.count(), 2);
}

#[test]
fn an_owner_is_told_the_name_the_team_holds_for_a_known_person() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    add(&world, BEA, "Bea", &teammate(&world, 5));
    asking(&world, SEED, |mut approving, _| {
        let known = say(&world, &mut approving, Whose::Existing(BEA));
        assert_eq!(known.unwrap(), "Bea");
        let new = say(&world, &mut approving, Whose::New("Grace".into()));
        assert_eq!(new.unwrap(), "Grace");
    });
}

#[test]
fn an_owner_refuses_the_request_they_choose_and_its_place_is_free() {
    let world = World::new();
    let invite = invite(&world);
    let relay = &world.relay;
    let first = &world.first;
    let mut waiting: Vec<Joining> = (20..25)
        .map(|n| {
            let seed = DeviceSeed::from_bytes(&[n; 32]);
            Joining::start(relay, &invite, seed, "laptop").unwrap()
        })
        .collect();
    let open = || {
        let listed = open_requests(relay, &first.access, &first.keys).unwrap();
        listed.iter().map(|join| join.n).collect::<Vec<_>>()
    };
    assert_eq!(open(), [1, 2, 3, 4, 5]);
    // One that has been answered, and so cannot be opened again.
    let body = JoinChallenge { sealed: vec![1] }.to_bytes();
    send(relay, first, ORG, "join/3/challenge", Method::Post, body);

    refuse_request(relay, &first.access, &first.keys, 3).unwrap();

    assert_eq!(open(), [1, 2, 4, 5]);
    let told = waiting[2].poll(relay).map(|_| ());
    assert!(
        matches!(told, Err(JoinError::Refused("the request was refused"))),
        "{told:?}"
    );
    assert!(Joining::start(relay, &invite, seed(), "laptop").is_ok());
}

/// What becomes of one request the approver sends.
enum Fault {
    None,
    /// It never reaches the relay.
    Unsent,
    /// The relay takes it, and its reply is lost.
    Unheard,
    /// Answered with this status in the relay's place, which does not see it.
    Answers(u16, Code),
    /// The relay takes it, and this status is what comes back.
    Says(u16, Code),
}

/// The relay as the approving computer reaches it over a line that drops. `fault` is told each
/// request and how many commits have been sent, this one included.
struct Drops<'a, F> {
    relay: &'a Relay,
    commits: AtomicUsize,
    fault: F,
}

impl<F: Fn(&Request, usize) -> Fault + Send + Sync> Transport for Drops<'_, F> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post && req.path.ends_with("/entries");
        let before = self
            .commits
            .fetch_add(usize::from(commit), Ordering::SeqCst);
        match (self.fault)(&req, before + usize::from(commit)) {
            Fault::None => self.relay.send(req),
            Fault::Unsent => Err(Offline),
            Fault::Unheard => {
                self.relay.send(req)?;
                Err(Offline)
            }
            Fault::Says(status, code) => {
                self.relay.send(req)?;
                Ok(Response {
                    status,
                    body: code.to_bytes(),
                })
            }
            Fault::Answers(status, code) => Ok(Response {
                status,
                body: code.to_bytes(),
            }),
        }
    }
}

fn drops<F>(world: &World, fault: F) -> Drops<'_, F> {
    Drops {
        relay: &world.relay,
        commits: AtomicUsize::new(0),
        fault,
    }
}

fn commit_of(req: &Request) -> bool {
    req.method == Method::Post && req.path.ends_with("/entries")
}

/// Whether the team lists the computer of `seed`, and if so whether confirmed.
fn in_team(world: &World, seed: u8) -> Option<bool> {
    let key = Computer::new(seed).access.key.verifying_key().to_bytes();
    let computers = team(world).computers();
    let found = computers.iter().find(|c| c.device.access == key);
    found.map(|c| c.confirmed)
}

/// Has the first computer approve the one of `seed` over a line that does `fault`, and gives what
/// it said.
fn approved_over(
    world: &World,
    seed: u8,
    fault: impl Fn(&Request, usize) -> Fault + Send + Sync,
) -> Result<(), JoinError> {
    let first = &world.first;
    let line = drops(world, fault);
    let mut said = None;
    asking(world, [seed; 32], |mut approving, code| {
        say(world, &mut approving, Whose::Existing(PERSON)).unwrap();
        let approved =
            approving.approve(&line, &Timer::default(), &first.state, &first.keys, &code);
        said = Some(approved.map(|_| ()));
    });
    said.unwrap()
}

#[test]
fn a_computer_that_did_not_finish_joining_is_taken_out_again() {
    // The computer is added and the approver does not hear it.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let said = approved_over(&world, SEED[0], |req, commits| match commit_of(req) {
        true if commits == 1 => Fault::Unheard,
        _ => Fault::None,
    });
    assert!(matches!(said, Err(JoinError::Offline(_))), "{said:?}");
    assert_eq!(in_team(&world, SEED[0]), None);
    assert_eq!(team(&world).removed().len(), 1);

    // It proves the finish code and the confirm never leaves.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let said = approved_over(&world, SEED[0], |req, commits| match commit_of(req) {
        true if commits == 2 => Fault::Unsent,
        _ => Fault::None,
    });
    assert!(matches!(said, Err(JoinError::Offline(_))), "{said:?}");
    assert_eq!(in_team(&world, SEED[0]), None);
}

#[test]
fn a_confirm_whose_reply_is_lost_still_ends_in_a_welcome_and_the_folders() {
    let world = shared();
    let said = approved_over(&world, SEED[0], |req, commits| match commit_of(req) {
        true if commits == 2 => Fault::Unheard,
        _ => Fault::None,
    });
    said.unwrap();
    assert_eq!(in_team(&world, SEED[0]), Some(true));
    let granted = right_of(&world, FOLDER, &Computer::new(SEED[0]));
    assert_eq!(granted, Some(Right::Admin));
}

/// The relay takes commit `lost`, its reply is lost, and the next read of the team log is served
/// as it was before that commit.
struct Behind<'a> {
    relay: &'a Relay,
    lost: usize,
    commits: AtomicUsize,
    from: Mutex<Option<u64>>,
}

impl Behind<'_> {
    fn on(relay: &Relay, lost: usize) -> Behind<'_> {
        Behind {
            relay,
            lost,
            commits: AtomicUsize::new(0),
            from: Mutex::default(),
        }
    }
}

impl Transport for Behind<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        if commit_of(&req) && self.commits.fetch_add(1, Ordering::SeqCst) + 1 == self.lost {
            let before: Page = get(self.relay, &Computer::new(1), ORG, "entries?after=0");
            *self.from.lock().unwrap() = before.entries.last().map(|last| last.seq + 1);
            self.relay.send(req)?;
            return Err(Offline);
        }
        let team = format!("/l/{}/entries", ORG.hex());
        let read = req.method == Method::Get && req.path.contains(&team);
        let mut reply = self.relay.send(req)?;
        if read && let Some(from) = self.from.lock().unwrap().take() {
            let mut page = Page::from_bytes(&reply.body).unwrap();
            page.entries.retain(|entry| entry.seq < from);
            reply.body = page.to_bytes();
        }
        Ok(reply)
    }
}

/// Has the first computer approve the one of `SEED` over `line`, and gives what it said.
fn approved_behind(world: &World, line: &Behind<'_>) -> Result<(), JoinError> {
    let first = &world.first;
    let mut said = None;
    asking(world, SEED, |mut approving, code| {
        say(world, &mut approving, Whose::Existing(PERSON)).unwrap();
        let approved = approving.approve(line, &Timer::default(), &first.state, &first.keys, &code);
        said = Some(approved.map(|_| ()));
    });
    said.unwrap()
}

#[test]
fn a_computer_confirmed_since_the_team_was_read_is_not_taken_out() {
    let world = shared();
    // The confirm is taken, and the team read right after does not show it yet.
    let said = approved_behind(&world, &Behind::on(&world.relay, 2));

    said.unwrap();
    assert_eq!(in_team(&world, SEED[0]), Some(true));
    assert!(team(&world).removed().is_empty());
}

#[test]
fn a_computer_added_and_not_yet_shown_is_named() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let said = approved_behind(&world, &Behind::on(&world.relay, 1));

    assert!(
        matches!(&said, Err(JoinError::MayRemain(computer)) if computer == "desk"),
        "{said:?}"
    );
    assert_eq!(in_team(&world, SEED[0]), Some(false));
}

#[test]
fn every_proposal_of_a_computer_is_withdrawn_by_one_commit() {
    let world = World::new();
    second_owner(&world);
    // The first proposal is taken and said to conflict, so it is made again. The line takes one
    // commit more, the withdrawal.
    let said = approved_over(&world, 7, |req, commits| match commit_of(req) {
        true if commits == 1 => Fault::Says(409, Code::Conflict),
        true if commits == 2 => Fault::Unheard,
        true if commits > 3 => Fault::Unsent,
        _ => Fault::None,
    });

    assert!(matches!(said, Err(JoinError::Offline(_))), "{said:?}");
    assert_eq!(team(&world).pending().len(), 0);
}

#[test]
fn a_computer_that_cannot_be_taken_out_is_named() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    // The line drops as the computer is added, and stays down.
    let said = approved_over(&world, SEED[0], |_, commits| match commits {
        0 => Fault::None,
        1 => Fault::Unheard,
        _ => Fault::Unsent,
    });
    assert!(
        matches!(&said, Err(JoinError::MayRemain(computer)) if computer == "desk"),
        "{said:?}"
    );
    assert_eq!(in_team(&world, SEED[0]), Some(false));
}

#[test]
fn a_proposal_that_was_not_heard_is_withdrawn() {
    let world = World::new();
    second_owner(&world);
    // Another computer's proposal waits already, and keeps waiting.
    waiting(&world);
    let before = team(&world).pending();
    let said = approved_over(&world, 7, |req, commits| match commit_of(req) {
        true if commits == 1 => Fault::Unheard,
        _ => Fault::None,
    });
    assert!(matches!(said, Err(JoinError::Offline(_))), "{said:?}");
    let after = team(&world).pending();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].hash, before[0].hash);
}

/// The seed of a computer that asks once `second_owner` has taken `SEED`.
const THIRD: u8 = 6;

/// Asks where two owners must agree, and gives the approval that waits.
fn waiting(world: &World) -> Pending {
    waiting_for(world, Whose::Existing(PERSON))
}

fn waiting_for(world: &World, whose: Whose) -> Pending {
    let first = &world.first;
    let mut kept = None;
    asking(world, [THIRD; 32], |mut approving, code| {
        say(world, &mut approving, whose).unwrap();
        let approved = approving.approve(
            &world.relay,
            &Timer::default(),
            &first.state,
            &first.keys,
            &code,
        );
        let Ok(Approved::Waiting(pending)) = approved else {
            panic!("a second owner was not asked");
        };
        kept = Some(pending);
    });
    kept.unwrap()
}

/// The second yes of the owner `theirs` to the one proposal that waits.
fn second_yes(world: &World, theirs: &Computer) {
    let proposal = team(world).pending().remove(0);
    let Proposable::AddDevice { device, .. } = proposal.ops[0].clone() else {
        panic!("not the computer");
    };
    let yes = TeamOp::Approve {
        proposals: vec![proposal.hash],
    };
    by_hand_as(world, theirs, yes, &[device]);
}

#[test]
fn a_computer_approved_too_late_is_taken_out_when_resumed() {
    let world = World::new();
    let first = &world.first;
    let theirs = second_owner(&world);
    let kept = waiting(&world).to_bytes();
    second_yes(&world, &theirs);
    let admin = Computer::new(1);
    let body = JoinRefuse.to_bytes();
    send(
        &world.relay,
        &admin,
        ORG,
        "join/2/refuse",
        Method::Post,
        body,
    );
    assert_eq!(in_team(&world, THIRD), Some(false));
    let resume = |line: &dyn Transport| {
        let pending = Pending::from_bytes(&kept).unwrap();
        Approving::resume(
            line,
            &Timer::default(),
            &first.state,
            &first.access,
            &first.keys,
            pending,
        )
    };

    // While the team cannot be reached the approval is not over, and is resumed again.
    let offline = drops(&world, |req: &Request, _| {
        match req.path.contains("/join") {
            true => Fault::None,
            false => Fault::Unsent,
        }
    });
    let said = resume(&offline);
    assert!(matches!(said, Err(JoinError::Offline(_))), "{said:?}");

    let said = resume(&world.relay);
    assert!(matches!(said, Err(JoinError::Expired)), "{said:?}");
    assert_eq!(in_team(&world, THIRD), None);
    // Another that is not confirmed is left as it was.
    assert_eq!(in_team(&world, 2), Some(false));
}

#[test]
fn a_resume_that_does_not_check_takes_the_proposal_back() {
    let world = World::new();
    let first = &world.first;
    second_owner(&world);
    let pending = waiting(&world);
    let request = pending.request;
    let altered = Meddled {
        relay: &world.relay,
        change: |req: &Request, body: &mut Vec<u8>| {
            if req.method == Method::Get && req.path.ends_with("/join") {
                let mut joins = Joins::from_bytes(body).unwrap();
                for join in &mut joins.open {
                    join.reveal = Some(JoinReveal { sealed: vec![1] });
                }
                *body = joins.to_bytes();
            }
        },
    };

    let said = Approving::resume(
        &altered,
        &Timer::default(),
        &first.state,
        &first.access,
        &first.keys,
        pending,
    );

    assert!(matches!(said, Err(JoinError::Mismatch)), "{said:?}");
    assert!(team(&world).pending().is_empty());
    let open = open_requests(&world.relay, &first.access, &first.keys).unwrap();
    assert!(open.iter().all(|join| join.n != request), "{open:?}");
}

#[test]
fn a_relay_that_names_the_furthest_end_changes_nothing() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    let furthest = |req: &Request, body: &mut Vec<u8>| {
        if req.method != Method::Get {
            return;
        }
        if req.path.ends_with("/join/1") {
            let mut held = JoinState::from_bytes(body).unwrap();
            held.expires_ms = u64::MAX;
            *body = held.to_bytes();
        } else if req.path.ends_with("/join") {
            let mut joins = Joins::from_bytes(body).unwrap();
            for join in &mut joins.open {
                join.expires_ms = u64::MAX;
            }
            *body = joins.to_bytes();
        }
    };
    let seen = Meddled {
        relay,
        change: furthest,
    };
    thread::scope(|scope| {
        let seen = &seen;
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(seen, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, seen)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, seen);
            joining.finish(seen, &state, &code).unwrap();
        });
        let n = first_open(seen.relay, first);
        let mut approving = Approving::open(seen, &first.access, &first.keys, n).unwrap();
        let code = approving
            .challenge(seen, &Timer::default(), &first.keys)
            .unwrap();
        say(&world, &mut approving, Whose::Existing(PERSON)).unwrap();
        spoken.finish.send(code.text().to_owned()).unwrap();
        let code = spoken.approve.recv().unwrap();
        approving
            .approve(seen, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
    });
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

#[test]
fn a_mistyped_finish_code_is_told_and_sends_nothing() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            assert!(
                !joining.finishes("AAAA-AAAA"),
                "nothing to compare with yet"
            );
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            let wrong = if code.starts_with('A') { "B" } else { "A" };
            let wrong = format!("{wrong}{}", &code[1..]);
            assert!(joining.finishes(&code));
            assert!(!joining.finishes(&wrong));
            welcomed(&mut joining, relay);
            let finished = joining.finish(relay, &state, &wrong);
            assert!(matches!(finished, Err(JoinError::Mismatch)));
            assert_eq!(state.high_water(ORG).unwrap(), None);
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        assert_eq!(approving.computer(), Some("laptop"));
        let approved =
            approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
        assert!(matches!(approved, Err(JoinError::Expired)));
    });
    assert_eq!(in_team(&world, SEED[0]), None);
}

#[test]
fn an_approval_out_of_order_is_refused_and_a_challenged_one_can_be_declined() {
    let world = World::new();
    let first = &world.first;
    let relay = &world.relay;
    let invite = invite(&world);
    Joining::start(relay, &invite, DeviceSeed::from_bytes(&[20; 32]), "desk").unwrap();
    let approving = Approving::open(relay, &first.access, &first.keys, 1).unwrap();
    assert_eq!(approving.computer(), None);
    let early = approving.approve(
        relay,
        &Timer::default(),
        &first.state,
        &first.keys,
        "AAAA-AAAA",
    );
    assert!(matches!(early, Err(JoinError::Refused("no reveal yet"))));
    refuse_request(relay, &first.access, &first.keys, 1).unwrap();

    asking(&world, SEED, |approving, code| {
        let unsaid = approving.approve(relay, &Timer::default(), &first.state, &first.keys, &code);
        assert!(matches!(
            unsaid,
            Err(JoinError::Refused(
                "whose computer this is has not been said"
            ))
        ));
        let listed = open_requests(relay, &first.access, &first.keys).unwrap();
        assert!(listed[0].answered);
        let again = Approving::open(relay, &first.access, &first.keys, listed[0].n);
        let answered = matches!(
            again,
            Err(JoinError::Refused("the request was already answered"))
        );
        assert!(answered);
    });

    let (approve, finish, spoken) = pair();
    thread::scope(|scope| {
        scope.spawn(move || {
            let seed = DeviceSeed::from_bytes(&[21; 32]);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
        });
        let n = loop {
            let listed = open_requests(relay, &first.access, &first.keys).unwrap();
            if let Some(join) = listed.iter().find(|join| !join.answered) {
                break join.n;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        let code = approving
            .challenge(relay, &Timer::default(), &first.keys)
            .unwrap();
        spoken.finish.send(code.text().to_owned()).unwrap();
        spoken.approve.recv().unwrap();
        approving.decline(relay).unwrap();
        let listed = open_requests(relay, &first.access, &first.keys).unwrap();
        assert!(listed.iter().all(|join| join.n != n));
    });
}

#[test]
fn an_invite_to_one_folder_opens_no_request() {
    let world = World::new();
    let mut invite = invite(&world);
    invite.log = Some(FOLDER);
    let started = Joining::start(&world.relay, &invite, seed(), "laptop");
    let refused = matches!(
        started,
        Err(JoinError::Refused(
            "joining one folder is not supported yet"
        ))
    );
    assert!(refused);
    let first = &world.first;
    let open = open_requests(&world.relay, &first.access, &first.keys).unwrap();
    assert!(open.is_empty());
}

#[test]
fn a_reveal_whose_reply_is_lost_is_not_sent_again() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    let lost = AtomicBool::new(false);
    let line = drops(&world, |req: &Request, _| {
        match req.path.ends_with("/reveal") && !lost.swap(true, Ordering::SeqCst) {
            true => Fault::Unheard,
            false => Fault::None,
        }
    });
    thread::scope(|scope| {
        let line = &line;
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(line, &invite, seed(), "laptop").unwrap();
            let code = loop {
                match joining.poll(line) {
                    Ok(Polled::Challenged { approve_code }) => break approve_code,
                    Ok(Polled::Waiting) | Err(JoinError::Offline(_)) => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    other => panic!("{:?}", other.map(|_| ())),
                }
            };
            approve.send(code.text().to_owned()).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, line);
            joining.finish(line, &state, &code).unwrap();
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        approving
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
    });
    assert!(lost.load(Ordering::SeqCst));
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

/// `resume` over `line` with the bytes the secret store kept.
fn resumed(world: &World, line: &dyn Transport, kept: &[u8]) -> Result<Welcome, JoinError> {
    let first = &world.first;
    let pending = Pending::from_bytes(kept).unwrap();
    Approving::resume(
        line,
        &Timer::default(),
        &first.state,
        &first.access,
        &first.keys,
        pending,
    )
}

/// Has two owners agree on the computer of `THIRD` and lets `then` resume the approval, with the
/// computer still at its side of the join.
fn agreed(world: &World, theirs: &Computer, then: impl FnOnce(&[u8])) {
    let first = &world.first;
    asking(world, [THIRD; 32], |mut approving, code| {
        say(world, &mut approving, Whose::Existing(PERSON)).unwrap();
        let approved = approving.approve(
            &world.relay,
            &Timer::default(),
            &first.state,
            &first.keys,
            &code,
        );
        let Ok(Approved::Waiting(pending)) = approved else {
            panic!("a second owner was not asked");
        };
        second_yes(world, theirs);
        then(&pending.to_bytes());
    });
}

#[test]
fn an_approval_resumed_again_welcomes_the_same_joiner_to_the_same_request() {
    let world = World::new();
    let theirs = second_owner(&world);
    agreed(&world, &theirs, |kept| {
        let first = resumed(&world, &world.relay, kept).unwrap();
        // The relay may say another commitment by now: the one first seen is what counts.
        let changed = Meddled {
            relay: &world.relay,
            change: |req: &Request, body: &mut Vec<u8>| {
                if req.method == Method::Get && req.path.ends_with("/join") {
                    let mut joins = Joins::from_bytes(body).unwrap();
                    for join in &mut joins.open {
                        join.request.commitment[0] ^= 1;
                    }
                    *body = joins.to_bytes();
                }
            },
        };
        let again = resumed(&world, &changed, kept).unwrap();
        assert_eq!(again.request, first.request);
        assert_eq!(again.joiner, first.joiner);
    });
    assert_eq!(in_team(&world, THIRD), Some(true));
}

#[test]
fn an_approval_cut_off_after_the_welcome_is_finished_when_resumed() {
    let world = World::new();
    let theirs = second_owner(&world);
    agreed(&world, &theirs, |kept| {
        // No commit is taken: neither the confirm nor the removal.
        let cut = drops(&world, |req: &Request, _| match commit_of(req) {
            true => Fault::Answers(403, Code::Unlisted),
            false => Fault::None,
        });
        let said = resumed(&world, &cut, kept);
        assert!(matches!(said, Err(JoinError::MayRemain(_))), "{said:?}");
        assert_eq!(in_team(&world, THIRD), Some(false));
        resumed(&world, &world.relay, kept).unwrap();
    });
    assert_eq!(in_team(&world, THIRD), Some(true));
}

#[test]
fn a_resume_that_may_leave_the_computer_in_keeps_its_request() {
    let world = World::new();
    let theirs = second_owner(&world);
    agreed(&world, &theirs, |kept| {
        // The welcome never leaves and no commit is taken, so the computer cannot be taken out.
        let cut = drops(&world, |req: &Request, _| {
            match req.path.ends_with("/welcome") {
                true => Fault::Unsent,
                false if commit_of(req) => Fault::Answers(403, Code::Unlisted),
                false => Fault::None,
            }
        });
        let said = resumed(&world, &cut, kept);
        assert!(matches!(said, Err(JoinError::MayRemain(_))), "{said:?}");
        resumed(&world, &world.relay, kept).unwrap();
    });
    assert_eq!(in_team(&world, THIRD), Some(true));
}

#[test]
fn a_resumed_welcome_that_is_refused_takes_the_computer_out_and_ends_the_approval() {
    // The second time the relay does not hear that the request is over.
    for told in [true, false] {
        let world = World::new();
        let theirs = second_owner(&world);
        agreed(&world, &theirs, |kept| {
            let unwelcome = drops(&world, |req: &Request, _| {
                match req.path.ends_with("/welcome") {
                    true => Fault::Answers(403, Code::Unlisted),
                    false if req.path.ends_with("/refuse") && !told => Fault::Unsent,
                    false => Fault::None,
                }
            });
            let said = resumed(&world, &unwelcome, kept);
            assert!(matches!(said, Err(JoinError::Refused(_))), "{said:?}");
            assert_eq!(in_team(&world, THIRD), None);
            let first = &world.first;
            let open = open_requests(&world.relay, &first.access, &first.keys).unwrap();
            let request = Pending::from_bytes(kept).unwrap().request;
            assert_eq!(open.iter().any(|join| join.n == request), !told);
            let said = resumed(&world, &world.relay, kept);
            assert!(matches!(said, Err(JoinError::Expired)), "{said:?}");
        });
    }
}

#[test]
fn a_folder_that_cannot_be_shared_leaves_the_joined_computer_in() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let folder = FOLDER.hex();
    let said = approved_over(&world, SEED[0], |req, _| {
        match commit_of(req) && req.path.contains(&folder) {
            true => Fault::Answers(400, Code::Bad),
            false => Fault::None,
        }
    });
    assert!(
        matches!(
            said,
            Err(JoinError::Refused(
                "the computer joined, but a folder could not be shared with it"
            ))
        ),
        "{said:?}"
    );
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

#[test]
fn an_approver_holds_the_relay_to_its_end_and_asks_again_while_it_is_unreachable() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    // The line is down for one read while the approver waits for the reveal.
    let reads = AtomicUsize::new(0);
    let said = approved_over(&world, SEED[0], |req, _| {
        let read = req.method == Method::Get && req.path.ends_with("/join");
        match read && reads.fetch_add(1, Ordering::SeqCst) == 0 {
            true => Fault::Unsent,
            false => Fault::None,
        }
    });
    said.unwrap();

    // By this computer's clock the request ended while it waited for the proof.
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let first = &world.first;
    let ended = Meddled {
        relay: &world.relay,
        change: |req: &Request, body: &mut Vec<u8>| {
            if req.method == Method::Get && req.path.ends_with("/join") {
                let mut joins = Joins::from_bytes(body).unwrap();
                for join in &mut joins.open {
                    if join.welcome.is_some() {
                        join.expires_ms = 0;
                        join.done = None;
                    }
                }
                *body = joins.to_bytes();
            }
        },
    };
    asking(&world, SEED, |mut approving, code| {
        say(&world, &mut approving, Whose::Existing(PERSON)).unwrap();
        let approved =
            approving.approve(&ended, &Timer::default(), &first.state, &first.keys, &code);
        let approved = approved.map(|_| ());
        assert!(matches!(approved, Err(JoinError::Expired)), "{approved:?}");
    });
    assert_eq!(in_team(&world, SEED[0]), None);
}

#[test]
fn a_refusal_of_the_relay_is_said() {
    let world = World::new();
    let first = &world.first;
    for (status, code, said) in [
        (401, Code::Clock, "this computer's clock is wrong"),
        (401, Code::Ticket, "the ticket has expired"),
        (409, Code::Conflict, "the log moved on: try again"),
        (410, Code::Gone, "the request has ended"),
        (403, Code::Unlisted, "the relay refused"),
        (500, Code::Rate, "the relay could not be reached"),
    ] {
        let line = drops(&world, move |_: &Request, _| Fault::Answers(status, code));
        let refused = open_requests(&line, &first.access, &first.keys).unwrap_err();
        assert_eq!(refused.to_string(), said, "{status}");
    }
}

#[test]
fn a_commit_another_computer_got_ahead_of_is_made_again() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let said = approved_over(&world, SEED[0], |req, commits| match commit_of(req) {
        true if commits == 1 => Fault::Answers(409, Code::Conflict),
        _ => Fault::None,
    });
    said.unwrap();
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

#[test]
fn an_owner_with_no_confirmed_computer_is_not_asked_for_a_second_yes() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let grace = teammate(&world, 5);
    let added = Proposable::AddDevice {
        person: BEA,
        name: "Grace".into(),
        device: grace.device(),
    };
    by_hand(&world, TeamOp::Change(added), &[grace.device()]);
    let owner = Proposable::SetRole {
        person: BEA,
        role: Role::Owner,
    };
    by_hand(&world, TeamOp::Change(owner), &[]);

    let approved = joining(&world, SEED, Whose::Existing(PERSON));

    assert!(matches!(approved, Approved::Welcome(_)));
}

#[test]
fn a_folder_listing_a_computer_the_team_let_go_does_not_fail_the_join() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    // A computer the team does not list, which the next owner pass revokes.
    let stray = teammate(&world, 30);
    let until = now_ms() + 86_400_000;
    in_folder(&world, &stray, Held::Read, Right::Read, until);

    let approved = joining(&world, SEED, Whose::Existing(PERSON));

    assert!(matches!(approved, Approved::Welcome(_)));
    let new = right_of(&world, FOLDER, &Computer::new(SEED[0]));
    assert_eq!(new, Some(Right::Admin));
}

#[test]
fn a_computer_nobody_confirmed_gives_a_joined_one_nothing() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let until = now_ms() + 86_400_000;
    // Cy's other computer is on the folder and was never confirmed.
    let cy = teammate(&world, 8);
    let added = Proposable::AddDevice {
        person: CY,
        name: "Cy".into(),
        device: cy.device(),
    };
    by_hand(&world, TeamOp::Change(added), &[cy.device()]);
    in_folder(&world, &cy, Held::Read, Right::Read, until);

    let approved = joining(&world, [9; 32], Whose::Existing(CY));

    assert!(matches!(approved, Approved::Welcome(_)));
    assert_eq!(on_folder(&world, &Computer::new(9)), None);
}

#[test]
fn a_folder_that_can_never_list_the_computer_counts_no_refusal() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let dir = world.first.dir();
    world
        .first
        .state
        .set_folder(FOLDER, folder_at(dir))
        .unwrap();
    // The folder holds the joining computer's keys under another id.
    let mut taken = Computer::new(SEED[0]);
    taken.id = [99; 16];
    let until = now_ms() + 86_400_000;
    in_folder(&world, &taken, Held::Read, Right::Read, until);

    let approved = joining(&world, SEED, Whose::Existing(PERSON));

    assert!(matches!(approved, Approved::Welcome(_)));
    // Five counted refusals stop a folder, so a grant that cannot be made is not tried.
    let counted = world.first.state.record_refusal(FOLDER, 403).unwrap();
    assert_eq!(counted, 1);
}

#[test]
fn a_finish_that_did_not_get_through_is_tried_again() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    let dones = AtomicUsize::new(0);
    let reads = AtomicBool::new(false);
    // The request cannot be read once, and then the relay takes the proof and its reply is lost.
    let line = drops(&world, |req: &Request, _| {
        if req.path.ends_with("/done") {
            return match dones.fetch_add(1, Ordering::SeqCst) {
                0 => Fault::Unheard,
                _ => Fault::None,
            };
        }
        match reads.swap(false, Ordering::SeqCst) {
            true => Fault::Unsent,
            false => Fault::None,
        }
    });
    thread::scope(|scope| {
        let (line, reads, dones) = (&line, &reads, &dones);
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(line, &invite, seed(), "laptop").unwrap();
            let approve_code = challenged(&mut joining, line);
            let code = finish.recv().unwrap();
            // Before the welcome is there: the approve code is not typed yet.
            let early = joining.finish(line, &state, &code);
            assert!(matches!(early, Err(JoinError::Refused(_))));
            approve.send(approve_code).unwrap();
            welcomed(&mut joining, line);

            reads.store(true, Ordering::SeqCst);
            let unread = joining.finish(line, &state, &code);
            assert!(matches!(unread, Err(JoinError::Offline(_))));
            assert_eq!(state.high_water(ORG).unwrap(), None);

            // The head is kept before the proof leaves.
            let unheard = joining.finish(line, &state, &code);
            assert!(matches!(unheard, Err(JoinError::Offline(_))));
            let kept = state.high_water(ORG).unwrap().expect("no head kept");

            let welcome = joining.finish(line, &state, &code).unwrap();
            assert_eq!(welcome.team_seq, kept.seq);
            assert_eq!(dones.load(Ordering::SeqCst), 1, "the proof went twice");
        });
        let n = first_open(relay, first);
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        let finish_code = approving
            .challenge(relay, &Timer::default(), &first.keys)
            .unwrap();
        say(&world, &mut approving, Whose::Existing(PERSON)).unwrap();
        spoken.finish.send(finish_code.text().to_owned()).unwrap();
        let code = spoken.approve.recv().unwrap();
        approving
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
    });
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

/// Has the first computer approve the one of `seed` over a line that does `fault`, and gives what
/// it said and what the joining computer is told when it next asks.
fn told_after(
    world: &World,
    seed: u8,
    fault: impl Fn(&Request, usize) -> Fault + Send + Sync,
) -> (Result<(), JoinError>, Result<(), JoinError>) {
    let invite = invite(world);
    let (approve, finish, spoken) = pair();
    let (over, ended) = channel::<()>();
    let relay = &world.relay;
    let first = &world.first;
    let line = drops(world, fault);
    thread::scope(|scope| {
        let joiner = scope.spawn(move || {
            let seed = DeviceSeed::from_bytes(&[seed; 32]);
            let mut joining = Joining::start(relay, &invite, seed, "desk").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
            let _ = ended.recv();
            joining.poll(relay).map(|_| ())
        });
        let (approving, code) = answer(world, &spoken, Whose::Existing(PERSON));
        let approved =
            approving.approve(&line, &Timer::default(), &first.state, &first.keys, &code);
        drop(over);
        (approved.map(|_| ()), joiner.join().unwrap())
    })
}

#[test]
fn an_approval_that_fails_ends_its_request_and_the_joiner_is_told() {
    fn refused_commit(req: &Request, _: usize) -> Fault {
        match commit_of(req) {
            true => Fault::Answers(403, Code::Unlisted),
            false => Fault::None,
        }
    }
    fn unheard_hold(req: &Request, _: usize) -> Fault {
        match req.path.ends_with("/hold") {
            true => Fault::Unheard,
            false => Fault::None,
        }
    }
    let faults: [fn(&Request, usize) -> Fault; 2] = [refused_commit, unheard_hold];
    for two_owners in [false, true] {
        // With one owner nothing is held.
        for fault in &faults[..1 + usize::from(two_owners)] {
            let world = World::new();
            if two_owners {
                second_owner(&world);
            } else {
                world.first.sync(&world.relay).unwrap();
            }

            let (said, told) = told_after(&world, 7, fault);

            assert!(said.is_err(), "{said:?}");
            let first = &world.first;
            let open = open_requests(&world.relay, &first.access, &first.keys).unwrap();
            // Where there are two, the first request made the second owner and is finished.
            let request = 1 + u64::from(two_owners);
            assert!(open.iter().all(|join| join.n != request), "{open:?}");
            assert!(
                matches!(told, Err(JoinError::Refused("the request was refused"))),
                "{told:?}"
            );
        }
    }
}

#[test]
fn a_resumed_confirm_whose_reply_is_lost_still_ends_in_a_welcome() {
    let world = World::new();
    let theirs = second_owner(&world);
    agreed(&world, &theirs, |kept| {
        // The first commit of this resume is the confirm.
        let unheard = drops(&world, |req: &Request, commits| match commit_of(req) {
            true if commits == 1 => Fault::Unheard,
            _ => Fault::None,
        });
        let welcome = resumed(&world, &unheard, kept).unwrap();
        assert_eq!(welcome.request, Pending::from_bytes(kept).unwrap().request);
    });
    assert_eq!(in_team(&world, THIRD), Some(true));
    let granted = right_of(&world, FOLDER, &Computer::new(THIRD));
    assert_eq!(granted, Some(Right::Admin));
}

#[test]
fn a_relay_that_asks_for_fewer_reads_is_asked_again() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let relay = &world.relay;
    // The first read of each wait, for the reveal and for the proof, is told to slow down.
    let posted = AtomicBool::new(false);
    let slowed = AtomicUsize::new(0);
    let line = drops(&world, |req: &Request, _| {
        if req.path.ends_with("/challenge") || req.path.ends_with("/welcome") {
            posted.store(true, Ordering::SeqCst);
            return Fault::None;
        }
        let read = req.method == Method::Get && req.path.ends_with("/join");
        if !read || !posted.swap(false, Ordering::SeqCst) {
            return Fault::None;
        }
        slowed.fetch_add(1, Ordering::SeqCst);
        Fault::Answers(429, Code::Rate)
    });
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(relay, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, relay);
            joining.finish(relay, &state, &code).unwrap();
        });
        let n = first_open(relay, first);
        let mut approving = Approving::open(relay, &first.access, &first.keys, n).unwrap();
        let finish_code = approving
            .challenge(&line, &Timer::default(), &first.keys)
            .unwrap();
        say(&world, &mut approving, Whose::Existing(PERSON)).unwrap();
        spoken.finish.send(finish_code.text().to_owned()).unwrap();
        let code = spoken.approve.recv().unwrap();
        approving
            .approve(&line, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
    });
    assert_eq!(slowed.load(Ordering::SeqCst), 2);
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}

#[test]
fn a_caller_that_wakes_an_approver_has_it_read_the_request_at_once() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let relay = &world.relay;
    let invite = invite(&world);
    let second = Some(Duration::from_secs(1));

    // Waiting for the reveal, which never comes. The request is ended and the approver woken.
    let waiter = InjectedWaiter::default();
    Joining::start(relay, &invite, seed(), "laptop").unwrap();
    let mut approving = Approving::open(relay, &first.access, &first.keys, 1).unwrap();
    thread::scope(|scope| {
        let waiter = &waiter;
        scope.spawn(move || {
            assert_eq!(waiter.await_wait(1), second);
            end(relay, 1);
            waiter.wake();
        });
        let waited = approving.challenge(relay, waiter, &first.keys);
        assert!(matches!(waited, Err(JoinError::Expired)));
    });

    // Waiting for the proof.
    let waiter = InjectedWaiter::default();
    let (approve, finish, spoken) = pair();
    thread::scope(|scope| {
        let (waiter, invite) = (&waiter, &invite);
        scope.spawn(move || {
            let mut joining = Joining::start(relay, invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, relay)).unwrap();
            finish.recv().unwrap();
            assert_eq!(waiter.await_wait(1), second);
            end(relay, 2);
            waiter.wake();
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        let approved = approving.approve(relay, waiter, &first.state, &first.keys, &code);
        assert!(matches!(approved, Err(JoinError::Expired)));
    });
    assert_eq!(in_team(&world, SEED[0]), None);
}

#[test]
fn a_resumed_approval_waits_on_its_callers_waiter() {
    let world = World::new();
    let first = &world.first;
    let theirs = second_owner(&world);
    let pending = waiting(&world);
    second_yes(&world, &theirs);
    let relay = &world.relay;
    let request = pending.request;
    let waiter = InjectedWaiter::default();
    thread::scope(|scope| {
        let waiter = &waiter;
        scope.spawn(move || {
            waiter.await_wait(1);
            end(relay, request);
            waiter.wake();
        });
        let resumed = Approving::resume(
            relay,
            waiter,
            &first.state,
            &first.access,
            &first.keys,
            pending,
        );
        assert!(matches!(resumed, Err(JoinError::Expired)));
    });
    assert_eq!(in_team(&world, THIRD), None);
}

/// Ends request `n`, as the first computer.
fn end(relay: &Relay, n: u64) {
    let path = format!("join/{n}/refuse");
    let body = JoinRefuse.to_bytes();
    send(relay, &Computer::new(1), ORG, &path, Method::Post, body);
}

/// The team log shows `done` for a request.
fn proved(relay: &Relay) -> bool {
    let joins: Joins = get(relay, &Computer::new(1), ORG, "join");
    joins.open.iter().any(|join| join.done.is_some())
}

#[test]
fn a_welcome_whose_reply_is_lost_still_ends_in_a_confirmed_computer() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let relay = &world.relay;
    // The reply is lost only once the joiner has used the welcome.
    let said = approved_over(&world, SEED[0], |req, _| {
        if !req.path.ends_with("/welcome") {
            return Fault::None;
        }
        relay.send(req.clone()).unwrap();
        while !proved(relay) {
            thread::sleep(Duration::from_millis(10));
        }
        Fault::Unsent
    });
    said.unwrap();
    assert_eq!(in_team(&world, SEED[0]), Some(true));
    assert!(team(&world).removed().is_empty());
}

#[test]
fn a_welcome_whose_reply_and_next_read_are_lost_still_ends_in_a_confirmed_computer() {
    let world = World::new();
    world.first.sync(&world.relay).unwrap();
    let welcomed = AtomicBool::new(false);
    let said = approved_over(&world, SEED[0], |req, _| {
        if req.path.ends_with("/welcome") {
            welcomed.store(true, Ordering::SeqCst);
            return Fault::Unheard;
        }
        match welcomed.swap(false, Ordering::SeqCst) {
            true => Fault::Unsent,
            false => Fault::None,
        }
    });
    said.unwrap();
    assert_eq!(in_team(&world, SEED[0]), Some(true));
    assert!(team(&world).removed().is_empty());
}

#[test]
fn a_second_resume_while_the_first_waits_keeps_the_computer_in() {
    let world = World::new();
    let theirs = second_owner(&world);
    agreed(&world, &theirs, |kept| {
        let first = &world.first;
        let relay = &world.relay;
        // Both resumes run on one computer, so each has its own handle on the one sync state.
        let path = first.dir().join(brain_index::files::SYNC);
        let (access, keys) = (&first.access, &first.keys);
        let resume = |line: &dyn Transport| {
            let state = State::open(&path).unwrap();
            let pending = Pending::from_bytes(kept).unwrap();
            Approving::resume(line, &Timer::default(), &state, access, keys, pending)
        };
        let (at_welcome, second_read) = channel();
        let (go, gone) = channel::<()>();
        let gone = Mutex::new(gone);
        let (waits, first_waits) = channel();
        let second_done = AtomicBool::new(false);
        // The second has read the request before the welcome was there, and sends its own late.
        let late = drops(&world, move |req: &Request, _| {
            if req.path.ends_with("/welcome") {
                at_welcome.send(()).unwrap();
                gone.lock().unwrap().recv().unwrap();
            }
            Fault::None
        });
        // The first is kept from seeing the proof, so it waits until the second has ended.
        let held = Meddled {
            relay,
            change: |req: &Request, body: &mut Vec<u8>| {
                if req.method != Method::Get || !req.path.ends_with("/join") {
                    return;
                }
                let mut joins = Joins::from_bytes(body).unwrap();
                if !second_done.load(Ordering::SeqCst) {
                    for join in &mut joins.open {
                        join.done = None;
                        if join.welcome.is_some() {
                            let _ = waits.send(());
                        }
                    }
                    *body = joins.to_bytes();
                }
            },
        };
        thread::scope(|scope| {
            let (resume, second_done) = (&resume, &second_done);
            let second = scope.spawn(move || resume(&late).map(|_| ()));
            second_read.recv().unwrap();
            let waiting = scope.spawn(move || {
                first_waits.recv().unwrap();
                go.send(()).unwrap();
                let second = second.join().unwrap();
                second_done.store(true, Ordering::SeqCst);
                second
            });
            let first = resume(&held).map(|_| ());
            let second = waiting.join().unwrap();
            let removed = team(&world).removed().len();
            assert_eq!(removed, 0, "taken out: {second:?}, {first:?}");
            assert!(second.is_ok(), "the second: {second:?}");
            assert!(first.is_ok(), "the first: {first:?}");
        });
    });
    assert_eq!(in_team(&world, THIRD), Some(true));
}

/// Resumes the approval in `kept`, which nobody can finish: it ends, and so does its request.
fn ends_when_resumed(world: &World, kept: &[u8]) {
    let said = resumed(world, &world.relay, kept).map(|_| ());
    assert!(matches!(said, Err(JoinError::Expired)), "{said:?}");
    let first = &world.first;
    let open = open_requests(&world.relay, &first.access, &first.keys).unwrap();
    let request = Pending::from_bytes(kept).unwrap().request;
    assert!(open.iter().all(|join| join.n != request), "{open:?}");
}

#[test]
fn a_proposal_the_second_owner_withdrew_ends_its_request_when_resumed() {
    let world = World::new();
    let theirs = second_owner(&world);
    let kept = waiting(&world).to_bytes();
    let proposal = team(&world).pending().remove(0);
    let no = TeamOp::Withdraw {
        proposals: vec![proposal.hash],
    };
    by_hand_as(&world, &theirs, no, &[]);
    assert!(team(&world).pending().is_empty());

    ends_when_resumed(&world, &kept);
}

#[test]
fn a_proposal_that_lapsed_ends_its_request_when_resumed() {
    let world = World::new();
    let theirs = second_owner(&world);
    let kept = waiting_for(&world, Whose::New("Ada".into())).to_bytes();
    // Another of that name is agreed first, so this one can no longer be made.
    let device = teammate(&world, 8).device();
    let other = Proposable::AddDevice {
        person: CY,
        name: "Ada".into(),
        device: device.clone(),
    };
    let propose = TeamOp::Propose { ops: vec![other] };
    by_hand_as(&world, &theirs, propose, &[]);
    let proposals = team(&world).pending();
    assert_eq!(proposals.len(), 2);
    let yes = TeamOp::Approve {
        proposals: vec![proposals[1].hash],
    };
    by_hand_as(&world, &world.first, yes, &[device]);
    assert!(team(&world).pending().is_empty());

    ends_when_resumed(&world, &kept);
}

#[test]
fn a_computer_taken_back_before_ends_its_request_when_resumed() {
    let world = World::new();
    let theirs = second_owner(&world);
    let kept = waiting(&world).to_bytes();
    second_yes(&world, &theirs);
    // The welcome never leaves, and the removal is taken with its reply lost.
    let cut = drops(&world, |req: &Request, commits| {
        if req.path.ends_with("/welcome") {
            Fault::Unsent
        } else if commit_of(req) && commits == 1 {
            Fault::Unheard
        } else {
            Fault::None
        }
    });
    let said = resumed(&world, &cut, &kept).map(|_| ());
    assert!(matches!(said, Err(JoinError::MayRemain(_))), "{said:?}");
    assert_eq!(in_team(&world, THIRD), None);

    ends_when_resumed(&world, &kept);
}

#[test]
fn a_join_whose_request_ran_out_after_its_proof_is_still_finished() {
    let world = World::new();
    let first = &world.first;
    first.sync(&world.relay).unwrap();
    let invite = invite(&world);
    let (approve, finish, spoken) = pair();
    let (over, approved) = channel::<()>();
    let relay = &world.relay;
    // The relay takes the proof and its reply is lost.
    let line = drops(&world, |req: &Request, _| {
        match req.path.ends_with("/done") {
            true => Fault::Unheard,
            false => Fault::None,
        }
    });
    thread::scope(|scope| {
        let line = &line;
        scope.spawn(move || {
            let _ends = Ends(relay);
            let dir = tempfile::tempdir().unwrap();
            let state = State::open(&dir.path().join("sync.db")).unwrap();
            let mut joining = Joining::start(line, &invite, seed(), "laptop").unwrap();
            approve.send(challenged(&mut joining, line)).unwrap();
            let code = finish.recv().unwrap();
            welcomed(&mut joining, line);
            let unheard = joining.finish(line, &state, &code);
            assert!(matches!(unheard, Err(JoinError::Offline(_))));
            approved.recv().unwrap();
            // The request's end is now an hour before it was opened.
            relay.logs.lock().unwrap()[&ORG]
                .execute("UPDATE joins SET expires_ms = opened_ms - 3600000", [])
                .unwrap();
            joining.finish(line, &state, &code).unwrap();
        });
        let (approving, code) = answer(&world, &spoken, Whose::Existing(PERSON));
        approving
            .approve(relay, &Timer::default(), &first.state, &first.keys, &code)
            .unwrap();
        over.send(()).unwrap();
    });
    assert_eq!(in_team(&world, SEED[0]), Some(true));
}
