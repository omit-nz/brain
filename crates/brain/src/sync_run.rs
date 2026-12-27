//! The daemon's side of team sync: the socket its threads hold, and starting, feeding and ending
//! them as what this computer holds of its team says. Nothing here waits for a pass but a daemon
//! that is ending.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use brain_index::files;
use brain_index::store::Store;
use brain_platform::dirs::Dirs;
use brain_sync::log::MOST;
use brain_sync::pass::SyncPass;
use brain_sync::threads::{Link, Threads, Waiters};
use brain_sync::{Access, Keys, Offline, Pushes, State};
use brain_wire::{Id, Prove};
use sha2::{Digest, Sha256};

use crate::out::terminal;
use crate::sync::Net;
use crate::sync_http::{Https, Socket};
use crate::sync_judge;

/// A socket that stayed up this long starts the backoff over.
const STEADY: Duration = Duration::from_secs(60);
/// How long after a failed start, or a look that found nothing to run, the next one is made, on a
/// wake the daemon makes anyway.
const AGAIN: Duration = Duration::from_secs(60);
/// The most a daemon that is ending waits for a pass under way.
const STOP_WAIT: Duration = Duration::from_secs(2);

struct RelaySocket {
    relay: String,
    org: Id,
    access: Access,
    since: Mutex<Option<Instant>>,
}

impl Link for RelaySocket {
    fn connect(&self) -> Result<Arc<dyn Pushes>, Offline> {
        let socket = Socket::connect(&self.relay, self.org, &self.access)?;
        *self.since.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        Ok(Arc::new(socket))
    }

    fn prove(&self, challenge: [u8; 32]) -> Prove {
        Prove::sign(&self.access.key, challenge)
    }

    fn steady(&self) -> bool {
        let since = self.since.lock().unwrap_or_else(PoisonError::into_inner);
        since.is_some_and(|at| at.elapsed() >= STEADY)
    }
}

/// A hash of what the running threads were started with.
type Stamp = [u8; 32];

/// When `sync.db` and its log were written; None where there is no `sync.db`.
type Written = Option<[Option<SystemTime>; 2]>;

fn written(db: &Path) -> Written {
    let at = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    db.exists()
        .then(|| [at(db), at(&db.with_extension("db-wal"))])
}

/// What is running, if this computer has anything to sync.
#[derive(Default)]
pub struct Running {
    held: Option<(Stamp, Threads)>,
    /// Told to end and not yet seen to have: nothing is started beside it.
    ending: Option<Threads>,
    /// As of the last look.
    seen: Written,
    again: Option<Instant>,
    said: Option<String>,
}

impl Running {
    /// Called on the daemon's own wakes: it only looks at files until `sync.db` changes.
    pub fn turn(&mut self, dirs: &Dirs, vault: &Path) {
        let said = self.look(
            written(&dirs.data.join(files::SYNC)),
            Instant::now(),
            || read(dirs, vault, &Net::of(dirs)),
            |setup| start(dirs, vault, setup),
        );
        if let Some(said) = said {
            say(&said);
        }
    }

    /// Starts, ends or restarts as `read` says, which is asked only once `sync.db` has been
    /// written, or a restart or a failed try is due. `read` gives None where nothing is to run.
    /// Returns a failure to be said, the first time it is met.
    fn look<S>(
        &mut self,
        at: Written,
        now: Instant,
        read: impl FnOnce() -> Result<Option<(Stamp, S)>>,
        start: impl FnOnce(S) -> Result<Threads>,
    ) -> Option<String> {
        if self.ending.as_ref().is_some_and(|ending| !ending.ended()) {
            return None;
        }
        self.ending = None;
        if at.is_none() {
            self.end();
            return None;
        }
        if std::mem::replace(&mut self.seen, at) == at && self.again.is_none_or(|due| now < due) {
            return None;
        }
        self.again = None;
        let done = read().and_then(|wanted| {
            let Some((stamp, setup)) = wanted else {
                self.end();
                // Keys are saved after `sync.db` is last written when a team is made or joined.
                self.again = Some(now + AGAIN);
                return Ok(());
            };
            match &self.held {
                Some((held, _)) if *held == stamp => {}
                // What is to run now starts once these have ended.
                Some(_) => self.end(),
                None => self.held = Some((stamp, start(setup)?)),
            }
            Ok(())
        });
        let Err(e) = done else {
            self.said = None;
            return None;
        };
        self.again = Some(now + AGAIN);
        let said = format!("sync did not start: {e:#}");
        if self.said.as_ref() == Some(&said) {
            return None;
        }
        self.said = Some(said.clone());
        Some(said)
    }

    /// A note was saved, moved or removed, or the index has read what changed.
    pub fn saved(&self) {
        if let Some((_, threads)) = &self.held {
            threads.saved();
        }
    }

    /// Tells the threads to end, which takes no time, and keeps them until they have. Off, a
    /// restart, another vault and a daemon that is ending all go through here.
    pub fn end(&mut self) {
        if let Some((_, threads)) = self.held.take() {
            threads.end();
            self.ending = Some(threads);
            self.seen = None;
        }
    }
}

impl Drop for Running {
    /// The daemon is ending.
    fn drop(&mut self) {
        self.end();
        // Not waited out past that: every write of a pass is made to survive a death at any point.
        if let Some(threads) = &self.ending {
            threads.ended_within(STOP_WAIT);
        }
    }
}

struct Setup {
    keys: Keys,
    ticket: String,
    vault_id: String,
    save: PathBuf,
}

/// None for a computer in no team, or with sync off.
fn read(dirs: &Dirs, vault: &Path, net: &Net) -> Result<Option<(Stamp, Setup)>> {
    let state = State::open(&dirs.data.join(files::SYNC))?;
    if state.is_off()? {
        return Ok(None);
    }
    let Some(keys) = net.keys()? else {
        return Ok(None);
    };
    let ticket = net.access(&keys)?.ticket;
    let store = Store::open(&dirs.data)?;
    // Not the vault that only left this path: a folder put in its place is not that vault.
    let vault_id = store
        .vault_here(vault)?
        .context("brain has no record of this vault")?;
    let save = store.save_folder(&vault_id)?;
    let folders = state.folders_of(&vault_id)?;
    let stamp = stamp(
        &keys.encode()?,
        &ticket,
        (vault, &vault_id),
        &save,
        state.resets()?,
        &folders,
    );
    let setup = Setup {
        keys,
        ticket,
        vault_id,
        save,
    };
    Ok(Some((stamp, setup)))
}

/// What the threads are started with: a change to any of it restarts them, and a restart is a full
/// pass. A folder newly shared or accepted is synced by that pass, and one reset is filled.
fn stamp(
    keys: &[u8],
    ticket: &str,
    (root, vault_id): (&Path, &str),
    save: &Path,
    resets: i64,
    folders: &[(Id, PathBuf)],
) -> Stamp {
    let mut stamp = Sha256::new();
    stamp.update(keys);
    stamp.update(ticket);
    stamp.update(root.as_os_str().as_encoded_bytes());
    stamp.update(vault_id);
    stamp.update(save.as_os_str().as_encoded_bytes());
    stamp.update(resets.to_le_bytes());
    for (log, folder) in folders {
        stamp.update(log.0);
        stamp.update(folder.as_os_str().as_encoded_bytes());
    }
    stamp.finalize().into()
}

fn start(dirs: &Dirs, vault: &Path, setup: Setup) -> Result<Threads> {
    let Setup {
        keys,
        ticket,
        vault_id,
        save,
    } = setup;
    let access = || Access {
        key: keys.seed.access(keys.org.0),
        ticket: ticket.clone(),
    };
    let link = RelaySocket {
        relay: keys.relay.clone(),
        org: keys.org,
        access: access(),
        since: Mutex::default(),
    };
    let (data, root) = (dirs.data.clone(), vault.to_path_buf());
    let pass = SyncPass {
        transport: Https::new(&keys.relay)?,
        access: access(),
        db: data.join(files::SYNC),
        vault: root.clone(),
        vault_id,
        save,
        judge: Box::new(move |rel, text| sync_judge::judge(&data, &root, rel, text)),
        most: MOST,
        say,
        keys,
    };
    Ok(Threads::start(
        Arc::new(pass),
        Arc::new(link),
        Waiters::default(),
    )?)
}

/// What the threads say goes where the daemon's other words go.
fn say(line: &str) {
    eprintln!("{}", terminal(line));
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
    use std::thread;

    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, rename_within, write_atomic};
    use brain_seal::DeviceSeed;
    use brain_sync::pass::{Unsent, Work};
    use brain_sync::testing::{InjectedWaiter, MemorySecrets};
    use brain_sync::threads::Passes;
    use brain_sync::{Secrets, VaultFolder};

    use super::*;

    const HUNG: Duration = Duration::from_secs(20);

    /// A pass that says it began and runs until the test lets it go.
    struct Held {
        began: Mutex<Sender<()>>,
        release: Mutex<Receiver<()>>,
    }

    impl Passes for Held {
        fn run(&self, _: &Work, _: &std::sync::atomic::AtomicBool) -> Result<(), Unsent> {
            let _ = self.began.lock().unwrap().send(());
            let _ = self.release.lock().unwrap().recv_timeout(HUNG);
            Ok(())
        }
    }

    struct NoRelay;

    impl Link for NoRelay {
        fn connect(&self) -> Result<Arc<dyn Pushes>, Offline> {
            Err(Offline)
        }

        fn prove(&self, _: [u8; 32]) -> Prove {
            unreachable!("no socket opens")
        }

        fn steady(&self) -> bool {
            false
        }
    }

    /// Threads whose first pass is under way until `release` is dropped.
    struct Under {
        threads: Threads,
        began: Receiver<()>,
        release: Sender<()>,
        waiters: [Arc<InjectedWaiter>; 2],
    }

    fn under() -> Under {
        let (began, has_begun) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let pass = Held {
            began: Mutex::new(began),
            release: Mutex::new(held),
        };
        let [settle, done] = [(); 2].map(|()| Arc::new(InjectedWaiter::default()));
        let waiters = Waiters {
            settle: settle.clone(),
            done: done.clone(),
            ..Waiters::default()
        };
        let threads = Threads::start(Arc::new(pass), Arc::new(NoRelay), waiters).unwrap();
        // The pass asked for at the start reads files, so it lets them settle first.
        let settling = settle.await_wait(1).expect("a settle has an end");
        settle.advance(settling);
        has_begun.recv_timeout(HUNG).unwrap();
        Under {
            threads,
            began: has_begun,
            release,
            waiters: [settle, done],
        }
    }

    fn at(secs: u64) -> Written {
        Some([
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            None,
        ])
    }

    /// A look that must neither read nor start.
    fn idle(running: &mut Running, written: Written, now: Instant) {
        let said = running.look::<()>(written, now, || panic!("read"), |()| panic!("started"));
        assert_eq!(said, None);
    }

    fn running(threads: Threads) -> Running {
        let mut running = Running::default();
        running.held = Some(([1; 32], threads));
        running
    }

    fn held_stamp(running: &Running) -> Option<Stamp> {
        running.held.as_ref().map(|(stamp, _)| *stamp)
    }

    #[test]
    fn a_computer_in_no_team_starts_nothing_and_makes_no_file() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        create_dir_private(&dirs.data).unwrap();
        let mut running = Running::default();
        running.turn(&dirs, home.path());
        running.turn(&dirs, home.path());
        assert!(running.held.is_none() && running.ending.is_none());
        assert!(!dirs.data.join(files::SYNC).exists());
    }

    #[test]
    fn what_is_running_is_kept_until_sync_db_is_written_and_its_stamp_changes() {
        let mut running = Running::default();
        let now = Instant::now();
        let first = under();
        running.look(at(1), now, || Ok(Some(([1; 32], first.threads))), Ok);
        assert_eq!(held_stamp(&running), Some([1; 32]));
        idle(&mut running, at(1), now);
        running.look::<()>(at(2), now, || Ok(Some(([1; 32], ()))), |()| panic!("again"));
        assert_eq!(held_stamp(&running), Some([1; 32]));

        // Its pass is still under way: nothing is read or started beside it.
        running.look::<()>(
            at(3),
            now,
            || Ok(Some(([2; 32], ()))),
            |()| panic!("beside"),
        );
        assert_eq!(held_stamp(&running), None);
        idle(&mut running, at(4), now);
        idle(&mut running, at(5), now + AGAIN);
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));

        // `sync.db` has not been written since, and the new one still starts.
        let second = under();
        running.look(at(3), now, || Ok(Some(([2; 32], second.threads))), Ok);
        assert_eq!(held_stamp(&running), Some([2; 32]));
        assert!(running.ending.is_none());
    }

    #[test]
    fn a_sync_db_that_goes_ends_what_runs_and_starts_it_again_when_it_is_back() {
        let mut running = Running::default();
        let now = Instant::now();
        let first = under();
        running.held = Some(([1; 32], first.threads));
        running.seen = at(1);
        idle(&mut running, None, now);
        assert!(running.held.is_none());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        idle(&mut running, None, now);
        assert!(running.ending.is_none());
        let second = under();
        running.look(at(1), now, || Ok(Some(([1; 32], second.threads))), Ok);
        assert_eq!(held_stamp(&running), Some([1; 32]));
    }

    #[test]
    fn a_start_that_fails_is_tried_again_and_said_once() {
        let mut running = Running::default();
        let now = Instant::now();
        let fail = |running: &mut Running, written, now, why: &'static str| {
            running.look(
                written,
                now,
                || Ok(Some(([1; 32], ()))),
                |()| Err(anyhow::anyhow!(why)),
            )
        };
        let said = |why: &str| Some(format!("sync did not start: {why}"));
        assert_eq!(fail(&mut running, at(1), now, "no"), said("no"));
        idle(&mut running, at(1), now + AGAIN - Duration::from_millis(1));
        assert_eq!(fail(&mut running, at(1), now + AGAIN, "no"), None);
        assert_eq!(fail(&mut running, at(2), now + AGAIN, "why"), said("why"));
        let started = under();
        let went = running.look(
            at(3),
            now + AGAIN,
            || Ok(Some(([1; 32], started.threads))),
            Ok,
        );
        assert_eq!(went, None);
        // Once it has gone through, the same failure is news.
        running.held = None;
        assert_eq!(fail(&mut running, at(4), now + AGAIN, "why"), said("why"));
    }

    #[test]
    fn a_look_that_finds_nothing_to_run_looks_again_later() {
        let mut running = Running::default();
        let now = Instant::now();
        let first = under();
        running.held = Some(([1; 32], first.threads));
        running.look::<()>(at(1), now, || Ok(None), |()| panic!("off"));
        assert!(running.held.is_none() && running.ending.is_some());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        running.look::<()>(at(1), now, || Ok(None), |()| panic!("off"));
        idle(&mut running, at(1), now + AGAIN - Duration::from_millis(1));
        let second = under();
        running.look(
            at(1),
            now + AGAIN,
            || Ok(Some(([1; 32], second.threads))),
            Ok,
        );
        assert_eq!(held_stamp(&running), Some([1; 32]));
        // What was due has been done.
        idle(&mut running, at(1), now + AGAIN * 2);
    }

    #[test]
    fn off_written_by_another_process_ends_the_threads_at_the_next_turn() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        create_dir_private(&dirs.data).unwrap();
        State::open(&dirs.data.join(files::SYNC))
            .unwrap()
            .set_off(true)
            .unwrap();
        let first = under();
        let mut running = running(first.threads);
        // The pass is under way: a turn that waited for it would not come back.
        running.turn(&dirs, home.path());
        assert!(running.held.is_none());
        assert!(!running.ending.as_ref().unwrap().ended());
        assert_eq!(first.release.send(()), Ok(()));
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
    }

    #[test]
    fn a_save_reaches_the_threads_that_run() {
        let first = under();
        let running = running(first.threads);
        first.release.send(()).unwrap();
        running.saved();
        // The pass thread lets a save settle before it reads it.
        first.waiters[0].await_wait(2);
        assert_eq!(first.began.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn a_daemon_that_ends_waits_two_seconds_at_most_for_a_pass() {
        let first = under();
        let done = Arc::clone(&first.waiters[1]);
        let running = running(first.threads);
        let (left, gone) = mpsc::channel();
        thread::spawn(move || {
            drop(running);
            left.send(()).unwrap();
        });
        assert_eq!(done.await_wait(1), Some(Duration::from_secs(2)));
        assert_eq!(gone.try_recv(), Err(TryRecvError::Empty));
        done.advance(Duration::from_secs(2));
        assert_eq!(gone.recv_timeout(HUNG), Ok(()));
        drop(first.release);
    }

    fn link(relay: String) -> RelaySocket {
        RelaySocket {
            relay,
            org: Id([0; 16]),
            access: Access {
                key: DeviceSeed::from_bytes(&[1; 32]).access([0; 16]),
                ticket: "a ticket".into(),
            },
            since: Mutex::default(),
        }
    }

    #[test]
    fn a_socket_is_steady_after_a_minute_up() {
        let link = link(String::new());
        assert!(!link.steady(), "never connected");
        *link.since.lock().unwrap() = Some(Instant::now());
        assert!(!link.steady());
        *link.since.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(60));
        assert!(link.steady());
    }

    #[test]
    fn a_socket_is_timed_from_when_it_opens() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let link = link(format!("http://{}", listener.local_addr().unwrap()));
        let served = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            drop(tungstenite::accept(stream).unwrap());
        });
        let before = Instant::now();
        link.connect().unwrap();
        assert!(link.since.lock().unwrap().is_some_and(|at| at >= before));
        served.join().unwrap();
    }

    /// A computer whose brain has read a vault and holds a team's keys and ticket.
    struct Joined {
        _home: tempfile::TempDir,
        dirs: Dirs,
        vault: PathBuf,
        secrets: MemorySecrets,
    }

    fn keys(relay: &str) -> Keys {
        Keys {
            seed: DeviceSeed::from_bytes(&[1; 32]),
            org: Id([2; 16]),
            genesis: [3; 32],
            inviter: [4; 32],
            machine: [5; 32],
            relay: relay.into(),
        }
    }

    fn joined() -> Joined {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let root = home.path().join("vault");
        for made in [&dirs.data, &root] {
            create_dir_private(made).unwrap();
        }
        write_atomic(&root, Path::new("a.md"), b"one\n", Privacy::Private).unwrap();
        let vault = Vault::open(&root).unwrap();
        brain_index::upgrade::ready(&dirs.data, &vault, SystemClock.now()).unwrap();
        brain_index::Index::open(&dirs.data)
            .unwrap()
            .reindex(&vault, SystemClock.now())
            .unwrap();
        let secrets = MemorySecrets::default();
        let held = keys("http://127.0.0.1:1").encode().unwrap();
        secrets.store("keys", &held).unwrap();
        secrets.store("ticket", b"a ticket").unwrap();
        Joined {
            _home: home,
            vault: vault.root,
            dirs,
            secrets,
        }
    }

    impl Joined {
        fn read(&self) -> Result<Option<(Stamp, Setup)>> {
            let items = self.secrets.items.lock().unwrap().clone();
            let secrets = MemorySecrets {
                items: Mutex::new(items),
            };
            let net = Net {
                secrets: Box::new(secrets),
                test: true,
            };
            read(&self.dirs, &self.vault, &net)
        }

        fn stamp(&self) -> Option<Stamp> {
            self.read().unwrap().map(|(stamp, _)| stamp)
        }

        fn state(&self) -> State {
            State::open(&self.dirs.data.join(files::SYNC)).unwrap()
        }

        fn id(&self) -> String {
            let store = Store::open(&self.dirs.data).unwrap();
            store.vault_here(&self.vault).unwrap().expect("recorded")
        }

        fn set_folder(&self, log: u8, vault: &str, path: &str) {
            let at = VaultFolder {
                vault,
                root: &self.vault,
                path: Path::new(path),
            };
            self.state().set_folder(Id([log; 16]), at).unwrap();
        }
    }

    #[test]
    fn what_is_to_run_is_read_from_this_computer_and_stamped() {
        let here = joined();
        let (first, setup) = here.read().unwrap().expect("a team");
        assert_eq!(setup.ticket, "a ticket");
        assert_eq!(setup.keys.relay, "http://127.0.0.1:1");
        assert_eq!(setup.save, Path::new("0-inbox"));
        assert_eq!(here.stamp(), Some(first));

        let mut seen = vec![first];
        let mut changed = |what: &str| {
            let now = here.stamp().expect("a team");
            assert!(!seen.contains(&now), "{what}");
            seen.push(now);
        };
        let other = keys("http://127.0.0.1:2").encode().unwrap();
        here.secrets.store("keys", &other).unwrap();
        changed("the relay");
        here.secrets.store("ticket", b"another").unwrap();
        changed("the ticket");
        here.state().count_reset().unwrap();
        changed("a reset");
        here.set_folder(7, &here.id(), "team");
        changed("a folder");
        here.set_folder(7, &here.id(), "plans");
        changed("where a folder is");
        // The threads run the folders of their own vault alone.
        let before = here.stamp();
        here.set_folder(8, "another vault", "team");
        assert_eq!(here.stamp(), before);
    }

    #[test]
    fn the_vault_the_save_folder_and_which_log_a_folder_is_are_in_the_stamp() {
        let of = |root: &str, id: &str, save: &str, log: u8| {
            let folders = [(Id([log; 16]), PathBuf::from("f"))];
            let (root, save) = (Path::new(root), Path::new(save));
            stamp(b"keys", "ticket", (root, id), save, 0, &folders)
        };
        assert_ne!(of("v", "1", "s", 1), of("w", "1", "s", 1));
        assert_ne!(of("v", "1", "s", 1), of("v", "2", "s", 1));
        assert_ne!(of("v", "1", "s", 1), of("v", "1", "t", 1));
        assert_ne!(of("v", "1", "s", 1), of("v", "1", "s", 2));
    }

    #[test]
    fn a_folder_put_where_a_vault_was_is_not_that_vault() {
        let here = joined();
        let parent = here.vault.parent().unwrap();
        rename_within(parent, Path::new("vault"), Path::new("moved")).unwrap();
        let store = Store::open(&here.dirs.data).unwrap();
        let id = store.vault_id(&here.vault).unwrap().expect("recorded");
        store.move_vault(&id, &parent.join("moved")).unwrap();
        create_dir_private(&here.vault).unwrap();
        let why = here.read().err().expect("refused").to_string();
        assert_eq!(why, "brain has no record of this vault");
    }

    /// A write that is still in the log leaves `sync.db` itself as it was.
    #[test]
    fn a_write_of_sync_db_or_of_its_log_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join(files::SYNC);
        assert_eq!(written(&db), None);
        write_atomic(dir.path(), Path::new(files::SYNC), b"", Privacy::Private).unwrap();
        let alone = written(&db).expect("there");
        let log = db.with_extension("db-wal");
        let log = log.strip_prefix(dir.path()).unwrap();
        write_atomic(dir.path(), log, b"", Privacy::Private).unwrap();
        assert_ne!(written(&db), Some(alone));
    }

    #[test]
    fn nothing_is_to_run_with_sync_off_or_no_keys() {
        let here = joined();
        here.state().set_off(true).unwrap();
        assert_eq!(here.stamp(), None);
        here.state().set_off(false).unwrap();
        assert!(here.stamp().is_some());
        here.secrets.forget("keys").unwrap();
        assert_eq!(here.stamp(), None);
    }

    #[test]
    fn keys_with_no_ticket_and_a_vault_brain_never_read_are_said() {
        let here = joined();
        let why = |read: Result<Option<(Stamp, Setup)>>| read.err().expect("refused").to_string();
        let net = Net {
            secrets: Box::new(MemorySecrets {
                items: Mutex::new(here.secrets.items.lock().unwrap().clone()),
            }),
            test: true,
        };
        assert_eq!(
            why(read(&here.dirs, &here.vault.join("elsewhere"), &net)),
            "brain has no record of this vault"
        );
        here.secrets.forget("ticket").unwrap();
        assert_eq!(why(here.read()), "this computer holds no ticket");
    }
}
