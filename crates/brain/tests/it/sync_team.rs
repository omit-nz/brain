//! `brain_sync::team` against the relay's own logic, run in process: a team made from nothing, a
//! folder shared with some of it, taken on a teammate's computer, and the owner pass that keeps
//! each folder's members in step with the team log.

use brain_seal::codes::RecoveryCode;
use brain_seal::{
    Anchor, Canonical, Clear, Device, EpochKey, FolderOp, Held, Logged, Op, Payload, Position,
    Proposable, Role, Sealed, SignedOp, Team, TeamOp, log_keys, open_payload, seal_payload,
};
use brain_sync::team::{self, Party};
use brain_sync::{State, SyncError, pull};
use brain_wire::{AccessState, Entry, Id, Listed, Method, Page, Right, SUITE, Ticket};
use ed25519_dalek::SigningKey;

use crate::sync_log::{Computer, ORG, Relay, World, commit, get, now_ms, opened};

const BEA: [u8; 16] = [5; 16];
const CY: [u8; 16] = [8; 16];

fn party<'a>(world: &'a World, by: &'a Computer) -> Party<'a> {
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

fn position(entry: &Entry) -> Position {
    Position {
        org: entry.org.0,
        log: entry.log.0,
        seq: entry.seq,
        prev: entry.prev,
        epoch: entry.epoch,
    }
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

/// Writes one team operation as the first computer, with the access list it leaves.
fn by_hand(world: &World, op: TeamOp, wraps: &[Device]) {
    let by = &world.first;
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let before = page.entries.last().unwrap();
    let mut after = team(world);
    let made = world.control(before, Op::Team(op), by, by, wraps);
    let (signed, clear) = opened(&world.team_key, &made);
    after
        .apply(&signed, &position(&made), &clear, made.hash())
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
fn teammate(world: &World, n: u8) -> Computer {
    let mut computer = Computer::new(n);
    computer.keys.genesis = world.first.keys.genesis;
    computer
}

/// Adds `computer` to the team for `person`, confirmed.
fn add(world: &World, person: [u8; 16], name: &str, computer: &Computer) {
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
struct Team3 {
    world: World,
    bea: Computer,
    bea2: Computer,
    cy: Computer,
}

fn team3() -> Team3 {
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
fn access(world: &World, log: Id) -> AccessState {
    get(&world.relay, &world.first, log, "access")
}

fn right_of(world: &World, log: Id, computer: &Computer) -> Option<Right> {
    let key = computer.access.key.verifying_key().to_bytes();
    access(world, log)
        .keys
        .into_iter()
        .find(|l| l.key == key)
        .map(|l| l.right)
}

fn posts(relay: &Relay) -> usize {
    relay
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| *method == Method::Post)
        .count()
}

fn share(t: &Team3, people: &[&str]) -> (Id, tempfile::TempDir) {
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

/// Reads the team log then `log` on `by`, as the daemon does when the socket names it.
fn reads(world: &World, by: &Computer, log: Id) -> Result<(), SyncError> {
    let team = by.pull_log(&world.relay, ORG)?;
    by.state.written(ORG, &[], Some(team.cursor)).unwrap();
    pull(&by.state, &world.relay, &by.access, log, &by.keys).map(drop)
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
    let kit_text = founding.kit().replace('-', "");

    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join(brain_index::files::SYNC)).unwrap();
    let keys = founding.commit(&relay, &state).unwrap();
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
    let held = brain_sync::team::offered(&party_on(&relay, &read)).unwrap();
    assert!(held.is_empty(), "a new team has no folder");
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
        assert!(!bytes.windows(32).any(|w| w == &kit_seed[..]));
        assert!(!bytes.windows(16).any(|w| w == &kit_text.as_bytes()[..16]));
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

#[test]
fn a_granted_folder_is_offered_until_it_is_accepted_and_to_no_one_else() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);

    reads(w, &t.bea, log).unwrap();
    let offered = team::offered(&party(w, &t.bea)).unwrap();
    assert_eq!(offered, vec![(log, "plans".to_string())]);

    let here = tempfile::tempdir().unwrap();
    team::accept(&t.bea.state, log, here.path()).unwrap();
    assert_eq!(
        t.bea.state.folder(log).unwrap().as_deref(),
        Some(here.path())
    );
    assert!(t.bea.state.consent(log).unwrap().is_some());
    assert!(team::offered(&party(w, &t.bea)).unwrap().is_empty());
    // Taken again to the same place it is where it was; to another it is refused.
    team::accept(&t.bea.state, log, here.path()).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(team::accept(&t.bea.state, log, elsewhere.path()).is_err());
    // A log never read here is not taken.
    assert!(team::accept(&t.bea.state, Id([3; 16]), elsewhere.path()).is_err());

    // Cy was not named: the log does not open to Cy, and nothing is offered.
    assert!(reads(w, &t.cy, log).is_err());
    assert!(team::offered(&party(w, &t.cy)).unwrap().is_empty());
}

#[test]
fn the_owner_pass_grants_a_named_persons_new_computer_and_nothing_twice() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let bea3 = teammate(w, 10);
    add(w, BEA, "Bea", &bea3);
    let cy2 = teammate(w, 11);
    add(w, CY, "Cy", &cy2);

    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &bea3), Some(Right::Write));
    assert_eq!(right_of(w, log, &cy2), None, "Cy holds no computer there");

    let before = posts(&w.relay);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(
        posts(&w.relay),
        before,
        "a pass with nothing to do commits nothing"
    );
}

#[test]
fn the_owner_pass_revokes_a_computer_the_team_removed_and_rotates() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);

    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(matches!(
        right_of(w, log, &t.bea2),
        Some(Right::Removed { .. })
    ));
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
    assert_eq!(access(w, log).epoch, 2);
    assert_eq!(reads(w, &t.bea2, log), Err(SyncError::Removed));
    reads(w, &t.bea, log).unwrap();
}

/// The keys of `log` as the first computer reads them.
fn keys_of(world: &World, log: Id) -> Vec<(u32, EpochKey)> {
    let page: Page = get(&world.relay, &world.first, log, "entries?after=0");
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
    let team = team(world);
    log_keys(&logged, &world.first.keys.seed, ORG.0, &Anchor::Team(&team)).unwrap()
}

/// Revokes `computer` from `log` alone, as the first computer, by hand.
fn revoke_from_folder(world: &World, log: Id, computer: &Computer) {
    let first = &world.first;
    let page: Page = get(&world.relay, first, log, "entries?after=0");
    let before = page.entries.last().unwrap();
    let keys = keys_of(world, log);
    let (epoch, key) = keys.iter().max_by_key(|(epoch, _)| *epoch).unwrap();
    let position = Position {
        org: ORG.0,
        log: log.0,
        seq: before.seq + 1,
        prev: before.hash(),
        epoch: *epoch,
    };
    let clear = Clear::default();
    let op = SignedOp::new(
        Op::Folder(FolderOp::Revoke {
            device: computer.id,
        }),
        first.id,
        &first.keys.seed.identity(ORG.0),
        &position,
        &clear,
    );
    let mut made = Entry {
        suite: SUITE,
        org: ORG,
        log,
        seq: position.seq,
        prev: position.prev,
        epoch: position.epoch,
        author: first.access.key.verifying_key().to_bytes(),
        blobs: Vec::new(),
        payload: Vec::new(),
        signature: [0; 64],
    };
    let plain = Sealed::Op(op).to_bytes();
    made.payload = Payload {
        sealed: seal_payload(key, &made.header_bytes(), &plain),
        clear,
    }
    .to_bytes();
    made.sign(&first.access.key);
    let now = access(world, log);
    let gone = computer.access.key.verifying_key().to_bytes();
    let keys = now
        .keys
        .into_iter()
        .map(|mut l| {
            if l.key == gone {
                l.right = Right::Removed {
                    until_seq: made.seq,
                    hash: made.hash(),
                };
            }
            l
        })
        .collect();
    commit(
        &world.relay,
        first,
        vec![made],
        Some((now.version, now.epoch, keys)),
    );
}

#[test]
fn a_folder_removal_is_not_undone_by_the_owner_pass() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    revoke_from_folder(w, log, &t.bea2);
    pull(
        &w.first.state,
        &w.relay,
        &w.first.access,
        log,
        &w.first.keys,
    )
    .unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(matches!(
        right_of(w, log, &t.bea2),
        Some(Right::Removed { .. })
    ));
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
}

#[test]
fn the_owner_pass_makes_each_right_match_the_role() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Cy"]);
    // The world's own folder lists the owner's second computer as a writer.
    let folder = crate::sync_log::FOLDER;
    assert_eq!(right_of(w, folder, &w.second), Some(Right::Write));
    by_hand(
        w,
        TeamOp::Change(Proposable::SetRole {
            person: BEA,
            role: Role::Owner,
        }),
        &[],
    );
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, folder, &w.second), Some(Right::Admin));
    // Bea is an owner now, so holds every folder, and Cy keeps a writer's right.
    for log in [folder, log] {
        assert_eq!(right_of(w, log, &t.bea), Some(Right::Admin));
        assert_eq!(right_of(w, log, &t.bea2), Some(Right::Admin));
    }
    assert_eq!(right_of(w, log, &t.cy), Some(Right::Write));
}

#[test]
fn an_approved_kit_reaches_every_folder() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let kit = teammate(w, 13);
    by_hand(
        w,
        TeamOp::Change(Proposable::ReplaceRecovery {
            device: kit.device(),
        }),
        &[kit.device()],
    );
    team::owner_pass(&party(w, &w.first)).unwrap();
    for log in [crate::sync_log::FOLDER, log] {
        assert_eq!(right_of(w, log, &kit), Some(Right::Recover));
        assert!(matches!(
            right_of(w, log, &w.kit),
            Some(Right::Removed { .. })
        ));
    }
}

#[test]
fn the_owner_pass_on_a_members_computer_writes_nothing() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    reads(w, &t.bea, log).unwrap();
    let before = posts(&w.relay);
    team::owner_pass(&party(w, &t.bea)).unwrap();
    assert_eq!(posts(&w.relay), before);
}
