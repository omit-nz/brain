//! `brain_sync::team` against the relay's own logic, run in process: a team made from nothing, a
//! folder shared with some of it, taken on a teammate's computer, and the owner pass that keeps
//! each folder's members in step with the team log.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use brain_seal::codes::RecoveryCode;
use brain_seal::{
    Anchor, Canonical, Clear, Device, EpochKey, FolderOp, Held, Logged, Member, Op, Payload,
    Position, Proposable, Role, Sealed, SignedOp, Team, TeamOp, WrapPublic, log_keys, open_payload,
    seal_payload,
};
use brain_sync::team::{self, Party};
use brain_sync::{Access, Offline, State, SyncError, Transport, pull, push};
use brain_wire::{
    AccessState, AccessWrite, Code, Commit, Entry, Id, Listed, Method, Page, Request, Response,
    Right, SIGNATURE_HEADER, SUITE, Ticket, Wire, sign_request,
};
use ed25519_dalek::SigningKey;

use crate::sync_log::{
    Computer, ORG, Relay, World, commit, folder_at, get, now_ms, opened, place_at, put,
    raise_alone, send,
};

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
        folder_at(dir.path()),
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
        w.first.state.folder(log).unwrap(),
        Some(place_at(dir.path()))
    );
    assert_eq!(access(w, log).epoch, 1);
}

#[test]
fn a_share_naming_no_one_known_or_made_by_a_member_sends_nothing() {
    let t = team3();
    let w = &t.world;
    let dir = tempfile::tempdir().unwrap();
    let before = posts(&w.relay);
    let nobody = team::share(
        &party(w, &w.first),
        folder_at(dir.path()),
        "plans",
        &["Zed".into()],
    );
    assert!(nobody.is_err());
    assert_eq!(posts(&w.relay), before);

    let bea = &t.bea;
    bea.pull_log(&w.relay, ORG).unwrap();
    let before = posts(&w.relay);
    let by_member = team::share(&party(w, bea), folder_at(dir.path()), "plans", &[]);
    assert!(by_member.is_err());
    assert_eq!(posts(&w.relay), before);
}

/// One folder is one log: a second share of it, or taking another log into it, is refused.
#[test]
fn a_folder_already_shared_is_neither_shared_nor_taken_again() {
    let t = team3();
    let w = &t.world;
    let (first, dir) = share(&t, &["Bea"]);
    let before = posts(&w.relay);
    let inside = dir.path().join("sub");
    let again = team::share(
        &party(w, &w.first),
        folder_at(&inside),
        "more",
        &["Bea".into()],
    );
    assert_eq!(again, Err(SyncError::Refused(409)));
    assert_eq!(posts(&w.relay), before, "nothing was made on the relay");

    let (second, _dir) = share(&t, &["Bea"]);
    let (state, keys) = (&t.bea.state, &t.bea.keys);
    reads(w, &t.bea, first).unwrap();
    reads(w, &t.bea, second).unwrap();
    let here = tempfile::tempdir().unwrap();
    team::accept(state, keys, first, folder_at(here.path())).unwrap();
    let taken = team::accept(state, keys, second, folder_at(here.path()));
    assert_eq!(taken, Err(SyncError::Refused(409)));
    assert_eq!(state.consent(second).unwrap(), None);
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
    team::accept(&t.bea.state, &t.bea.keys, log, folder_at(here.path())).unwrap();
    assert_eq!(
        t.bea.state.folder(log).unwrap(),
        Some(place_at(here.path()))
    );
    assert!(t.bea.state.consent(log).unwrap().is_some());
    assert!(team::offered(&party(w, &t.bea)).unwrap().is_empty());
    // Taken again to the same place it is where it was; to another it is refused.
    team::accept(&t.bea.state, &t.bea.keys, log, folder_at(here.path())).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(team::accept(&t.bea.state, &t.bea.keys, log, folder_at(elsewhere.path())).is_err());
    // A log never read here is not taken.
    assert!(
        team::accept(
            &t.bea.state,
            &t.bea.keys,
            Id([3; 16]),
            folder_at(elsewhere.path())
        )
        .is_err()
    );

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
            author: entry.author,
            header,
            payload,
        })
        .collect();
    let team = team(world);
    let anchor = match log {
        ORG => Anchor::Pinned(computer.keys.genesis),
        _ => Anchor::Team(&team),
    };
    log_keys(&logged, &computer.keys.seed, ORG.0, &anchor).unwrap()
}

/// Revokes `computer` from `log` alone, as the first computer, by hand.
pub(crate) fn revoke_from_folder(world: &World, log: Id, computer: &Computer) {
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

/// Writes one folder operation as the first computer, its key wrapped to `to`, `list` changing
/// the relay's list of keys to match.
pub(crate) fn folder_by_hand(
    world: &World,
    log: Id,
    op: FolderOp,
    to: &[WrapPublic],
    list: impl Fn(&mut Vec<Listed>, &Entry),
) {
    folder_by_hand_of(world, log, &world.first, op, to, list);
}

/// `folder_by_hand`, by `by`.
pub(crate) fn folder_by_hand_of(
    world: &World,
    log: Id,
    by: &Computer,
    op: FolderOp,
    to: &[WrapPublic],
    list: impl Fn(&mut Vec<Listed>, &Entry),
) {
    let page: Page = get(&world.relay, by, log, "entries?after=0");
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
    let op = SignedOp::new(
        Op::Folder(op),
        by.id,
        &by.keys.seed.identity(ORG.0),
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
        author: by.access.key.verifying_key().to_bytes(),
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
    made.sign(&by.access.key);
    let now = access(world, log);
    let mut keys = now.keys;
    list(&mut keys, &made);
    commit(
        &world.relay,
        by,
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
    assert_eq!(
        access(w, log).epoch,
        2,
        "the old kit's key opens nothing new"
    );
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
    let log = team::share(&p, folder_at(dir.path()), "plans", &["Bea".into()]).unwrap();
    assert_eq!(
        w.first.state.folder(log).unwrap(),
        Some(place_at(dir.path()))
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
    let shared = team::share(
        &party(w, &w.first),
        folder_at(dir.path()),
        "plans",
        &["Dee".into()],
    );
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

/// The team has let the computer that made it go, and no owner has written in it since.
#[test]
fn a_folder_only_a_former_owners_computer_vouches_for_is_not_offered() {
    let t = team3();
    let w = &t.world;
    w.second.sync(&w.relay).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let by = party(w, &w.second);
    let log = team::share(&by, folder_at(dir.path()), "plans", &["Bea".into()]).unwrap();
    let device = w.second.id;
    by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);

    reads(w, &t.bea, log).unwrap();
    let (state, keys) = (&t.bea.state, &t.bea.keys);
    let here = tempfile::tempdir().unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap(), []);
    let taken = team::accept(state, keys, log, folder_at(here.path()));
    assert_eq!(taken, Err(SyncError::Refused(404)));
    assert_eq!(state.folder(log).unwrap(), None);

    // An owner's pass takes the computer out of it, and is nobody's word for the folder.
    reads(w, &w.first, log).unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    reads(w, &t.bea, log).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap(), []);
    // An owner who takes it gives theirs.
    let owners = tempfile::tempdir().unwrap();
    team::accept(&w.first.state, &w.first.keys, log, folder_at(owners.path())).unwrap();
    team::owner_pass(&party(w, &w.first)).unwrap();
    reads(w, &t.bea, log).unwrap();
    assert_eq!(team::offered(&party(w, &t.bea)).unwrap().len(), 1);
    team::accept(state, keys, log, folder_at(here.path())).unwrap();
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
        right_of(w, log, &w.second),
        Some(Right::Removed { .. })
    ));
}

#[test]
fn a_demoted_owner_is_left_a_writer() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    // As a demotion leaves a folder: a member's computer still listed as an admin of it.
    let device = t.bea.device();
    let key = t.bea.access.key.verifying_key().to_bytes();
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
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Admin));
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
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

/// The relay, keeping the removals of the first commit to `log` that has one and losing the new key
/// sent with them, then answering that it failed.
struct HalfARemoval<'a> {
    relay: &'a Relay,
    by: &'a Access,
    log: Id,
    done: AtomicBool,
}

impl Transport for HalfARemoval<'_> {
    fn send(&self, mut req: Request) -> Result<Response, Offline> {
        let ours = req.path.ends_with(&format!("{}/entries", self.log.hex()));
        if req.method != Method::Post || !ours || self.done.load(Ordering::SeqCst) {
            return self.relay.send(req);
        }
        let mut commit = Commit::from_bytes(&req.body).unwrap();
        let new_key = commit.entries.pop().unwrap();
        let access = commit.access.as_mut().unwrap();
        assert_eq!(
            new_key.epoch, access.epoch,
            "a removal ends with its new key"
        );
        access.epoch -= 1;
        req.body = commit.to_bytes();
        let signature = sign_request(&self.by.key, &req, now_ms(), [7; 16]);
        req.headers.retain(|(name, _)| name != SIGNATURE_HEADER);
        req.headers.push((SIGNATURE_HEADER.into(), signature));
        assert_eq!(self.relay.send(req).unwrap().status, 200, "a commit");
        self.done.store(true, Ordering::SeqCst);
        Ok(Response {
            status: 500,
            body: Vec::new(),
        })
    }
}

#[test]
fn a_removal_a_relay_cut_in_half_is_given_its_new_key_by_the_next_pass() {
    let t = team3();
    let w = &t.world;
    let owner = &w.first;
    let (log, _dir) = share(&t, &["Bea"]);
    team::owner_pass(&party(w, owner)).unwrap();
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);
    let half = HalfARemoval {
        relay: &w.relay,
        by: &owner.access,
        log,
        done: AtomicBool::new(false),
    };
    let mut p = party(w, owner);
    p.transport = &half;
    assert!(team::owner_pass(&p).is_err());
    assert!(half.done.load(Ordering::SeqCst));
    assert_eq!(
        access(w, log).epoch,
        1,
        "the removal stands, with no new key"
    );

    // The relay is honest again.
    team::owner_pass(&party(w, owner)).unwrap();
    assert_eq!(epochs_opened_by(w, log, &t.bea2), [1]);
    assert_eq!(epochs_opened_by(w, log, &t.bea), [1, 2]);
    let late = [put(1, "late.md", "after the removal")];
    let sent = push(
        &owner.state,
        &w.relay,
        &owner.access,
        log,
        &owner.keys,
        &late,
        &|_| true,
    );
    assert_eq!(sent.unwrap().seqs.len(), 1);
    let before = posts(&w.relay);
    team::owner_pass(&party(w, owner)).unwrap();
    assert_eq!(posts(&w.relay), before, "one new key, and no more");
}

/// The second removal ends with the new key both need, so its commit does not start with one too.
#[test]
fn a_removal_after_one_cut_in_half_makes_one_new_key_for_both() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea", "Cy"]);
    revoke_from_folder(w, log, &t.bea2);
    for device in [t.bea2.id, t.cy.id] {
        by_hand(w, TeamOp::Change(Proposable::RemoveDevice { device }), &[]);
    }
    assert_eq!(access(w, log).epoch, 1);

    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(access(w, log).epoch, 2);
    assert_eq!(epochs_opened_by(w, log, &t.bea), [1, 2]);
    for gone in [&t.bea2, &t.cy] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
        assert!(matches!(
            right_of(w, log, gone),
            Some(Right::Removed { .. })
        ));
    }
}

/// The team log's own removal, written with no new key, as a relay that lost it leaves one.
#[test]
fn a_removal_with_no_new_key_on_the_team_log_is_given_one_by_the_owner_pass() {
    let t = team3();
    let w = &t.world;
    let remove = Proposable::RemoveDevice { device: t.bea2.id };
    by_hand(w, TeamOp::Change(remove), &[]);
    assert!(team(w).left_in_epoch());
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert!(!team(w).left_in_epoch());
    assert_eq!(epochs_opened_by(w, ORG, &t.bea2), [1]);
    assert_eq!(epochs_opened_by(w, ORG, &t.bea), [1, 2]);
    let before = posts(&w.relay);
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(posts(&w.relay), before);
}

#[test]
fn a_persons_new_computer_is_given_no_more_than_their_other_one_has() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Cy"]);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let end = Some(now_ms() + 86_400_000);
    let member = Member {
        not_after: end,
        ..t.cy.member(Held::Read)
    };
    let key = member.access;
    let lists = |keys: &mut Vec<Listed>, _: &Entry| {
        for listed in keys.iter_mut().filter(|l| l.key == key) {
            listed.right = Right::Read;
            listed.not_after = end;
        }
    };
    folder_by_hand(w, log, FolderOp::Grant { member }, &[], lists);
    let cy2 = teammate(w, 9);
    add(w, CY, "Cy", &cy2);
    team::owner_pass(&party(w, &w.first)).unwrap();
    let key = cy2.access.key.verifying_key().to_bytes();
    let listed = access(w, log).keys.into_iter().find(|l| l.key == key);
    let listed = listed.expect("the new computer is listed");
    assert_eq!((listed.right, listed.not_after), (Right::Read, end));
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

/// That neither of Bea's computers reads `log`, though it goes on under a new key.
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
        &|_| true,
    )
    .unwrap();
    for computer in [&t.bea, &t.bea2] {
        let read = pull(
            &computer.state,
            &w.relay,
            &computer.access,
            log,
            &computer.keys,
        );
        let said = format!("computer {} cut after {cut_after}", computer.id[0]);
        assert_eq!(read, Err(SyncError::Removed), "{said}");
        let right = right_of(w, log, computer);
        assert!(matches!(right, Some(Right::Removed { .. })), "{said}");
    }
    assert_eq!(access(w, log).epoch, 2, "one new key for the whole removal");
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
pub(crate) fn epochs_opened_by(world: &World, log: Id, computer: &Computer) -> Vec<u32> {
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

    team::owner_pass(&party(w, &w.first)).unwrap();
    for gone in [&t.bea2, &w.kit] {
        assert_eq!(epochs_opened_by(w, log, gone), [1]);
        let right = right_of(w, log, gone);
        assert!(matches!(right, Some(Right::Removed { .. })), "{right:?}");
    }
    for kept in [&t.bea, &new_kit] {
        assert_eq!(epochs_opened_by(w, log, kept), [1, 2, 3]);
    }
}

/// The save itself waits until the owner pass has taken them out.
#[test]
fn a_missing_key_written_by_a_save_goes_to_no_one_the_team_let_go() {
    let (t, log, _new_kit) = raised_with_two_let_go();
    let w = &t.world;
    let by = &w.first;
    let files = [put(1, "a.md", "one")];
    let save = || {
        push(
            &by.state,
            &w.relay,
            &by.access,
            log,
            &by.keys,
            &files,
            &|_| true,
        )
    };
    assert_eq!(save(), Err(SyncError::Conflict));
    assert_eq!(epochs_opened_by(w, log, by), [1, 2]);
    team::owner_pass(&party(w, by)).unwrap();
    save().unwrap();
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

    // Stopped after its first commit, which must be the one that gives out no new key.
    let cut = CutAfter::new(&w.relay, log, 1);
    let mut p = party(w, &w.first);
    p.transport = &cut;
    let _ = team::owner_pass(&p);
    assert_eq!(epochs(&w.kit), [1], "the old kit opens no new key");
    assert_eq!(right_of(w, log, &new_kit), Some(Right::Recover));
    assert_eq!(access(w, log).epoch, 1);

    // The next pass takes out the computer and the old kit at once.
    team::owner_pass(&party(w, &w.first)).unwrap();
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

#[test]
fn an_owner_pass_refused_as_late_pulls_again_and_commits() {
    for on_team in [true, false] {
        let t = team3();
        let w = &t.world;
        let (log, _dir) = share(&t, &["Bea"]);
        team::owner_pass(&party(w, &w.first)).unwrap();
        let remove = Proposable::RemoveDevice { device: t.bea2.id };
        by_hand(w, TeamOp::Change(remove), &[]);
        let late = OneConflict {
            relay: &w.relay,
            log: if on_team { ORG } else { log },
            done: AtomicBool::new(false),
        };
        let mut p = party(w, &w.first);
        p.transport = &late;
        team::owner_pass(&p).unwrap();
        assert!(late.done.load(Ordering::SeqCst));
        assert!(!team(w).left_in_epoch());
        assert!(matches!(
            right_of(w, log, &t.bea2),
            Some(Right::Removed { .. })
        ));
    }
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

#[test]
fn a_folder_shared_with_over_a_hundred_computers_reaches_every_one() {
    let t = team3();
    let w = &t.world;
    let many: Vec<Computer> = (100..200).map(|n| teammate(w, n)).collect();
    add_many(w, &many, |_| ([30; 16], "Eli".into()));
    let (log, _dir) = share(&t, &["Eli"]);
    for computer in &many {
        assert_eq!(right_of(w, log, computer), Some(Right::Write));
    }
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

/// Lists `device` with `right` in `log`, as an owner's computer that has been taken over would.
pub(crate) fn slip_in(world: &World, log: Id, device: Device, right: Held) {
    let (key, wrap) = (device.access, device.wrap.clone());
    let listed = match right {
        Held::Recover => Right::Recover,
        _ => Right::Write,
    };
    let grant = FolderOp::Grant {
        member: Member {
            device: device.id,
            computer: device.computer,
            identity: device.identity,
            wrap: device.wrap,
            access: device.access,
            right,
            not_after: None,
        },
    };
    folder_by_hand(world, log, grant, &[wrap], |keys, _| {
        keys.push(Listed {
            key,
            right: listed,
            not_after: None,
        });
    });
}

#[test]
fn a_key_the_team_never_knew_is_taken_out_and_given_no_new_key() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let (computer, kit, posing) = (teammate(w, 14), teammate(w, 15), teammate(w, 16));
    slip_in(w, log, computer.device(), Held::Write);
    slip_in(w, log, kit.device(), Held::Recover);
    // Its own keys under the id of a computer the team does know.
    let mut device = posing.device();
    device.id = t.cy.id;
    slip_in(w, log, device, Held::Write);

    team::owner_pass(&party(w, &w.first)).unwrap();
    for unknown in [&computer, &kit, &posing] {
        let right = right_of(w, log, unknown);
        assert!(matches!(right, Some(Right::Removed { .. })), "{right:?}");
        assert_eq!(epochs_opened_by(w, log, unknown), [1]);
    }
    assert_eq!(right_of(w, log, &w.kit), Some(Right::Recover));
    assert_eq!(epochs_opened_by(w, log, &t.bea), [1, 2]);
}

/// A list can be written with no entry that says so.
#[test]
fn a_key_only_the_relay_lists_is_taken_off_its_list() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let unknown = teammate(w, 14);
    let mut now = access(w, log);
    now.keys.push(Listed {
        key: unknown.access.key.verifying_key().to_bytes(),
        right: Right::Write,
        not_after: None,
    });
    let write = Commit {
        entries: Vec::new(),
        access: Some(AccessWrite {
            replaces: now.version,
            epoch: now.epoch,
            keys: now.keys,
        }),
    };
    let body = write.to_bytes();
    let reply = send(&w.relay, &w.first, log, "entries", Method::Post, body);
    assert_eq!(reply.status, 200);
    assert_eq!(right_of(w, log, &unknown), Some(Right::Write));

    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(right_of(w, log, &unknown), None);
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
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
