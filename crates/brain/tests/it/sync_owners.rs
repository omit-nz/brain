//! What a stolen owner computer writes, and what the kit takes back, as a client reads it.

use brain_seal::{
    Clear, EpochKey, FolderOp, Held, Member, Op, Position, Proposable, Sealed, SignedOp, TeamOp,
};
use brain_sync::{Intent, Origin, SkipReason, SyncError};
use brain_wire::{AccessState, Entry, Id, Method, Right};
use sha2::{Digest, Sha256};

use crate::sync_log::{Computer, FOLDER, ORG, PERSON, World, bodies, commit, entry, get, put};

/// A rotation of the folder: by whom, from which key, and for whom its wraps open.
struct Rotation<'a> {
    by: &'a Computer,
    epoch: u32,
    from: (u32, &'a EpochKey),
    /// The computers whose wrap is junk.
    junk: &'a [u8],
    void_from: Option<u64>,
}

/// Commits `r` with the relay's epoch raised one a write to its number, and returns its key.
fn rotate(w: &World, r: &Rotation<'_>) -> EpochKey {
    let key = EpochKey::random();
    let before = w.entries(FOLDER).pop().unwrap();
    let position = Position {
        org: ORG.0,
        log: FOLDER.0,
        seq: before.seq + 1,
        prev: before.hash(),
        epoch: r.epoch,
    };
    let to = [&w.first, &w.second, &w.kit];
    let wraps = to.map(|c| c.device().wrap);
    let mut clear = Clear::new(ORG.0, FOLDER.0, r.epoch, &key, Some(r.from), &wraps).unwrap();
    for (wrap, of) in clear.wraps.iter_mut().zip(to) {
        if r.junk.contains(&of.id[0]) {
            wrap[40] ^= 1;
        }
    }
    let op = Op::Folder(FolderOp::NewEpoch {
        epoch: r.epoch,
        void_from: r.void_from,
    });
    let identity = |of: &Computer| of.keys.seed.identity(ORG.0);
    let mut op = SignedOp::new(op, r.by.id, &identity(r.by), &position, &clear);
    if r.void_from.is_some() {
        op.approve(w.kit.id, &identity(&w.kit), &position, &clear);
    }
    let made = entry(r.by, position, Vec::new(), &key, clear, |_| Sealed::Op(op));
    let now: AccessState = get(&w.relay, &w.first, FOLDER, "access");
    commit(
        &w.relay,
        r.by,
        vec![made],
        Some((now.version, r.epoch, now.keys)),
    );
    key
}

/// The first computer's push of one file, after it has read the log.
fn sends(w: &World, by: &Computer, file: u8, body: &str) {
    by.sync(&w.relay).unwrap();
    by.push(&w.relay, &[put(file, &format!("{file}.md"), body)])
        .unwrap();
}

/// How often a log was asked for from its first entry.
fn from_the_start(w: &World) -> usize {
    let mut sent = w.relay.sent.lock().unwrap();
    let first = |(method, path): &&(Method, String)| {
        *method == Method::Get && path.contains(&FOLDER.hex()) && path.ends_with("after=0")
    };
    let n = sent.iter().filter(first).count();
    sent.clear();
    n
}

#[test]
fn a_member_with_junk_wraps_reads_again() {
    let w = World::new();
    sends(&w, &w.first, 1, "one");
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one"]);
    let shut_out = Rotation {
        by: &w.first,
        epoch: 2,
        from: (1, &w.key),
        junk: &[2],
        void_from: None,
    };
    let second = rotate(&w, &shut_out);
    sends(&w, &w.first, 2, "two");
    let pulled = w.second.sync(&w.relay).unwrap();
    assert!(pulled.applied.is_empty());
    assert_eq!(pulled.skipped.len(), 2);

    // The next one is wrapped well, and its back link gives the key of the one missed.
    rotate(
        &w,
        &Rotation {
            epoch: 3,
            from: (2, &second),
            junk: &[],
            ..shut_out
        },
    );
    sends(&w, &w.first, 3, "three");
    let pulled = w.second.sync(&w.relay).unwrap();
    assert_eq!(bodies(&pulled), ["two", "three"]);
    assert!(pulled.skipped.is_empty(), "{:?}", pulled.skipped);
    // And it goes on from there as anyone does.
    sends(&w, &w.second, 4, "four");
    assert_eq!(bodies(&w.first.sync(&w.relay).unwrap()), ["three", "four"]);
}

#[test]
fn a_junk_back_link_is_read_again_only_once() {
    let w = World::new();
    sends(&w, &w.first, 1, "one");
    sends(&w, &w.first, 2, "two");
    w.second.sync(&w.relay).unwrap();
    rotate(
        &w,
        &Rotation {
            by: &w.first,
            epoch: 2,
            from: (1, &EpochKey::random()),
            junk: &[],
            void_from: None,
        },
    );
    from_the_start(&w);
    let pulled = w.second.sync(&w.relay).unwrap();
    let skipped: Vec<_> = pulled.skipped.iter().map(|s| (s.seq, s.why)).collect();
    assert_eq!(skipped, [(4, SkipReason::AuthorRefused)]);
    assert_eq!(from_the_start(&w), 1);
    w.second.sync(&w.relay).unwrap();
    assert_eq!(from_the_start(&w), 0);
}

fn grant(of: &Computer, right: Held) -> FolderOp {
    let d = of.device();
    FolderOp::Grant {
        member: Member {
            device: d.id,
            computer: d.computer,
            identity: d.identity,
            wrap: d.wrap,
            access: d.access,
            right,
            not_after: None,
        },
    }
}

/// The second computer is an admin that turns: it rotates the folder away from the owner and the
/// kit, and writes over a file there.
fn turned() -> (World, EpochKey) {
    let w = World::new();
    let before = w.entries(FOLDER).pop().unwrap();
    let op = Op::Folder(grant(&w.second, Held::Admin));
    let made = w.control(&before, op, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![made], None);
    // Confirmed as an owner's computer, so an admin of every folder on the relay.
    let confirm = Op::Team(TeamOp::Confirm {
        device: w.second.id,
    });
    let before = w.entries(ORG).pop().unwrap();
    let confirmed = w.control(&before, confirm, &w.first, &w.first, &[]);
    let mut now: AccessState = get(&w.relay, &w.first, ORG, "access");
    let key = w.second.access.key.verifying_key().to_bytes();
    for listed in now.keys.iter_mut().filter(|l| l.key == key) {
        listed.right = Right::Admin;
    }
    commit(
        &w.relay,
        &w.first,
        vec![confirmed],
        Some((now.version, now.epoch, now.keys)),
    );
    sends(&w, &w.first, 1, "the owner's");
    w.first.sync(&w.relay).unwrap();
    applies(&w.second, &w);
    let stolen = rotate(
        &w,
        &Rotation {
            by: &w.second,
            epoch: 2,
            from: (1, &w.key),
            junk: &[1, 3],
            void_from: None,
        },
    );
    (w, stolen)
}

/// Pulls the folder and records each file as `folder::apply` does.
fn applies(on: &Computer, w: &World) -> Vec<String> {
    let team = on.pull_log(&w.relay, ORG).unwrap();
    on.state.written(ORG, &[], Some(team.cursor)).unwrap();
    let pulled = on.pull_log(&w.relay, FOLDER).unwrap();
    let mut files = Vec::new();
    for one in &pulled.applied {
        let brain_seal::Act::Put { file, path, .. } = &one.change.act else {
            continue;
        };
        let body = one.body.clone().unwrap_or_default();
        let row = Intent {
            file: Id(*file),
            path: path.clone(),
            version: one.seq,
            body_hash: Sha256::digest(&body).into(),
            replaces_hash: None,
            body: Some(body),
            origin: Origin::Received,
        };
        on.state.intend(FOLDER, &[row]).unwrap();
        files.push(Id(*file));
    }
    on.state
        .written(FOLDER, &files, Some(pulled.cursor))
        .unwrap();
    bodies(&pulled)
}

#[test]
fn a_file_changed_under_a_voided_epoch_is_given_back_and_never_overwritten() {
    let (w, _) = turned();
    let from = w.entries(FOLDER).last().unwrap().seq;
    sends(&w, &w.second, 1, "the thief's");
    sends(&w, &w.second, 2, "written in the window");
    assert_eq!(applies(&w.second, &w), ["written in the window"]);
    // The owner's computer can open none of it.
    let pulled = w.first.sync(&w.relay).unwrap();
    assert!(pulled.applied.is_empty());

    rotate(
        &w,
        &Rotation {
            by: &w.first,
            epoch: 3,
            from: (1, &w.key),
            junk: &[],
            void_from: Some(from),
        },
    );
    sends(&w, &w.first, 3, "after");

    // The one that followed is given the file as it was. What it holds there now is under no row,
    // so it is kept beside it, and so is the file it had written.
    assert_eq!(applies(&w.second, &w), ["the owner's", "after"]);
    let row = |file: u8| w.second.state.file(FOLDER, Id([file; 16])).unwrap();
    assert_eq!(row(1).unwrap().body.unwrap(), b"the owner's");
    assert!(row(2).is_none());
    // Both write on in the same epoch.
    sends(&w, &w.second, 4, "together");
    assert_eq!(
        bodies(&w.first.sync(&w.relay).unwrap()),
        ["after", "together"]
    );

    // One that reads it all at once never sees the voided epoch.
    let fresh = Computer::new(1);
    let fresh = Computer {
        keys: brain_sync::Keys {
            genesis: w.first.keys.genesis,
            ..fresh.keys
        },
        ..fresh
    };
    let all = bodies(&fresh.sync(&w.relay).unwrap());
    assert_eq!(all, ["the owner's", "after", "together"]);
}

#[test]
fn a_joiner_reads_a_log_longer_than_a_page() {
    let w = World::new();
    sends(&w, &w.first, 1, "one");
    // Junk a stolen computer fills the log with, more than the relay sends in one page.
    for _ in 0..6 {
        w.write(&w.first, Vec::new(), Vec::new(), |e| {
            e.payload = vec![0; 500_000];
        });
    }
    let page: brain_wire::Page = get(&w.relay, &w.first, FOLDER, "entries?after=0");
    assert!(page.more);
    let last = page.entries.last().unwrap().seq;
    // What gives the joiner its later key comes after the first page.
    sends(&w, &w.first, 2, "two");
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["one", "two"]);
    assert!(w.second.state.cursor(FOLDER).unwrap() > last);
}

/// One team entry of the first computer's, approved by the kit where `kit` says so.
fn team_entry(w: &World, op: TeamOp, signer: &Computer, kit: bool, wraps: &[&Computer]) -> Entry {
    let before = w.entries(ORG).pop().unwrap();
    let wraps: Vec<_> = wraps.iter().map(|c| c.device()).collect();
    let made = w.approved(
        &before,
        Op::Team(op),
        signer,
        kit.then_some(&w.kit),
        &w.first,
        &wraps,
    );
    commit(&w.relay, &w.first, vec![made.clone()], None);
    made
}

#[test]
fn newer_rules_the_kit_approved_stop_the_team_and_its_folders() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    // Without the kit's approval they stop nobody.
    team_entry(&w, TeamOp::Rules { version: 2 }, &w.first, false, &[]);
    w.second.sync(&w.relay).unwrap();
    team_entry(&w, TeamOp::Rules { version: 2 }, &w.first, true, &[]);
    let team = w.second.pull_log(&w.relay, ORG);
    assert_eq!(team.unwrap_err(), SyncError::Outdated);
    let folder = w.second.pull_log(&w.relay, FOLDER);
    assert_eq!(folder.unwrap_err(), SyncError::Outdated);
    let team = w.second.pull_log(&w.relay, ORG);
    assert_eq!(team.unwrap_err(), SyncError::Outdated);
}

/// The kit holds no key that may write on the relay, so a computer brings what it signs.
#[test]
fn what_the_kit_signs_is_taken_from_any_computer() {
    let w = World::new();
    let new = Computer::new(4);
    let add = TeamOp::Change(Proposable::AddDevice {
        person: PERSON,
        name: "owner".into(),
        device: new.device(),
    });
    team_entry(&w, add, &w.kit, false, &[&new]);
    let pulled = w.second.pull_log(&w.relay, ORG).unwrap();
    assert!(pulled.skipped.is_empty(), "{:?}", pulled.skipped);
    assert_eq!(w.second.state.control(ORG).unwrap().len(), 3);
}
