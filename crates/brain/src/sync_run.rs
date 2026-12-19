//! The daemon's side of team sync: the socket the threads hold, and starting them once this
//! computer is in a team.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use brain_index::files;
use brain_index::store::Store;
use brain_platform::dirs::Dirs;
use brain_sync::keys::TICKET_ITEM;
use brain_sync::pass::SyncPass;
use brain_sync::threads::{Link, Threads, Waiters};
use brain_sync::{Access, Keys, Offline, Pushes, Secrets, State, SystemSecrets};
use brain_wire::{Id, Prove};

use crate::out::terminal;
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

/// The threads of sync, if this computer has any to run.
#[derive(Default)]
pub struct Running {
    threads: Option<Threads>,
    /// What `sync.db` looked like when a start was last tried, so one that found no team is
    /// tried again only once the file has been written.
    tried: Option<[Option<SystemTime>; 2]>,
}

impl Running {
    /// Starts sync once there is a team and ends it once there is none. Called on the daemon's
    /// own wakes: it only looks at files until `sync.db` changes.
    pub fn turn(&mut self, dirs: &Dirs, vault: &Path) {
        let db = dirs.data.join(files::SYNC);
        if !db.exists() {
            self.threads = None;
            self.tried = None;
            return;
        }
        if self.threads.is_some() {
            return;
        }
        let written = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
        let now = [written(&db), written(&db.with_extension("db-wal"))];
        if self.tried.replace(now) == Some(now) {
            return;
        }
        match start(dirs, vault) {
            Ok(threads) => self.threads = threads,
            Err(e) => eprintln!("{}", terminal(&format!("sync did not start: {e:#}"))),
        }
    }

    /// A note was saved, moved or removed.
    pub fn saved(&self) {
        if let Some(threads) = &self.threads {
            threads.saved();
        }
    }
}

/// None for a computer in no team, or with sync off.
fn start(dirs: &Dirs, vault: &Path) -> Result<Option<Threads>> {
    let db = dirs.data.join(files::SYNC);
    if State::open(&db)?.is_off()? {
        return Ok(None);
    }
    let secrets = SystemSecrets(dirs);
    let Some(keys) = Keys::load(&secrets)? else {
        return Ok(None);
    };
    let ticket = secrets
        .load(TICKET_ITEM)?
        .context("this computer holds no ticket")?;
    let ticket = String::from_utf8(ticket.to_vec()).context("the ticket is not text")?;
    let access = || Access {
        key: keys.seed.access(keys.org.0),
        ticket: ticket.clone(),
    };
    let store = Store::open(&dirs.data)?;
    let id = store
        .vault_id(vault)?
        .context("brain has no record of this vault")?;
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
        db,
        vault: vault.to_path_buf(),
        save: store.save_folder(&id)?,
        say: |said| eprintln!("{}", terminal(said)),
    };
    let threads = Threads::start(Arc::new(pass), Arc::new(link), Waiters::default())?;
    Ok(Some(threads))
}
