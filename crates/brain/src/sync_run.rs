//! The daemon's side of team sync: the socket the threads hold, and starting them once this
//! computer is in a team.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use brain_index::files;
use brain_index::store::Store;
use brain_platform::dirs::Dirs;
use brain_platform::fs::file_id;
use brain_sync::pass::SyncPass;
use brain_sync::threads::{Link, Passes, Threads, Unsent, Waiters, Work};
use brain_sync::{Access, Keys, Offline, Pushes, State};
use brain_wire::{Id, Prove};
use sha2::{Digest, Sha256};

use crate::out::terminal;
use crate::sync::Net;
use crate::sync_asks;
use crate::sync_http::{Https, Socket};

/// A socket that stayed up this long starts the backoff over.
const STEADY: Duration = Duration::from_secs(60);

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

/// The threads, ended and waited for when dropped, so no old pass runs beside a new one.
pub struct Started(Option<Threads>);

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(threads) = self.0.take() {
            threads.stop();
        }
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

/// How long after a failed start it is tried again, on a wake the daemon makes anyway.
const AGAIN: Duration = Duration::from_secs(60);

/// What is running, if this computer has anything to sync.
pub struct Running<H = Started> {
    held: Option<(Stamp, H)>,
    /// As of the last look.
    seen: Written,
    again: Option<Instant>,
    said: Option<String>,
}

impl<H> Default for Running<H> {
    fn default() -> Running<H> {
        Running {
            held: None,
            seen: None,
            again: None,
            said: None,
        }
    }
}

impl<H> Running<H> {
    /// Starts, ends or restarts as `read` says, which is asked only once `sync.db` has been
    /// written or a failed try is due again. `read` gives None where nothing is to run.
    fn look<S>(
        &mut self,
        at: Written,
        now: Instant,
        read: impl FnOnce() -> Result<Option<(Stamp, S)>>,
        start: impl FnOnce(S) -> Result<H>,
    ) {
        if at.is_none() {
            self.held = None;
            self.seen = None;
            self.again = None;
            return;
        }
        if std::mem::replace(&mut self.seen, at) == at && self.again.is_none_or(|due| now < due) {
            return;
        }
        self.again = None;
        let done = read().and_then(|wanted| {
            let Some((stamp, setup)) = wanted else {
                self.held = None;
                // Keys are saved after `sync.db` is last written when a team is made or joined.
                self.again = Some(now + AGAIN);
                return Ok(());
            };
            if self.held.as_ref().is_none_or(|(held, _)| *held != stamp) {
                self.held = None;
                self.held = Some((stamp, start(setup)?));
            }
            Ok(())
        });
        match done {
            Ok(()) => self.said = None,
            Err(e) => {
                self.again = Some(now + AGAIN);
                let said = format!("sync did not start: {e:#}");
                if self.said.as_ref() != Some(&said) {
                    eprintln!("{}", terminal(&said));
                    self.said = Some(said);
                }
            }
        }
    }
}

impl Running {
    /// Called on the daemon's own wakes: it only looks at files until `sync.db` changes.
    pub fn turn(&mut self, dirs: &Dirs, vault: &Path) {
        self.look(
            written(&dirs.data.join(files::SYNC)),
            Instant::now(),
            || read(dirs, vault),
            |setup| start(dirs, vault, setup),
        );
    }

    /// A window was answered: what it saved may not show in `sync.db`.
    pub fn look_again(&mut self) {
        self.seen = None;
    }

    /// A note was saved, moved or removed.
    pub fn saved(&self) {
        if let Some((_, Started(Some(threads)))) = &self.held {
            threads.saved();
        }
    }
}

/// The thread that asks about waiting requests in windows. A join waits there for minutes, so it
/// is never the daemon's loop.
#[derive(Default)]
pub struct Asking {
    thread: Option<JoinHandle<()>>,
    /// The queue as it was when last asked about: one that could not be asked is not asked
    /// again until it changes.
    asked: Vec<PathBuf>,
}

impl Asking {
    /// Called on the daemon's own wakes.
    /// Whether a window has been answered since the last call.
    pub fn turn(&mut self, dirs: &Dirs) -> bool {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return false;
        }
        let answered = self.thread.take().is_some();
        if let Err(e) = sync_asks::drop_stale(dirs) {
            eprintln!("{}", terminal(&format!("sync: {e:#}")));
        }
        let waiting: Vec<PathBuf> = match sync_asks::waiting(dirs) {
            Ok(waiting) => waiting.into_iter().map(|(path, _)| path).collect(),
            Err(_) => return answered,
        };
        if waiting.is_empty() || waiting == self.asked {
            self.asked = waiting;
            return answered;
        }
        self.asked = waiting;
        let dirs = dirs.clone();
        self.thread = Some(thread::spawn(move || {
            if let Err(e) = sync_asks::serve(&dirs) {
                eprintln!("{}", terminal(&format!("sync: {e:#}")));
            }
        }));
        answered
    }
}

/// A pass that runs only while no folder or `sync.db` is being set aside.
struct Alone(SyncPass<Https>, Dirs);

impl Passes for Alone {
    fn run(&self, work: &Work, stop: &AtomicBool) -> Result<(), Unsent> {
        let _passing = sync_asks::passing(&self.1).map_err(|_| Unsent)?;
        self.0.run(work, stop)
    }
}

struct Setup {
    keys: Keys,
    ticket: String,
    save: PathBuf,
}

/// None for a computer in no team, or with sync off.
fn read(dirs: &Dirs, vault: &Path) -> Result<Option<(Stamp, Setup)>> {
    if State::open(&dirs.data.join(files::SYNC))?.is_off()? {
        return Ok(None);
    }
    let net = Net::of(dirs);
    let Some(keys) = net.keys()? else {
        return Ok(None);
    };
    let ticket = net.access(&keys)?.ticket;
    let folders = State::open(&dirs.data.join(files::SYNC))?.folders()?;
    let store = Store::open(&dirs.data)?;
    let id = store
        .vault_id(vault)?
        .context("brain has no record of this vault")?;
    let save = store.save_folder(&id)?;
    let mut stamp = Sha256::new();
    stamp.update(&*keys.encode()?);
    stamp.update(&ticket);
    stamp.update(save.as_os_str().as_encoded_bytes());
    // A folder newly shared or accepted is synced by the full pass a restart asks for.
    for (log, folder) in folders {
        stamp.update(log.0);
        stamp_folder(&mut stamp, &folder);
    }
    let setup = Setup { keys, ticket, save };
    Ok(Some((stamp.finalize().into(), setup)))
}

/// A folder's path, and which folder is there: a reset puts a new one at the same path, which
/// only a full pass fills again.
fn stamp_folder(stamp: &mut Sha256, folder: &Path) {
    stamp.update(folder.as_os_str().as_encoded_bytes());
    if let Ok(Some(id)) = file_id(folder) {
        stamp.update(id.file.to_le_bytes());
        stamp.update(id.birth_ns.to_le_bytes());
    }
}

fn start(dirs: &Dirs, vault: &Path, setup: Setup) -> Result<Started> {
    let Setup { keys, ticket, save } = setup;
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
    let pass = SyncPass {
        transport: Https::new(&keys.relay)?,
        access: access(),
        keys,
        db: dirs.data.join(files::SYNC),
        vault: vault.to_path_buf(),
        save,
        say: |said| eprintln!("{}", terminal(said)),
    };
    let pass = Alone(pass, dirs.clone());
    let threads = Threads::start(Arc::new(pass), Arc::new(link), Waiters::default())?;
    Ok(Started(Some(threads)))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use anyhow::bail;
    use brain_platform::fs::{create_dir_private, rename_within};

    use super::*;

    #[test]
    fn a_new_folder_at_the_same_path_is_stamped_anew() {
        let dir = tempfile::tempdir().unwrap();
        let plans = dir.path().join("plans");
        let stamped = || {
            let mut stamp = Sha256::new();
            stamp_folder(&mut stamp, &plans);
            Stamp::from(stamp.finalize())
        };
        create_dir_private(&plans).unwrap();
        let before = stamped();
        assert_eq!(before, stamped());
        rename_within(dir.path(), Path::new("plans"), Path::new("set aside")).unwrap();
        create_dir_private(&plans).unwrap();
        assert_ne!(before, stamped());
    }

    /// Counts how many are running.
    struct Held(Rc<Cell<u32>>);

    impl Drop for Held {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    struct Daemon {
        running: Running<Held>,
        live: Rc<Cell<u32>>,
        starts: u32,
        now: Instant,
        /// The second `sync.db` was last written in; None where there is none.
        db: Option<u64>,
    }

    impl Daemon {
        fn new() -> Daemon {
            Daemon {
                running: Running::default(),
                live: Rc::default(),
                starts: 0,
                now: Instant::now(),
                db: None,
            }
        }

        fn write(&mut self) {
            self.db = Some(self.db.unwrap_or(0) + 1);
        }

        /// One wake, where `wanted` is what the files and secrets say.
        fn turn(&mut self, wanted: Result<Option<u8>>) {
            let (live, starts) = (&self.live, &mut self.starts);
            let at = self.db.map(|second| {
                let time = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
                [Some(time), None]
            });
            self.running.look(
                at,
                self.now,
                || Ok(wanted?.map(|n| ([n; 32], ()))),
                |()| {
                    *starts += 1;
                    live.set(live.get() + 1);
                    Ok(Held(Rc::clone(live)))
                },
            );
        }
    }

    #[test]
    fn sync_starts_restarts_and_ends_with_what_the_files_say() {
        let mut d = Daemon::new();
        d.turn(Ok(Some(1)));
        assert_eq!((d.live.get(), d.starts), (0, 0), "no sync.db");

        d.write();
        d.turn(Ok(None));
        d.write();
        d.turn(Ok(Some(1)));
        d.write();
        d.turn(Ok(Some(1)));
        assert_eq!((d.live.get(), d.starts), (1, 1), "the same setup is kept");

        d.write();
        d.turn(Ok(Some(2)));
        assert_eq!((d.live.get(), d.starts), (1, 2), "a new ticket");

        d.write();
        d.turn(Ok(None));
        assert_eq!(d.live.get(), 0, "off");

        d.write();
        d.turn(Ok(Some(2)));
        assert_eq!((d.live.get(), d.starts), (1, 3), "on");

        d.db = None;
        d.turn(Ok(Some(2)));
        assert_eq!(d.live.get(), 0, "the team was left");
    }

    #[test]
    fn a_failed_start_is_tried_again_though_nothing_was_written() {
        let mut d = Daemon::new();
        d.write();
        d.turn((|| bail!("locked"))());
        d.turn(Ok(Some(1)));
        assert_eq!(d.starts, 0, "not before it is due");

        d.now += AGAIN;
        d.turn(Ok(Some(1)));
        assert_eq!((d.live.get(), d.starts), (1, 1));
    }
}
