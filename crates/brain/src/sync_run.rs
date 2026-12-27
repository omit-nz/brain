//! The daemon's side of team sync: the socket its threads hold, and starting, feeding and ending
//! them as what this computer holds of its team says. Nothing here waits for a pass but a daemon
//! that is ending, and nothing waits for the keys.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow};
use brain_index::files;
use brain_index::store::Store;
use brain_index::vaults::mark_problem;
use brain_note::mark::{self, Mark};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{DirId, dir_id};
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

/// Which folder is at the vault's path: its identity, and what its `.brain` says, None where
/// that cannot be read.
type Folder = (Option<DirId>, Option<Option<Mark>>);

/// When `sync.db` and its log were written, and which folder is at the vault's path; None where
/// there is no `sync.db`.
type Written = Option<([Option<SystemTime>; 2], Folder)>;

fn written(db: &Path, vault: &Path) -> Written {
    let at = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    db.exists().then(|| {
        let times = [at(db), at(&db.with_extension("db-wal"))];
        (
            times,
            (dir_id(vault).ok().flatten(), mark::read(vault).ok()),
        )
    })
}

/// Brain's record does not name the folder at the vault's path yet: nothing to run, and nothing
/// to say of it.
#[derive(Debug)]
struct Unsettled;

impl std::fmt::Display for Unsettled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("brain's record does not name this folder yet")
    }
}

impl std::error::Error for Unsettled {}

/// The folder's `.brain` cannot be read or names another vault, in brain-index's words.
#[derive(Debug)]
struct Marked(String);

impl std::fmt::Display for Marked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}; sync is off until .brain is mended or taken out",
            self.0
        )
    }
}

impl std::error::Error for Marked {}

/// How what a read found to run is started.
type Start = Box<dyn FnOnce() -> Result<Threads> + Send>;

/// What a read of what this computer holds of its team came to: what is to run, by its stamp.
/// None where nothing is.
type Found = Result<Option<(Stamp, Start)>>;

/// What is running, if this computer has anything to sync.
#[derive(Default)]
pub struct Running {
    held: Option<(Stamp, Threads)>,
    /// Told to end and not yet seen to have: nothing is started beside it.
    ending: Option<Threads>,
    /// The read under way, with the vault it is of. It has a thread of its own because the
    /// system's secret store may hold it until the person answers a prompt, so it is joined only
    /// once it has finished.
    reading: Option<(PathBuf, JoinHandle<Found>)>,
    /// As of the last read.
    seen: Written,
    again: Option<Instant>,
    /// The last try failed: the next waits for `again` whatever is written meanwhile, since each
    /// read of the secret store may ask the person.
    failed: bool,
    said: Option<String>,
}

impl Running {
    /// Called on the daemon's own wakes: it only looks at files, and has what this computer holds
    /// read once `sync.db` or the folder's `.brain` changes, or another folder is at the vault's
    /// path.
    pub fn turn(&mut self, dirs: &Dirs, vault: &Path) {
        let db = dirs.data.join(files::SYNC);
        // A failed try holds every read back until it is due again, and a read under way may be
        // held until the person answers. Off waits for neither, and `sync.db` alone says it, with
        // no secret read.
        let off = || State::open_for_mark(&db).and_then(|state| state.is_off());
        if (self.failed || self.reading.is_some()) && matches!(off(), Ok(true)) {
            self.end();
            return;
        }
        let at = written(&db, vault);
        let (dirs, root) = (dirs.clone(), vault.to_path_buf());
        let reads = move || -> Found {
            let wanted = read(&dirs, &root, &Net::of(&dirs))?;
            Ok(wanted.map(|(stamp, setup)| {
                let start: Start = Box::new(move || start(&dirs, &root, setup));
                (stamp, start)
            }))
        };
        if let Some(said) = self.look(at, Instant::now(), vault, reads) {
            say(&said);
        }
    }

    /// Takes what a finished read found, or has `read` run once `at` is not what it was, or a
    /// restart or a failed try is due. Returns a failure to be said, the first time it is met.
    fn look(
        &mut self,
        at: Written,
        now: Instant,
        vault: &Path,
        read: impl FnOnce() -> Found + Send + 'static,
    ) -> Option<String> {
        if self.ending.as_ref().is_some_and(|ending| !ending.ended()) {
            return None;
        }
        self.ending = None;
        if at.is_none() {
            self.end();
            return None;
        }
        // Nothing is read or started beside a read under way: two could ask the person at once.
        let under_way = self.reading.as_ref();
        if under_way.is_some_and(|(_, reading)| !reading.is_finished()) {
            return None;
        }
        if let Some((of, reading)) = self.reading.take() {
            if of == vault {
                let found = reading
                    .join()
                    .unwrap_or_else(|_| Err(anyhow!("reading what this computer holds stopped")));
                return self.take(found, now);
            }
            // Of a vault no longer served: thrown away, and this one is read.
            self.seen = None;
        }
        let due = self.again.is_some_and(|due| now >= due);
        if !due && (self.failed || self.seen == at) {
            return None;
        }
        (self.seen, self.again, self.failed) = (at, None, false);
        match thread::Builder::new().name("sync-keys".into()).spawn(read) {
            Ok(reading) => {
                self.reading = Some((vault.to_path_buf(), reading));
                None
            }
            Err(e) => self.take(Err(e.into()), now),
        }
    }

    /// Starts, ends or restarts as `found` says.
    fn take(&mut self, found: Found, now: Instant) -> Option<String> {
        let done = found.and_then(|wanted| {
            let Some((stamp, start)) = wanted else {
                self.end();
                // Keys are saved after `sync.db` is last written when a team is made or joined.
                self.again = Some(now + AGAIN);
                return Ok(());
            };
            match &self.held {
                Some((held, _)) if *held == stamp => {}
                // What is to run now starts once these have ended.
                Some(_) => self.end(),
                None => self.held = Some((stamp, start()?)),
            }
            Ok(())
        });
        let Err(e) = done else {
            self.said = None;
            return None;
        };
        let (unsettled, marked) = (e.is::<Unsettled>(), e.is::<Marked>());
        // Either way the folder is not one to sync, so what runs ends.
        if unsettled || marked {
            self.end();
        }
        if unsettled {
            // A pass of the index takes the folder, so the next turn reads again.
            self.seen = None;
            return None;
        }
        // A `.brain` is read before any key is asked for, so its next write is looked at at once.
        (self.again, self.failed) = (Some(now + AGAIN), !marked);
        // Threads that run go on with what they were started with.
        let what = if self.held.is_some() {
            "restart"
        } else {
            "start"
        };
        let said = format!("sync did not {what}: {e:#}");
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

    /// Tells the threads to end, which takes no time, and keeps them until they have. What a read
    /// under way finds is thrown away: it was asked for before this. Off, a `sync.db` that is
    /// gone, a restart, another vault and a daemon that is ending all go through here.
    pub fn end(&mut self) {
        if let Some((of, _)) = &mut self.reading {
            of.clear();
        }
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
    folder_id: Option<DirId>,
    save: PathBuf,
}

/// None for a computer in no team, or with sync off. `Unsettled` while brain's record does not
/// name the folder at the vault's path, and `Marked` where its `.brain` says it is not that one.
fn read(dirs: &Dirs, vault: &Path, net: &Net) -> Result<Option<(Stamp, Setup)>> {
    // Never made here: one removed since it was looked for is a team just left.
    let Some(state) = State::open_existing(&dirs.data.join(files::SYNC))? else {
        return Ok(None);
    };
    if state.is_off()? {
        return Ok(None);
    }
    let store = Store::open(&dirs.data)?;
    // Asked before the keys, so no secret is read to find that there is nothing to run yet.
    let (vault_id, folder_id) = settled(&store, vault)?;
    let Some(keys) = net.keys()? else {
        return Ok(None);
    };
    let ticket = net.access(&keys)?.ticket;
    // Asked again: the secret store may have held this read while sync was turned off.
    if state.is_off()? {
        return Ok(None);
    }
    let save = store.save_folder(&vault_id)?;
    let folders = state.folders_of(&vault_id)?;
    let stamp = stamp(
        &keys.encode()?,
        &ticket,
        (vault, &vault_id, folder_id),
        &save,
        state.resets()?,
        &folders,
    );
    let setup = Setup {
        keys,
        ticket,
        vault_id,
        folder_id,
        save,
    };
    Ok(Some((stamp, setup)))
}

/// The id of the vault brain's record names the folder at `vault` as, and that folder's identity.
/// `Unsettled` until the record holds this very folder, which a pass of the index sees to, and
/// `Marked` where its `.brain` does not name that vault.
fn settled(store: &Store, vault: &Path) -> Result<(String, Option<DirId>)> {
    // Not the vault that only left this path: a folder put in its place is not that vault.
    let id = store.vault_here(vault)?.ok_or(Unsettled)?;
    let folder = dir_id(vault).ok().flatten();
    if store.vault_identity(&id)? != folder.map(|folder| folder.to_string()) {
        return Err(Unsettled.into());
    }
    match mark_problem(vault, &id) {
        Some(why) => Err(Marked(why).into()),
        None => Ok((id, folder)),
    }
}

/// What the threads are started with: a change to any of it restarts them, and a restart is a full
/// pass. A folder newly shared or accepted is synced by that pass, and one reset is filled.
fn stamp(
    keys: &[u8],
    ticket: &str,
    (root, vault_id, folder_id): (&Path, &str, Option<DirId>),
    save: &Path,
    resets: i64,
    folders: &[(Id, PathBuf)],
) -> Stamp {
    let mut stamp = Sha256::new();
    stamp.update(keys);
    stamp.update(ticket);
    stamp.update(root.as_os_str().as_encoded_bytes());
    stamp.update(vault_id);
    if let Some(folder) = folder_id {
        stamp.update(folder.to_string());
    }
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
        folder_id,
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
        folder_id,
        vault: root.clone(),
        vault_id,
        save,
        judge: Box::new(move |rel, text| sync_judge::judge(&data, &root, rel, text)),
        most: MOST,
        say,
        said: Default::default(),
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
    use brain_platform::fs::{Privacy, create_dir_private, remove, rename_within, write_atomic};
    use brain_seal::DeviceSeed;
    use brain_sync::pass::{Unsent, Work};
    use brain_sync::testing::{InjectedWaiter, MemorySecrets};
    use brain_sync::threads::Passes;
    use brain_sync::{Secrets, VaultFolder};
    use zeroize::Zeroizing;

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
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        Some(([Some(time), None], (None, None)))
    }

    fn vault() -> &'static Path {
        Path::new("vault")
    }

    /// What starts `threads` when it is taken.
    fn runs(stamp: u8, threads: Threads) -> Found {
        Ok(Some(([stamp; 32], Box::new(move || Ok(threads)))))
    }

    /// What must not be started when it is taken.
    fn not_started(stamp: u8) -> Found {
        let start: Start = Box::new(|| -> Result<Threads> { panic!("started") });
        Ok(Some(([stamp; 32], start)))
    }

    /// Waits for the read that is out to finish.
    fn finished(running: &Running) {
        let (_, reading) = running.reading.as_ref().expect("a read is out");
        let deadline = Instant::now() + HUNG;
        while !reading.is_finished() {
            assert!(Instant::now() < deadline, "the read did not finish");
            thread::yield_now();
        }
    }

    /// A look that has `read` run, and the look that takes what it found.
    fn looks(
        running: &mut Running,
        written: Written,
        now: Instant,
        read: impl FnOnce() -> Found + Send + 'static,
    ) -> Option<String> {
        assert_eq!(running.look(written, now, vault(), read), None);
        finished(running);
        running.look(written, now, vault(), || panic!("a second read"))
    }

    /// A look that must read nothing.
    fn idle(running: &mut Running, written: Written, now: Instant) {
        let said = running.look(written, now, vault(), || Ok(None));
        assert_eq!(said, None);
        assert!(running.reading.is_none(), "read");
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
        looks(&mut running, at(1), now, move || runs(1, first.threads));
        assert_eq!(held_stamp(&running), Some([1; 32]));
        idle(&mut running, at(1), now);
        looks(&mut running, at(2), now, || not_started(1));
        assert_eq!(held_stamp(&running), Some([1; 32]));

        // Its pass is still under way: nothing is read or started beside it.
        looks(&mut running, at(3), now, || not_started(2));
        assert_eq!(held_stamp(&running), None);
        idle(&mut running, at(4), now);
        idle(&mut running, at(5), now + AGAIN);
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));

        // `sync.db` has not been written since, and the new one still starts.
        let second = under();
        looks(&mut running, at(3), now, move || runs(2, second.threads));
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
        looks(&mut running, at(1), now, move || runs(1, second.threads));
        assert_eq!(held_stamp(&running), Some([1; 32]));
    }

    #[test]
    fn a_start_that_fails_is_tried_again_and_said_once() {
        let mut running = Running::default();
        let now = Instant::now();
        let fail = |running: &mut Running, written, now, why: &'static str| {
            looks(running, written, now, move || {
                let start: Start = Box::new(move || Err(anyhow!(why)));
                Ok(Some(([1; 32], start)))
            })
        };
        let said = |why: &str| Some(format!("sync did not start: {why}"));
        assert_eq!(fail(&mut running, at(1), now, "no"), said("no"));
        idle(&mut running, at(1), now + AGAIN - Duration::from_millis(1));
        assert_eq!(fail(&mut running, at(1), now + AGAIN, "no"), None);
        let now = now + AGAIN * 2;
        assert_eq!(fail(&mut running, at(2), now, "why"), said("why"));
        let started = under();
        let now = now + AGAIN;
        let went = looks(&mut running, at(3), now, move || runs(1, started.threads));
        assert_eq!(went, None);
        // Once it has gone through, the same failure is news.
        running.held = None;
        assert_eq!(fail(&mut running, at(4), now, "why"), said("why"));
    }

    #[test]
    fn after_a_failed_read_no_write_brings_another_before_it_is_due() {
        let mut running = Running::default();
        let now = Instant::now();
        let said = looks(&mut running, at(1), now, || Err(anyhow!("denied")));
        assert_eq!(said.as_deref(), Some("sync did not start: denied"));
        idle(&mut running, at(2), now);
        idle(&mut running, at(3), now + AGAIN - Duration::from_millis(1));
        looks(&mut running, at(3), now + AGAIN, || Ok(None));
        // It went through, so a write is looked at at once again.
        looks(&mut running, at(4), now + AGAIN, || Ok(None));
    }

    #[test]
    fn a_read_that_fails_over_running_threads_is_said_as_no_restart() {
        let first = under();
        let mut running = running(first.threads);
        let said = looks(&mut running, at(1), Instant::now(), || {
            Err(anyhow!("no ticket"))
        });
        assert_eq!(said.as_deref(), Some("sync did not restart: no ticket"));
        assert_eq!(held_stamp(&running), Some([1; 32]));
        drop(first.release);
    }

    #[test]
    fn a_read_that_stops_short_is_said() {
        let mut running = Running::default();
        let said = looks(&mut running, at(1), Instant::now(), || panic!("no keys"));
        assert_eq!(
            said.as_deref(),
            Some("sync did not start: reading what this computer holds stopped")
        );
    }

    /// A read that is out until the sender is used or dropped, and then finds what must not
    /// start.
    fn blocked() -> (Sender<()>, impl FnOnce() -> Found + Send) {
        let (release, held) = mpsc::channel::<()>();
        let read = move || {
            let _ = held.recv_timeout(HUNG);
            not_started(1)
        };
        (release, read)
    }

    #[test]
    fn a_read_that_blocks_holds_up_no_look_and_none_is_made_beside_it() {
        let mut running = Running::default();
        let now = Instant::now();
        let (release, read) = blocked();
        assert_eq!(running.look(at(1), now, vault(), read), None);
        let out = |running: &Running| {
            let (of, reading) = running.reading.as_ref().expect("a read is out");
            assert!(!reading.is_finished(), "the look waited for it");
            (of.clone(), reading.thread().id())
        };
        let first = out(&running);
        // Written since, due, and on another vault too: still the one read.
        for served in ["vault", "another"] {
            let served = Path::new(served);
            let said = running.look(at(2), now + AGAIN * 2, served, || Ok(None));
            assert_eq!(said, None);
            assert_eq!(out(&running), first);
        }

        drop(release);
        finished(&running);
        // What it found is of a vault no longer served: nothing is started, and the one served is
        // read though `sync.db` is as it was.
        let next = Path::new("another");
        assert_eq!(running.look(at(1), now, next, || Ok(None)), None);
        assert!(running.held.is_none());
        let (of, _) = running.reading.as_ref().expect("a read is out");
        assert_eq!(of, next);
    }

    #[test]
    fn a_read_out_while_sync_db_was_gone_is_not_taken() {
        let mut running = Running::default();
        let now = Instant::now();
        let (release, read) = blocked();
        assert_eq!(running.look(at(1), now, vault(), read), None);
        idle_beside_a_read(&mut running, None, now);
        drop(release);
        finished(&running);
        // Back, as after a team is left and another joined: what was out is thrown away, and
        // this `sync.db` is read.
        let said = running.look(at(2), now, vault(), || Ok(None));
        assert_eq!(said, None);
        assert!(running.held.is_none());
        assert!(running.reading.is_some(), "read again");
    }

    /// A look that must start no read beside the one out.
    fn idle_beside_a_read(running: &mut Running, written: Written, now: Instant) {
        let out = |running: &Running| {
            let (_, reading) = running.reading.as_ref().expect("a read is out");
            reading.thread().id()
        };
        let before = out(running);
        let said = running.look(written, now, vault(), || Ok(None));
        assert_eq!(said, None);
        assert_eq!(out(running), before);
    }

    #[test]
    fn a_folder_the_record_has_not_taken_ends_what_runs_and_is_read_again_at_once() {
        let first = under();
        let mut running = running(first.threads);
        let now = Instant::now();
        let said = looks(&mut running, at(1), now, || Err(Unsettled.into()));
        assert_eq!(said, None);
        assert!(running.held.is_none() && running.ending.is_some());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        // Neither a write nor a minute on.
        looks(&mut running, at(1), now, || Err(Unsettled.into()));
        let second = under();
        looks(&mut running, at(1), now, move || runs(1, second.threads));
        assert_eq!(held_stamp(&running), Some([1; 32]));
    }

    #[test]
    fn off_written_after_a_failed_read_ends_the_threads_with_no_read() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        create_dir_private(&dirs.data).unwrap();
        let state = State::open(&dirs.data.join(files::SYNC)).unwrap();
        let first = under();
        let mut running = running(first.threads);
        looks(&mut running, at(1), Instant::now(), || {
            Err(anyhow!("denied"))
        });
        state.set_off(false).unwrap();
        running.turn(&dirs, home.path());
        assert!(running.held.is_some() && running.reading.is_none());
        state.set_off(true).unwrap();
        running.turn(&dirs, home.path());
        assert!(running.held.is_none() && running.reading.is_none());
        drop(first.release);
    }

    #[test]
    fn off_written_while_a_read_is_out_ends_the_threads() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        create_dir_private(&dirs.data).unwrap();
        let state = State::open(&dirs.data.join(files::SYNC)).unwrap();
        let first = under();
        let mut running = running(first.threads);
        let (release, read) = blocked();
        assert_eq!(running.look(at(1), Instant::now(), home.path(), read), None);
        running.turn(&dirs, home.path());
        assert!(running.held.is_some(), "on");
        state.set_off(true).unwrap();
        running.turn(&dirs, home.path());
        assert!(running.held.is_none());
        drop(release);
        drop(first.release);
    }

    #[test]
    fn what_a_read_found_before_off_was_written_is_not_started() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        create_dir_private(&dirs.data).unwrap();
        let state = State::open(&dirs.data.join(files::SYNC)).unwrap();
        let first = under();
        let running = &mut running(first.threads);
        let found = || not_started(2);
        assert_eq!(
            running.look(at(1), Instant::now(), home.path(), found),
            None
        );
        finished(running);
        let out = |running: &Running| running.reading.as_ref().map(|(_, read)| read.thread().id());
        let before = out(running);
        state.set_off(true).unwrap();
        running.turn(&dirs, home.path());
        assert!(running.held.is_none());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        // Off is all there is to know: no turn reads again while it stands.
        for _ in 0..2 {
            running.turn(&dirs, home.path());
            assert!(running.held.is_none());
            assert_eq!(out(running), before);
        }
        // On again: what was found before is thrown away, and read anew.
        state.set_off(false).unwrap();
        running.turn(&dirs, home.path());
        assert!(running.held.is_none());
        assert!(out(running).is_some_and(|read| Some(read) != before));
    }

    /// The secret store, which holds a read while sync is turned off.
    struct TurnedOff {
        held: MemorySecrets,
        db: PathBuf,
    }

    impl Secrets for TurnedOff {
        fn store(&self, name: &str, secret: &[u8]) -> std::io::Result<()> {
            self.held.store(name, secret)
        }

        fn load(&self, name: &str) -> std::io::Result<Option<Zeroizing<Vec<u8>>>> {
            State::open(&self.db).unwrap().set_off(true).unwrap();
            self.held.load(name)
        }

        fn forget(&self, name: &str) -> std::io::Result<()> {
            self.held.forget(name)
        }
    }

    #[test]
    fn sync_turned_off_while_the_secret_store_holds_a_read_starts_nothing() {
        let here = joined();
        let items = here.secrets.items.lock().unwrap().clone();
        let secrets = TurnedOff {
            held: MemorySecrets {
                items: Mutex::new(items),
            },
            db: here.dirs.data.join(files::SYNC),
        };
        let net = Net {
            secrets: Box::new(secrets),
            test: true,
        };
        assert!(read(&here.dirs, &here.vault, &net).unwrap().is_none());
    }

    #[test]
    fn another_folder_at_the_path_is_read_again_though_sync_db_was_not_written() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let root = home.path().join("vault");
        for made in [&dirs.data, &root] {
            create_dir_private(made).unwrap();
        }
        State::open(&dirs.data.join(files::SYNC)).unwrap();
        let mut running = Running::default();
        running.seen = written(&dirs.data.join(files::SYNC), &root);
        running.turn(&dirs, &root);
        assert!(running.reading.is_none(), "nothing changed");
        // There is no store here, so this read stops before it would ask for a key.
        rename_within(home.path(), Path::new("vault"), Path::new("moved")).unwrap();
        create_dir_private(&root).unwrap();
        running.turn(&dirs, &root);
        assert!(running.reading.is_some(), "read");
    }

    #[test]
    fn a_daemon_that_ends_does_not_wait_for_a_read() {
        let mut running = Running::default();
        let (release, read) = blocked();
        assert_eq!(running.look(at(1), Instant::now(), vault(), read), None);
        let (left, gone) = mpsc::channel();
        thread::spawn(move || {
            drop(running);
            left.send(()).unwrap();
        });
        assert_eq!(gone.recv_timeout(HUNG / 2), Ok(()));
        drop(release);
    }

    #[test]
    fn a_look_that_finds_nothing_to_run_looks_again_later() {
        let mut running = Running::default();
        let now = Instant::now();
        let first = under();
        running.held = Some(([1; 32], first.threads));
        looks(&mut running, at(1), now, || Ok(None));
        assert!(running.held.is_none() && running.ending.is_some());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        looks(&mut running, at(1), now, || Ok(None));
        idle(&mut running, at(1), now + AGAIN - Duration::from_millis(1));
        let second = under();
        looks(&mut running, at(1), now + AGAIN, move || {
            runs(1, second.threads)
        });
        assert_eq!(held_stamp(&running), Some([1; 32]));
        // What was due has been done.
        idle(&mut running, at(1), now + AGAIN * 2);
    }

    #[test]
    fn off_written_by_another_process_ends_the_threads_once_it_is_read() {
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
        finished(&running);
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
        let secrets = MemorySecrets::default();
        let held = keys("http://127.0.0.1:1").encode().unwrap();
        secrets.store("keys", &held).unwrap();
        secrets.store("ticket", b"a ticket").unwrap();
        State::open(&dirs.data.join(files::SYNC)).unwrap();
        let joined = Joined {
            _home: home,
            vault: vault.root,
            dirs,
            secrets,
        };
        joined.index();
        joined
    }

    fn put(vault: &Path, rel: &str, text: &str) {
        write_atomic(vault, Path::new(rel), text.as_bytes(), Privacy::Private).unwrap();
    }

    impl Joined {
        /// A pass of the index over the vault.
        fn index(&self) {
            let vault = Vault::open(&self.vault).unwrap();
            brain_index::Index::open(&self.dirs.data)
                .unwrap()
                .reindex(&vault, SystemClock.now())
                .unwrap();
        }

        /// Whether a read finds that the record does not name this folder.
        fn unsettled(&self) -> bool {
            self.read().err().is_some_and(|e| e.is::<Unsettled>())
        }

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
        here.state().forget_folder(Id([7; 16])).unwrap();
        let none = here.stamp();
        here.set_folder(8, "another vault", "team");
        assert_eq!(here.stamp(), none);
    }

    #[test]
    fn the_vault_the_save_folder_and_which_log_a_folder_is_are_in_the_stamp() {
        let with = |root: &str, id: &str, save: &str, log: u8, folder: Option<DirId>| {
            let folders = [(Id([log; 16]), PathBuf::from("f"))];
            let (root, save) = (Path::new(root), Path::new(save));
            stamp(b"keys", "ticket", (root, id, folder), save, 0, &folders)
        };
        let of = |root, id, save, log| with(root, id, save, log, None);
        let folder = |file| Some(DirId::Windows { volume: 1, file });
        assert_ne!(
            with("v", "1", "s", 1, folder(1)),
            with("v", "1", "s", 1, folder(2))
        );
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
        assert!(here.unsettled());
    }

    #[test]
    fn a_folder_the_record_does_not_name_yet_starts_nothing_until_a_pass_takes_it() {
        let here = joined();
        let first = here.stamp().expect("a team");
        let parent = here.vault.parent().unwrap();
        rename_within(parent, Path::new("vault"), Path::new("moved")).unwrap();
        // Nothing at the path is no folder the record names.
        assert!(here.unsettled());
        create_dir_private(&here.vault).unwrap();
        put(&here.vault, "b.md", "two\n");
        // No key is asked for to find that out: a read that reached them would miss the ticket.
        here.secrets.forget("ticket").unwrap();
        assert!(here.unsettled());

        here.index();
        here.secrets.store("ticket", b"a ticket").unwrap();
        // As after a disk is mounted again: the same vault, and threads started anew.
        assert_ne!(here.stamp().expect("a team"), first);
    }

    const OTHER_MARK: &str = "id = \"00000000-0000-7000-8000-000000000000\"\nmade = false\n";

    #[test]
    fn a_folder_whose_mark_does_not_name_the_vault_starts_nothing_and_is_said() {
        let here = joined();
        for (mark, why) in [
            (OTHER_MARK, "names another vault"),
            ("not a mark", "cannot read .brain"),
        ] {
            put(&here.vault, ".brain", mark);
            let found = here.read().map(|_| None);
            let mut running = Running::default();
            let said = looks(&mut running, at(1), Instant::now(), move || found).expect(mark);
            assert!(said.contains(why), "{said}");
            assert!(said.contains("sync is off until"), "{said}");
        }
        remove(&here.vault.join(".brain")).unwrap();
        assert!(here.stamp().is_some());
    }

    #[test]
    fn a_bad_mark_ends_what_runs_is_said_once_and_a_write_is_read_at_once() {
        fn marked() -> Found {
            Err(Marked("why".into()).into())
        }
        let first = under();
        let mut running = running(first.threads);
        let now = Instant::now();
        let said = looks(&mut running, at(1), now, marked);
        assert_eq!(
            said.as_deref(),
            Some("sync did not start: why; sync is off until .brain is mended or taken out")
        );
        assert!(running.held.is_none() && running.ending.is_some());
        drop(first.release);
        assert!(running.ending.as_ref().unwrap().ended_within(HUNG));
        assert_eq!(looks(&mut running, at(1), now, marked), None);
        idle(&mut running, at(1), now);
        // No minute is waited out, as after a failure that may have asked for a key.
        assert_eq!(looks(&mut running, at(2), now, marked), None);
        // And it is looked at again with nothing written.
        assert_eq!(looks(&mut running, at(2), now + AGAIN, marked), None);
    }

    #[test]
    fn another_mark_is_read_though_sync_db_was_not_written() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let root = home.path().join("vault");
        for made in [&dirs.data, &root] {
            create_dir_private(made).unwrap();
        }
        State::open(&dirs.data.join(files::SYNC)).unwrap();
        put(&root, ".brain", OTHER_MARK);
        let mut running = Running::default();
        running.seen = written(&dirs.data.join(files::SYNC), &root);
        running.turn(&dirs, &root);
        assert!(running.reading.is_none(), "nothing changed");
        put(
            &root,
            ".brain",
            &OTHER_MARK.replace("000000000000", "000000000001"),
        );
        running.turn(&dirs, &root);
        assert!(running.reading.is_some(), "read");
    }

    /// A write that is still in the log leaves `sync.db` itself as it was.
    #[test]
    fn a_write_of_sync_db_or_of_its_log_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join(files::SYNC);
        assert_eq!(written(&db, dir.path()), None);
        write_atomic(dir.path(), Path::new(files::SYNC), b"", Privacy::Private).unwrap();
        let alone = written(&db, dir.path()).expect("there");
        let log = db.with_extension("db-wal");
        let log = log.strip_prefix(dir.path()).unwrap();
        write_atomic(dir.path(), log, b"", Privacy::Private).unwrap();
        assert_ne!(written(&db, dir.path()), Some(alone));
    }

    #[test]
    fn reading_makes_no_sync_db() {
        let here = joined();
        let db = here.dirs.data.join(files::SYNC);
        remove(&db).unwrap();
        assert!(here.read().unwrap().is_none());
        assert!(!db.exists());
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
    fn keys_with_no_ticket_are_said_and_a_folder_brain_never_read_is_not_yet_taken() {
        let here = joined();
        let net = Net {
            secrets: Box::new(MemorySecrets {
                items: Mutex::new(here.secrets.items.lock().unwrap().clone()),
            }),
            test: true,
        };
        let elsewhere = read(&here.dirs, &here.vault.join("elsewhere"), &net);
        assert!(elsewhere.is_err_and(|e| e.is::<Unsettled>()));
        here.secrets.forget("ticket").unwrap();
        let why = here.read().err().expect("refused").to_string();
        assert_eq!(why, "this computer holds no ticket");
    }
}
