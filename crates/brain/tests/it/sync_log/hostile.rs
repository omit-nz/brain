//! What a relay that breaks its rules, or a computer the team let go, cannot make of a log here.

use brain_sync::team::{Party, owner_pass};

use super::*;

/// An entry after `last` that `by` signs with its access key and seals under a key of its own.
pub(super) fn made_up(last: &Entry, by: &Computer) -> Entry {
    let position = Position {
        org: ORG.0,
        log: last.log.0,
        seq: last.seq + 1,
        prev: last.hash(),
        epoch: 1,
    };
    let changes = Changes {
        device: by.id,
        at_ms: now_ms(),
        changes: Vec::new(),
    };
    let identity = by.keys.seed.identity(ORG.0);
    let signed = SignedChanges::new(changes, &identity, &position, &Clear::default());
    entry(
        by,
        position,
        Vec::new(),
        &EpochKey::random(),
        Clear::default(),
        |_| Sealed::Changes(signed),
    )
}

/// The team's removal of the second computer, on the team log alone.
pub(super) fn let_second_go(w: &World) {
    let last = w.entries(ORG).pop().unwrap();
    let removal = Op::Team(TeamOp::Change(Proposable::RemoveDevice {
        device: w.second.id,
    }));
    let removal = w.control(&last, removal, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![removal], None);
}

fn sent_a_blob(w: &World) -> bool {
    let sent = w.relay.sent.lock().unwrap();
    sent.iter().any(|(_, path)| path.ends_with("/b"))
}

#[test]
fn an_end_that_no_member_signed_is_not_kept_and_forks_nothing() {
    for log in [ORG, FOLDER] {
        for signed in [false, true] {
            let w = World::new();
            let honest = w.entries(log);
            let last = honest.last().unwrap();
            let mut junk = made_up(last, &Computer::new(42));
            if !signed {
                junk.signature = [0; 64];
            }
            let served = Served([honest.clone(), vec![junk]].concat());
            let by = &w.second;
            if log == FOLDER {
                // Read before the team log, so held back: nothing of it is remembered.
                assert!(
                    pull(&by.state, &served, &by.access, log, &by.keys)
                        .unwrap()
                        .held
                );
                assert_eq!(by.state.high_water(log).unwrap(), None);
                by.pull_log(&w.relay, ORG).unwrap();
            }

            let pulled = pull(&by.state, &served, &by.access, log, &by.keys).unwrap();

            assert_eq!(pulled.cursor, last.seq);
            assert!(pulled.skipped.is_empty());
            let high = by.state.high_water(log).unwrap().unwrap();
            assert_eq!((high.seq, high.hash), (last.seq, last.hash()));
            by.pull_log(&w.relay, log).unwrap();
        }
    }
}

/// The team log is read by the save itself: the last pull may be from before the removal.
#[test]
fn nothing_is_sealed_where_the_team_let_a_computer_go_since_the_last_pull() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let_second_go(&w);

    let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert!(!sent_a_blob(&w));
}

/// Else a second save of the same new file, made before a pull, gives it a second id.
#[test]
fn a_save_after_a_death_before_its_record_waits_for_a_pull() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let db = w.first._dir.path().join(brain_index::files::SYNC);
    let db = Connection::open(db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER die BEFORE INSERT ON files BEGIN SELECT RAISE(ABORT, 'died'); END",
    )
    .unwrap();
    let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);
    assert!(matches!(pushed, Err(SyncError::Store(_))), "{pushed:?}");
    db.execute_batch("DROP TRIGGER die").unwrap();

    let again = w.first.push(&w.relay, &[put(2, "a.md", "one")]);

    assert_eq!(again.unwrap_err(), SyncError::Conflict);
    assert_eq!(w.entries(FOLDER).len(), 2);
    w.first.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(3, "b.md", "two")]).unwrap();
}

/// A control entry written after the death says nothing of the file that was never recorded.
#[test]
fn a_control_commit_after_a_death_does_not_pass_over_the_unrecorded_file() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let db = w.first._dir.path().join(brain_index::files::SYNC);
    let db = Connection::open(db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER die BEFORE INSERT ON files BEGIN SELECT RAISE(ABORT, 'died'); END",
    )
    .unwrap();
    let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);
    assert!(matches!(pushed, Err(SyncError::Store(_))), "{pushed:?}");
    db.execute_batch("DROP TRIGGER die").unwrap();
    // The owner pass catches the folder up, which writes a control entry.
    raise_alone(&w, FOLDER, 2);
    owner_pass(&Party {
        transport: &w.relay,
        state: &w.first.state,
        access: &w.first.access,
        keys: &w.first.keys,
    })
    .unwrap();
    assert!(w.entries(FOLDER).len() > 2);

    let again = w.first.push(&w.relay, &[put(2, "a.md", "one")]);

    assert_eq!(again.unwrap_err(), SyncError::Conflict);
}

/// A relay that refuses the team log alone.
struct NoTeamLog<'a>(&'a Relay);

impl Transport for NoTeamLog<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        match route(&req).expect("a path of the relay's").log == ORG {
            true => Ok(reply(403, Vec::new())),
            false => self.0.send(req),
        }
    }
}

/// The folder's own requests were answered, so nothing of it is stopped.
#[test]
fn a_refused_team_log_does_not_count_against_the_folder_that_reads_it() {
    let w = World::new();
    let by = &w.first;
    by.sync(&w.relay).unwrap();
    by.state.set_folder(FOLDER, by._dir.path()).unwrap();
    let relay = NoTeamLog(&w.relay);
    let changes = [put(1, "a.md", "one")];

    for _ in 0..6 {
        let pushed = push(&by.state, &relay, &by.access, FOLDER, &by.keys, &changes);
        assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    }

    assert_eq!(by.state.stopped(FOLDER).unwrap(), None);
    by.push(&w.relay, &changes).unwrap();
}

/// Another writer of sync.db can take a sequence between the check and the insert.
#[test]
fn a_control_entry_taken_while_it_is_kept_is_forked_and_raises_nothing() {
    let w = World::new();
    let by = &w.second;
    let db = by._dir.path().join(brain_index::files::SYNC);
    let db = Connection::open(db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER other BEFORE INSERT ON control BEGIN
             INSERT OR IGNORE INTO control(log, seq, entry) VALUES (NEW.log, NEW.seq, x'00');
         END",
    )
    .unwrap();

    let pulled = by.pull_log(&w.relay, ORG);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
    assert_eq!(by.state.high_water(ORG).unwrap(), None);
}

/// A catch up leaves no file to record, and is this computer's own all the same.
#[test]
fn a_new_epoch_this_computer_wrote_needs_no_pull_before_the_next_save() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    raise_alone(&w, FOLDER, 2);
    w.first.push(&w.relay, &[]).unwrap();

    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
}

/// Else its wraps are tried by every reader on every pull.
#[test]
fn an_operation_that_lists_a_blob_is_not_taken() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let mut log = w.entries(FOLDER);
    let position = Position {
        org: ORG.0,
        log: FOLDER.0,
        seq: 2,
        prev: log[0].hash(),
        epoch: 1,
    };
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let identity = w.first.keys.seed.identity(ORG.0);
    let op = SignedOp::new(revoke, w.first.id, &identity, &position, &Clear::default());
    log.push(entry(
        &w.first,
        position,
        vec![[5; 32]],
        &w.key,
        Clear::default(),
        |_| Sealed::Op(op),
    ));

    assert_eq!(
        skipped_in(&w.first, FOLDER, log),
        [(2, SkipReason::AuthorRefused)]
    );
}

/// Only a folder on this computer can be reset by its person, so only that is ever stopped.
#[test]
fn refusals_never_stop_a_log_that_has_no_folder_here() {
    let w = World::new();
    for _ in 0..6 {
        w.relay.next.store(403, Ordering::SeqCst);
        let refused = w.first.pull_log(&w.relay, ORG);
        assert_eq!(refused.unwrap_err(), SyncError::Refused(403));
    }

    w.first.sync(&w.relay).unwrap();
}

#[test]
fn nothing_is_sealed_to_a_key_a_removed_computer_holds() {
    let change = [put(1, "a.md", "one")];
    // The folder revoked it and no new epoch has begun.
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let revoke = w.control(&w.entries(FOLDER)[0], revoke, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![revoke], None);
    w.first.sync(&w.relay).unwrap();

    let pushed = w.first.push(&w.relay, &change);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert!(!sent_a_blob(&w));

    // The team let it go and the folder still lists it.
    let w = World::new();
    let_second_go(&w);
    w.first.sync(&w.relay).unwrap();

    let pushed = w.first.push(&w.relay, &change);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert!(!sent_a_blob(&w));
}

/// Its last edits may be from before it was let go, so they wait for the folder to say where it
/// ended and are not lost.
#[test]
fn a_change_by_a_computer_the_team_let_go_waits_for_its_folder_to_revoke_it() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let_second_go(&w);
    let (before, blob) = w.blob(1, "a member's", &w.key);
    w.write(&w.first, vec![before], vec![blob], |_| {});
    let (theirs, blob) = w.blob(2, "let go", &w.key);
    w.write(&w.second, vec![theirs], vec![blob], |_| {});

    let pulled = w.first.sync(&w.relay).unwrap();

    assert_eq!(bodies(&pulled), ["a member's"]);
    assert_eq!((pulled.cursor, pulled.more), (2, false));
    assert_eq!(w.first.state.high_water(FOLDER).unwrap(), Some(w.head()));

    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let last = w.entries(FOLDER).pop().unwrap();
    let revoke = w.control(&last, revoke, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![revoke], None);

    assert_eq!(bodies(&w.first.sync(&w.relay).unwrap()), ["let go"]);
}

/// Many probes may name one blob, and each would be opened into a copy of its own.
#[test]
fn a_probe_is_neither_fetched_nor_applied() {
    let w = World::new();
    let (edit, blob) = w.blob(1, "an edit", &w.key);
    w.write(&w.first, vec![edit], vec![blob], |_| {});
    let (_, blob) = w.blob(1, "a probe", &w.key);
    let probe = Change {
        actor: ActorKind::Agent,
        act: Act::Probe {
            file: [1; 16],
            blob,
        },
    };
    w.write(&w.second, vec![probe], vec![blob], |_| {});

    let pulled = w.first.sync(&w.relay).unwrap();

    assert_eq!(bodies(&pulled), ["an edit"]);
    assert_eq!((pulled.applied.len(), pulled.cursor), (1, 3));
    assert!(!w.relay.wanted.lock().unwrap().contains(&blob));
}

/// Pulls and applies until there is no more, and says what each pull brought.
pub(super) fn in_batches(w: &World, by: &Computer, most: Most) -> Vec<Pulled> {
    by.pull_log(&w.relay, ORG).unwrap();
    let mut pulls = Vec::new();
    loop {
        let pulled = pull_within(&by.state, &w.relay, &by.access, FOLDER, &by.keys, most).unwrap();
        by.state.written(FOLDER, &[], Some(pulled.cursor)).unwrap();
        let more = pulled.more;
        pulls.push(pulled);
        if !more {
            return pulls;
        }
        assert!(pulls.len() < 100, "a pull that says more moves on");
    }
}

fn all_bodies(pulls: &[Pulled]) -> Vec<String> {
    pulls.iter().flat_map(bodies).collect()
}

pub(super) const FEW: Most = Most { entries: 3, ..MOST };

/// One put an entry, `count` of them, by the first computer.
fn puts(w: &World, count: u8) -> Vec<String> {
    (1..=count)
        .map(|n| {
            let body = format!("note {n}");
            let (put, blob) = w.blob(n, &body, &w.key);
            w.write(&w.first, vec![put], vec![blob], |_| {});
            body
        })
        .collect()
}

#[test]
fn a_log_past_the_bound_is_read_in_batches_to_its_end() {
    let w = World::new();
    let made = puts(&w, 10);
    w.rotate();

    let pulls = in_batches(&w, &w.second, FEW);

    assert!(pulls.len() > 3, "{} pulls", pulls.len());
    assert_eq!(all_bodies(&pulls), made);
    assert_eq!(pulls.last().unwrap().cursor, 12);
}

/// Its first key is past the first batch, which must not read as never having been given the log.
#[test]
fn a_computer_granted_past_the_bound_reads_the_log_from_its_start() {
    let w = World::new();
    let made = puts(&w, 10);
    let mut added = Computer::new(4);
    added.keys.genesis = w.first.keys.genesis;
    let last = w.entries(ORG).pop().unwrap();
    let add = Op::Team(TeamOp::Change(Proposable::AddDevice {
        person: PERSON,
        name: "owner".into(),
        device: added.device(),
    }));
    let add = w.control(&last, add, &w.first, &w.first, &[added.device()]);
    let now: AccessState = get(&w.relay, &w.first, ORG, "access");
    let with = |mut keys: Vec<Listed>, right| {
        keys.push(Listed {
            key: added.device().access,
            right,
            not_after: None,
        });
        keys
    };
    let access = (now.version, 1, with(now.keys, Right::Read));
    commit(&w.relay, &w.first, vec![add], Some(access));
    let last = w.entries(FOLDER).pop().unwrap();
    let grant = Op::Folder(FolderOp::Grant {
        member: added.member(Held::Write),
    });
    let grant = w.control(&last, grant, &w.first, &w.first, &[added.device()]);
    let now: AccessState = get(&w.relay, &w.first, FOLDER, "access");
    let access = (now.version, 1, with(now.keys, Right::Write));
    commit(&w.relay, &w.first, vec![grant], Some(access));

    assert_eq!(all_bodies(&in_batches(&w, &added, FEW)), made);
}

#[test]
fn a_removal_past_the_bound_is_learned_before_a_file_is_fetched() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    puts(&w, 10);
    let last = w.entries(FOLDER).pop().unwrap();
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let revoke = w.control(&last, revoke, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![revoke], None);
    let by = &w.second;

    let pulled = pull_within(&by.state, &w.relay, &by.access, FOLDER, &by.keys, FEW);

    assert_eq!(pulled.unwrap_err(), SyncError::Removed);
    assert!(w.relay.wanted.lock().unwrap().is_empty());
}

/// The key changes after its removal do not open for it. Let in again, it has to read them, so the
/// high water may not have passed one.
#[test]
fn a_computer_let_in_again_reads_the_key_changes_it_could_not_open() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    let last = w.entries(FOLDER).pop().unwrap();
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let revoke = w.control(&last, revoke, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![revoke], None);
    let without = [&w.first, &w.kit];
    let second_key = w.new_epoch((1, &w.key), &without);
    let third_key = w.new_epoch((2, &second_key), &without);
    let pulled = w.second.pull_log(&w.relay, FOLDER);
    assert_eq!(pulled.unwrap_err(), SyncError::Removed);

    let head = w.head();
    let position = Position {
        org: ORG.0,
        log: FOLDER.0,
        seq: head.seq + 1,
        prev: head.hash,
        epoch: 3,
    };
    let wraps = [w.second.device().wrap];
    let clear = Clear::new(ORG.0, FOLDER.0, 3, &third_key, None, &wraps).unwrap();
    let grant = Op::Folder(FolderOp::Grant {
        member: w.second.member(Held::Write),
    });
    let identity = w.first.keys.seed.identity(ORG.0);
    let op = SignedOp::new(grant, w.first.id, &identity, &position, &clear);
    let grant = entry(&w.first, position, Vec::new(), &third_key, clear, |_| {
        Sealed::Op(op)
    });
    commit(&w.relay, &w.first, vec![grant], None);

    let few = Most { entries: 1, ..MOST };
    let pulls = in_batches(&w, &w.second, few);

    assert_eq!(pulls.last().unwrap().cursor, 5);
}

#[test]
fn a_pull_holds_no_more_bodies_than_its_bound_and_the_next_brings_the_rest() {
    let w = World::new();
    let large = |n: u8| char::from(b'a' + n).to_string().repeat(900_000);
    let made: Vec<String> = (1..=6)
        .map(|n| {
            let (put, blob) = w.blob(n, &large(n), &w.key);
            w.write(&w.first, vec![put], vec![blob], |_| {});
            large(n)
        })
        .collect();
    let most = Most {
        bodies: 1_000_000,
        ..MOST
    };

    let pulls = in_batches(&w, &w.second, most);

    assert_eq!(all_bodies(&pulls), made);
    for pulled in &pulls {
        let held: usize = bodies(pulled).iter().map(String::len).sum();
        assert!(held <= most.bodies + MOST_BLOB_BYTES, "{held}");
    }
}

/// The last put of a file is past where the bodies end, so the one before it is the file's.
#[test]
fn a_pull_cut_by_its_bodies_applies_the_version_it_reached() {
    let w = World::new();
    let bodies_of = ["x", "a", "b", "c", "y"].map(|text| text.repeat(900_000));
    for (file, body) in [1, 2, 3, 4, 1].into_iter().zip(&bodies_of) {
        let (put, blob) = w.blob(file, body, &w.key);
        w.write(&w.first, vec![put], vec![blob], |_| {});
    }
    let most = Most {
        bodies: 1_000_000,
        ..MOST
    };

    let pulls = in_batches(&w, &w.second, most);

    assert!(pulls.len() > 1);
    assert_eq!(bodies(&pulls[0])[0], bodies_of[0]);
    assert_eq!(all_bodies(&pulls), bodies_of);
}

/// Entries nobody of the team signed bring no key and no end.
#[test]
fn a_relay_that_never_ends_a_log_is_left() {
    struct Endless(Mutex<(Computer, Vec<Entry>)>);
    impl Transport for Endless {
        fn send(&self, req: Request) -> Result<Response, Offline> {
            let after: usize = req.path.rsplit_once("after=").unwrap().1.parse().unwrap();
            let mut held = self.0.lock().unwrap();
            let (stranger, made) = &mut *held;
            while made.len() < after + 2 {
                let mut next = made_up(made.last().unwrap(), stranger);
                next.blobs = vec![[1; 32]];
                next.signature = [0; 64];
                made.push(next);
            }
            let entries = made[after..].to_vec();
            Ok(reply(
                200,
                Page {
                    entries,
                    more: true,
                }
                .to_bytes(),
            ))
        }
    }
    let w = World::new();
    let genesis = w.entries(ORG).remove(0);
    let served = Endless(Mutex::new((Computer::new(42), vec![genesis])));
    // The first computer opens the start of the log and the second does not.
    for (by, ends) in [
        (&w.first, Ok((1, false))),
        (&w.second, Err(SyncError::Refused(413))),
    ] {
        let pulled = pull_within(&by.state, &served, &by.access, ORG, &by.keys, FEW);

        assert_eq!(pulled.map(|pulled| (pulled.cursor, pulled.more)), ends);
    }
}

/// Not `Removed`, which says that an owner did it.
#[test]
fn a_first_entry_that_is_not_the_one_pinned_is_a_fork_whatever_it_holds() {
    let spoils: [fn(&mut Entry); 3] = [
        |e| e.signature = [0; 64],
        |e| e.blobs = vec![[5; 32]],
        |e| e.payload = vec![0; 40],
    ];
    for (at, spoil) in spoils.into_iter().enumerate() {
        let w = World::new();
        let mut log = w.entries(ORG);
        log.truncate(1);
        spoil(&mut log[0]);
        // The first is its bad signature.
        if at > 0 {
            log[0].sign(&w.first.access.key);
        }
        let by = &w.second;

        let pulled = pull(&by.state, &Served(log), &by.access, ORG, &by.keys);

        assert_eq!(pulled.unwrap_err(), SyncError::Forked, "{at}");
        assert_eq!(by.state.high_water(ORG).unwrap(), None);
        by.pull_log(&w.relay, ORG).unwrap();
    }
}

/// A death between the two leaves the entry held and the high water before it.
#[test]
fn a_control_entry_held_past_the_high_water_is_not_served_as_another() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let honest = w.entries(FOLDER);
    let before = w.first.state.high_water(FOLDER).unwrap();
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let revoke = w.control(&honest[0], revoke, &w.first, &w.first, &[]);
    assert!(w.first.state.put_control(&revoke).unwrap());
    let by = &w.first;
    let pulled = |next: Entry| {
        let served = Served([honest.clone(), vec![next]].concat());
        pull(&by.state, &served, &by.access, FOLDER, &by.keys)
    };

    let other = pulled(made_up(&honest[0], &w.second));

    assert_eq!(other.unwrap_err(), SyncError::Forked);
    // Nor is a log that ends short of it: it was seen.
    let short = Served(honest.clone());
    let short = pull(&by.state, &short, &by.access, FOLDER, &by.keys);
    assert_eq!(short.unwrap_err(), SyncError::Forked);
    assert_eq!(by.state.high_water(FOLDER).unwrap(), before);
    assert_eq!(pulled(revoke).unwrap().cursor, 2);
}

/// A save reads the team log's control entries first, and no file of it.
#[test]
fn a_team_log_cut_short_of_a_held_entry_stops_the_save_that_reads_it() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let last = w.entries(ORG).pop().unwrap();
    let removal = Op::Team(TeamOp::Change(Proposable::RemoveDevice {
        device: w.second.id,
    }));
    let removal = w.control(&last, removal, &w.first, &w.first, &[]);
    assert!(w.first.state.put_control(&removal).unwrap());
    raise_alone(&w, FOLDER, 2);

    let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Forked);
}

/// The relay can check neither the inner signature nor what a member wrote under an old key.
#[test]
fn a_change_with_a_bad_signature_or_an_old_epoch_applies_nothing() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.rotate();
    let mut log = w.entries(FOLDER);
    // Opens under the first epoch's key, which every member still has.
    let change = |signer: &Computer, last: &Entry| {
        let position = Position {
            org: ORG.0,
            log: FOLDER.0,
            seq: last.seq + 1,
            prev: last.hash(),
            epoch: 1,
        };
        let changes = Changes {
            device: w.second.id,
            at_ms: now_ms(),
            changes: vec![Change {
                actor: ActorKind::Agent,
                act: Act::Delete {
                    file: [1; 16],
                    base: 1,
                },
            }],
        };
        let identity = signer.keys.seed.identity(ORG.0);
        let signed = SignedChanges::new(changes, &identity, &position, &Clear::default());
        entry(
            &w.second,
            position,
            Vec::new(),
            &w.key,
            Clear::default(),
            |_| Sealed::Changes(signed),
        )
    };
    let create = log[0].clone();
    log.push(change(&w.second, &log[1]));
    let old = skipped_in(&w.first, FOLDER, log);
    assert_eq!(old, [(3, SkipReason::AuthorRefused)]);

    let inner = change(&w.first, &create);
    let mut outer = change(&w.second, &inner);
    outer.signature = [0; 64];
    // One a member signed follows, or the end would not be read as part of the log.
    let good = change(&w.second, &outer);
    let bad = skipped_in(&w.first, FOLDER, vec![create, inner, outer, good]);
    assert_eq!(
        bad,
        [(2, SkipReason::BadSignature), (3, SkipReason::BadSignature)]
    );
}
