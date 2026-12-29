//! `brain_sync::pass` for two computers that share a folder, against the relay run in process.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use brain_platform::fs::dir_id;
use brain_sync::folder::Judged;
use brain_sync::log::MOST;
use brain_sync::pass::{SyncPass, Unsent, Work};
use brain_sync::{Access, Keys, Offline, Transport, VaultFolder};
use brain_wire::{Code, Method, Request, Response, Wire};
use sha2::{Digest, Sha256};

use crate::sync_log::{Computer, FOLDER, ORG, Relay, World, put};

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
        let at = VaultFolder {
            vault: "v",
            root: &vault,
            path: Path::new("team"),
        };
        computer.state.set_folder(FOLDER, at).unwrap();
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
            folder_id: dir_id(&vault).unwrap(),
            vault,
            vault_id: "v".into(),
            save: "0-inbox".into(),
            judge: Box::new(|_, _| Judged::Clear),
            most: MOST,
            say: |said| eprintln!("{said}"),
            said: Default::default(),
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

#[test]
fn a_note_the_index_has_not_read_is_left_for_the_retry() {
    let w = World::new();
    let mut first = Home::new(&w.first, &w.relay);
    let second = Home::new(&w.second, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.write("new.md", "new\n");
    first.pass.judge = Box::new(|path, _| match path.ends_with("new.md") {
        true => Judged::NotYet,
        false => Judged::Clear,
    });
    assert_eq!(first.run(saved()), Err(Unsent));
    second.run(full()).unwrap();
    assert_eq!(second.read("a.md").as_deref(), Some("one\n"));
    assert_eq!(second.read("new.md"), None);

    // One a filter holds is not sent either, and there is nothing to try again.
    first.pass.judge = Box::new(|_, _| Judged::Held);
    first.run(saved()).unwrap();
    first.pass.judge = Box::new(|_, _| Judged::Clear);
    first.run(saved()).unwrap();
    second.run(saved()).unwrap();
    assert_eq!(second.read("new.md").as_deref(), Some("new\n"));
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

/// A save folder is config, so two computers may differ. The one that leaves a teammate's newer
/// text out never writes its older one over it, after a rename it has sent too.
#[test]
fn a_version_one_computer_leaves_out_is_not_written_over() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let mut second = Home::new(&w.second, &w.relay);
    first.run(full()).unwrap();
    fs::create_dir(first.folder.join("kept")).unwrap();
    first.write("kept/a.md", "one\n");
    first.run(saved()).unwrap();
    second.run(full()).unwrap();
    second.pass.save = "team/kept".into();
    first.write("kept/a.md", "two\n");
    first.run(saved()).unwrap();
    second.run(saved()).unwrap();
    assert_eq!(second.read("kept/a.md").as_deref(), Some("one\n"));

    fs::rename(second.folder.join("kept/a.md"), second.folder.join("b.md")).unwrap();
    second.run(saved()).unwrap();
    second.write("b.md", "mine\n");
    second.run(saved()).unwrap();
    first.run(saved()).unwrap();

    assert_eq!(first.read("b.md").as_deref(), Some("two\n"));
    assert_eq!(first.read("b (2).md").as_deref(), Some("mine\n"));
}

/// A pull stops at `Most::bodies`, so this log takes more than one.
#[test]
fn a_long_log_is_read_to_its_end_in_one_pass() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let mut second = Home::new(&w.second, &w.relay);
    second.pass.most.bodies = 1;
    first.run(full()).unwrap();
    // Each too large to come in one reply with the next.
    let much = "a".repeat(900_000);
    let names: Vec<_> = (100..103).map(|n| (n, format!("big{n}.md"))).collect();
    for (n, name) in &names {
        let one = [put(*n, name, &format!("{n}{much}"))];
        w.first.push(&w.relay, &one).unwrap();
    }

    second.run(full()).unwrap();

    for (n, name) in &names {
        let held = second.read(name).unwrap();
        assert!(held == format!("{n}{much}"), "{name}");
    }
}

#[test]
fn a_folder_the_relay_refuses_has_the_team_log_read_again() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    w.relay.sent.lock().unwrap().clear();
    w.relay.next.store(403, Ordering::SeqCst);

    assert_eq!(first.run(saved()), Err(Unsent));

    let sent = w.relay.sent.lock().unwrap();
    let team = format!("/l/{}/", ORG.hex());
    assert!(sent.iter().any(|(_, path)| path.contains(&team)));
}

#[test]
fn a_pushed_head_of_a_log_with_no_folder_has_it_read() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    w.first.state.forget_folder(FOLDER).unwrap();

    first
        .run(Work {
            moved: [(FOLDER, brain_wire::Head::default())].into(),
            ..Work::default()
        })
        .unwrap();

    assert!(!w.first.state.control(FOLDER).unwrap().is_empty());
}

/// What a pass says of a folder that was found emptied.
const EMPTIED: &str =
    "the folder holds none of its notes, and nothing is read or sent until a note is in it again";

fn times_emptied(said: &Mutex<Vec<String>>) -> usize {
    let said = said.lock().unwrap();
    said.iter().filter(|line| line.contains(EMPTIED)).count()
}

static TAKEN_AWAY: Mutex<Option<PathBuf>> = Mutex::new(None);
static SAID_AWAY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Away before anything is written, and away once it has been: neither is a failure to retry.
#[test]
fn a_folder_that_is_away_fails_no_pass() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let mut second = Home::new(&w.second, &w.relay);
    second.pass.say = |said| {
        SAID_AWAY.lock().unwrap().push(said.into());
        if let Some(folder) = TAKEN_AWAY.lock().unwrap().take() {
            fs::rename(&folder, folder.with_extension("gone")).unwrap();
        }
    };
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.run(saved()).unwrap();
    second.run(full()).unwrap();
    first.write("a.md", "theirs\n");
    first.run(saved()).unwrap();
    second.write("a.md", "mine\n");
    *TAKEN_AWAY.lock().unwrap() = Some(second.folder.clone());

    // The conflict is said between the write and the read, and the folder goes then.
    second.run(saved()).unwrap();
    assert!(!second.folder.exists());

    second.run(saved()).unwrap();
    // A link left where the folder was is not the folder.
    #[cfg(unix)]
    {
        let gone = second.folder.with_extension("gone");
        std::os::unix::fs::symlink(gone, &second.folder).unwrap();
        second.run(saved()).unwrap();
    }
    assert_eq!(times_emptied(&SAID_AWAY), 0);
}

static SAID_AT_APPLY: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[test]
fn an_emptied_folder_is_said_once_a_pass_and_fails_none() {
    let w = World::new();
    let mut first = Home::new(&w.first, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.write("b.md", "two\n");
    first.run(saved()).unwrap();
    fs::remove_file(first.folder.join("a.md")).unwrap();
    fs::remove_file(first.folder.join("b.md")).unwrap();
    first.pass.say = |said| SAID_AT_APPLY.lock().unwrap().push(said.into());

    for pass in 1..=2 {
        first.run(saved()).unwrap();
        assert_eq!(times_emptied(&SAID_AT_APPLY), pass);
    }
    assert_eq!(first.pass.transport.commits.load(Ordering::SeqCst), 1);
}

static TO_EMPTY: Mutex<Option<PathBuf>> = Mutex::new(None);
static SAID_AT_READ: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Emptied once the pull is written and before the folder is read.
#[test]
fn a_folder_emptied_under_a_pass_is_said() {
    let w = World::new();
    let first = Home::new(&w.first, &w.relay);
    let mut second = Home::new(&w.second, &w.relay);
    second.pass.say = |said| {
        SAID_AT_READ.lock().unwrap().push(said.into());
        if let Some(folder) = TO_EMPTY.lock().unwrap().take() {
            for entry in fs::read_dir(folder).unwrap() {
                fs::remove_file(entry.unwrap().path()).unwrap();
            }
        }
    };
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.write("b.md", "two\n");
    first.run(saved()).unwrap();
    second.run(full()).unwrap();
    first.write("a.md", "theirs\n");
    first.run(saved()).unwrap();
    second.write("a.md", "mine\n");
    *TO_EMPTY.lock().unwrap() = Some(second.folder.clone());

    // The conflict is said between the write and the read, and the folder is emptied then.
    second.run(saved()).unwrap();

    assert_eq!(times_emptied(&SAID_AT_READ), 1);
}

/// The push of the delete meets the teammate's rename, and the next one carries it all the same.
#[test]
fn a_delete_beside_a_teammates_rename_reaches_every_computer() {
    let w = World::new();
    let renamed = AtomicBool::new(false);
    let first = Home::new(&w.first, &w.relay);
    let second = Home::new(&w.second, &w.relay);
    first.run(full()).unwrap();
    first.write("a.md", "one\n");
    first.run(saved()).unwrap();
    second.run(full()).unwrap();
    fs::remove_file(second.folder.join("a.md")).unwrap();
    *second.pass.transport.on_commit.lock().unwrap() = Some(Box::new(|| {
        if !renamed.swap(true, Ordering::SeqCst) {
            fs::rename(first.folder.join("a.md"), first.folder.join("b.md")).unwrap();
            first.run(saved()).unwrap();
        }
        None
    }));

    second.run(saved()).unwrap();
    first.run(saved()).unwrap();

    assert_eq!((first.read("a.md"), first.read("b.md")), (None, None));
    assert_eq!((second.read("a.md"), second.read("b.md")), (None, None));
    let archived = first.pass.vault.join("_archive/team/b.md");
    assert_eq!(fs::read_to_string(archived).unwrap(), "one\n");
}
