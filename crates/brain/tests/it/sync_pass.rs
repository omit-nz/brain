//! `brain_sync::pass` for two computers that share a folder, against the relay run in process.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use brain_sync::pass::SyncPass;
use brain_sync::threads::{Passes, Unsent, Work};
use brain_sync::{Access, Keys, Offline, Transport};
use brain_wire::{Code, Method, Request, Response, Wire};
use sha2::{Digest, Sha256};

use crate::sync_log::{Computer, FOLDER, ORG, Relay, World};

/// What a test does in place of the relay, or before it, when a commit arrives.
type OnCommit<'a> = Box<dyn Fn() -> Option<Response> + Send + Sync + 'a>;

struct To<'a> {
    relay: &'a Relay,
    on_commit: Mutex<Option<OnCommit<'a>>>,
    commits: AtomicUsize,
}

impl Transport for To<'_> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        if req.method == Method::Post && req.path.ends_with("/entries") {
            self.commits.fetch_add(1, Ordering::SeqCst);
            if let Some(on) = self.on_commit.lock().unwrap().as_ref()
                && let Some(response) = on()
            {
                return Ok(response);
            }
        }
        self.relay.send(req)
    }
}

/// A computer's vault with the shared folder `team` in it.
struct Home<'a> {
    pass: SyncPass<To<'a>>,
    folder: PathBuf,
}

impl<'a> Home<'a> {
    fn new(computer: &Computer, relay: &'a Relay) -> Home<'a> {
        let vault = computer.dir().join("vault");
        fs::create_dir_all(vault.join("team")).unwrap();
        let vault = vault.canonicalize().unwrap();
        let folder = vault.join("team");
        computer.state.set_folder(FOLDER, &folder).unwrap();
        let keys = Keys::decode(&computer.keys.encode().unwrap()).unwrap();
        let access = Access {
            key: keys.seed.access(ORG.0),
            ticket: computer.access.ticket.clone(),
        };
        let pass = SyncPass {
            transport: To {
                relay,
                on_commit: Mutex::new(None),
                commits: AtomicUsize::new(0),
            },
            keys,
            access,
            db: computer.dir().join(brain_index::files::SYNC),
            vault,
            save: "0-inbox".into(),
            say: |said| eprintln!("{said}"),
        };
        Home { pass, folder }
    }

    fn run(&self, work: Work) -> Result<(), Unsent> {
        self.pass.run(&work, &AtomicBool::new(false))
    }

    fn write(&self, name: &str, body: &str) {
        fs::write(self.folder.join(name), body).unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.folder.join(name)).ok()
    }
}

fn full() -> Work {
    Work {
        full: true,
        ..Work::default()
    }
}

fn saved() -> Work {
    Work {
        saved: true,
        ..Work::default()
    }
}

#[test]
fn a_note_saved_on_one_computer_appears_on_the_other_and_so_does_its_edit() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let second = Home::new(&w.second, &w.relay);
    first.write("a.md", "one\n");

    first.run(full()).unwrap();
    second.run(full()).unwrap();
    assert_eq!(second.read("a.md").as_deref(), Some("one\n"));

    second.write("a.md", "two\n");
    second.run(saved()).unwrap();
    first.run(saved()).unwrap();
    assert_eq!(first.read("a.md").as_deref(), Some("two\n"));
}

#[test]
fn a_push_that_got_409_ends_with_the_teammates_entry_on_disk() {
    let w = World::new();
    let second = Home::new(&w.second, &w.relay);
    let beaten = AtomicBool::new(false);
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    second.run(full()).unwrap();
    first.write("mine.md", "mine\n");
    second.write("theirs.md", "theirs\n");

    *first.pass.transport.on_commit.lock().unwrap() = Some(Box::new(|| {
        if !beaten.swap(true, Ordering::SeqCst) {
            second.run(saved()).unwrap();
        }
        None
    }));
    first.run(saved()).unwrap();

    assert_eq!(first.read("theirs.md").as_deref(), Some("theirs\n"));
    assert_eq!(first.pass.transport.commits.load(Ordering::SeqCst), 2);
    second.run(saved()).unwrap();
    assert_eq!(second.read("mine.md").as_deref(), Some("mine\n"));
}

#[test]
fn a_folder_that_keeps_moving_is_tried_five_times_and_left_for_the_retry() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    *first.pass.transport.on_commit.lock().unwrap() = Some(Box::new(|| {
        Some(Response {
            status: 409,
            body: Code::Conflict.to_bytes(),
        })
    }));

    assert_eq!(first.run(saved()), Err(Unsent));
    assert_eq!(first.pass.transport.commits.load(Ordering::SeqCst), 5);
}

#[test]
fn a_sent_agent_write_loses_its_mark() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    let hash: [u8; 32] = Sha256::digest("one\n").into();
    w.first.state.record_agent_write("team/a.md", hash).unwrap();

    first.run(saved()).unwrap();

    assert!(!w.first.state.is_agent_write("team/a.md", hash).unwrap());
}

#[test]
fn a_pushed_head_of_another_log_reads_no_folder() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    w.relay.sent.lock().unwrap().clear();

    // A log the relay does not know: the pass asks for it, fails, and touches nothing else.
    let ran = first.run(Work {
        moved: [(brain_wire::Id([99; 16]), brain_wire::Head::default())].into(),
        ..Work::default()
    });
    assert_eq!(ran, Err(Unsent));

    let sent = w.relay.sent.lock().unwrap();
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|(_, path)| !path.contains(&FOLDER.hex())));
}

#[test]
fn a_pushed_team_head_runs_the_owner_pass() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    w.relay.sent.lock().unwrap().clear();

    first
        .run(Work {
            moved: [(ORG, brain_wire::Head::default())].into(),
            ..Work::default()
        })
        .unwrap();

    let sent = w.relay.sent.lock().unwrap();
    assert!(sent.iter().any(|(_, path)| path.contains(&FOLDER.hex())));
}

#[test]
fn a_pushed_head_applies_and_reads_no_unsettled_file() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let second = Home::new(&w.second, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.run(saved()).unwrap();

    // The second has read no team log yet, so the folder's first pull is held.
    second.write("half.md", "still being writ");
    second
        .run(Work {
            moved: [(FOLDER, brain_wire::Head::default())].into(),
            ..Work::default()
        })
        .unwrap();

    assert_eq!(second.read("a.md").as_deref(), Some("one\n"));
    assert_eq!(second.pass.transport.commits.load(Ordering::SeqCst), 0);
}

#[cfg(unix)]
#[test]
fn a_change_that_could_not_be_written_is_left_for_the_retry() {
    use std::os::unix::fs::PermissionsExt;

    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let second = Home::new(&w.second, &w.relay);
    first.run(full()).unwrap();
    second.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.run(saved()).unwrap();

    let mode = |m| fs::set_permissions(&second.folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let refused = second.run(full());
    mode(0o700);

    assert_eq!(refused, Err(Unsent));
    second.run(full()).unwrap();
    assert_eq!(second.read("a.md").as_deref(), Some("one\n"));
}

static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn a_file_the_relay_will_not_take_is_named() {
    let w = World::new();
    let mut first = Home::new(&w.first, &w.relay);
    first.pass.say = |said| SAID.lock().unwrap().push(said.into());
    first.run(full()).unwrap();
    first.write("big.md", &"much ".repeat(2000));
    w.relay.most_bytes.store(4000, Ordering::SeqCst);

    first.run(saved()).unwrap();

    let said = SAID.lock().unwrap().join("\n");
    assert!(said.contains("would not take big.md"), "{said}");
}

#[test]
fn sync_that_is_off_or_stopping_sends_nothing() {
    let w = World::new();
    let mut first = Home::new(&w.first, &w.relay);
    w.relay.sent.lock().unwrap().clear();

    let stopped = first.pass.run(&full(), &AtomicBool::new(true));
    assert_eq!(stopped, Err(Unsent));

    w.first.state.set_off(true).unwrap();
    first.run(full()).unwrap();
    w.first.state.set_off(false).unwrap();
    // As after leave, which moves `sync.db` aside: a pass must not make it again. The real one
    // stays, held open by this test, which Windows does not let go of.
    let left = w.first.dir().join("left.db");
    first.pass.db = left.clone();
    first.run(full()).unwrap();
    assert!(!left.exists());

    assert!(w.relay.sent.lock().unwrap().is_empty());
}
