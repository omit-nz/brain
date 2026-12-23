//! What the sync threads run: the team log, then each shared folder pulled, applied, read and
//! pushed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, ensure};
use brain_note::{Vault, rel_key};
use brain_seal::ActorKind;
use brain_wire::{Id, Request, Response};
use sha2::{Digest, Sha256};

use crate::folder::{Arrived, Here, apply, local_changes};
use crate::log::{self, Local, SyncError, pull, push};
use crate::recovery::note;
use crate::team::{Party, owner_pass};
use crate::threads::{Passes, Unsent, Work};
use crate::{Access, FolderError, Keys, Offline, State, Transport};

/// How many times a folder is pulled and pushed again after the log moved on under it.
const TRIES: u32 = 5;

/// What every member is told while a recovery waits.
pub const RECOVERY_WAITS: &str = "someone started recovering this team with its recovery kit. If no owner did, an owner replaces the kit now, which ends it";

/// One computer's passes.
pub struct SyncPass<T> {
    pub transport: T,
    pub keys: Keys,
    pub access: Access,
    /// `sync.db`, opened for each pass.
    pub db: PathBuf,
    pub vault: PathBuf,
    /// The save folder, relative to the vault, which is never sent.
    pub save: PathBuf,
    /// Told what a pass could not do.
    pub say: fn(&str),
}

/// Sends nothing once the threads are told to end.
struct Until<'a, T> {
    transport: &'a T,
    stop: &'a AtomicBool,
}

impl<T: Transport> Transport for Until<'_, T> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(Offline);
        }
        self.transport.send(req)
    }
}

impl<T: Transport + Send> Passes for SyncPass<T> {
    fn run(&self, work: &Work, stop: &AtomicBool) -> Result<(), Unsent> {
        let relay = Until {
            transport: &self.transport,
            stop,
        };
        match self.pass(work, &relay) {
            Ok(true) => Ok(()),
            Ok(false) => Err(Unsent),
            Err(e) => {
                if !stop.load(Ordering::SeqCst) {
                    (self.say)(&format!("sync: {e:#}"));
                }
                Err(Unsent)
            }
        }
    }
}

impl<T: Transport> SyncPass<T> {
    /// Whether everything asked for was done. One folder that fails holds back no other.
    fn pass(&self, work: &Work, relay: &Until<'_, T>) -> Result<bool> {
        // Gone once the team is left: opening it would make it again.
        if !self.db.try_exists()? {
            return Ok(true);
        }
        let state = State::open(&self.db)?;
        if state.is_off()? || state.recovering()? {
            return Ok(true);
        }
        let mut done = true;
        if work.full || work.team || work.moved.contains_key(&self.keys.org) {
            done = self.told(relay, None, self.team_log(&state, relay));
            // With the team log unread there is nothing to bring the folders in step with.
            if done {
                done = self.told(relay, None, self.owners(&state, relay));
                done &= self.told(relay, None, self.waits(&state, relay));
            }
        }
        let folders = state.folders()?;
        // A head of a log with no folder here: read once, so that the folder can be offered.
        for log in work.moved.keys() {
            let mapped = folders.iter().any(|(held, _)| held == log);
            if *log != self.keys.org && !mapped && state.control(*log)?.is_empty() {
                done &= self.told(relay, None, self.learn(&state, relay, *log));
            }
        }
        for (log, folder) in folders {
            if relay.stop.load(Ordering::SeqCst) {
                return Ok(false);
            }
            // Files are read only once they have settled, which a pushed head does not wait for.
            let reads = work.full || work.saved;
            if reads || work.moved.contains_key(&log) {
                let synced = self.folder(&state, relay, log, &folder, reads);
                if let Err(e) = &synced
                    && refused(e)
                {
                    done &= self.told(relay, None, self.team_log(&state, relay));
                }
                done &= self.told(relay, Some(&folder), synced);
            }
        }
        Ok(done)
    }

    /// Says what failed, unless it failed because the threads are ending.
    fn told(&self, relay: &Until<'_, T>, folder: Option<&Path>, done: Result<()>) -> bool {
        let Err(e) = done else { return true };
        if relay.stop.load(Ordering::SeqCst) {
            return false;
        }
        let what = folder.map_or_else(|| "the team".into(), |f| f.display().to_string());
        (self.say)(&format!("sync: {what}: {e:#}"));
        false
    }

    fn team_log(&self, state: &State, relay: &Until<'_, T>) -> Result<()> {
        let org = self.keys.org;
        let pulled = pull(state, relay, &self.access, org, &self.keys)?;
        if !pulled.held {
            state.set_cursor(org, pulled.cursor)?;
        }
        Ok(())
    }

    fn party<'a>(&'a self, state: &'a State, relay: &'a Until<'_, T>) -> Party<'a> {
        Party {
            transport: relay,
            state,
            access: &self.access,
            keys: &self.keys,
        }
    }

    /// Brings each folder's members in step with the team log, on an owner's computer.
    fn owners(&self, state: &State, relay: &Until<'_, T>) -> Result<()> {
        owner_pass(&self.party(state, relay)).context("bringing a shared folder's members in step")
    }

    /// Says that someone recovers the team with its kit, once for each time one is started.
    fn waits(&self, state: &State, relay: &Until<'_, T>) -> Result<()> {
        let before = state.release_ms()?;
        note(&self.party(state, relay)).context("asking whether a recovery waits")?;
        if state.release_ms()?.is_some_and(|now| before != Some(now)) {
            (self.say)(RECOVERY_WAITS);
        }
        Ok(())
    }

    fn learn(&self, state: &State, relay: &Until<'_, T>, log: Id) -> Result<()> {
        if pull(state, relay, &self.access, log, &self.keys)?.held {
            self.team_log(state, relay)?;
            pull(state, relay, &self.access, log, &self.keys)?;
        }
        Ok(())
    }

    /// One folder. `reads` says its own files are read and sent too.
    fn folder(
        &self,
        state: &State,
        relay: &Until<'_, T>,
        log: Id,
        folder: &Path,
        reads: bool,
    ) -> Result<()> {
        let vault = Vault::open(&self.vault)?;
        for _ in 0..TRIES {
            let pulled = pull(state, relay, &self.access, log, &self.keys)?;
            if pulled.held {
                self.team_log(state, relay)?;
                continue;
            }
            let here = Here {
                save: self.save.clone(),
                computer: self.computer(state)?,
            };
            let arrived = match apply(state, &vault, folder, log, &pulled, &here) {
                // Nothing is sent for a folder that is away, and its return is a save.
                Err(FolderError::Away) => return Ok(()),
                arrived => arrived?,
            };
            self.arrived(&arrived);
            // A file that could not be written holds the cursor, so it is tried again.
            ensure!(
                state.cursor(log)? >= pulled.cursor,
                "a teammate's change could not be written yet"
            );
            if !reads {
                return Ok(());
            }
            let changes = match local_changes(state, &vault, folder, &here) {
                Err(FolderError::Away) => return Ok(()),
                changed => changed?.changes,
            };
            if changes.is_empty() {
                return Ok(());
            }
            match push(state, relay, &self.access, log, &self.keys, &changes) {
                Err(SyncError::Conflict) => {}
                pushed => {
                    let left_out = pushed?.left_out;
                    for local in changes.iter().filter(|c| left_out.contains(&c.file)) {
                        (self.say)(&format!("sync: the relay would not take {}", local.path));
                    }
                    return self.unmark(state, &vault, folder, &changes, &left_out);
                }
            }
        }
        Err(SyncError::Conflict).context("the folder kept moving")
    }

    /// What a person should hear of a pull that was applied.
    fn arrived(&self, arrived: &Arrived) {
        for conflict in &arrived.conflicts {
            let copy = conflict.copy.display();
            (self.say)(&format!("sync: two versions, the other kept as {copy}"));
        }
        for left in &arrived.left_out {
            let path = left.path.display();
            (self.say)(&format!("sync: {path} was not written: {:?}", left.why));
        }
    }

    /// The name the team knows this computer by, for a conflict copy.
    fn computer(&self, state: &State) -> Result<String> {
        let named = log::team(state, &self.keys)?.and_then(|team| {
            let id = self.keys.device_in_team(&team)?;
            let found = team.computers().into_iter().find(|c| c.device.id == id);
            found.map(|c| c.device.computer)
        });
        Ok(named.unwrap_or_else(|| "this computer".into()))
    }

    /// Forgets the mark of each agent's write that has now been sent, so that a later write
    /// keeps its own.
    fn unmark(
        &self,
        state: &State,
        vault: &Vault,
        folder: &Path,
        sent: &[Local],
        left_out: &[Id],
    ) -> Result<()> {
        let folder = folder.canonicalize()?;
        let within = folder.strip_prefix(&vault.root)?;
        for local in sent {
            if local.actor != ActorKind::Agent || left_out.contains(&local.file) {
                continue;
            }
            if let Some(body) = &local.body {
                let path = rel_key(&within.join(&local.path));
                state.forget_agent_write(&path, Sha256::digest(body).into())?;
            }
        }
        Ok(())
    }
}

/// Whether the relay or the log turned this computer away, which the team log explains.
fn refused(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref(),
        Some(SyncError::Removed | SyncError::Refused(_))
    )
}
