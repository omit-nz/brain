//! The keys a computer rebuilds from a whole log and its own seed.

use brain_seal::{
    Anchor, Canonical, Clear, EpochKey, FolderOp, Held, Id, Logged, Member, Op, Payload, Position,
    Refused, Sealed, SignedChanges, SignedOp, TeamOp, log_keys, seal_payload,
};

use super::support::*;

const LOG: Id = [0xf0; 16];

/// A log as a relay serves it, with the key each epoch was really sealed under.
struct Served {
    log: Id,
    entries: Vec<(Position, [u8; 32], [u8; 32], Payload)>,
    keys: Vec<(u32, EpochKey)>,
}

impl Served {
    fn new(log: Id) -> Served {
        Served {
            log,
            entries: Vec::new(),
            keys: vec![(1, EpochKey::random())],
        }
    }

    fn epoch(&self) -> u32 {
        self.keys.last().unwrap().0
    }

    fn key(&self) -> &EpochKey {
        &self.keys.last().unwrap().1
    }

    fn wraps(&self, to: &[u8]) -> Clear {
        let to: Vec<_> = to.iter().map(|n| pc(*n).device.wrap).collect();
        Clear::new(ORG, self.log, self.epoch(), self.key(), None, &to).unwrap()
    }

    /// A `NewEpoch`'s clear part, and the new key from here on.
    fn rotate(&mut self, to: &[u8]) -> (u32, Clear) {
        let epoch = self.epoch() + 1;
        (epoch, self.rotate_to(epoch, to))
    }

    fn rotate_to(&mut self, epoch: u32, to: &[u8]) -> Clear {
        let from = self.epoch();
        let key = EpochKey::random();
        let to: Vec<_> = to.iter().map(|n| pc(*n).device.wrap).collect();
        let back = Some((from, self.key()));
        let clear = Clear::new(ORG, self.log, epoch, &key, back, &to).unwrap();
        self.keys.push((epoch, key));
        clear
    }

    /// Signs `op` by computer `by` and seals it under the current key.
    fn put(&mut self, by: u8, op: Op, clear: Clear) {
        let seq = self.entries.len() as u64 + 1;
        let e = entry(self.log, seq, self.epoch(), &pc(by), op, clear);
        let body = Sealed::Op(e.op).to_bytes();
        let sealed = seal_payload(self.key(), &header(seq), &body);
        let payload = Payload {
            clear: e.clear,
            sealed,
        };
        self.entries.push((e.position, e.hash, e.author, payload));
    }

    fn read(&self, by: u8, anchor: &Anchor) -> Result<Vec<(u32, [u8; 32])>, Refused> {
        let headers: Vec<_> = self.entries.iter().map(|e| header(e.0.seq)).collect();
        let logged: Vec<_> = self
            .entries
            .iter()
            .zip(&headers)
            .map(|((position, hash, author, payload), header)| Logged {
                position: *position,
                hash: *hash,
                author: *author,
                header,
                payload,
            })
            .collect();
        let keys = log_keys(&logged, &pc(by).seed, ORG, anchor)?;
        Ok(keys.iter().map(|(n, k)| (*n, *k.to_bytes())).collect())
    }

    /// The keys of the first `last` epochs, as they were made.
    fn made(&self, last: usize) -> Vec<(u32, [u8; 32])> {
        let keys = self.keys[..last].iter();
        keys.map(|(n, k)| (*n, *k.to_bytes())).collect()
    }
}

fn header(seq: u64) -> [u8; 8] {
    seq.to_be_bytes()
}

fn team() -> Served {
    let mut served = Served::new(ORG);
    let Op::Team(op) = genesis(&pc(1), &pc(99)).op.op else {
        unreachable!()
    };
    let clear = served.wraps(&[99, 1]);
    served.put(1, Op::Team(op), clear);
    served
}

fn pinned() -> Anchor<'static> {
    Anchor::Pinned(hash_of(ORG, 1))
}

fn rotate_team(served: &mut Served, to: &[u8]) {
    let (epoch, clear) = served.rotate(to);
    served.put(1, Op::Team(TeamOp::NewEpoch { epoch }), clear);
}

fn member(n: u8, right: Held) -> Member {
    let device = pc(n).device;
    Member {
        device: device.id,
        computer: device.computer,
        identity: device.identity,
        wrap: device.wrap,
        access: device.access,
        right,
        not_after: None,
    }
}

fn folder() -> Served {
    let mut served = Served::new(LOG);
    let op = FolderOp::Create {
        name: "notes".into(),
        members: vec![member(1, Held::Admin), member(99, Held::Recover)],
    };
    let clear = served.wraps(&[1, 99]);
    served.put(1, Op::Folder(op), clear);
    served
}

#[test]
fn the_kit_alone_reads_a_team_never_rotated_and_one_rotated_twice() {
    let mut served = team();
    assert_eq!(served.read(99, &pinned()).unwrap(), served.made(1));
    rotate_team(&mut served, &[1, 99]);
    rotate_team(&mut served, &[1, 99]);
    assert_eq!(served.read(99, &pinned()).unwrap(), served.made(3));
}

#[test]
fn a_computer_added_after_a_rotation_reads_back_to_the_first_epoch() {
    let mut served = team();
    rotate_team(&mut served, &[1, 99]);
    let clear = served.wraps(&[3]);
    served.put(1, Op::Team(change(add(CY, &pc(3)))), clear);
    assert_eq!(served.read(3, &pinned()).unwrap(), served.made(2));
    assert_eq!(served.read(4, &pinned()).unwrap(), []);
}

#[test]
fn a_computer_revoked_from_a_folder_reads_up_to_its_removal() {
    let mut served = folder();
    let grant = FolderOp::Grant {
        member: member(2, Held::Write),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    let device = pc(2).device.id;
    let revoke = Op::Folder(FolderOp::Revoke { device });
    served.put(1, revoke, Clear::default());
    let (epoch, clear) = served.rotate(&[1, 99]);
    served.put(1, Op::Folder(FolderOp::NewEpoch { epoch }), clear);
    let anchor = Anchor::Pinned(hash_of(LOG, 1));
    assert_eq!(served.read(2, &anchor).unwrap(), served.made(1));
    assert_eq!(served.read(1, &anchor).unwrap(), served.made(2));
}

#[test]
fn a_folder_of_an_unknown_signer_is_held_and_one_behind_another_pin_refused() {
    let served = folder();
    let ours = TeamLog::new();
    let anchor = Anchor::Team(&ours.team);
    assert_eq!(served.read(99, &anchor).unwrap(), served.made(1));
    let stranger = {
        let first = genesis(&pc(7), &pc(99));
        brain_seal::Team::from_genesis(
            &first.op,
            &first.position,
            &first.clear,
            first.hash,
            first.author,
        )
        .unwrap()
    };
    let held = served.read(99, &Anchor::Team(&stranger));
    assert_eq!(held, Err(Refused::NotYet));
    let other = served.read(99, &Anchor::Pinned([9; 32]));
    assert_eq!(other, Err(Refused::Rule("pinned")));
    // Nor one this computer was given no key of.
    let unread = served.read(55, &Anchor::Pinned([9; 32]));
    assert_eq!(unread, Err(Refused::Rule("pinned")));
    assert_eq!(served.read(55, &folder_pin()), Ok(Vec::new()));
    let other_team = team().read(1, &Anchor::Pinned([9; 32]));
    assert_eq!(other_team, Err(Refused::Rule("pinned")));
    let another = {
        let mut first = genesis(&pc(7), &pc(99));
        (first.position.org, first.position.log) = ([8; 16], [8; 16]);
        let (op, by) = (first.op.op, first.op.by);
        first.op = SignedOp::new(op, by, &pc(7).key, &first.position, &first.clear);
        let e = first;
        brain_seal::Team::from_genesis(&e.op, &e.position, &e.clear, e.hash, e.author).unwrap()
    };
    let unread = served.read(55, &Anchor::Team(&another));
    assert_eq!(unread, Err(Refused::Rule("position")));
    // Nor a team log, which only a pin opens, read as a folder's.
    let as_folder = team().read(55, &anchor);
    assert_eq!(as_folder, Err(Refused::Rule("position")));
}

#[test]
fn a_writers_junk_wrap_or_back_link_changes_no_key() {
    let mut served = folder();
    let grant = FolderOp::Grant {
        member: member(2, Held::Write),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    // The writer wraps a key of its own to the admin and links it to another, for the epoch that
    // comes next, in an entry that is no operation.
    let (junk, older) = (EpochKey::random(), EpochKey::random());
    let to = [pc(1).device.wrap];
    let clear = Clear::new(ORG, LOG, 2, &junk, Some((1, &older)), &to).unwrap();
    let position = Position {
        org: ORG,
        log: LOG,
        seq: 3,
        prev: hash_of(LOG, 2),
        epoch: 2,
    };
    let payload = batch_payload(2, &position, clear, &junk);
    let author = pc(2).device.access;
    served
        .entries
        .push((position, hash_of(LOG, 3), author, payload));
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(1));
    rotate_folder(&mut served, &[1, 99, 2]);
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(2));
}

#[test]
fn a_new_epoch_whose_back_link_holds_another_key_is_refused_by_a_holder_of_the_last_key() {
    let mut served = team();
    let clear = served.wraps(&[2]);
    served.put(1, Op::Team(change(add(CY, &pc(2)))), clear);
    let key = EpochKey::random();
    let to = [pc(1).device.wrap, pc(99).device.wrap, pc(2).device.wrap];
    let junk = EpochKey::random();
    let back = Some((1, &junk));
    let clear = Clear::new(ORG, ORG, 2, &key, back, &to).unwrap();
    // Sealed to the new key, linking a key that was never the log's.
    served.keys.push((2, key));
    served.put(1, Op::Team(TeamOp::NewEpoch { epoch: 2 }), clear);
    assert_eq!(served.read(1, &pinned()).unwrap(), served.made(1));
    // The refused one began nothing: the real one takes its number.
    served.keys.pop();
    rotate_team(&mut served, &[1, 99, 2]);
    for reader in [1, 2] {
        let keys = served.read(reader, &pinned()).unwrap();
        assert_eq!(keys, served.made(2), "{reader}");
    }
}

#[test]
fn a_wrap_changed_missing_or_added_after_signing_is_refused() {
    let new_epoch =
        |log: &TeamLog| log.entry(&pc(1), TeamOp::NewEpoch { epoch: 2 }, clear(2, Some(1)));
    for wraps in [0, 1, 3] {
        let mut log = TeamLog::new();
        let mut e = new_epoch(&log);
        e.clear.wraps.resize(wraps, vec![0; 8]);
        assert_eq!(log.apply(&e), refused("signature"), "{wraps}");
    }
    let mut log = TeamLog::new();
    let mut e = new_epoch(&log);
    e.clear.wraps[0][0] ^= 1;
    assert_eq!(log.apply(&e), refused("signature"));
}

#[test]
fn a_key_counts_only_once_it_opens_an_authorised_operation() {
    let mut served = team();
    let (epoch, clear) = served.rotate(&[1, 99]);
    served.put(5, Op::Team(TeamOp::NewEpoch { epoch }), clear);
    assert_eq!(served.read(1, &pinned()).unwrap(), served.made(1));
}

/// Whoever holds an epoch's key can seal an owner's operation again in an entry of its own, which
/// the operation's signature does not cover. The state refuses it, so the walk for keys does.
#[test]
fn an_operation_sent_by_another_computer_counts_for_no_key() {
    let mut served = folder();
    let grant = |n| {
        Op::Folder(FolderOp::Grant {
            member: member(n, Held::Write),
        })
    };
    let clear = served.wraps(&[2]);
    served.put(1, grant(2), clear);
    let clear = served.wraps(&[3]);
    served.put(1, grant(3), clear);
    served.entries.last_mut().unwrap().2 = pc(2).device.access;
    rotate_folder(&mut served, &[1, 99, 2]);
    for reader in [1, 2, 99] {
        assert_eq!(
            served.read(reader, &folder_pin()).unwrap(),
            served.made(2),
            "{reader}"
        );
    }

    let mut served = team();
    let clear = served.wraps(&[2]);
    served.put(1, Op::Team(change(add(CY, &pc(2)))), clear);
    served.entries.last_mut().unwrap().2 = pc(3).device.access;
    rotate_team(&mut served, &[1, 99]);
    assert_eq!(served.read(1, &pinned()).unwrap(), served.made(2));

    // The same of the operation that brings a key.
    let mut served = folder();
    rotate_folder(&mut served, &[1, 99]);
    served.entries.last_mut().unwrap().2 = pc(99).device.access;
    for reader in [1, 99] {
        let keys = served.read(reader, &folder_pin()).unwrap();
        assert_eq!(keys, served.made(1), "{reader}");
    }
}

/// The kit signs an approval and an owner's computer sends it.
#[test]
fn an_approval_of_the_kits_sent_by_an_owners_computer_counts_for_keys() {
    let mut served = team();
    let propose = TeamOp::Propose {
        ops: vec![add(CY, &pc(3))],
    };
    served.put(1, Op::Team(propose), Clear::default());
    let approve = TeamOp::Approve {
        proposals: vec![hash_of(ORG, 2)],
    };
    let clear = served.wraps(&[3]);
    served.put(99, Op::Team(approve), clear);
    served.entries.last_mut().unwrap().2 = pc(1).device.access;
    // The next epoch wraps to computer 3 too, so it is taken only if the approval was.
    rotate_team(&mut served, &[1, 99, 3]);
    for reader in [1, 3] {
        let keys = served.read(reader, &pinned()).unwrap();
        assert_eq!(keys, served.made(2), "{reader}");
    }
}

/// An admin that seals an operation under a key of its own, in an epoch that has one, is not
/// followed: the rest of the folder does not hold that key.
#[test]
fn a_second_key_of_an_epoch_opens_nothing() {
    let mut served = folder();
    let own = EpochKey::random();
    let logs = std::mem::replace(&mut served.keys[0].1, own);
    let clear = served.wraps(&[1]);
    let grant = FolderOp::Grant {
        member: member(3, Held::Write),
    };
    served.put(1, Op::Folder(grant), clear);
    served.keys[0].1 = logs;
    // It would need a wrap for computer 3 had the grant been taken.
    rotate_folder(&mut served, &[1, 99]);
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(2));
}

fn folder_pin() -> Anchor<'static> {
    Anchor::Pinned(hash_of(LOG, 1))
}

fn rotate_folder(served: &mut Served, to: &[u8]) {
    let (epoch, clear) = served.rotate(to);
    served.put(1, Op::Folder(FolderOp::NewEpoch { epoch }), clear);
}

#[test]
fn a_computer_granted_after_rotations_reads_the_folder_from_the_start() {
    let mut served = folder();
    rotate_folder(&mut served, &[1, 99]);
    rotate_folder(&mut served, &[1, 99]);
    let grant = FolderOp::Grant {
        member: member(2, Held::Read),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    assert_eq!(served.read(2, &folder_pin()).unwrap(), served.made(3));
}

/// A batch `by` signs for `position`, sealed under `key`: what an entry of a file's changes holds,
/// and no operation.
fn batch_payload(by: u8, position: &Position, clear: Clear, key: &EpochKey) -> Payload {
    let signed = SignedChanges::new(batch(by), &pc(by).key, position, &clear);
    let body = Sealed::Changes(signed).to_bytes();
    let sealed = seal_payload(key, &header(position.seq), &body);
    Payload { clear, sealed }
}

/// An entry that holds no operation, as a file entry does.
fn put_file(served: &mut Served) {
    let seq = served.entries.len() as u64 + 1;
    let position = Position {
        org: ORG,
        log: served.log,
        seq,
        prev: hash_of(served.log, seq - 1),
        epoch: served.epoch(),
    };
    let payload = batch_payload(1, &position, Clear::default(), served.key());
    let hash = hash_of(served.log, seq);
    let author = pc(1).device.access;
    served.entries.push((position, hash, author, payload));
}

/// A reader keeps the control entries only, and reads the same keys with the files between them.
#[test]
fn keys_replay_over_the_control_entries_of_a_log_with_files_between() {
    let mut served = folder();
    put_file(&mut served);
    rotate_folder(&mut served, &[1, 99]);
    put_file(&mut served);
    let grant = FolderOp::Grant {
        member: member(2, Held::Read),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    put_file(&mut served);
    // A revoke has no wraps. The next epoch has none for computer 2, so it is taken only if the
    // revoke was.
    let device = pc(2).device.id;
    let revoke = Op::Folder(FolderOp::Revoke { device });
    served.put(1, revoke, Clear::default());
    put_file(&mut served);
    rotate_folder(&mut served, &[1, 99]);
    for left in [9, 5] {
        assert_eq!(served.entries.len(), left);
        assert_eq!(served.read(2, &folder_pin()).unwrap(), served.made(2));
        assert_eq!(served.read(99, &folder_pin()).unwrap(), served.made(3));
        served.entries.retain(|e| ![2, 4, 6, 8].contains(&e.0.seq));
    }
}

#[test]
fn entries_out_of_order_off_the_chain_or_of_another_log_are_refused() {
    let position = Err(Refused::Rule("position"));
    let served = || {
        let mut served = folder();
        rotate_folder(&mut served, &[1, 99]);
        rotate_folder(&mut served, &[1, 99]);
        served
    };
    let mut off = served();
    off.entries[2].0.prev = [5; 32];
    assert_eq!(off.read(1, &folder_pin()), position);
    let mut swapped = served();
    swapped.entries.swap(1, 2);
    assert_eq!(swapped.read(1, &folder_pin()), position);
    let mut other = served();
    other.entries[2].0.log = [8; 16];
    assert_eq!(other.read(1, &folder_pin()), position);
    let mut headless = served();
    headless.entries.remove(0);
    assert_eq!(headless.read(1, &folder_pin()), position);
    let mut hung = served();
    hung.entries[0].0.prev = [5; 32];
    // A computer with no key would be told it was never given the log.
    assert_eq!(hung.read(55, &folder_pin()), position);
    let mut theirs = served();
    theirs.entries[2].0.org = [8; 16];
    assert_eq!(theirs.read(1, &folder_pin()), position);
    let mut twice = served();
    twice.entries[2].0.seq = twice.entries[1].0.seq;
    assert_eq!(twice.read(1, &folder_pin()), position);
}

/// A writer starts an epoch under a key of its own, linked back to the log's as a real one is.
/// Nobody allowed it, so its key counts for nothing, and the admin's epoch of the same number is the
/// one read.
#[test]
fn an_epoch_nobody_allowed_does_not_stand_for_the_admins_of_the_same_number() {
    let mut served = folder();
    let grant = |n, right| {
        Op::Folder(FolderOp::Grant {
            member: member(n, right),
        })
    };
    let clear = served.wraps(&[2]);
    served.put(1, grant(2, Held::Write), clear);
    let (epoch, clear) = served.rotate(&[1, 2, 3]);
    served.put(2, Op::Folder(FolderOp::NewEpoch { epoch }), clear);
    served.keys.pop();
    rotate_folder(&mut served, &[1, 99, 2]);
    let clear = served.wraps(&[3]);
    served.put(1, grant(3, Held::Read), clear);
    for reader in [1, 3] {
        let keys = served.read(reader, &folder_pin()).unwrap();
        assert_eq!(keys, served.made(2), "{reader}");
    }
}

#[test]
fn an_empty_log_gives_no_key_and_a_team_log_is_trusted_by_its_pin_alone() {
    assert_eq!(Served::new(ORG).read(1, &pinned()), Ok(Vec::new()));
    let ours = TeamLog::new();
    let read = team().read(1, &Anchor::Team(&ours.team));
    assert_eq!(read, Err(Refused::Rule("position")));
}

#[test]
fn keys_are_read_across_epochs_that_skip_numbers() {
    let mut served = folder();
    for epoch in [5, 9] {
        let clear = served.rotate_to(epoch, &[1, 99]);
        served.put(1, Op::Folder(FolderOp::NewEpoch { epoch }), clear);
    }
    // Granted after both, it has the older keys from the links alone.
    let grant = FolderOp::Grant {
        member: member(2, Held::Read),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    assert_eq!(served.read(2, &folder_pin()).unwrap(), served.made(3));
}

#[test]
fn a_new_epoch_whose_link_is_junk_is_skipped_in_a_folder() {
    let mut served = folder();
    let key = EpochKey::random();
    let to = [pc(1).device.wrap, pc(99).device.wrap];
    let mut clear = Clear::new(ORG, LOG, 2, &key, Some((1, &key)), &to).unwrap();
    // The right epoch to link from, and bytes that open under no key.
    clear.back.as_mut().unwrap()[9] ^= 1;
    served.keys.push((2, key));
    served.put(1, Op::Folder(FolderOp::NewEpoch { epoch: 2 }), clear);
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(1));
    served.keys.pop();
    rotate_folder(&mut served, &[1, 99]);
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(2));
}
