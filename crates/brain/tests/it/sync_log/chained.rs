//! What ties the entries read to the log already seen, and what a push is chained onto.

use super::hostile::{FEW, in_batches, made_up};
use super::*;

/// The relay, but for the reads of what follows these sequences.
/// Lies about the folder's log alone.
struct Lying<'a>(&'a Relay, Vec<(u64, Page)>);

impl Transport for Lying<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let asked = |after: &u64| {
            let asked = format!("l/{}/entries?after={after}", FOLDER.hex());
            req.path.ends_with(&asked)
        };
        match self.1.iter().find(|(after, _)| asked(after)) {
            Some((_, page)) => Ok(reply(200, page.to_bytes())),
            None => self.0.send(req),
        }
    }
}

/// `entries`, and a stranger's after them until a batch is cut.
fn padded(mut entries: Vec<Entry>) -> Vec<Entry> {
    let stranger = Computer::new(42);
    while entries.len() <= FEW.entries {
        entries.push(made_up(entries.last().unwrap(), &stranger));
    }
    entries
}

/// One put as the next entry after `last`, signed by `by` and sent to no relay.
fn unsent(w: &World, last: &Entry, by: &Computer, file: u8, body: &str) -> Entry {
    let (put, blob) = w.blob(file, body, &w.key);
    let position = Position {
        org: ORG.0,
        log: FOLDER.0,
        seq: last.seq + 1,
        prev: last.hash(),
        epoch: 1,
    };
    let changes = Changes {
        device: by.id,
        at_ms: now_ms(),
        changes: vec![put],
    };
    let identity = by.keys.seed.identity(ORG.0);
    let signed = SignedChanges::new(changes, &identity, &position, &Clear::default());
    let clear = Clear::default();
    entry(by, position, vec![blob], &w.key, clear, |_| {
        Sealed::Changes(signed)
    })
}

fn write_one(w: &World, by: &Computer, file: u8, body: &str) {
    let (put, blob) = w.blob(file, body, &w.key);
    w.write(by, vec![put], vec![blob], |_| {});
}

fn revoke_second(w: &World) -> Entry {
    let revoke = Op::Folder(FolderOp::Revoke {
        device: w.second.id,
    });
    let last = w.entries(FOLDER).pop().unwrap();
    let revoke = w.control(&last, revoke, &w.first, &w.first, &[]);
    commit(&w.relay, &w.first, vec![revoke.clone()], None);
    revoke
}

/// Pulls from a relay that serves `page` past 1, the cursor, which must be refused with nothing
/// moved, and then from the honest one.
fn is_forked_and_loses_nothing(w: &World, by: &Computer, page: Vec<Entry>, honest: &[&str]) {
    let page = Page {
        entries: padded(page),
        more: true,
    };
    let lying = Lying(&w.relay, vec![(1, page)]);

    let pulled = pull_within(&by.state, &lying, &by.access, FOLDER, &by.keys, FEW);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
    assert_eq!(bodies(&by.sync(&w.relay).unwrap()), honest);
}

/// A relay keeps the signed entry of a commit it refused, and a later one took its place.
#[test]
fn an_entry_the_relay_refused_is_not_applied_in_the_place_of_the_real_one() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    let refused = unsent(&w, &w.entries(FOLDER)[0], &w.first, 1, "a refused draft");
    let sent = ["two", "three", "four", "five"];
    for (file, body) in (2..).zip(sent) {
        write_one(&w, &w.first, file, body);
    }
    // Seen to its end, and nothing of it applied.
    w.second.pull_log(&w.relay, FOLDER).unwrap();

    is_forked_and_loses_nothing(&w, &w.second, vec![refused], &sent);
}

/// A relay that serves such a batch and then says the log ends there, below what was seen.
#[test]
fn a_batch_after_which_the_log_ends_too_soon_is_not_applied() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    let refused = unsent(&w, &w.entries(FOLDER)[0], &w.first, 1, "a refused draft");
    for file in 2..=6 {
        write_one(&w, &w.first, file, "sent");
    }
    w.second.pull_log(&w.relay, FOLDER).unwrap();
    let cut = Page {
        entries: padded(vec![refused]),
        more: true,
    };
    let ended = Page {
        entries: Vec::new(),
        more: false,
    };
    let lying = Lying(&w.relay, vec![(1, cut), (4, ended)]);
    let by = &w.second;

    let pulled = pull_within(&by.state, &lying, &by.access, FOLDER, &by.keys, FEW);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
    assert_eq!(bodies(&by.sync(&w.relay).unwrap()).len(), 5);
}

/// Such an answer must not be asked for again and again.
#[test]
fn a_page_past_the_high_water_does_not_keep_a_pull_waiting() {
    let w = World::new();
    w.second.sync(&w.relay).unwrap();
    for file in 1..=6 {
        write_one(&w, &w.first, file, "sent");
    }
    w.second.pull_log(&w.relay, FOLDER).unwrap();
    let past = Page {
        entries: vec![made_up(&w.entries(FOLDER)[6], &w.first)],
        more: true,
    };
    let lying = Lying(&w.relay, vec![(4, past)]);
    let by = &w.second;

    let pulled = pull_within(&by.state, &lying, &by.access, FOLDER, &by.keys, FEW);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
}

/// The same on a log not read before: the batch and the log's end are two answers of one relay.
#[test]
fn a_first_batch_that_does_not_lead_to_the_logs_end_is_not_applied() {
    let w = World::new();
    w.second.pull_log(&w.relay, ORG).unwrap();
    let create = w.entries(FOLDER).remove(0);
    let refused = unsent(&w, &create, &w.first, 1, "a refused draft");
    write_one(&w, &w.first, 2, "two");
    // Two answers to one question: the batch, and then the whole log.
    struct Twice<'a>(&'a Relay, Mutex<Option<Vec<Entry>>>);
    impl Transport for Twice<'_> {
        fn send(&self, req: Request) -> Result<Response, Offline> {
            if req.path.ends_with("entries?after=0")
                && let Some(entries) = self.1.lock().unwrap().take()
            {
                let page = Page {
                    entries,
                    more: true,
                };
                return Ok(reply(200, page.to_bytes()));
            }
            self.0.send(req)
        }
    }
    let twice = Twice(&w.relay, Mutex::new(Some(padded(vec![create, refused]))));
    let by = &w.second;

    let pulled = pull_within(&by.state, &twice, &by.access, FOLDER, &by.keys, FEW);

    assert_eq!(pulled.unwrap_err(), SyncError::Forked);
    assert_eq!(bodies(&by.sync(&w.relay).unwrap()), ["two"]);
}

#[test]
fn a_removed_computers_entry_in_the_place_of_its_removal_is_not_applied() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    write_one(&w, &w.first, 1, "before");
    let before = w.entries(FOLDER).pop().unwrap();
    revoke_second(&w);
    write_one(&w, &w.first, 2, "later");
    write_one(&w, &w.first, 3, "last");
    w.first.pull_log(&w.relay, FOLDER).unwrap();
    let forged = unsent(&w, &before, &w.second, 9, "after its removal");

    let honest = ["before", "later", "last"];
    is_forked_and_loses_nothing(&w, &w.first, vec![before, forged], &honest);
}

/// The relay's list may lag behind the folder's, and takes an entry no reader does.
#[test]
fn an_entry_of_a_revoked_computer_is_not_kept_and_stops_no_push() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let revoke = revoke_second(&w);
    write_one(&w, &w.second, 1, "one more");
    w.first.sync(&w.relay).unwrap();
    let high = w.first.state.high_water(FOLDER).unwrap().unwrap();
    assert_eq!((high.seq, high.hash), (revoke.seq, revoke.hash()));
    // The key it held goes out of use with the next epoch.
    raise_alone(&w, FOLDER, 2);

    let pushed = w.first.push(&w.relay, &[put(2, "b.md", "two")]).unwrap();

    assert_eq!(pushed.seqs, [4, 5]);
    let high = w.first.state.high_water(FOLDER).unwrap().unwrap();
    assert_eq!((high.seq, high.hash), (w.head().seq, w.head().hash));
    // Now that a member's entry stands on it, it is read and said.
    let pulled = w.first.sync(&w.relay).unwrap();
    let skipped: Vec<_> = pulled.skipped.iter().map(|s| (s.seq, s.why)).collect();
    assert_eq!(skipped, [(3, SkipReason::AuthorRefused)]);
    assert_eq!(pulled.cursor, 5);
}

/// A reader stops at a batch that no member signed in, so what stood after it would be lost.
#[test]
fn a_push_onto_a_whole_batch_that_no_reader_takes_is_a_conflict() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    revoke_second(&w);
    for file in 1..=3 {
        write_one(&w, &w.second, file, "one more");
    }
    w.first.sync(&w.relay).unwrap();
    raise_alone(&w, FOLDER, 2);
    let by = &w.first;
    let change = [put(6, "f.md", "six")];
    let entries = w.entries(FOLDER);
    let junk = entries[2..].iter().map(|e| e.payload.len() + 32).sum();
    let within = |most| {
        push_within(
            &by.state,
            &w.relay,
            &by.access,
            FOLDER,
            &by.keys,
            &change,
            &|_| true,
            most,
        )
    };

    w.relay.sent.lock().unwrap().clear();
    let bytes = Most {
        bytes: junk,
        ..MOST
    };
    for most in [FEW, bytes] {
        assert_eq!(within(most).unwrap_err(), SyncError::Conflict);
    }
    let only_read = |(method, _): &(Method, String)| *method == Method::Get;
    assert!(w.relay.sent.lock().unwrap().iter().all(only_read));
    let room = Most {
        bytes: junk + 1,
        ..MOST
    };
    assert_eq!(within(room).unwrap().seqs, [6, 7]);
    // Every reader gets past them, wherever its batches start.
    for anew in [false, true] {
        if anew {
            by.state.forget_log(FOLDER).unwrap();
        }
        let pulls = in_batches(&w, by, room);
        assert_eq!(pulls.last().unwrap().cursor, 7);
    }
}

/// A stranger's entry after what this computer has just pushed and not applied yet.
#[test]
fn an_end_that_nobody_signed_does_not_stop_the_push_after_a_push() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    w.first.push(&w.relay, &[put(1, "a.md", "one")]).unwrap();
    let mine = w.entries(FOLDER).pop().unwrap();
    let junk = made_up(&mine, &Computer::new(42));
    let ends = [(1, vec![mine, junk.clone()]), (2, vec![junk])];
    let ends = ends.map(|(after, entries)| {
        let more = false;
        (after, Page { entries, more })
    });
    let by = &w.first;
    w.relay.sent.lock().unwrap().clear();

    let pushed = push(
        &by.state,
        &Lying(&w.relay, ends.into()),
        &by.access,
        FOLDER,
        &by.keys,
        &[put(2, "b.md", "two")],
        &|_| true,
    );

    // The honest relay has no such end, so it refuses the commit: this push got that far.
    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    let sent = w.relay.sent.lock().unwrap();
    let last = sent.last().unwrap();
    assert!(last.0 == Method::Post && last.1.ends_with("/entries"));
}

/// It is only let read the team log's list once another computer of an owner's confirms it.
#[test]
fn an_owners_computer_nobody_confirmed_does_not_ask_for_the_access_list() {
    let w = World::new();
    let by = &w.second;
    by.sync(&w.relay).unwrap();
    let pushed = push(&by.state, &w.relay, &by.access, ORG, &by.keys, &[], &|_| {
        true
    });
    assert!(pushed.unwrap().seqs.is_empty());
}

/// Else this computer would sign for a history that is not the one it has seen.
#[test]
fn a_push_is_not_chained_onto_an_end_that_does_not_follow_what_was_seen() {
    let w = World::new();
    write_one(&w, &w.first, 1, "one");
    w.first.sync(&w.relay).unwrap();
    let mut elsewhere = made_up(&w.entries(FOLDER)[1], &Computer::new(42));
    elsewhere.prev = [5; 32];
    let end = Page {
        entries: vec![elsewhere],
        more: false,
    };
    let lying = Lying(&w.relay, vec![(2, end)]);
    let by = &w.first;

    let change = [put(2, "b.md", "two")];
    let pushed = push(
        &by.state,
        &lying,
        &by.access,
        FOLDER,
        &by.keys,
        &change,
        &|_| true,
    );

    assert_eq!(pushed.unwrap_err(), SyncError::Forked);
}

#[test]
fn a_push_past_an_entry_a_member_wrote_since_the_pull_is_a_conflict() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    write_one(&w, &w.second, 1, "theirs");

    let pushed = w.first.push(&w.relay, &[put(2, "b.md", "two")]);

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert_eq!(w.entries(FOLDER).len(), 2);
    let sent = w.relay.sent.lock().unwrap();
    // The one blob is the test's own.
    let blobs = sent.iter().filter(|(_, path)| path.ends_with("/b"));
    assert_eq!(blobs.count(), 1);
}

/// Its own entries fill the bound, and what is past it may be a teammate's.
#[test]
fn a_push_that_could_not_read_all_that_is_unapplied_is_a_conflict() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    for file in 1..=4 {
        write_one(&w, &w.first, file, "mine");
    }
    write_one(&w, &w.second, 5, "theirs");
    // Read and not applied.
    w.first.pull_log(&w.relay, FOLDER).unwrap();
    let by = &w.first;
    let change = [put(6, "f.md", "six")];

    let pushed = push_within(
        &by.state,
        &w.relay,
        &by.access,
        FOLDER,
        &by.keys,
        &change,
        &|_| true,
        FEW,
    );

    assert_eq!(pushed.unwrap_err(), SyncError::Conflict);
    assert_eq!(w.entries(FOLDER).len(), 6);
}

/// Each entry is past half the bound, so a batch holds two.
#[test]
fn a_batch_is_held_to_its_bytes() {
    let w = World::new();
    for file in 1..=4 {
        write_one(&w, &w.first, file, &format!("note {file}"));
    }
    let bytes = w.entries(FOLDER)[1].payload.len() + 40;
    let most = Most { bytes, ..MOST };
    let by = &w.second;
    by.pull_log(&w.relay, ORG).unwrap();
    by.pull_log(&w.relay, FOLDER).unwrap();
    by.state.written(FOLDER, &[], Some(1)).unwrap();

    let pulled = pull_within(&by.state, &w.relay, &by.access, FOLDER, &by.keys, most).unwrap();

    assert_eq!(bodies(&pulled), ["note 1", "note 2"]);
    assert!(pulled.more);
}

/// Else a relay fills the room of a pull with what nobody asked for.
#[test]
fn a_blob_nobody_asked_for_takes_no_room() {
    /// Serves the first blob asked for and one large one of its own.
    struct Stuffing<'a>(&'a Relay);
    impl Transport for Stuffing<'_> {
        fn send(&self, req: Request) -> Result<Response, Offline> {
            let answer = self.0.send(req.clone())?;
            if !req.path.ends_with("/b/get") {
                return Ok(answer);
            }
            let mut got = Got::from_bytes(&answer.body).unwrap();
            got.blobs.truncate(1);
            got.blobs.push(vec![0; 1_000_000]);
            Ok(reply(200, got.to_bytes()))
        }
    }
    let w = World::new();
    write_one(&w, &w.first, 1, "one");
    write_one(&w, &w.first, 2, "two");
    let most = Most {
        bodies: 1_000_000,
        ..MOST
    };
    let by = &w.second;
    by.pull_log(&w.relay, ORG).unwrap();

    let relay = Stuffing(&w.relay);
    let pulled = pull_within(&by.state, &relay, &by.access, FOLDER, &by.keys, most).unwrap();

    assert_eq!(bodies(&pulled), ["one", "two"]);
    assert!(!pulled.more);
}

/// The epochs of the folder whose keys `by` can open.
fn epochs_of(w: &World, by: &Computer) -> Vec<u32> {
    let entries = w.entries(FOLDER);
    let read: Vec<(&Entry, Vec<u8>, Payload)> = entries
        .iter()
        .map(|e| {
            let payload = Payload::from_bytes(&e.payload).unwrap();
            (e, e.header_bytes(), payload)
        })
        .collect();
    let logged: Vec<brain_seal::Logged> = read
        .iter()
        .map(|(e, header, payload)| brain_seal::Logged {
            position: Position {
                org: e.org.0,
                log: e.log.0,
                seq: e.seq,
                prev: e.prev,
                epoch: e.epoch,
            },
            hash: e.hash(),
            author: e.author,
            header,
            payload,
        })
        .collect();
    let anchor = Anchor::Pinned(entries[0].hash());
    let keys = brain_seal::log_keys(&logged, &by.keys.seed, ORG.0, &anchor).unwrap();
    keys.into_iter().map(|(epoch, _)| epoch).collect()
}

/// The folder still lists it, so its place among the wraps is filled and never with its own. Told
/// or not, the owner's computer reads the team log before it gives the key.
#[test]
fn a_new_epochs_key_is_not_given_to_a_computer_the_team_let_go() {
    for told in [true, false] {
        let w = World::new();
        w.first.sync(&w.relay).unwrap();
        hostile::let_second_go(&w);
        if told {
            w.first.sync(&w.relay).unwrap();
        }
        raise_alone(&w, FOLDER, 2);

        // It begins the epoch, and seals nothing while the folder lists that computer.
        let pushed = w.first.push(&w.relay, &[put(1, "a.md", "one")]);

        assert_eq!(pushed.unwrap_err(), SyncError::Conflict, "told {told}");
        let epochs: Vec<u32> = w.entries(FOLDER).iter().map(|e| e.epoch).collect();
        assert_eq!(epochs, [1, 2]);
        assert_eq!(epochs_of(&w, &w.second), [1]);
        assert_eq!(epochs_of(&w, &w.kit), [1, 2]);
    }
}

/// The relay, but for one request it gets just before the first commit that comes.
struct Raced<'a>(&'a Relay, Mutex<Option<Request>>);

impl Transport for Raced<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        if req.method == Method::Post
            && req.path.ends_with("/entries")
            && let Some(sooner) = self.1.lock().unwrap().take()
        {
            assert_eq!(self.0.send(sooner)?.status, 200);
        }
        self.0.send(req)
    }
}

#[test]
fn a_commit_that_lost_a_race_is_a_conflict_and_records_nothing() {
    let w = World::new();
    w.first.sync(&w.relay).unwrap();
    let (first, change) = (&w.first, [put(1, "a.md", "one")]);
    let before = first.state.high_water(FOLDER).unwrap();
    let theirs = Commit {
        entries: vec![unsent(&w, &w.entries(FOLDER)[0], &w.second, 2, "two")],
        access: None,
    };
    let sooner = request(
        &w.second,
        FOLDER,
        "entries",
        Method::Post,
        theirs.to_bytes(),
    );
    let raced = Raced(&w.relay, Mutex::new(Some(sooner)));

    let late = push(
        &first.state,
        &raced,
        &first.access,
        FOLDER,
        &first.keys,
        &change,
        &|_| true,
    );

    assert_eq!(late.unwrap_err(), SyncError::Conflict);
    assert!(raced.1.lock().unwrap().is_none());
    assert_eq!(first.state.high_water(FOLDER).unwrap(), before);
    assert!(first.state.files(FOLDER).unwrap().is_empty());
    assert_eq!(bodies(&first.sync(&w.relay).unwrap()), ["two"]);
    first.push(&w.relay, &change).unwrap();
    assert_eq!(bodies(&w.second.sync(&w.relay).unwrap()), ["two", "one"]);
}
