//! What the sync threads run: the team log, then each shared folder pulled, applied, read and
//! pushed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use brain_note::{Vault, rel_key};
use brain_seal::ActorKind;
use brain_wire::{Id, Request, Response};
use sha2::{Digest, Sha256};

use crate::folder::{Here, apply, local_changes};
use crate::log::{self, Local, SyncError, pull, push};
use crate::threads::{Passes, Unsent, Work};
use crate::{Access, FolderError, Keys, Offline, State, Transport};

/// How many times a folder is pulled and pushed again after the log moved on under it.
const TRIES: u32 = 5;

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
                (self.say)(&format!("sync: {e:#}"));
                Err(Unsent)
            }
        }
    }
}

impl<T: Transport> SyncPass<T> {
    /// Whether everything asked for was done. One folder that fails holds back no other.
    fn pass(&self, work: &Work, relay: &Until<'_, T>) -> Result<bool> {
        let state = State::open(&self.db)?;
        if state.is_off()? {
            return Ok(true);
        }
        let mut done = true;
        if work.full || work.team || work.moved.contains_key(&self.keys.org) {
            done = self.told(None, self.team_log(&state, relay));
        }
        for (log, folder) in state.folders()? {
            if relay.stop.load(Ordering::SeqCst) {
                return Ok(false);
            }
            if work.full || work.saved || work.moved.contains_key(&log) {
                let synced = self.folder(&state, relay, log, &folder);
                if let Err(e) = &synced
                    && refused(e)
                {
                    done &= self.told(None, self.team_log(&state, relay));
                }
                done &= self.told(Some(&folder), synced);
            }
        }
        Ok(done)
    }

    fn told(&self, folder: Option<&Path>, done: Result<()>) -> bool {
        let Err(e) = done else { return true };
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

    fn folder(&self, state: &State, relay: &Until<'_, T>, log: Id, folder: &Path) -> Result<()> {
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
            let done = apply(state, &vault, folder, log, &pulled, &here)
                .and_then(|_| local_changes(state, &vault, folder, &here));
            let changes = match done {
                // Nothing is sent for a folder that is away, and its return is a save.
                Err(FolderError::Away) => return Ok(()),
                done => done?.changes,
            };
            if changes.is_empty() {
                return Ok(());
            }
            match push(state, relay, &self.access, log, &self.keys, &changes) {
                Err(SyncError::Conflict) => {}
                pushed => return self.unmark(state, &vault, folder, &changes, &pushed?.left_out),
            }
        }
        Err(SyncError::Conflict).context("the folder kept moving")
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
