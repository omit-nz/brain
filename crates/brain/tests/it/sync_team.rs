//! `brain_sync::team` against the relay's own logic, run in process: a team made from nothing and a
//! folder shared with some of it.

use std::sync::atomic::{AtomicBool, Ordering};

use brain_seal::codes::RecoveryCode;
use brain_seal::{
    Anchor, Canonical, Device, Held, Logged, Op, Payload, Position, Proposable, Sealed, Team,
    TeamOp, log_keys, open_payload,
};
use brain_sync::team::{self, Party};
use brain_sync::{Offline, State, SyncError, Transport};
use brain_wire::{
    AccessState, Code, Entry, Id, Listed, Method, Page, Request, Response, Right, Ticket, Wire,
};
use ed25519_dalek::SigningKey;

use crate::sync_log::{Computer, ORG, Relay, World, commit, get, now_ms, opened};

pub(crate) const BEA: [u8; 16] = [5; 16];
pub(crate) const CY: [u8; 16] = [8; 16];

pub(crate) fn party<'a>(world: &'a World, by: &'a Computer) -> Party<'a> {
    party_on(&world.relay, by)
}

fn party_on<'a>(relay: &'a Relay, by: &'a Computer) -> Party<'a> {
    Party {
        transport: relay,
        state: &by.state,
        access: &by.access,
        keys: &by.keys,
    }
}

fn ticket(org: Id) -> String {
    let ticket = Ticket {
        org,
        not_after_ms: now_ms() + 86_400_000,
    };
    ticket.sign(&SigningKey::from_bytes(&[4; 32]))
}

pub(crate) fn position(entry: &Entry) -> Position {
    Position {
        org: entry.org.0,
        log: entry.log.0,
        seq: entry.seq,
        prev: entry.prev,
        epoch: entry.epoch,
    }
}

/// The team as the whole log the relay holds says it is, read with the first computer's key.
pub(crate) fn team(world: &World) -> Team {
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
            author: entry.author,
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
            None => {
                team = Some(Team::from_genesis(&op, &at, clear, held.hash, held.author).unwrap())
            }
            Some(team) => team.apply(&op, &at, clear, held.hash, held.author).unwrap(),
        }
    }
    team.unwrap()
}

/// Writes one team operation as the first computer, with the access list it leaves.
pub(crate) fn by_hand(world: &World, op: TeamOp, wraps: &[Device]) {
    by_hand_of(world, op, &world.first, wraps);
}

/// `by_hand`, the operation signed by `signer` and still sent by the first computer.
pub(crate) fn by_hand_of(world: &World, op: TeamOp, signer: &Computer, wraps: &[Device]) {
    let by = &world.first;
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let before = page.entries.last().unwrap();
    let mut after = team(world);
    let made = world.control(before, Op::Team(op), signer, by, wraps);
    let (signed, clear) = opened(&world.team_key, &made);
    after
        .apply(&signed, &position(&made), &clear, made.hash(), made.author)
        .unwrap();
    let all: Vec<&Entry> = page.entries.iter().chain([&made]).collect();
    let keys = after
        .access_list()
        .into_iter()
        .map(|l| Listed {
            key: l.key,
            right: match l.right {
                Held::Read => Right::Read,
                Held::Write => Right::Write,
                Held::Admin => Right::Admin,
                Held::Recover => Right::Recover,
                Held::Removed { until_seq } => Right::Removed {
                    until_seq,
                    hash: all.iter().find(|e| e.seq == until_seq).unwrap().hash(),
                },
            },
            not_after: l.not_after,
        })
        .collect();
    let now: AccessState = get(&world.relay, by, ORG, "access");
    commit(
        &world.relay,
        by,
        vec![made],
        Some((now.version, now.epoch, keys)),
    );
}

/// A computer of the team other than the first two, with the world's genesis.
pub(crate) fn teammate(world: &World, n: u8) -> Computer {
    let mut computer = Computer::new(n);
    computer.keys.genesis = world.first.keys.genesis;
    computer
}

/// Adds `computer` to the team for `person`, confirmed.
pub(crate) fn add(world: &World, person: [u8; 16], name: &str, computer: &Computer) {
    let device = computer.device();
    let added = Proposable::AddDevice {
        person,
        name: name.into(),
        device: device.clone(),
    };
    by_hand(world, TeamOp::Change(added), &[device]);
    by_hand(
        world,
        TeamOp::Confirm {
            device: computer.id,
        },
        &[],
    );
}

/// The world's team with the owner's second computer confirmed, Bea with two computers and Cy
/// with one, every one of them a member, and the first computer having read both logs.
pub(crate) struct Team3 {
    pub(crate) world: World,
    pub(crate) bea: Computer,
    pub(crate) bea2: Computer,
    pub(crate) cy: Computer,
}

pub(crate) fn team3() -> Team3 {
    let world = World::new();
    by_hand(
        &world,
        TeamOp::Confirm {
            device: world.second.id,
        },
        &[],
    );
    let bea = teammate(&world, 5);
    let bea2 = teammate(&world, 6);
    let cy = teammate(&world, 8);
    add(&world, BEA, "Bea", &bea);
    add(&world, BEA, "Bea", &bea2);
    add(&world, CY, "Cy", &cy);
    world.first.sync(&world.relay).unwrap();
    Team3 {
        world,
        bea,
        bea2,
        cy,
    }
}

/// What the relay lists on `log`, each key with its right.
pub(crate) fn access(world: &World, log: Id) -> AccessState {
    get(&world.relay, &world.first, log, "access")
}

pub(crate) fn right_of(world: &World, log: Id, computer: &Computer) -> Option<Right> {
    let key = computer.access.key.verifying_key().to_bytes();
    access(world, log)
        .keys
        .into_iter()
        .find(|l| l.key == key)
        .map(|l| l.right)
}

pub(crate) fn posts(relay: &Relay) -> usize {
    relay
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| *method == Method::Post)
        .count()
}

pub(crate) fn share(t: &Team3, people: &[&str]) -> (Id, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let people: Vec<String> = people.iter().map(|p| p.to_string()).collect();
    let log = team::share(
        &party(&t.world, &t.world.first),
        dir.path(),
        "plans",
        &people,
    )
    .unwrap();
    (log, dir)
}

#[test]
fn founding_sends_nothing_until_commit_and_the_kit_is_in_no_file() {
    let relay = Relay::default();
    let ticket = ticket(ORG);
    let founding = team::found("https://relay.invalid", &ticket, "desk", "Ada").unwrap();
    assert!(relay.sent.lock().unwrap().is_empty());
    let kit = RecoveryCode::parse(founding.kit()).unwrap();
    assert_eq!(kit.org, ORG.0);
    assert_eq!(kit.relay, "https://relay.invalid");
    assert_eq!(kit.ticket, ticket);
    let kit_seed = kit.seed.to_bytes();
    let kit_text = founding.kit().to_owned();
    // The kit in any grouping, or its seed.
    let holds_kit = |bytes: &[u8]| {
        let plain =
            |text: &[u8]| -> Vec<u8> { text.iter().copied().filter(|b| *b != b'-').collect() };
        let start = plain(&kit_text.as_bytes()[..19]);
        bytes.windows(32).any(|w| w == &kit_seed[..])
            || plain(bytes).windows(start.len()).any(|w| w == start)
    };
    for planted in [kit_text.clone(), kit_text.replace('-', "")] {
        assert!(holds_kit(format!("a line\n{planted}\n").as_bytes()));
    }
    assert!(holds_kit(&kit_seed[..]));

    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let keys = founding.keys();
    founding.commit(&relay, &state).unwrap();
    assert_eq!(keys.org, ORG);
    assert_eq!(keys.genesis, kit.genesis);
    assert_eq!(keys.relay, "https://relay.invalid");
    assert_eq!(keys.inviter, keys.seed.identity(ORG.0).public().hash());
    assert_eq!(posts(&relay), 1, "the first commit and nothing else");

    // Another reading of the log, from the relay, finds the team the founding made.
    let mut founder = Computer::new(1);
    founder.keys = keys;
    founder.access.key = founder.keys.seed.access(ORG.0);
    founder.access.ticket = ticket;
    let read = Computer {
        state: State::open(&dir.path().join("again.db")).unwrap(),
        ..founder
    };
    read.pull_log(&relay, ORG).unwrap();
    let page: Page = get(&relay, &read, ORG, "entries?after=0");
    assert_eq!(page.entries.len(), 1);
    let listed: AccessState = get(&relay, &read, ORG, "access");
    let mine = read.access.key.verifying_key().to_bytes();
    let kit_key = kit.seed.access(ORG.0).verifying_key().to_bytes();
    assert!(
        listed
            .keys
            .iter()
            .any(|l| l.key == mine && l.right == Right::Admin)
    );
    assert!(
        listed
            .keys
            .iter()
            .any(|l| l.key == kit_key && l.right == Right::Recover)
    );

    // Neither the kit's seed nor its text is in any file the founding wrote.
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!holds_kit(&bytes));
    }
}

#[test]
fn a_bad_ticket_relay_or_name_founds_nothing() {
    assert!(team::found("https://relay.invalid", "junk", "desk", "Ada").is_err());
    assert!(team::found("", &ticket(ORG), "desk", "Ada").is_err());
    assert!(team::found("https://relay.invalid", &ticket(ORG), "desk", "").is_err());
}

#[test]
fn a_shared_folder_lists_the_owners_the_kit_and_every_computer_of_the_people_named() {
    let t = team3();
    let (log, dir) = share(&t, &["Bea"]);
    let w = &t.world;
    assert_eq!(right_of(w, log, &w.first), Some(Right::Admin));
    assert_eq!(right_of(w, log, &w.second), Some(Right::Admin));
    assert_eq!(right_of(w, log, &w.kit), Some(Right::Recover));
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
    assert_eq!(right_of(w, log, &t.bea2), Some(Right::Write));
    assert_eq!(right_of(w, log, &t.cy), None);
    assert_eq!(
        w.first.state.folder(log).unwrap().as_deref(),
        Some(dir.path())
    );
    assert_eq!(access(w, log).epoch, 1);
}

#[test]
fn a_share_naming_no_one_known_or_made_by_a_member_sends_nothing() {
    let t = team3();
    let w = &t.world;
    let dir = tempfile::tempdir().unwrap();
    let before = posts(&w.relay);
    let nobody = team::share(&party(w, &w.first), dir.path(), "plans", &["Zed".into()]);
    assert!(nobody.is_err());
    assert_eq!(posts(&w.relay), before);

    let bea = &t.bea;
    bea.pull_log(&w.relay, ORG).unwrap();
    let before = posts(&w.relay);
    let by_member = team::share(&party(w, bea), dir.path(), "plans", &[]);
    assert!(by_member.is_err());
    assert_eq!(posts(&w.relay), before);
}

/// The relay, losing the reply to the first commit it takes.
struct LosesAReply<'a> {
    relay: &'a Relay,
    lost: AtomicBool,
}

impl Transport for LosesAReply<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post && req.path.ends_with("/entries");
        let reply = self.relay.send(req)?;
        if commit && !self.lost.swap(true, Ordering::SeqCst) {
            return Err(Offline);
        }
        Ok(reply)
    }
}

#[test]
fn a_commit_whose_reply_is_lost_still_makes_the_team_and_the_folder_once() {
    let relay = Relay::default();
    let founding = team::found("https://relay.invalid", &ticket(ORG), "desk", "Ada").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let lossy = LosesAReply {
        relay: &relay,
        lost: AtomicBool::new(false),
    };
    founding.commit(&lossy, &state).unwrap();

    let t = team3();
    let w = &t.world;
    let lossy = LosesAReply {
        relay: &w.relay,
        lost: AtomicBool::new(false),
    };
    let mut p = party(w, &w.first);
    p.transport = &lossy;
    let log = team::share(&p, dir.path(), "plans", &["Bea".into()]).unwrap();
    assert_eq!(
        w.first.state.folder(log).unwrap().as_deref(),
        Some(dir.path())
    );
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
}

/// A first commit the relay did not take leaves nothing here that says the team was made.
#[test]
fn a_first_commit_the_relay_refuses_keeps_no_team_and_can_be_sent_again() {
    let relay = Relay::default();
    let founding = team::found("https://relay.invalid", &ticket(ORG), "desk", "Ada").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let refuses = OneConflict {
        relay: &relay,
        log: ORG,
        done: AtomicBool::new(false),
    };
    assert_eq!(founding.commit(&refuses, &state), Err(SyncError::Conflict));
    assert!(state.control(ORG).unwrap().is_empty());
    assert_eq!(state.high_water(ORG).unwrap(), None);
    assert_eq!(state.cursor(ORG).unwrap(), 0);

    founding.commit(&refuses, &state).unwrap();
    assert_eq!(state.control(ORG).unwrap().len(), 1);
}

#[test]
fn a_share_refuses_a_person_no_computer_reaches() {
    let t = team3();
    let w = &t.world;
    let dir = tempfile::tempdir().unwrap();
    let waiting = teammate(w, 20);
    let unconfirmed = Proposable::AddDevice {
        person: [21; 16],
        name: "Dee".into(),
        device: waiting.device(),
    };
    by_hand(w, TeamOp::Change(unconfirmed), &[waiting.device()]);
    let before = posts(&w.relay);
    let shared = team::share(&party(w, &w.first), dir.path(), "plans", &["Dee".into()]);
    assert_eq!(shared, Err(SyncError::Refused(412)));
    assert_eq!(posts(&w.relay), before);
}

/// A name goes to whoever has a computer: the first Cy has none left.
#[test]
fn a_share_reaches_the_person_who_has_a_name_now() {
    let t = team3();
    let w = &t.world;
    let device = t.cy.id;
    by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);
    let new_cy = teammate(w, 22);
    add(w, [23; 16], "Cy", &new_cy);
    let (log, _dir) = share(&t, &["Cy"]);
    assert_eq!(right_of(w, log, &new_cy), Some(Right::Write));
    assert_eq!(right_of(w, log, &t.cy), None);
}

/// The relay, answering the first commit to `log` as one made on a head it has moved past.
struct OneConflict<'a> {
    relay: &'a Relay,
    log: Id,
    done: AtomicBool,
}

impl Transport for OneConflict<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post
            && req.path.ends_with(&format!("{}/entries", self.log.hex()));
        if commit && !self.done.swap(true, Ordering::SeqCst) {
            return Ok(Response {
                status: 409,
                body: Code::Conflict.to_bytes(),
            });
        }
        self.relay.send(req)
    }
}

/// Adds `computers`, confirmed, many entries a commit, each for the person `whose` says.
pub(crate) fn add_many(
    world: &World,
    computers: &[Computer],
    whose: impl Fn(&Computer) -> ([u8; 16], String),
) {
    let by = &world.first;
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let mut before = page.entries.last().unwrap().clone();
    let mut after = team(world);
    for batch in computers.chunks(10) {
        let mut entries = Vec::new();
        for computer in batch {
            let device = computer.device();
            let (person, name) = whose(computer);
            let added = Proposable::AddDevice {
                person,
                name,
                device: device.clone(),
            };
            let confirm = TeamOp::Confirm {
                device: computer.id,
            };
            for (op, wraps) in [(TeamOp::Change(added), vec![device]), (confirm, vec![])] {
                let made = world.control(&before, Op::Team(op), by, by, &wraps);
                let (signed, clear) = opened(&world.team_key, &made);
                after
                    .apply(&signed, &position(&made), &clear, made.hash(), made.author)
                    .unwrap();
                before = made.clone();
                entries.push(made);
            }
        }
        let keys = after
            .access_list()
            .into_iter()
            .map(|l| Listed {
                key: l.key,
                right: match l.right {
                    Held::Read => Right::Read,
                    Held::Write => Right::Write,
                    Held::Admin => Right::Admin,
                    Held::Recover => Right::Recover,
                    Held::Removed { .. } => unreachable!("nothing is removed here"),
                },
                not_after: l.not_after,
            })
            .collect();
        let now: AccessState = get(&world.relay, by, ORG, "access");
        commit(
            &world.relay,
            by,
            entries,
            Some((now.version, now.epoch, keys)),
        );
    }
}
