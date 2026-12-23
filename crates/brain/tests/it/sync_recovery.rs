//! What the recovery kit does besides an owner's computer, and what it does alone after the
//! relay's delay, against the relay's own logic run in process.

use std::sync::atomic::{AtomicBool, Ordering};

use brain_seal::codes::RecoveryCode;
use brain_seal::{
    Clear, DeviceSeed, EpochKey, FolderOp, Op, Position, Proposable, Role, Sealed, SignedOp, TeamOp,
};
use brain_sync::kit::{Change, Kit, change};
use brain_sync::recovery::{self, Release};
use brain_sync::team::{self, Party};
use brain_sync::{Access, Offline, State, SyncError, Transport};
use brain_wire::{AccessState, Code, Commit, Id, Method, Page, Request, Response, Right, Wire};

use crate::sync_log::{
    Computer, FOLDER, ORG, PERSON, Relay, World, bodies, commit, entry, get, put,
};
use crate::sync_team::{
    BEA, CutAfter, access, add, by_hand, party, position, reads, right_of, share, team, team3,
    teammate,
};

/// The kit `computer` stands for in a test's team, as a person types it.
pub(crate) fn typed(world: &World, computer: &Computer) -> Kit {
    let code = RecoveryCode {
        seed: DeviceSeed::from_bytes(&computer.keys.seed.to_bytes()),
        org: ORG.0,
        genesis: world.first.keys.genesis,
        relay: "https://relay.invalid".into(),
        ticket: "a ticket".into(),
    };
    Kit::parse(&code.to_text()).unwrap()
}

/// A kit nothing lists yet, with the keys it holds.
pub(crate) fn new_kit(world: &World, n: u8) -> (Kit, Computer) {
    let holds = teammate(world, n);
    (typed(world, &holds), holds)
}

/// The recovery that waits was started longer ago than the relay's delay.
pub(crate) fn waits_out(relay: &Relay) {
    let logs = relay.logs.lock().unwrap();
    let set = "UPDATE recovery SET started = started - 259200000";
    assert_eq!(logs[&ORG].execute(set, []).unwrap(), 1);
}

/// A computer in no team, with the keys `recovery::new_keys` makes.
struct Fresh {
    state: State,
    access: Access,
    keys: brain_sync::Keys,
    _dir: tempfile::TempDir,
}

impl Fresh {
    fn new(kit: &Kit) -> Fresh {
        let dir = tempfile::tempdir().unwrap();
        let keys = recovery::new_keys(kit);
        Fresh {
            state: State::open(&dir.path().join(brain_index::files::SYNC)).unwrap(),
            access: Access {
                key: keys.seed.access(ORG.0),
                ticket: "a ticket".into(),
            },
            keys,
            _dir: dir,
        }
    }

    fn party<'a>(&'a self, relay: &'a dyn Transport) -> Party<'a> {
        Party {
            transport: relay,
            state: &self.state,
            access: &self.access,
            keys: &self.keys,
        }
    }

    fn bodies(&self, relay: &Relay, log: Id) -> Vec<String> {
        self.state.set_cursor(log, 0).unwrap();
        bodies(&brain_sync::pull(&self.state, relay, &self.access, log, &self.keys).unwrap())
    }
}

/// The right the relay gives `key` on `log`, as `by` reads it.
fn listed(relay: &Relay, by: &Computer, log: Id, key: [u8; 32]) -> Option<Right> {
    let state: AccessState = get(relay, by, log, "access");
    let found = state.keys.into_iter().find(|l| l.key == key);
    found.map(|l| l.right)
}

/// Whether a replaced kit has no right left: the team log lists it no more, a folder as removed.
fn is_out(log: Id, right: Option<Right>) -> bool {
    match log == ORG {
        true => right.is_none(),
        false => matches!(right, Some(Right::Removed { .. })),
    }
}

fn key_of(access: &Access) -> [u8; 32] {
    access.key.verifying_key().to_bytes()
}

/// A rotation of `log` by the first computer whose wraps for all but that computer are junk.
fn shuts_everyone_out(w: &World, log: Id, key: &EpochKey) {
    let by = &w.first;
    let page: Page = get(&w.relay, by, log, "entries?after=0");
    let before = page.entries.last().unwrap();
    let at = Position {
        seq: before.seq + 1,
        prev: before.hash(),
        epoch: before.epoch + 1,
        ..position(before)
    };
    let next = EpochKey::random();
    let wraps = [&w.first, &w.second, &w.kit].map(|c| c.device().wrap);
    let link = Some((before.epoch, key));
    let mut clear = Clear::new(ORG.0, log.0, at.epoch, &next, link, &wraps).unwrap();
    for wrap in &mut clear.wraps[1..] {
        wrap[40] ^= 1;
    }
    let (epoch, void_from) = (at.epoch, None);
    let op = match log == ORG {
        true => Op::Team(TeamOp::NewEpoch { epoch, void_from }),
        false => Op::Folder(FolderOp::NewEpoch { epoch, void_from }),
    };
    let op = SignedOp::new(op, by.id, &by.keys.seed.identity(ORG.0), &at, &clear);
    let made = entry(by, at, Vec::new(), &next, clear, |_| Sealed::Op(op));
    let now: AccessState = get(&w.relay, by, log, "access");
    commit(
        &w.relay,
        by,
        vec![made],
        Some((now.version, epoch, now.keys)),
    );
}

#[test]
fn a_solo_kit_recovers_past_an_epoch_it_cannot_open() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.first
        .push(&w.relay, &[put(1, "a.md", "before the thief")])
        .unwrap();
    shuts_everyone_out(&w, ORG, &w.team_key);
    shuts_everyone_out(&w, FOLDER, &w.key);

    let kit = typed(&w, &w.kit);
    recovery::start(&w.relay, &kit).unwrap();
    let next = Kit::new(&w.first.keys, "a ticket");
    let new = Fresh::new(&kit);
    let release = Release {
        kit: &kit,
        next: &next,
        person: Id(PERSON),
        computer: "new laptop",
        lost: &[Id(w.first.id), Id(w.second.id)],
        logs: &[ORG, FOLDER],
    };
    let p = new.party(&w.relay);
    assert_eq!(
        recovery::release(&p, &release).unwrap_err(),
        SyncError::Refused(403),
        "not before the delay has passed"
    );
    waits_out(&w.relay);
    let done = recovery::release(&p, &release).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");

    // The new computer holds the team, and reads what was written before the thief shut it out.
    assert_eq!(new.bodies(&w.relay, FOLDER), ["before the thief"]);
    for log in [ORG, FOLDER] {
        for gone in [&w.first, &w.second] {
            let pulled = gone.pull_log(&w.relay, log);
            assert!(pulled.is_err() || pulled.unwrap().applied.is_empty());
        }
    }
    // The old kit is no one's any more: it starts nothing.
    let old = recovery::start(&w.relay, &kit);
    assert_eq!(old.unwrap_err(), SyncError::Refused(403));
    assert!(
        recovery::start(&w.relay, &next)
            .unwrap()
            .release_ms
            .is_some()
    );
}

#[test]
fn after_recovery_a_new_kit_replaces_the_old_and_the_lost_computer_is_removed() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    let kit = typed(w, &w.kit);
    let (next, next_holds) = new_kit(w, 30);
    recovery::start(&w.relay, &kit).unwrap();
    waits_out(&w.relay);
    let new = Fresh::new(&kit);
    let release = Release {
        kit: &kit,
        next: &next,
        person: Id(PERSON),
        computer: "new laptop",
        // The second computer is kept.
        lost: &[Id(w.first.id)],
        logs: &[ORG, FOLDER, log],
    };
    let done = recovery::release(&new.party(&w.relay), &release).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");

    for log in [ORG, FOLDER, log] {
        let right = |c: &Computer| listed(&w.relay, &w.second, log, key_of(&c.access));
        assert!(
            matches!(right(&w.first), Some(Right::Removed { .. })),
            "{log:?}"
        );
        assert!(is_out(log, right(&w.kit)), "{log:?}");
        assert_eq!(right(&w.second), Some(Right::Admin));
        assert_eq!(right(&next_holds), Some(Right::Recover));
        let mine = listed(&w.relay, &w.second, log, key_of(&new.access));
        assert_eq!(mine, Some(Right::Admin));
    }
    // Everyone kept reads on, and no recovery waits any more.
    w.second.sync(&w.relay).unwrap();
    reads(w, &t.bea, log).unwrap();
    let state = recovery::status(&w.relay, &t.bea.access, ORG).unwrap();
    assert!(state.release_ms.is_none());
    // Asked for again, it finds nothing left to do.
    let before = w.relay.sent.lock().unwrap().len();
    recovery::release(&new.party(&w.relay), &release).unwrap();
    let sent = w.relay.sent.lock().unwrap();
    let posts = sent[before..]
        .iter()
        .filter(|(_, path)| path.ends_with("/entries") || path.ends_with("/owners"));
    assert_eq!(posts.count(), 0);
}

#[test]
fn a_release_cut_short_is_finished_by_asking_again() {
    for most in 0..3 {
        let t = team3();
        let w = &t.world;
        let kit = typed(w, &w.kit);
        let (next, _) = new_kit(w, 30);
        recovery::start(&w.relay, &kit).unwrap();
        waits_out(&w.relay);
        let new = Fresh::new(&kit);
        let release = Release {
            kit: &kit,
            next: &next,
            person: Id(PERSON),
            computer: "new laptop",
            lost: &[Id(w.first.id)],
            logs: &[ORG, FOLDER],
        };
        for log in [ORG, FOLDER] {
            let cut = CutAfter::new(&w.relay, log, most);
            let done = recovery::release(&new.party(&cut), &release);
            assert!(done.is_err() || !done.unwrap().waiting.is_empty() || most == 2);
        }
        let done = recovery::release(&new.party(&w.relay), &release).unwrap();
        assert!(done.waiting.is_empty(), "{most}: {done:?}");
        let gone = listed(&w.relay, &w.second, FOLDER, key_of(&w.first.access));
        assert!(matches!(gone, Some(Right::Removed { .. })), "{most}");
    }
}

#[test]
fn every_member_is_told_while_it_waits() {
    let t = team3();
    let w = &t.world;
    let kit = typed(w, &w.kit);
    let started = recovery::start(&w.relay, &kit).unwrap();
    assert!(started.release_ms.is_some());
    for member in [&w.second, &t.bea, &t.cy] {
        reads(w, member, ORG).unwrap();
        recovery::note(&party(w, member)).unwrap();
        let told = member.state.release_ms().unwrap();
        assert!(told.is_some(), "computer {}", member.id[0]);
    }
    // An owner with a computer and the kit ends it, by replacing the kit.
    let (next, _) = new_kit(w, 30);
    let replace = Change {
        kit: Some(&next),
        ..Change::default()
    };
    change(&party(w, &w.first), &[&kit], &replace).unwrap();
    recovery::note(&party(w, &t.bea)).unwrap();
    assert_eq!(t.bea.state.release_ms().unwrap(), None);
}

#[test]
fn a_pass_cut_short_is_finished_with_the_kit() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    w.first.sync(&w.relay).unwrap();
    let kit = typed(w, &w.kit);
    let (next, next_holds) = new_kit(w, 30);
    let wanted = Change {
        remove: &[Id(w.second.id)],
        revoke: &[],
        demote: &[],
        kit: Some(&next),
    };
    let cut = CutAfter::new(&w.relay, log, 0);
    let mut p = party(w, &w.first);
    p.transport = &cut;
    let done = change(&p, &[&kit], &wanted).unwrap();
    assert_eq!(done.waiting, [log]);
    // The relay is right on every log already, and the log that is behind is named.
    let gone = right_of(w, log, &w.second);
    assert_ne!(gone, Some(Right::Admin));
    assert_eq!(w.first.state.waiting_for_kit().unwrap(), [log]);

    // The pass without a kit goes on with the rest and does not finish it.
    team::owner_pass(&party(w, &w.first)).unwrap();
    assert_eq!(w.first.state.waiting_for_kit().unwrap(), [log]);
    // One kit does not finish it: the folder's own is the one that was replaced.
    let done = change(&party(w, &w.first), &[&next], &Change::default()).unwrap();
    assert_eq!(done.waiting, [log]);
    let done = change(&party(w, &w.first), &[&next, &kit], &Change::default()).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    assert!(w.first.state.waiting_for_kit().unwrap().is_empty());
    assert!(matches!(
        right_of(w, log, &w.second),
        Some(Right::Removed { .. })
    ));
    assert_eq!(right_of(w, log, &next_holds), Some(Right::Recover));
    reads(w, &t.bea, log).unwrap();
}

#[test]
fn a_kit_replacement_cut_after_the_relay_took_it_is_finished_with_both_kits() {
    let t = team3();
    let w = &t.world;
    let kit = typed(w, &w.kit);
    let (next, next_holds) = new_kit(w, 30);
    let wanted = Change {
        kit: Some(&next),
        ..Change::default()
    };
    let cut = CutAfter::new(&w.relay, ORG, 0);
    let mut p = party(w, &w.first);
    p.transport = &cut;
    let done = change(&p, &[&kit], &wanted).unwrap();
    assert_eq!(done.waiting, [ORG]);
    assert_eq!(w.first.state.waiting_for_kit().unwrap(), [ORG]);
    let done = change(&party(w, &w.first), &[&kit, &next], &Change::default()).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    assert_eq!(team(w).kit().access, key_of(&next_holds.access));
    assert_eq!(right_of(w, FOLDER, &next_holds), Some(Right::Recover));
}

#[test]
fn an_approved_kit_reaches_every_folder() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Bea"]);
    w.first.sync(&w.relay).unwrap();
    let kit = typed(w, &w.kit);
    let (next, next_holds) = new_kit(w, 30);
    let wanted = Change {
        kit: Some(&next),
        ..Change::default()
    };
    let done = change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    for log in [ORG, FOLDER, log] {
        assert_eq!(right_of(w, log, &next_holds), Some(Right::Recover));
        assert!(is_out(log, right_of(w, log, &w.kit)), "{log:?}");
        // Rotated, so the old kit opens nothing written from here on.
        assert_eq!(access(w, log).epoch, 2, "{log:?}");
    }
}

#[test]
fn an_owner_made_a_member_keeps_every_folder_and_no_owners_right() {
    let t = team3();
    let w = &t.world;
    let owner = Proposable::SetRole {
        person: BEA,
        role: Role::Owner,
    };
    by_hand(w, TeamOp::Change(owner), &[]);
    let (log, _dir) = share(&t, &[]);
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Admin));
    let kit = typed(w, &w.kit);
    let wanted = Change {
        demote: &[Id(BEA)],
        ..Change::default()
    };
    let done = change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Write));
    assert_eq!(access(w, log).epoch, 1, "nobody was taken out");
    reads(w, &t.bea, log).unwrap();
    // Nobody demotes themself, or takes out the computer they are at.
    for bad in [
        Change {
            demote: &[Id(PERSON)],
            ..Change::default()
        },
        Change {
            remove: &[Id(w.first.id)],
            ..Change::default()
        },
    ] {
        let refused = change(&party(w, &w.first), &[&kit], &bad).unwrap_err();
        assert_eq!(refused, SyncError::Refused(400));
    }
}

#[test]
fn a_change_with_a_wrong_kit_sends_nothing() {
    let t = team3();
    let w = &t.world;
    let (wrong, _) = new_kit(w, 30);
    let before = right_of(w, ORG, &w.second);
    let wanted = Change {
        remove: &[Id(w.second.id)],
        ..Change::default()
    };
    let refused = change(&party(w, &w.first), &[&wrong], &wanted).unwrap_err();
    assert_eq!(refused, SyncError::Refused(403));
    assert_eq!(right_of(w, ORG, &w.second), before);
    assert!(Kit::parse("not a kit").is_err());
}

/// The relay, where a computer writes to the folder just before each commit with entries, which
/// are so all late, until a list alone has dropped its key.
struct Busy<'a> {
    relay: &'a Relay,
    dropped: AtomicBool,
}

impl Transport for Busy<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        if req.method == Method::Post
            && req.path.contains(&FOLDER.hex())
            && req.path.ends_with("/entries")
        {
            if Commit::from_bytes(&req.body).unwrap().entries.is_empty() {
                self.dropped.store(true, Ordering::SeqCst);
            } else if !self.dropped.load(Ordering::SeqCst) {
                return Ok(Response {
                    status: 409,
                    body: Code::Conflict.to_bytes(),
                });
            }
        }
        self.relay.send(req)
    }
}

#[test]
fn a_computer_that_keeps_writing_cannot_hold_off_its_removal() {
    let t = team3();
    let w = &t.world;
    w.first.sync(&w.relay).unwrap();
    // Bea is given the folder both of the owner's computers are in.
    let device = t.bea.device();
    let wrap = device.wrap.clone();
    let member = brain_seal::Member {
        device: device.id,
        computer: device.computer.clone(),
        identity: device.identity.clone(),
        wrap: wrap.clone(),
        access: device.access,
        right: brain_seal::Held::Write,
        not_after: None,
    };
    let key = key_of(&t.bea.access);
    crate::sync_team::folder_by_hand(w, FOLDER, FolderOp::Grant { member }, &[wrap], |keys, _| {
        keys.push(brain_wire::Listed {
            key,
            right: Right::Write,
            not_after: None,
        });
    });
    w.first.sync(&w.relay).unwrap();
    let busy = Busy {
        relay: &w.relay,
        dropped: AtomicBool::new(false),
    };
    let (by, gone) = (&w.first, Id(t.bea.id));
    let done =
        brain_sync::remove::remove_device(&by.state, &busy, &by.access, &by.keys, gone).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    let right = right_of(w, FOLDER, &t.bea);
    assert!(matches!(right, Some(Right::Removed { .. })), "{right:?}");
}

#[test]
fn every_added_or_promoted_owner_reads_every_folder() {
    let t = team3();
    let w = &t.world;
    let (log, _dir) = share(&t, &["Cy"]);
    w.first.sync(&w.relay).unwrap();
    // Bea is made an owner, and then adds another computer.
    assert!(team::set_owner(&party(w, &w.first), Id(BEA)).unwrap());
    let bea3 = teammate(w, 10);
    add(w, BEA, "Bea", &bea3);
    team::owner_pass(&party(w, &w.first)).unwrap();
    for owner in [&t.bea, &t.bea2, &bea3] {
        for log in [FOLDER, log] {
            assert_eq!(right_of(w, log, owner), Some(Right::Admin));
            reads(w, owner, log).unwrap();
            let held = team::offered(&party(w, owner)).unwrap();
            assert!(held.iter().any(|(offered, _)| *offered == log));
        }
        assert_eq!(right_of(w, ORG, owner), Some(Right::Admin));
    }
}

#[test]
fn every_way_an_owners_computer_is_listed_says_when_the_relay_kept_one() {
    let t = team3();
    let w = &t.world;
    let p = party(w, &w.first);
    let kept = || w.first.state.kept_owners().unwrap();
    let lowers = |computer: &Computer| {
        let key = computer.access.key.verifying_key().to_bytes();
        let logs = w.relay.logs.lock().unwrap();
        let sql = "INSERT INTO lowered(key) VALUES(?)";
        logs[&ORG].execute(sql, [key]).unwrap();
    };
    team::owner_pass(&p).unwrap();
    assert_eq!(kept(), 0);
    // One of Bea's two is kept as a reader when she is made an owner.
    lowers(&t.bea);
    assert!(!team::set_owner(&p, Id(BEA)).unwrap());
    assert_eq!(kept(), 1);
    assert_eq!(right_of(w, ORG, &t.bea), Some(Right::Read));
    // A share lists every owner's computer as an admin.
    w.first.state.set_kept_owners(0).unwrap();
    let (log, _dir) = share(&t, &["Cy"]);
    assert_eq!(kept(), 1);
    assert_eq!(right_of(w, log, &t.bea), Some(Right::Read));
    // So does the owner pass.
    w.first.state.set_kept_owners(0).unwrap();
    team::owner_pass(&p).unwrap();
    assert_eq!(kept(), 1);
    // The computer that was kept says so itself.
    reads(w, &t.bea, log).unwrap();
    team::owner_pass(&party(w, &t.bea)).unwrap();
    assert_eq!(t.bea.state.kept_owners().unwrap(), 1);
    // A change with the kit puts it right, and says that it did.
    let kit = typed(w, &w.kit);
    change(&p, &[&kit], &Change::default()).unwrap();
    assert_eq!(kept(), 0);
    assert_eq!(right_of(w, ORG, &t.bea), Some(Right::Admin));
}

#[test]
fn a_release_says_when_the_relay_kept_an_owners_computer() {
    let world = World::new();
    let (old, next) = (typed(&world, &world.kit), new_kit(&world, 9).0);
    recovery::start(&world.relay, &old).unwrap();
    waits_out(&world.relay);
    let new = Fresh::new(&old);
    new.state.set_kept_owners(3).unwrap();
    let release = Release {
        kit: &old,
        next: &next,
        person: Id(PERSON),
        computer: "fresh",
        lost: &[Id(world.first.id)],
        logs: &[ORG, FOLDER],
    };
    recovery::release(&new.party(&world.relay), &release).unwrap();
    assert_eq!(new.state.kept_owners().unwrap(), 0);
}
