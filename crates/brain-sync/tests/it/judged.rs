//! What the judge says by the time of a commit: `brain_sync::pass` for a computer that shares a
//! folder, with a relay that keeps what it is sent and checks none of it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use brain_platform::fs::dir_id;
use brain_seal::{ActorKind, MOST_CHANGES};
use brain_sync::folder::{Judged, OwnedJudge};
use brain_sync::log::MOST;
use brain_sync::pass::{SyncPass, Unsent, Work};
use brain_sync::team::{self, Party};
use brain_sync::{Access, Keys, Local, Offline, State, SyncError, Transport, VaultFolder, push};
use brain_wire::{
    AccessState, Blobs, Code, Commit, Entry, Got, Head, Id, Method, Page, Request, Response,
    Stored, Ticket, Want, Wire,
};
use ed25519_dalek::SigningKey;
use sha2::{Digest, Sha256};

use crate::support::at;

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Relay {
    requests: AtomicUsize,
    logs: Mutex<HashMap<String, Vec<Entry>>>,
    access: Mutex<HashMap<String, AccessState>>,
    blobs: Mutex<HashMap<[u8; 32], Vec<u8>>>,
    /// Run at the next upload of blobs: after a pass has judged and before it commits.
    at_upload: Mutex<Option<Hook>>,
    /// Run at the next download of blobs: after a pull has read its entries.
    at_download: Mutex<Option<Hook>>,
    /// An upload of blobs with a longer body is answered 413; 0 for none.
    most_bytes: AtomicUsize,
    /// The log, in hex, that no request reaches.
    down: Mutex<Option<String>>,
}

impl Relay {
    fn entries(&self) -> usize {
        self.logs.lock().unwrap().values().map(Vec::len).sum()
    }
}

struct To(Arc<Relay>);

impl Transport for To {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        self.0.requests.fetch_add(1, Ordering::SeqCst);
        let (_, at) = req.path.split_once("/l/").unwrap();
        let (log, what) = at.split_once('/').unwrap();
        if self.0.down.lock().unwrap().as_deref() == Some(log) {
            return Err(Offline);
        }
        let body = match (req.method, what) {
            (Method::Post, "b") => {
                if let Some(run) = self.0.at_upload.lock().unwrap().take() {
                    run();
                }
                let most = self.0.most_bytes.load(Ordering::SeqCst);
                if most != 0 && req.body.len() > most {
                    let body = Code::TooLarge.to_bytes();
                    return Ok(Response { status: 413, body });
                }
                let blobs = Blobs::from_bytes(&req.body).unwrap().blobs;
                let hashes = blobs.iter().map(|blob| Sha256::digest(blob).into());
                let hashes: Vec<[u8; 32]> = hashes.collect();
                let held = hashes.iter().copied().zip(blobs);
                self.0.blobs.lock().unwrap().extend(held);
                Stored { hashes }.to_bytes()
            }
            (Method::Post, "b/get") => {
                if let Some(run) = self.0.at_download.lock().unwrap().take() {
                    run();
                }
                let held = self.0.blobs.lock().unwrap();
                let wanted = Want::from_bytes(&req.body).unwrap().hashes;
                let blobs = wanted.iter().map(|hash| held[hash].clone()).collect();
                let omitted = Vec::new();
                Got { blobs, omitted }.to_bytes()
            }
            (Method::Post, "entries") => {
                let commit = Commit::from_bytes(&req.body).unwrap();
                let mut logs = self.0.logs.lock().unwrap();
                logs.entry(log.into()).or_default().extend(commit.entries);
                if let Some(write) = commit.access {
                    let state = AccessState {
                        version: write.replaces + 1,
                        epoch: write.epoch,
                        keys: write.keys,
                    };
                    self.0.access.lock().unwrap().insert(log.into(), state);
                }
                Vec::new()
            }
            (Method::Get, "access") => self.0.access.lock().unwrap()[log].to_bytes(),
            _ => {
                let after = what.strip_prefix("entries?after=").unwrap();
                let after: usize = after.parse().unwrap();
                let logs = self.0.logs.lock().unwrap();
                let held = logs.get(log).map_or(&[][..], Vec::as_slice);
                let entries = held.iter().skip(after).cloned().collect();
                let more = false;
                Page { entries, more }.to_bytes()
            }
        };
        Ok(Response { status: 200, body })
    }
}

/// A computer's vault with the shared folder `team` in it.
struct Home {
    pass: SyncPass<To>,
    folder: PathBuf,
    _dir: tempfile::TempDir,
}

impl Home {
    fn new(relay: &Arc<Relay>, keys: &Keys, ticket: &str) -> Home {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("vault/team")).unwrap();
        let vault = dir.path().join("vault").canonicalize().unwrap();
        let folder = vault.join("team");
        let keys = Keys::decode(&keys.encode().unwrap()).unwrap();
        let access = Access {
            key: keys.seed.access(keys.org.0),
            ticket: ticket.into(),
        };
        let pass = SyncPass {
            transport: To(Arc::clone(relay)),
            keys,
            access,
            db: dir.path().join("sync.db"),
            folder_id: dir_id(&vault).unwrap(),
            vault,
            vault_id: "v".into(),
            save: "0-inbox".into(),
            judge: Box::new(|_, _| Judged::Clear),
            most: MOST,
            say: |said| eprintln!("{said}"),
            said: Default::default(),
        };
        Home {
            pass,
            folder,
            _dir: dir,
        }
    }

    fn at(&self) -> VaultFolder<'_> {
        at(&self.pass.vault, "team")
    }

    fn state(&self) -> State {
        State::open(&self.pass.db).unwrap()
    }

    fn run(&self) -> Result<(), Unsent> {
        let work = Work {
            full: true,
            ..Work::default()
        };
        self.pass.run(&work, &AtomicBool::new(false))
    }

    fn write(&self, name: &str, body: &str) {
        fs::write(self.folder.join(name), body).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }

    fn files(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.folder).unwrap();
        let mut found: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        found
    }
}

/// A computer that shares `team` with its team, and a second with its keys and nothing else,
/// which gets what any other computer of the folder would.
fn world() -> (Arc<Relay>, Home, Home) {
    let relay = Arc::new(Relay::default());
    let ticket = Ticket {
        org: Id([9; 16]),
        not_after_ms: u64::MAX,
    };
    let ticket = ticket.sign(&SigningKey::from_bytes(&[1; 32]));
    let founding = team::found("https://relay.invalid", &ticket, "Desk", "Ana").unwrap();
    let keys = founding.keys();
    let first = Home::new(&relay, &keys, &ticket);
    let state = first.state();
    founding.commit(&first.pass.transport, &state).unwrap();
    let party = Party {
        transport: &first.pass.transport,
        state: &state,
        access: &first.pass.access,
        keys: &first.pass.keys,
    };
    let log = team::share(&party, first.at(), "plans", &[]).unwrap();
    let second = Home::new(&relay, &keys, &ticket);
    second.state().set_folder(log, second.at()).unwrap();
    (relay, first, second)
}

/// Clear of everything until blobs are uploaded, and from then on `Held` of the note `name`.
fn held_after_upload(relay: &Relay, name: &'static str) -> OwnedJudge {
    let uploaded = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&uploaded);
    *relay.at_upload.lock().unwrap() = Some(Box::new(move || seen.store(true, Ordering::SeqCst)));
    Box::new(
        move |path, _| match uploaded.load(Ordering::SeqCst) && path.ends_with(name) {
            true => Judged::Held,
            false => Judged::Clear,
        },
    )
}

fn hash(body: &str) -> [u8; 32] {
    Sha256::digest(body).into()
}

#[test]
fn a_note_held_by_the_time_of_the_commit_stays_and_the_others_go() {
    let (relay, mut first, second) = world();
    first.write("open.md", "open\n");
    first.write("private.md", "private\n");
    first.pass.judge = held_after_upload(&relay, "private.md");

    let ran = first.run();
    second.run().unwrap();
    assert_eq!(second.files(), ["open.md"]);
    assert_eq!(ran, Err(Unsent));

    first.run().unwrap();
    second.run().unwrap();
    assert_eq!(second.files(), ["open.md"]);
}

/// The new note has the name the moved one left, but for its case.
#[test]
fn a_move_held_by_the_time_of_the_commit_leaves_no_two_files_of_one_name() {
    let (relay, mut first, second) = world();
    first.write("a.md", "one\n");
    first.run().unwrap();
    second.run().unwrap();
    fs::rename(first.folder.join("a.md"), first.folder.join("b.md")).unwrap();
    first.write("A.md", "new\n");
    first.pass.judge = held_after_upload(&relay, "b.md");

    first.run().unwrap();
    second.run().unwrap();

    // The sender's own name for it: with the move left out alone the log would have held both.
    assert_eq!(first.files(), ["A (2).md", "b.md"]);
    assert_eq!(second.files(), ["A (2).md", "a.md"]);
    assert_eq!(second.read("A (2).md"), "new\n");
    assert_eq!(second.read("a.md"), "one\n");
}

#[test]
fn a_note_edited_during_the_upload_holds_back_no_other() {
    let (relay, mut first, second) = world();
    first.write("a.md", "one\n");
    first.write("b.md", "other\n");
    // As brain's judge: it has read what the disk holds now, and no other text.
    let vault = first.pass.vault.clone();
    first.pass.judge = Box::new(move |path, text| {
        let read = fs::read_to_string(vault.join(path)).is_ok_and(|held| hash(&held) == text);
        match read {
            true => Judged::Clear,
            false => Judged::NotYet,
        }
    });
    let note = first.folder.join("a.md");
    *relay.at_upload.lock().unwrap() = Some(Box::new(move || fs::write(note, "two\n").unwrap()));

    let ran = first.run();
    second.run().unwrap();
    assert_eq!(second.files(), ["b.md"]);
    assert_eq!(ran, Err(Unsent));

    first.run().unwrap();
    second.run().unwrap();
    assert_eq!(second.read("a.md"), "two\n");
}

/// Neither one held back nor one the relay would not take has been sent.
#[test]
fn a_note_of_an_agent_that_did_not_go_keeps_its_mark() {
    let (relay, mut first, _) = world();
    let big = "much ".repeat(20_000);
    let notes = [
        ("a.md", "one\n"),
        ("b.md", "two\n"),
        ("big.md", big.as_str()),
    ];
    let state = first.state();
    for (name, body) in notes {
        first.write(name, body);
        let path = format!("team/{name}");
        state.record_agent_write(&path, hash(body)).unwrap();
    }
    first.pass.judge = held_after_upload(&relay, "a.md");
    relay.most_bytes.store(20_000, Ordering::SeqCst);

    let ran = first.run();

    let marked = notes.map(|(name, body)| {
        let path = format!("team/{name}");
        state.is_agent_write(&path, hash(body)).unwrap()
    });
    assert_eq!(marked, [true, false, true]);
    assert_eq!(ran, Err(Unsent));
}

#[test]
fn a_delete_goes_with_no_leave_of_the_judge() {
    let (relay, mut first, second) = world();
    first.write("a.md", "one\n");
    first.write("b.md", "two\n");
    first.run().unwrap();
    second.run().unwrap();
    fs::remove_file(first.folder.join("a.md")).unwrap();
    first.write("c.md", "three\n");
    first.pass.judge = held_after_upload(&relay, "c.md");

    let ran = first.run();
    second.run().unwrap();

    assert_eq!(second.files(), ["b.md"]);
    assert_eq!(ran, Err(Unsent));
}

#[test]
fn an_edit_and_a_move_the_judge_still_clears_go() {
    let (relay, first, second) = world();
    first.write("a.md", "one\n");
    first.write("b.md", "two\n");
    first.run().unwrap();
    second.run().unwrap();
    first.write("a.md", "edited\n");
    fs::rename(first.folder.join("b.md"), first.folder.join("c.md")).unwrap();
    let before = relay.entries();

    first.run().unwrap();
    assert_eq!(relay.entries(), before + 1);
    second.run().unwrap();

    assert_eq!(second.files(), ["a.md", "c.md"]);
    assert_eq!(second.read("a.md"), "edited\n");
}

/// The paths are long, so that the entries of one push do not fit in one commit.
#[test]
fn a_long_push_asks_again_before_each_commit() {
    let (relay, first, _) = world();
    let state = first.state();
    let (log, _) = state.folders().unwrap().remove(0);
    let long = "a".repeat(2000);
    let changes: Vec<Local> = (0..1200u128)
        .map(|n| Local {
            file: Id(n.to_be_bytes()),
            base: None,
            path: format!("{n}{long}.md"),
            body: Some(b"x".to_vec()),
            moved: false,
            actor: ActorKind::Unrecorded,
        })
        .collect();
    let before = relay.entries();
    let asked = AtomicUsize::new(0);
    // Yes until a commit has landed.
    let may_go = |_| {
        asked.fetch_add(1, Ordering::SeqCst);
        relay.entries() == before
    };

    let pushed = push(
        &state,
        &first.pass.transport,
        &first.pass.access,
        log,
        &first.pass.keys,
        &changes,
        &may_go,
    )
    .unwrap();

    assert!(!pushed.seqs.is_empty());
    assert!(!pushed.held_back.is_empty());
    assert_eq!(relay.entries() - before, pushed.seqs.len());
    let sent = state.files(log).unwrap().len();
    assert_eq!(sent + pushed.held_back.len(), changes.len());
    // Each is asked for the commit it goes into, and those of the one entry that did not fit the
    // first commit are asked once more.
    assert!(asked.load(Ordering::SeqCst) <= changes.len() + MOST_CHANGES);
}

static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn the_only_note_held_back_makes_no_entry_and_says_nothing() {
    let (relay, mut first, _) = world();
    first.write("a.md", "one\n");
    first.pass.judge = held_after_upload(&relay, "a.md");
    first.pass.say = |said| SAID.lock().unwrap().push(said.into());
    let before = relay.entries();

    let ran = first.run();

    assert_eq!(relay.entries(), before);
    assert_eq!(*SAID.lock().unwrap(), Vec::<String>::new());
    assert_eq!(ran, Err(Unsent));
}

#[test]
fn a_stop_ends_the_judging() {
    let (_, mut first, _) = world();
    first.write("a.md", "one\n");
    first.write("b.md", "two\n");
    let stop = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(AtomicUsize::new(0));
    let (ends, counts) = (Arc::clone(&stop), Arc::clone(&asked));
    first.pass.judge = Box::new(move |_, _| {
        counts.fetch_add(1, Ordering::SeqCst);
        ends.store(true, Ordering::SeqCst);
        Judged::Clear
    });
    let work = Work {
        full: true,
        ..Work::default()
    };

    assert_eq!(first.pass.run(&work, &stop), Err(Unsent));

    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

static SAID_OFF: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A computer with three notes sent, then one edited, one moved and one deleted, and `run_at`
/// its `sync.db`, run while the edit is uploaded.
fn off_during_the_upload(run_at: impl FnOnce(PathBuf) + Send + 'static) -> (Arc<Relay>, Home) {
    let (relay, mut first, _) = world();
    for name in ["a.md", "b.md", "c.md"] {
        first.write(name, name);
    }
    first.run().unwrap();
    first.write("a.md", "edited\n");
    fs::rename(first.folder.join("b.md"), first.folder.join("d.md")).unwrap();
    fs::remove_file(first.folder.join("c.md")).unwrap();
    first.pass.say = |said| SAID_OFF.lock().unwrap().push(said.into());
    let db = first.pass.db.clone();
    *relay.at_upload.lock().unwrap() = Some(Box::new(move || run_at(db)));
    (relay, first)
}

/// Neither the edit, nor the move, nor the delete, and there is nothing to say of it.
fn none_of_it_goes(run_at: impl FnOnce(PathBuf) + Send + 'static) {
    let (relay, first) = off_during_the_upload(run_at);
    let before = relay.entries();

    assert_eq!(first.run(), Err(Unsent));

    assert!(
        relay.at_upload.lock().unwrap().is_none(),
        "nothing uploaded"
    );
    assert_eq!(relay.entries(), before);
    assert_eq!(*SAID_OFF.lock().unwrap(), Vec::<String>::new());
}

#[test]
fn sync_turned_off_by_another_process_during_an_upload_commits_nothing() {
    none_of_it_goes(|db| State::open(&db).unwrap().set_off(true).unwrap());
}

/// As after `leave`. Windows lets nobody remove the `sync.db` a pass holds open.
#[cfg(unix)]
#[test]
fn a_sync_db_gone_during_an_upload_commits_nothing() {
    none_of_it_goes(|db| fs::remove_file(db).unwrap());
}

/// Whether sync is on cannot be asked of a `sync.db` a newer brain has migrated.
#[test]
fn a_sync_db_that_cannot_be_asked_during_an_upload_commits_nothing() {
    none_of_it_goes(|db| {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations(namespace, id, applied_at) VALUES ('sync', '9999_later', '')",
            [],
        )
        .unwrap();
    });
}

/// What the run above does with sync left on, so that it is the `off` that holds it all back.
#[test]
fn a_move_a_delete_and_an_edit_go_in_one_entry_after_an_upload() {
    let (relay, first) = off_during_the_upload(|_| {});
    let before = relay.entries();

    first.run().unwrap();

    assert_eq!(relay.entries(), before + 1);
}

/// `end`, run as the last of a folder's files comes down, of the pass's stop and its `sync.db`.
fn ended_during_the_download(end: impl FnOnce(&AtomicBool, PathBuf) + Send + 'static) {
    let (relay, first, second) = world();
    first.write("a.md", "one\n");
    first.run().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (ends, db) = (Arc::clone(&stop), second.pass.db.clone());
    *relay.at_download.lock().unwrap() = Some(Box::new(move || end(&ends, db)));
    let work = Work {
        full: true,
        ..Work::default()
    };

    assert_eq!(second.pass.run(&work, &stop), Err(Unsent));

    assert!(
        relay.at_download.lock().unwrap().is_none(),
        "nothing downloaded"
    );
    assert_eq!(second.files(), Vec::<String>::new());
    let state = second.state();
    let (log, _) = state.folders().unwrap().remove(0);
    assert!(state.files(log).unwrap().is_empty());
    assert_eq!(state.cursor(log).unwrap(), 0);
    // Left for the next pass.
    state.set_off(false).unwrap();
    second.run().unwrap();
    assert_eq!(second.read("a.md"), "one\n");
}

#[test]
fn a_pass_told_to_end_writes_nothing_it_has_just_brought() {
    ended_during_the_download(|stop, _| stop.store(true, Ordering::SeqCst));
}

#[test]
fn a_pass_of_sync_turned_off_writes_nothing_it_has_just_brought() {
    ended_during_the_download(|_, db| State::open(&db).unwrap().set_off(true).unwrap());
}

/// The rows of another vault, one at the same path among them, are no folder of this one.
#[test]
fn a_pass_runs_the_folders_of_its_own_vault_alone() {
    let (relay, mut first, _) = world();
    first.write("a.md", "one\n");
    first.pass.vault_id = "w".into();
    let before = relay.entries();

    first.run().unwrap();

    assert_eq!(relay.entries(), before);
}

#[test]
fn a_vault_that_moved_is_synced_from_where_it_is_now() {
    let (_, mut first, second) = world();
    let moved = first.pass.vault.with_file_name("moved");
    fs::rename(&first.pass.vault, &moved).unwrap();
    first.pass.vault = moved.clone();
    fs::write(moved.join("team/a.md"), "one\n").unwrap();

    first.run().unwrap();
    second.run().unwrap();

    assert_eq!(second.read("a.md"), "one\n");
}

#[test]
fn a_folder_that_is_the_whole_vault_is_sent_and_written() {
    let (_, first, second) = world();
    for computer in [&first, &second] {
        let state = computer.state();
        let (log, _) = state.folders().unwrap().remove(0);
        let whole = at(&computer.pass.vault, "");
        state.set_folder(log, whole).unwrap();
    }
    fs::write(first.pass.vault.join("a.md"), "one\n").unwrap();

    first.run().unwrap();
    second.run().unwrap();

    let written = fs::read_to_string(second.pass.vault.join("a.md")).unwrap();
    assert_eq!(written, "one\n");
}

#[test]
fn a_folder_taken_in_one_vault_is_not_taken_again_in_another() {
    let (_, first, second) = world();
    first.run().unwrap();
    second.run().unwrap();
    let state = second.state();
    let (log, _) = state.folders().unwrap().remove(0);
    // The very folder again is the same yes.
    team::accept(&state, &second.pass.keys, log, second.at()).unwrap();

    let other = VaultFolder {
        vault: "w",
        ..second.at()
    };
    let taken = team::accept(&state, &second.pass.keys, log, other);
    assert_eq!(taken, Err(SyncError::Refused(409)));

    let beside = at(&second.pass.vault, "beside");
    let taken = team::accept(&state, &second.pass.keys, log, beside);
    assert_eq!(taken, Err(SyncError::Refused(409)));

    let party = Party {
        transport: &second.pass.transport,
        state: &state,
        access: &second.pass.access,
        keys: &second.pass.keys,
    };
    let more = VaultFolder {
        path: Path::new("more"),
        ..other
    };
    let taken = team::share(&party, more, "more", &[]);
    assert_eq!(taken, Err(SyncError::Refused(409)));
}

/// The vault of `home` renamed away, which leaves nothing at its path.
fn rename_away(vault: &Path) {
    fs::rename(vault, vault.with_file_name("away")).unwrap();
}

/// Another folder put at the path of `vault`, with a note in a folder of the shared one's name.
fn put_another_at(vault: &Path) {
    rename_away(vault);
    fs::create_dir_all(vault.join("team")).unwrap();
    fs::write(vault.join("team/other.md"), "of another folder\n").unwrap();
}

#[test]
fn another_folder_at_the_vaults_path_is_sent_nothing_of_and_written_nothing() {
    let (relay, first, second) = world();
    first.write("a.md", "one\n");
    first.run().unwrap();
    second.run().unwrap();
    second.write("b.md", "two\n");
    second.run().unwrap();
    put_another_at(&first.pass.vault);
    let (entries, requests) = (relay.entries(), relay.requests.load(Ordering::SeqCst));

    assert_eq!(first.run(), Err(Unsent));

    assert_eq!(relay.entries(), entries, "a put or a delete went");
    assert_eq!(relay.requests.load(Ordering::SeqCst), requests);
    assert_eq!(first.files(), ["other.md"]);
}

/// Away is not another folder: the team log is still read, as before.
#[test]
fn a_vault_that_is_away_is_not_another_folder() {
    let (relay, first, _) = world();
    first.run().unwrap();
    rename_away(&first.pass.vault);
    let requests = relay.requests.load(Ordering::SeqCst);

    assert_eq!(first.run(), Err(Unsent));

    assert!(relay.requests.load(Ordering::SeqCst) > requests);
}

thread_local! {
    static SWAP: Cell<Option<PathBuf>> = const { Cell::new(None) };
}

/// The pull is applied by the time there is a second version to tell of, and nothing is read yet.
#[test]
fn a_folder_put_there_while_a_pull_is_applied_is_not_read() {
    let (_, first, mut second) = world();
    first.write("a.md", "one\n");
    first.run().unwrap();
    second.run().unwrap();
    second.write("a.md", "three\n");
    first.write("a.md", "two\n");
    first.run().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let judged = Arc::clone(&asked);
    second.pass.judge = Box::new(move |path, _| {
        judged.lock().unwrap().push(path.to_path_buf());
        Judged::Clear
    });
    SWAP.set(Some(second.pass.vault.clone()));
    second.pass.say = |_| {
        if let Some(vault) = SWAP.take() {
            put_another_at(&vault);
        }
    };

    assert_eq!(second.run(), Err(Unsent));

    assert!(
        second.pass.vault.join("team/other.md").exists(),
        "not swapped"
    );
    assert_eq!(*asked.lock().unwrap(), Vec::<PathBuf>::new());
}

thread_local! {
    static SAID_HERE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Collects what `home` says on this thread.
fn collected(home: &mut Home) {
    home.pass.say = |said| SAID_HERE.with_borrow_mut(|all| all.push(said.into()));
}

fn judging(home: &mut Home, as_: Judged) {
    home.pass.judge = Box::new(move |_, _| as_);
}

#[test]
fn a_failure_is_said_once_until_a_pass_goes_through() {
    let (_, mut first, _) = world();
    collected(&mut first);
    first.write("a.md", "one\n");
    judging(&mut first, Judged::NotYet);
    let said = || SAID_HERE.with_borrow(Vec::len);

    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(said(), 1);

    judging(&mut first, Judged::Clear);
    first.run().unwrap();
    judging(&mut first, Judged::NotYet);
    first.write("b.md", "two\n");
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(said(), 2);
}

#[test]
fn a_sync_db_that_cannot_be_opened_is_said_once() {
    let (_, mut first, _) = world();
    collected(&mut first);
    for file in ["sync.db", "sync.db-wal", "sync.db-shm"] {
        let _ = fs::remove_file(first.pass.db.with_file_name(file));
    }
    fs::write(&first.pass.db, "not a database").unwrap();

    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(first.run(), Err(Unsent));

    assert_eq!(SAID_HERE.with_borrow(Vec::len), 1);
}

/// As after `leave`.
#[test]
fn a_pass_of_a_team_left_makes_no_sync_db() {
    let (_, first, _) = world();
    fs::remove_file(&first.pass.db).unwrap();

    first.run().unwrap();

    assert!(!first.pass.db.exists());
}

/// The team's log, as `world` founds it.
const TEAM: Id = Id([9; 16]);

/// A full or a saved pass, or one that only heard of new heads.
fn run(home: &Home, work: Work) -> Result<(), Unsent> {
    home.pass.run(&work, &AtomicBool::new(false))
}

fn saved() -> Work {
    Work {
        saved: true,
        ..Work::default()
    }
}

fn moved(logs: &[Id]) -> Work {
    Work {
        moved: logs.iter().map(|log| (*log, Head::default())).collect(),
        ..Work::default()
    }
}

fn said() -> Vec<String> {
    SAID_HERE.with_borrow(Vec::clone)
}

#[test]
fn a_failure_outlives_a_pass_that_never_tried_its_folder() {
    let (_, mut first, _) = world();
    collected(&mut first);
    let (log, _) = first.state().folders_of("v").unwrap().remove(0);
    first.write("a.md", "one\n");
    judging(&mut first, Judged::NotYet);
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(said().len(), 1);

    // A head of another log, then one of its own, which reads none of the folder's files.
    run(&first, moved(&[Id([5; 16])])).unwrap();
    run(&first, moved(&[log])).unwrap();
    assert_eq!(run(&first, saved()), Err(Unsent));

    assert_eq!(said().len(), 1, "{:?}", said());
}

#[test]
fn a_folders_failure_is_forgotten_when_that_folder_goes_through_and_no_other() {
    let (_, mut first, _) = world();
    collected(&mut first);
    let more = first.pass.vault.join("more");
    fs::create_dir(&more).unwrap();
    let state = first.state();
    let party = Party {
        transport: &first.pass.transport,
        state: &state,
        access: &first.pass.access,
        keys: &first.pass.keys,
    };
    team::share(&party, at(&first.pass.vault, "more"), "more", &[]).unwrap();
    let clear = Arc::new(AtomicBool::new(false));
    let of_more = Arc::clone(&clear);
    first.pass.judge =
        Box::new(
            move |path, _| match path.starts_with("more") && of_more.load(Ordering::SeqCst) {
                true => Judged::Clear,
                false => Judged::NotYet,
            },
        );
    first.write("a.md", "one\n");
    fs::write(more.join("b.md"), "two\n").unwrap();
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(said().len(), 2, "{:?}", said());

    clear.store(true, Ordering::SeqCst);
    assert_eq!(first.run(), Err(Unsent));
    clear.store(false, Ordering::SeqCst);
    fs::write(more.join("c.md"), "three\n").unwrap();
    assert_eq!(first.run(), Err(Unsent));

    let said = said();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[2].contains("more"), "{said:?}");
}

#[test]
fn the_teams_failure_is_forgotten_only_when_the_team_goes_through() {
    let (relay, mut first, _) = world();
    collected(&mut first);
    let down = |log: Option<Id>| *relay.down.lock().unwrap() = log.map(|log| log.hex());
    down(Some(TEAM));
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(first.run(), Err(Unsent));
    // The folder goes through, and the team log is not asked for.
    run(&first, saved()).unwrap();
    assert_eq!(first.run(), Err(Unsent));
    assert_eq!(said().len(), 1, "{:?}", said());

    down(None);
    first.run().unwrap();
    down(Some(TEAM));
    assert_eq!(first.run(), Err(Unsent));

    assert_eq!(said().len(), 2, "{:?}", said());
}

/// The team log is read before a pushed log with no folder is, and both are the team's.
#[test]
fn a_pushed_log_that_cannot_be_read_is_said_once_beside_a_team_log_that_can() {
    let (relay, mut first, _) = world();
    collected(&mut first);
    let other = Id([5; 16]);
    *relay.down.lock().unwrap() = Some(other.hex());
    let work = || Work {
        team: true,
        ..moved(&[other])
    };

    assert_eq!(run(&first, work()), Err(Unsent));
    assert_eq!(run(&first, work()), Err(Unsent));

    assert_eq!(said().len(), 1, "{:?}", said());
}

#[test]
fn a_sync_db_that_breaks_again_is_said_again() {
    let (_, mut first, _) = world();
    collected(&mut first);
    let db = first.pass.db.clone();
    let aside = db.with_extension("aside");
    let broken = || {
        fs::rename(&db, &aside).unwrap();
        fs::write(&db, "not a database").unwrap();
        assert_eq!(first.run(), Err(Unsent));
        fs::rename(&aside, &db).unwrap();
    };

    broken();
    first.run().unwrap();
    broken();

    assert_eq!(said().len(), 2, "{:?}", said());
}

const OTHER_MARK: &str = "id = \"00000000-0000-7000-8000-000000000000\"\nmade = false\n";

/// The folder's identity is the same here, as it is for another disk on a system that gives none.
#[test]
fn a_mark_that_does_not_name_the_vault_ends_the_pass() {
    let (relay, first, _) = world();
    first.run().unwrap();
    first.write("a.md", "one\n");
    for mark in [OTHER_MARK, "not a mark"] {
        fs::write(first.pass.vault.join(".brain"), mark).unwrap();
        let requests = relay.requests.load(Ordering::SeqCst);

        assert_eq!(first.run(), Err(Unsent), "{mark}");

        assert_eq!(relay.requests.load(Ordering::SeqCst), requests, "{mark}");
    }
}

#[test]
fn a_mark_that_names_the_vault_ends_nothing() {
    let (relay, mut first, _) = world();
    first.pass.vault_id = "00000000-0000-7000-8000-000000000000".into();
    fs::write(first.pass.vault.join(".brain"), OTHER_MARK).unwrap();
    let requests = relay.requests.load(Ordering::SeqCst);

    first.run().unwrap();

    assert!(relay.requests.load(Ordering::SeqCst) > requests);
}
