//! The keys a computer rebuilds from a whole log and its own seed.

use brain_seal::{
    Anchor, Canonical, Clear, EpochKey, FolderOp, Held, Id, Logged, Member, Op, Payload, Position,
    Refused, Sealed, TeamOp, log_keys, seal_payload,
};

use super::support::*;

const LOG: Id = [0xf0; 16];

/// A log as a relay serves it, with the key each epoch was really sealed under.
struct Served {
    log: Id,
    entries: Vec<(Position, [u8; 32], Payload)>,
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
        let (from, epoch) = (self.epoch(), self.epoch() + 1);
        let key = EpochKey::random();
        let to: Vec<_> = to.iter().map(|n| pc(*n).device.wrap).collect();
        let back = Some((from, self.key()));
        let clear = Clear::new(ORG, self.log, epoch, &key, back, &to).unwrap();
        self.keys.push((epoch, key));
        (epoch, clear)
    }

    /// Signs `op` by computer `by` and seals it under the current key.
    fn put(&mut self, by: u8, op: Op, clear: Clear) {
        let seq = self.entries.len() as u64 + 1;
        let mut e = entry(self.log, seq, self.epoch(), &pc(by), op, clear);
        if matches!(e.op.op, Op::Team(TeamOp::NewEpoch { void_from, .. }) if void_from.is_some()) {
            e.approve(&pc(99));
        }
        let body = Sealed::Op(e.op).to_bytes();
        let sealed = seal_payload(self.key(), &header(seq), &body);
        let payload = Payload {
            clear: e.clear,
            sealed,
        };
        self.entries.push((e.position, e.hash, payload));
    }

    fn read(&self, by: u8, anchor: &Anchor) -> Result<Vec<(u32, [u8; 32])>, Refused> {
        let headers: Vec<_> = self.entries.iter().map(|e| header(e.0.seq)).collect();
        let logged: Vec<_> = self
            .entries
            .iter()
            .zip(&headers)
            .map(|((position, hash, payload), header)| Logged {
                position: *position,
                hash: *hash,
                header,
                payload,
            })
            .collect();
        let keys = log_keys(&logged, &pc(by).seed, ORG, anchor)?;
        Ok(keys.iter().map(|(n, k)| (*n, *k.to_bytes())).collect())
    }

    /// The keys of epochs `1..=last`, as they were made.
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
    served.put(
        1,
        Op::Team(TeamOp::NewEpoch {
            epoch,
            void_from: None,
        }),
        clear,
    );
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
    served.put(
        1,
        Op::Folder(FolderOp::NewEpoch {
            epoch,
            void_from: None,
        }),
        clear,
    );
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
        brain_seal::Team::from_genesis(&first.op, &first.position, &first.clear, first.hash)
            .unwrap()
    };
    let held = served.read(99, &Anchor::Team(&stranger));
    assert_eq!(held, Err(Refused::NotYet));
    let other = served.read(99, &Anchor::Pinned([9; 32]));
    assert_eq!(other, Err(Refused::Rule("pinned")));
    let other_team = team().read(1, &Anchor::Pinned([9; 32]));
    assert_eq!(other_team, Err(Refused::Rule("pinned")));
}

#[test]
fn a_writers_junk_wrap_or_back_link_changes_no_key() {
    let mut served = folder();
    let grant = FolderOp::Grant {
        member: member(2, Held::Write),
    };
    let clear = served.wraps(&[2]);
    served.put(1, Op::Folder(grant), clear);
    let honest = served.read(1, &Anchor::Pinned(hash_of(LOG, 1))).unwrap();
    // The writer wraps keys of its own to the admin, in an entry that is not an operation.
    let junk = EpochKey::random();
    let to = [pc(1).device.wrap];
    let clear = Clear::new(ORG, LOG, 1, &junk, Some((0, &junk)), &to).unwrap();
    let position = Position {
        org: ORG,
        log: LOG,
        seq: 3,
        prev: hash_of(LOG, 2),
        epoch: 1,
    };
    let sealed = seal_payload(&junk, &header(3), b"not an operation");
    let payload = Payload { clear, sealed };
    served.entries.push((position, hash_of(LOG, 3), payload));
    assert_eq!(
        served.read(1, &Anchor::Pinned(hash_of(LOG, 1))).unwrap(),
        honest
    );
}

#[test]
fn a_new_epoch_whose_back_link_does_not_open_is_refused_by_a_holder_of_the_last_key() {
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
    served.put(
        1,
        Op::Team(TeamOp::NewEpoch {
            epoch: 2,
            void_from: None,
        }),
        clear,
    );
    assert_eq!(served.read(1, &pinned()).unwrap(), served.made(1));
}

#[test]
fn a_wrap_changed_missing_or_added_after_signing_is_refused() {
    let new_epoch = |log: &TeamLog| {
        log.entry(
            &pc(1),
            TeamOp::NewEpoch {
                epoch: 2,
                void_from: None,
            },
            clear(2, Some(1)),
        )
    };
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
    served.put(
        5,
        Op::Team(TeamOp::NewEpoch {
            epoch,
            void_from: None,
        }),
        clear,
    );
    assert_eq!(served.read(1, &pinned()).unwrap(), served.made(1));
}

fn folder_pin() -> Anchor<'static> {
    Anchor::Pinned(hash_of(LOG, 1))
}

fn rotate_folder(served: &mut Served, to: &[u8]) {
    let (epoch, clear) = served.rotate(to);
    served.put(
        1,
        Op::Folder(FolderOp::NewEpoch {
            epoch,
            void_from: None,
        }),
        clear,
    );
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
    let payload = Payload {
        clear: Clear::default(),
        sealed: seal_payload(served.key(), &header(seq), b"a file"),
    };
    let hash = hash_of(served.log, seq);
    served.entries.push((position, hash, payload));
}

/// A reader keeps the control entries only, so the file entries between them are not replayed.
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
    served.entries.retain(|e| !e.2.clear.wraps.is_empty());
    assert_eq!(served.entries.len(), 3);
    assert_eq!(served.read(2, &folder_pin()).unwrap(), served.made(2));
    assert_eq!(served.read(99, &folder_pin()).unwrap(), served.made(2));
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
    served.put(
        1,
        Op::Folder(FolderOp::NewEpoch {
            epoch: 2,
            void_from: None,
        }),
        clear,
    );
    assert_eq!(served.read(1, &folder_pin()).unwrap(), served.made(1));
}

/// Bo's computer 2 turns on the team: a rotation the other owner and the kit cannot open, an entry
/// under it, and then the owner's void of both at `epoch`.
fn forked(epoch: u32) -> Served {
    let mut served = team();
    for (person, n) in [(BO, 2), (CY, 3)] {
        let clear = served.wraps(&[n]);
        served.put(1, Op::Team(change(add(person, &pc(n)))), clear);
        let device = pc(n).device.id;
        served.put(1, Op::Team(TeamOp::Confirm { device }), Clear::default());
    }
    let owner = Op::Team(change(role(BO, brain_seal::Role::Owner)));
    served.put(1, owner, Clear::default());

    let from = served.entries.len() as u64 + 1;
    let (next, mut clear) = served.rotate(&[1, 99, 2, 3]);
    clear.wraps[0][40] ^= 1;
    clear.wraps[1][40] ^= 1;
    let op = TeamOp::NewEpoch {
        epoch: next,
        void_from: None,
    };
    served.put(2, Op::Team(op), clear);
    let clear = served.wraps(&[6]);
    served.put(2, Op::Team(change(add(BO, &pc(6)))), clear);

    let key = EpochKey::random();
    let to: Vec<_> = [1, 99, 2, 3].map(|n| pc(n).device.wrap).into();
    let back = Some((1, &served.keys[0].1));
    let clear = Clear::new(ORG, ORG, epoch, &key, back, &to).unwrap();
    served.keys.push((epoch, key));
    let op = TeamOp::NewEpoch {
        epoch,
        void_from: Some(from),
    };
    served.put(1, Op::Team(op), clear);
    served
}

#[test]
fn a_void_brings_both_sides_of_a_fork_together() {
    let mut served = forked(3);
    rotate_team(&mut served, &[1, 99, 2, 3]);
    let all = served.made(4);
    let without: Vec<_> = all.iter().filter(|(n, _)| *n != 2).copied().collect();
    // The member followed the rotation and the owner and the kit could not: all go on alike.
    assert_eq!(served.read(3, &pinned()).unwrap(), all);
    assert_eq!(served.read(1, &pinned()).unwrap(), without);
    assert_eq!(served.read(99, &pinned()).unwrap(), without);
    assert_eq!(served.read(6, &pinned()).unwrap(), served.made(2));
}

/// Two keys for one number would leave each side of a fork reading its own.
#[test]
fn a_void_never_reuses_an_epoch_number() {
    let served = forked(2);
    let made = served.made(2);
    assert_eq!(served.read(1, &pinned()).unwrap(), made[..1]);
    assert_eq!(served.read(3, &pinned()).unwrap(), made);
}
