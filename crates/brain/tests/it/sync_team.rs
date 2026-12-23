//! `brain_sync::team` against the relay's own logic, run in process: a team made from nothing, a
//! folder shared with some of it, taken on a teammate's computer, and the owner pass that keeps
//! each folder's members in step with the team log.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use brain_seal::codes::RecoveryCode;
use brain_seal::{
    Anchor, Canonical, Clear, Device, EpochKey, Folder, FolderOp, Held, Logged, Member, Op,
    Payload, Position, Proposable, Role, Sealed, SignedOp, Team, TeamOp, WrapPublic, log_keys,
    open_payload, seal_payload,
};
use brain_sync::kit::{Change, change};
use brain_sync::remove::remove_from_folder;
use brain_sync::team::{self, Party};
use brain_sync::{Offline, State, SyncError, Transport, pull, push};
use brain_wire::{
    AccessState, Code, Entry, Id, Listed, Method, Page, Request, Response, Right, SUITE, Ticket,
};
use ed25519_dalek::SigningKey;

use crate::sync_log::{Computer, ORG, Relay, World, commit, get, now_ms, opened, put, raise_alone};
use crate::sync_recovery::typed;

pub(crate) const BEA: [u8; 16] = [5; 16];
const CY: [u8; 16] = [8; 16];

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

pub(crate) fn ticket(org: Id) -> String {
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

/// Writes one team operation as the first computer, with the kit's approval where it takes one, and
/// the access list it leaves.
pub(crate) fn by_hand(world: &World, op: TeamOp, wraps: &[Device]) {
    by_hand_of(world, &world.first, op, wraps);
}

/// The same, as `by`, whatever computer that is.
pub(crate) fn by_hand_of(world: &World, by: &Computer, op: TeamOp, wraps: &[Device]) {
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let before = page.entries.last().unwrap();
    let mut after = team(world);
    let kit = after.needs_kit(&op).then_some(&world.kit);
    let made = world.approved(before, Op::Team(op), by, kit, by, wraps);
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
pub(crate) fn teammate(world: &World, n: u8) -> Computer {
    let mut computer = Computer::new(n);
    computer.keys.genesis = world.first.keys.genesis;
    computer
}

/// Adds `computer` to the team for `person`, confirmed.
pub(crate) fn add(world: &World, person: [u8; 16], name: &str, computer: &Computer) {
    add_of(world, &world.first, person, name, computer);
}

/// The same, as `by`.
pub(crate) fn add_of(
    world: &World,
    by: &Computer,
    person: [u8; 16],
    name: &str,
    computer: &Computer,
) {
    let device = computer.device();
    let added = Proposable::AddDevice {
        person,
        name: name.into(),
        device: device.clone(),
    };
    by_hand_of(world, by, TeamOp::Change(added), &[device]);
    by_hand_of(
        world,
        by,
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

fn posts(relay: &Relay) -> usize {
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

/// Reads the team log then `log` on `by`, as the daemon does when the socket names it.
pub(crate) fn reads(world: &World, by: &Computer, log: Id) -> Result<(), SyncError> {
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
    keys_opened_by(world, log, &world.first)
}

/// The keys of `log` that `computer` can open from every entry the log holds.
fn keys_opened_by(world: &World, log: Id, computer: &Computer) -> Vec<(u32, EpochKey)> {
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
    log_keys(&logged, &computer.keys.seed, ORG.0, &Anchor::Team(&team)).unwrap()
}

/// `log` as every reader judges it, which the relay's own rows may differ from.
fn roster(world: &World, log: Id) -> Folder {
    let keys = keys_of(world, log);
    let page: Page = get(&world.relay, &world.first, log, "entries?after=0");
    let mut folder: Option<Folder> = None;
    for made in &page.entries {
        let Some((_, key)) = keys.iter().find(|(epoch, _)| *epoch == made.epoch) else {
            continue;
        };
        let payload = Payload::from_bytes(&made.payload).unwrap();
        let plain = open_payload(key, &made.header_bytes(), &payload.sealed).unwrap();
        let Ok(Sealed::Op(op)) = Sealed::from_bytes(&plain) else {
            continue;
        };
        let (at, clear, hash) = (position(made), &payload.clear, made.hash());
        match &mut folder {
            Some(folder) => folder.apply(&op, &at, clear, hash).unwrap(),
            None => {
                let anchor = team(world);
                let created = Folder::create(&op, &at, clear, hash, &Anchor::Team(&anchor));
                folder = Some(created.unwrap());
            }
        }
    }
    folder.unwrap()
}

/// What the entries of `log` give `computer`.
fn held_of(world: &World, log: Id, computer: &Computer) -> Option<Held> {
    let key = computer.access.key.verifying_key().to_bytes();
    let list = roster(world, log).access_list();
    list.into_iter().find(|l| l.key == key).map(|l| l.right)
}

/// Revokes `computer` from `log` alone, as the first computer, by hand.
fn revoke_from_folder(world: &World, log: Id, computer: &Computer) {
    let gone = computer.access.key.verifying_key().to_bytes();
    let op = FolderOp::Revoke {
        device: computer.id,
    };
    folder_by_hand(world, log, op, &[], |keys, made| {
        for listed in keys.iter_mut().filter(|l| l.key == gone) {
            listed.right = Right::Removed {
                until_seq: made.seq,
                hash: made.hash(),
            };
        }
    });
}

/// Writes one folder operation as the first computer, with the kit's approval where it takes one,
/// its key wrapped to `to`, `list` changing the relay's list of keys to match.
pub(crate) fn folder_by_hand(
    world: &World,
    log: Id,
    op: FolderOp,
    to: &[WrapPublic],
    list: impl Fn(&mut Vec<Listed>, &Entry),
) {
    folder_by_hand_of(world, &world.first, log, op, to, list);
}

/// The same, as `first`.
pub(crate) fn folder_by_hand_of(
    world: &World,
    first: &Computer,
    log: Id,
    op: FolderOp,
    to: &[WrapPublic],
    list: impl Fn(&mut Vec<Listed>, &Entry),
) {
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
    let clear = if to.is_empty() {
        Clear::default()
    } else {
        Clear::new(ORG.0, log.0, *epoch, key, None, to).unwrap()
    };
    let needs_kit = roster(world, log).needs_kit(&op);
    let mut op = SignedOp::new(
        Op::Folder(op),
        first.id,
        &first.keys.seed.identity(ORG.0),
        &position,
        &clear,
    );
    if needs_kit {
        let kit = &world.kit;
        op.approve(kit.id, &kit.keys.seed.identity(ORG.0), &position, &clear);
    }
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
    let mut keys = now.keys;
    list(&mut keys, &made);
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
    assert_eq!(held_of(w, folder, &w.second), Some(Held::Write));
    by_hand(
        w,
        TeamOp::Change(Proposable::SetRole {
            person: BEA,
            role: Role::Owner,
        }),
        &[],
    );
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(held_of(w, folder, &w.second), Some(Held::Admin));
    // Bea is an owner now, so holds every folder, and Cy keeps a writer's right.
    for log in [folder, log] {
        for computer in [&t.bea, &t.bea2] {
            assert_eq!(held_of(w, log, computer), Some(Held::Admin));
            assert_eq!(right_of(w, log, computer), Some(Right::Admin));
        }
    }
    assert_eq!(right_of(w, log, &t.cy), Some(Right::Write));
}

/// A new kit and a lowered admin wait for the one who types the kit; what needs none is done.
#[test]
fn the_owner_pass_leaves_what_takes_the_kit_and_does_the_rest() {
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
    grant_admin(w, log, &t.bea);
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);

    team::owner_pass(&party(w, &w.first)).unwrap();

    assert!(matches!(
        right_of(w, log, &t.bea2),
        Some(Right::Removed { .. })
    ));
    assert_eq!(held_of(w, log, &t.bea), Some(Held::Admin));
    assert_eq!(held_of(w, log, &w.kit), Some(Held::Recover));
    assert_eq!(held_of(w, log, &kit), None);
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

#[test]
fn a_share_refuses_a_name_two_people_have_and_a_person_no_computer_reaches() {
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
    let other_cy = teammate(w, 22);
    add(w, [23; 16], "Cy", &other_cy);
    let before = posts(&w.relay);
    for (name, status) in [("Dee", 412), ("Cy", 409)] {
        let shared = team::share(&party(w, &w.first), dir.path(), "plans", &[name.into()]);
        assert_eq!(shared, Err(SyncError::Refused(status)), "{name}");
    }
    assert_eq!(posts(&w.relay), before);
}

#[test]
fn an_unconfirmed_computer_is_given_no_key() {
    let t = team3();
    let w = &t.world;
    let bea3 = teammate(w, 24);
    let unconfirmed = Proposable::AddDevice {
        person: BEA,
        name: "Bea".into(),
        device: bea3.device(),
    };
    by_hand(w, TeamOp::Change(unconfirmed), &[bea3.device()]);
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &bea3), None);
}

#[test]
fn an_owner_computer_revoked_from_a_folder_alone_is_not_granted_again() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    revoke_from_folder(w, log, &w.second);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(matches!(
        held_of(w, log, &w.second),
        Some(Held::Removed { .. })
    ));
}

/// Lists `computer`, a member's, as an admin of `log`, as a demotion leaves one.
fn grant_admin(w: &World, log: Id, computer: &Computer) {
    let device = computer.device();
    let key = computer.access.key.verifying_key().to_bytes();
    let grant = FolderOp::Grant {
        member: Member {
            device: device.id,
            computer: device.computer,
            identity: device.identity,
            wrap: device.wrap,
            access: device.access,
            right: Held::Admin,
            not_after: None,
        },
    };
    folder_by_hand(w, log, grant, &[], |keys, _| {
        for listed in keys.iter_mut().filter(|l| l.key == key) {
            listed.right = Right::Admin;
        }
    });
    assert_eq!(held_of(w, log, computer), Some(Held::Admin));
    // The relay has the team's word for who is one.
    assert_eq!(right_of(w, log, computer), Some(Right::Write));
}

#[test]
fn a_rotation_writes_a_new_key_the_removed_computer_cannot_open() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(keys_of(w, log).len(), 2, "both epochs open to the owner");
}

/// The relay, taking the first `most` commits to `log` and out of reach for every one after them.
pub(crate) struct CutAfter<'a> {
    relay: &'a Relay,
    log: Id,
    most: usize,
    commits: AtomicUsize,
}

impl<'a> CutAfter<'a> {
    pub(crate) fn new(relay: &'a Relay, log: Id, most: usize) -> CutAfter<'a> {
        let commits = AtomicUsize::new(0);
        CutAfter {
            relay,
            log,
            most,
            commits,
        }
    }
}

impl Transport for CutAfter<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post
            && req.path.ends_with(&format!("{}/entries", self.log.hex()));
        if commit && self.commits.fetch_add(1, Ordering::SeqCst) >= self.most {
            return Err(Offline);
        }
        self.relay.send(req)
    }
}

#[test]
fn an_epoch_raised_with_no_key_is_finished_by_the_next_pass() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    raise_alone(w, log, 2);
    assert_eq!(keys_of(w, log).len(), 1, "no entry holds the new key");

    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(keys_of(w, log).len(), 2);
}

/// That neither of Bea's computers reads `log`, though it goes on under a new key. One the team
/// removed finds the log ended for it, and one removed from the folder alone reads that it was.
fn both_are_out(t: &Team3, log: Id, cut_after: usize) {
    let w = &t.world;
    let owner = &w.first;
    let late = [put(1, "late.md", "after the removal")];
    push(
        &owner.state,
        &w.relay,
        &owner.access,
        log,
        &owner.keys,
        &late,
    )
    .unwrap();
    let by_team = team(w).computers().iter().all(|c| c.person != BEA);
    for computer in [&t.bea, &t.bea2] {
        let read = pull(
            &computer.state,
            &w.relay,
            &computer.access,
            log,
            &computer.keys,
        );
        let said = format!("computer {} cut after {cut_after}", computer.id[0]);
        match by_team {
            true => assert!(read.is_ok_and(|p| p.applied.is_empty()), "{said}"),
            false => assert_eq!(read, Err(SyncError::Removed), "{said}"),
        }
        let right = right_of(w, log, computer);
        assert!(matches!(right, Some(Right::Removed { .. })), "{said}");
    }
    assert_eq!(access(w, log).epoch, 2, "one new key for the whole removal");
}

#[test]
fn a_removal_cut_short_leaves_no_computer_of_the_person_receiving() {
    for most in [1, 2] {
        let t = team3();
        let w = &t.world;
        let (log, _dir) = share(&t, &["Bea"]);
        for computer in [&t.bea, &t.bea2] {
            reads(w, computer, log).unwrap();
        }
        let cut = CutAfter::new(&w.relay, log, most);
        let (by, bea) = (&w.first, Id(BEA));
        remove_from_folder(&by.state, &cut, &by.access, &by.keys, bea, log).unwrap();
        both_are_out(&t, log, most);
    }
}

#[test]
fn a_removal_that_never_reached_the_relay_removes_no_one_and_is_asked_again() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    for computer in [&t.bea, &t.bea2] {
        reads(w, computer, log).unwrap();
    }
    let (by, bea) = (&w.first, Id(BEA));
    let cut = CutAfter::new(&w.relay, log, 0);
    let first = remove_from_folder(&by.state, &cut, &by.access, &by.keys, bea, log).unwrap();
    assert_eq!((first.done, first.waiting), (vec![], vec![log]));
    assert_eq!(access(w, log).epoch, 1);
    for computer in [&t.bea, &t.bea2] {
        assert_eq!(right_of(w, log, computer), Some(Right::Write));
    }

    let again = remove_from_folder(&by.state, &w.relay, &by.access, &by.keys, bea, log).unwrap();
    assert_eq!((again.done, again.waiting), (vec![log], vec![]));
    both_are_out(&t, log, 0);
}

#[test]
fn an_owner_pass_cut_short_leaves_no_removed_computer_receiving() {
    for most in [1, 2] {
        let t = team3();
        let w = &t.world;
        let (log, _dir) = share(&t, &["Bea"]);
        team::owner_pass(&party(w, &w.first)).unwrap();
        for computer in [&t.bea, &t.bea2] {
            reads(w, computer, log).unwrap();
            let device = computer.id;
            by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);
        }
        let cut = CutAfter::new(&w.relay, log, most);
        let mut p = party(w, &w.first);
        p.transport = &cut;
        let _ = team::owner_pass(&p);
        both_are_out(&t, log, most);
    }
}

/// The epochs of `log` whose key `computer` can open.
fn epochs_opened_by(world: &World, log: Id, computer: &Computer) -> Vec<u32> {
    let keys = keys_opened_by(world, log, computer);
    keys.into_iter().map(|(epoch, _)| epoch).collect()
}

/// Replaces the team's recovery kit, in the team log alone, and returns the new one.
fn replaces_the_kit(world: &World) -> Computer {
    let kit = teammate(world, 13);
    let device = kit.device();
    let replace = Proposable::ReplaceRecovery { device };
    by_hand(world, TeamOp::Change(replace), &[kit.device()]);
    kit
}

/// The first computer's pass with the replaced kit and the new one typed.
fn finishes_with_both_kits(world: &World, new_kit: &Computer) {
    let kits = [&world.kit, new_kit].map(|kit| typed(world, kit));
    let p = party(world, &world.first);
    let done = change(&p, &[&kits[0], &kits[1]], &Change::default()).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
}

#[test]
fn a_person_removed_from_a_folder_leaves_no_new_key_to_a_replaced_kit() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea", "Cy"]);
    let new_kit = replaces_the_kit(w);

    let (by, bea) = (&w.first, Id(BEA));
    let done = remove_from_folder(&by.state, &w.relay, &by.access, &by.keys, bea, log).unwrap();
    assert_eq!(done.done, [log]);
    assert_eq!(access(w, log).epoch, 2);
    assert_eq!(epochs_opened_by(w, log, &w.kit), [1], "the old kit");
    for gone in [&t.bea, &t.bea2] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
    }
    assert_eq!(epochs_opened_by(w, log, &t.cy), [1, 2]);

    // The kits typed after it bring the new one in and take the old one out.
    finishes_with_both_kits(w, &new_kit);
    assert_eq!(epochs_opened_by(w, log, &w.kit), [1], "the old kit");
    assert_eq!(epochs_opened_by(w, log, &new_kit), [1, 2, 3]);
    reads(w, &t.cy, log).unwrap();
}

/// A folder that still lists a computer and a kit the team has let go, its epoch raised on the
/// relay with no key in the log.
fn raised_with_two_let_go() -> (Team3, Id, Computer) {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let device = t.bea2.id;
    by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);
    let new_kit = replaces_the_kit(w);
    raise_alone(w, log, 2);
    (t, log, new_kit)
}

#[test]
fn a_missing_key_written_by_a_control_commit_goes_to_no_one_the_team_let_go() {
    let (t, log, new_kit) = raised_with_two_let_go();
    let w = &t.world;
    // Stopped after the missing key, before anyone is revoked.
    let cut = CutAfter::new(&w.relay, log, 1);
    let mut p = party(w, &w.first);
    p.transport = &cut;
    let _ = team::owner_pass(&p);
    assert_eq!(epochs_opened_by(w, log, &w.first), [1, 2]);
    assert_eq!(right_of(w, log, &t.bea2), Some(Right::Write), "listed yet");
    for gone in [&t.bea2, &w.kit] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
    }

    finishes_with_both_kits(w, &new_kit);
    for gone in [&t.bea2, &w.kit] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
        let right = right_of(w, log, gone);
        assert!(matches!(right, Some(Right::Removed { .. })), "{right:?}");
    }
    for kept in [&t.bea, &new_kit] {
        assert_eq!(epochs_opened_by(w, log, kept), [1, 2, 3]);
    }
}

/// The computer that saves has not read the removal yet: the missing key waits until it has.
#[test]
fn a_missing_key_written_by_a_save_goes_to_no_one_the_team_let_go() {
    let (t, log, _new_kit) = raised_with_two_let_go();
    let w = &t.world;
    let by = &w.first;
    let files = [put(1, "a.md", "one")];
    push(&by.state, &w.relay, &by.access, log, &by.keys, &files).unwrap();
    assert_eq!(epochs_opened_by(w, log, by), [1, 2]);
    for gone in [&t.bea2, &w.kit] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
    }
    let read = pull(&t.bea.state, &w.relay, &t.bea.access, ORG, &t.bea.keys).unwrap();
    t.bea.state.written(ORG, &[], Some(read.cursor)).unwrap();
    let read = pull(&t.bea.state, &w.relay, &t.bea.access, log, &t.bea.keys).unwrap();
    assert_eq!(read.applied.len(), 1);
}

#[test]
fn a_replaced_kit_is_given_no_new_key_when_a_computer_goes_with_it() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let epochs = |computer: &Computer| epochs_opened_by(w, log, computer);
    assert_eq!(epochs(&w.kit), [1]);
    let device = t.bea2.id;
    by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);
    let new_kit = replaces_the_kit(w);

    // One commit takes out the computer and the old kit and brings the new one in.
    finishes_with_both_kits(w, &new_kit);
    assert_eq!(epochs(&w.kit), [1], "the old kit opens no new key");
    assert_eq!(access(w, log).epoch, 2, "one new key for both");
    let ends = [&t.bea2, &w.kit].map(|gone| match right_of(w, log, gone) {
        Some(Right::Removed { until_seq, .. }) => until_seq,
        right => panic!("still listed: {right:?}"),
    });
    assert_eq!(ends[0].abs_diff(ends[1]), 1, "one commit: {ends:?}");
    assert_eq!(epochs(&new_kit), [1, 2]);
    assert_eq!(epochs(&t.bea), [1, 2]);
}

/// The relay, answering the first commit as one made on a head the log has moved past.
struct OneConflict<'a> {
    relay: &'a Relay,
    done: AtomicBool,
}

impl Transport for OneConflict<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let commit = req.method == Method::Post && req.path.ends_with("/entries");
        if commit && !self.done.swap(true, Ordering::SeqCst) {
            return Ok(Response {
                status: 409,
                body: brain_wire::Wire::to_bytes(&Code::Conflict),
            });
        }
        self.relay.send(req)
    }
}

#[test]
fn an_owner_pass_refused_as_late_pulls_again_and_commits() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);
    let late = OneConflict {
        relay: &w.relay,
        done: AtomicBool::new(false),
    };
    let mut p = party(w, &w.first);
    p.transport = &late;
    team::owner_pass(&p).unwrap();
    assert!(late.done.load(Ordering::SeqCst));
    assert!(matches!(
        right_of(w, log, &t.bea2),
        Some(Right::Removed { .. })
    ));
}

#[test]
fn a_grant_whose_reply_is_lost_is_not_made_twice() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let bea3 = teammate(w, 10);
    add(w, BEA, "Bea", &bea3);
    let lossy = LosesAReply {
        relay: &w.relay,
        lost: AtomicBool::new(false),
    };
    let mut p = party(w, &w.first);
    p.transport = &lossy;
    let _ = team::owner_pass(&p);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &bea3), Some(Right::Write));
    let before = posts(&w.relay);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(posts(&w.relay), before);
}

/// Adds `computers` for one person, confirmed, many entries a commit.
fn add_many(world: &World, person: [u8; 16], name: &str, computers: &[Computer]) {
    let by = &world.first;
    let page: Page = get(&world.relay, by, ORG, "entries?after=0");
    let mut before = page.entries.last().unwrap().clone();
    let mut after = team(world);
    for batch in computers.chunks(10) {
        let mut entries = Vec::new();
        for computer in batch {
            let device = computer.device();
            let added = Proposable::AddDevice {
                person,
                name: name.into(),
                device: device.clone(),
            };
            let confirm = TeamOp::Confirm {
                device: computer.id,
            };
            for (op, wraps) in [(TeamOp::Change(added), vec![device]), (confirm, vec![])] {
                let made = world.control(&before, Op::Team(op), by, by, &wraps);
                let (signed, clear) = opened(&world.team_key, &made);
                after
                    .apply(&signed, &position(&made), &clear, made.hash())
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

#[test]
fn a_folder_shared_with_over_a_hundred_computers_reaches_every_one() {
    let t = team3();
    let w = &t.world;
    let many: Vec<Computer> = (100..200).map(|n| teammate(w, n)).collect();
    add_many(w, [30; 16], "Eli", &many);
    let (log, _dir) = share(&t, &["Eli"]);
    let commits = format!("{}/entries", log.hex());
    let sent = w.relay.sent.lock().unwrap();
    let of_folder =
        |(method, path): &&(Method, String)| *method == Method::Post && path.ends_with(&commits);
    // The first 100 with the folder, and all the rest in one more.
    assert_eq!(sent.iter().filter(of_folder).count(), 2);
    drop(sent);
    for computer in &many {
        assert_eq!(right_of(w, log, computer), Some(Right::Write));
    }

    // And one commit takes every one of them out again.
    let (by, eli) = (&w.first, Id([30; 16]));
    let once = CutAfter::new(&w.relay, log, 1);
    let removal = remove_from_folder(&by.state, &once, &by.access, &by.keys, eli, log).unwrap();
    assert_eq!(removal.done, [log]);
    let now = access(w, log);
    let gone = |l: &&Listed| matches!(l.right, Right::Removed { .. });
    assert_eq!((now.epoch, now.keys.iter().filter(gone).count()), (2, 100));
}

#[test]
fn an_owner_pass_sees_a_grant_it_has_not_pulled_and_revokes_it() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    w.second.sync(&w.relay).unwrap();
    reads(w, &w.second, log).unwrap();
    let bea3 = teammate(w, 10);
    add(w, BEA, "Bea", &bea3);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &bea3), Some(Right::Write));
    let remove = Proposable::RemoveDevice { device: bea3.id };
    by_hand(w, TeamOp::Change(remove), &[]);

    team::owner_pass(&party(w, &w.second)).unwrap();
    assert!(matches!(
        right_of(w, log, &bea3),
        Some(Right::Removed { .. })
    ));
}

#[test]
fn a_recovery_key_the_team_does_not_know_is_not_revoked() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    // As a kit replaced since this computer last read the team.
    let newer = teammate(w, 14);
    let device = newer.device();
    let key = newer.access.key.verifying_key().to_bytes();
    let grant = FolderOp::Grant {
        member: Member {
            device: device.id,
            computer: device.computer,
            identity: device.identity,
            wrap: device.wrap.clone(),
            access: device.access,
            right: Held::Recover,
            not_after: None,
        },
    };
    folder_by_hand(w, log, grant, &[device.wrap], |keys, _| {
        keys.push(Listed {
            key,
            right: Right::Recover,
            not_after: None,
        });
    });
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(held_of(w, log, &newer), Some(Held::Recover));
}

#[test]
fn an_owner_pass_fetches_no_file() {
    let t = team3();
    let w = &t.world;
    w.second.sync(&w.relay).unwrap();
    w.second.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    w.relay.wanted.lock().unwrap().clear();
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(w.relay.wanted.lock().unwrap().is_empty());
}
