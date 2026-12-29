//! What the sync threads run: the team log, then each shared folder pulled, applied, read and
//! pushed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, ensure};
use brain_index::vaults::mark_problem;
use brain_note::{Vault, rel_key};
use brain_platform::fs::{DirId, dir_id, is_folder};
use brain_seal::ActorKind;
use brain_wire::{Head, Id, Request, Response};
use sha2::{Digest, Sha256};

use crate::folder::{Arrived, Changed, Here, Judged, OwnedJudge, Why, apply, local_changes};
use crate::log::{self, Local, Most, Pushed, SyncError, TRIES, pull, pull_within, push};
use crate::team::{Party, owner_pass};
use crate::{Access, FolderError, Keys, Offline, State, Transport};

/// What one pass is asked to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Work {
    /// Everything, the team log first and local changes included: at start and after a
    /// reconnect.
    pub full: bool,
    /// A note in a shared folder was saved.
    pub saved: bool,
    /// The team log is to be pulled.
    pub team: bool,
    /// The heads the relay pushed, by log.
    pub moved: BTreeMap<Id, Head>,
}

/// What a failure is said of, beside a folder's path: the pass itself, or the team.
const PASS: &str = "";
const TEAM: &str = "the team";

/// A pass that did not finish, so its work is still to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsent;

/// One computer's passes.
pub struct SyncPass<T> {
    pub transport: T,
    pub keys: Keys,
    pub access: Access,
    /// `sync.db`, opened for each pass.
    pub db: PathBuf,
    pub vault: PathBuf,
    /// The identity of the folder at `vault` when this was made, none where the system gives none.
    pub folder_id: Option<DirId>,
    /// The vault's id: a pass runs the folders `sync.db` holds of it and no other.
    pub vault_id: String,
    /// The save folder, relative to the vault, which is never sent.
    pub save: PathBuf,
    /// What the index says of a text, by its path in the vault and the hash of its bytes: only one
    /// it clears is sent.
    pub judge: OwnedJudge,
    /// What one pull of a folder holds at most: `MOST`, or less in a test.
    pub most: Most,
    /// Told what a pass could not do.
    pub say: fn(&str),
    /// The failures said, by what each was said of, until that goes through, so that a save does
    /// not say them again.
    pub said: Mutex<BTreeSet<(String, String)>>,
}

/// Sends nothing once the threads are told to end, once sync is off or left on this computer, or
/// once another folder is at the vault's path.
struct Until<'a, T> {
    transport: &'a T,
    stop: &'a AtomicBool,
    db: &'a Path,
    vault: &'a Path,
    folder_id: Option<DirId>,
    vault_id: &'a str,
}

impl<T> Until<'_, T> {
    /// Whether the pass is to end, which is no failure to tell of: told to, sync is off or its
    /// `sync.db` gone, by whichever process, or another folder is at the vault's path, one whose
    /// `.brain` does not name this vault among them. What cannot be asked of `sync.db` ends it
    /// too, and the next pass says why where it cannot open it.
    fn ends(&self) -> bool {
        let off = State::open_for_mark(self.db).and_then(|state| state.is_off());
        // Nothing at the path is a vault that is away, not another folder. Where the system gives
        // no identity, only `.brain` says which folder this is.
        let another = dir_id(self.vault).is_ok_and(|now| now != self.folder_id)
            || mark_problem(self.vault, self.vault_id).is_some();
        self.stop.load(Ordering::SeqCst) || another || !matches!(off, Ok(false))
    }
}

impl<T: Transport> Transport for Until<'_, T> {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        // Asked of every request, so of a commit too.
        if self.ends() {
            return Err(Offline);
        }
        self.transport.send(req)
    }
}

impl<T: Transport> SyncPass<T> {
    /// `stop` turns true when the caller is to end: a pass looks at it between requests and before
    /// it asks the judge of a note, and returns `Unsent`, so a stop does not wait out a first sync.
    pub fn run(&self, work: &Work, stop: &AtomicBool) -> Result<(), Unsent> {
        let relay = Until {
            transport: &self.transport,
            stop,
            db: &self.db,
            vault: &self.vault,
            folder_id: self.folder_id,
            vault_id: &self.vault_id,
        };
        match self.pass(work, &relay) {
            Ok(done) => {
                self.went_through(PASS);
                if done { Ok(()) } else { Err(Unsent) }
            }
            Err(e) => {
                if !stop.load(Ordering::SeqCst) {
                    self.failed(PASS, format!("sync: {e:#}"));
                }
                Err(Unsent)
            }
        }
    }

    fn said(&self) -> MutexGuard<'_, BTreeSet<(String, String)>> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says a failure of `what` that was not said since that last went through.
    fn failed(&self, what: &str, line: String) {
        let key = (what.to_string(), line);
        if !self.said().contains(&key) {
            (self.say)(&key.1);
            self.said().insert(key);
        }
    }

    /// Forgets what was said of `what`, so that its next failure is news.
    fn went_through(&self, what: &str) {
        self.said().retain(|(of, _)| of != what);
    }

    /// Whether everything asked for was done. One folder that fails holds back no other.
    fn pass(&self, work: &Work, relay: &Until<'_, T>) -> Result<bool> {
        // Gone once the team is left, and never made again here.
        let Some(state) = State::open_existing(&self.db)? else {
            return Ok(true);
        };
        if state.is_off()? {
            return Ok(true);
        }
        let mut done = true;
        let asked = work.full || work.team || work.moved.contains_key(&self.keys.org);
        if asked {
            done = self.told(relay, TEAM, self.team_log(&state, relay));
            // With the team log unread there is nothing to bring the folders in step with.
            if done {
                done = self.told(relay, TEAM, self.owners(&state, relay));
            }
        }
        let folders = state.folders_of(&self.vault_id)?;
        // A head of a log with no folder here: read once, so that the folder can be offered.
        for log in work.moved.keys() {
            let mapped = folders.iter().any(|(held, _)| held == log);
            if *log != self.keys.org && !mapped && state.control(*log)?.is_empty() {
                done &= self.told(relay, TEAM, self.learn(&state, relay, *log));
            }
        }
        // Only here, so that a pushed log that fails beside a team log that does not stays said.
        if asked && done {
            self.went_through(TEAM);
        }
        for (log, path) in folders {
            let folder = self.vault.join(path);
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
                    done &= self.told(relay, TEAM, self.team_log(&state, relay));
                }
                let synced = synced.map(|sent| done &= sent);
                let what = folder.display().to_string();
                let through = self.told(relay, &what, synced);
                // A pass that read none of its files has not gone through it.
                if through && reads {
                    self.went_through(&what);
                }
                done &= through;
            }
        }
        Ok(done)
    }

    /// Says what failed, unless it failed because the threads are ending.
    fn told(&self, relay: &Until<'_, T>, what: &str, done: Result<()>) -> bool {
        let Err(e) = done else { return true };
        if relay.ends() {
            return false;
        }
        self.failed(what, format!("sync: {what}: {e:#}"));
        false
    }

    fn team_log(&self, state: &State, relay: &Until<'_, T>) -> Result<()> {
        let org = self.keys.org;
        loop {
            let pulled = pull(state, relay, &self.access, org, &self.keys)?;
            if !pulled.held {
                state.set_cursor(org, pulled.cursor)?;
            }
            if !pulled.more {
                return Ok(());
            }
        }
    }

    /// Brings each folder's members in step with the team log, on an owner's computer.
    fn owners(&self, state: &State, relay: &Until<'_, T>) -> Result<()> {
        let party = Party {
            transport: relay,
            state,
            access: &self.access,
            keys: &self.keys,
        };
        owner_pass(&party).context("bringing a shared folder's members in step")
    }

    fn learn(&self, state: &State, relay: &Until<'_, T>, log: Id) -> Result<()> {
        if pull(state, relay, &self.access, log, &self.keys)?.held {
            self.team_log(state, relay)?;
            pull(state, relay, &self.access, log, &self.keys)?;
        }
        Ok(())
    }

    /// One folder. `reads` says its own files are read and sent too. False where a text was held
    /// back at its commit, so that the folder is tried again, with nothing to say of it.
    fn folder(
        &self,
        state: &State,
        relay: &Until<'_, T>,
        log: Id,
        folder: &Path,
        reads: bool,
    ) -> Result<bool> {
        let vault = Vault::open(&self.vault)?;
        let mut tries = 0;
        while tries < TRIES {
            let pulled = pull_within(state, relay, &self.access, log, &self.keys, self.most)?;
            if pulled.held {
                self.team_log(state, relay)?;
                tries += 1;
                continue;
            }
            // Told to end while the files came down: what they brought is left for the next pass.
            if relay.ends() {
                return Ok(false);
            }
            let here = Here {
                save: self.save.clone(),
                computer: self.computer(state)?,
            };
            let arrived = match apply(state, &vault, folder, log, &pulled, &here) {
                // Nothing is sent for a folder that is away, and its return is a save.
                Err(FolderError::Away) => {
                    self.away(folder);
                    return Ok(true);
                }
                arrived => arrived?,
            };
            self.arrived(&arrived);
            // The rest of a long log is read before anything is sent on top of it.
            if pulled.more {
                continue;
            }
            if !reads {
                all_done(state, log, false)?;
                return Ok(true);
            }
            // Asked again: applying a pull takes a while, and what is read next must be of the
            // vault this pass was made for.
            if relay.ends() {
                return Ok(false);
            }
            // Each question opens the index, so a stop is not made to wait for them all.
            let judge = |path: &Path, text: [u8; 32]| match relay.stop.load(Ordering::SeqCst) {
                true => Judged::NotYet,
                false => (self.judge)(path, text),
            };
            let changed = match local_changes(state, &vault, folder, log, &here, &judge) {
                Err(FolderError::Away) => {
                    self.away(folder);
                    return Ok(true);
                }
                changed => changed?,
            };
            let Changed {
                changes,
                left_out,
                asked,
            } = changed;
            let unread = left_out.iter().any(|left| left.why == Why::NotRead);
            if changes.is_empty() {
                all_done(state, log, unread)?;
                return Ok(true);
            }
            // The upload before a commit can take minutes, in which a note is marked private or
            // sharing is turned off.
            let may_go = |file| {
                let cleared = asked.get(&file);
                cleared.is_some_and(|(path, text)| judge(path, *text) == Judged::Clear)
            };
            match push(
                state,
                relay,
                &self.access,
                log,
                &self.keys,
                &changes,
                &may_go,
            ) {
                Err(SyncError::Conflict) => tries += 1,
                pushed => {
                    let Pushed {
                        left_out,
                        held_back,
                        ..
                    } = pushed?;
                    for local in changes.iter().filter(|c| left_out.contains(&c.file)) {
                        (self.say)(&format!("sync: the relay would not take {}", local.path));
                    }
                    let unsent = [&left_out[..], &held_back].concat();
                    self.unmark(state, &vault, folder, &changes, &unsent)?;
                    all_done(state, log, unread)?;
                    return Ok(held_back.is_empty());
                }
            }
        }
        Err(SyncError::Conflict).context("the folder kept moving")
    }

    /// A folder that is not there says nothing. One that is there was found emptied, which nothing
    /// ends but a note put in it, so the person hears of it.
    fn away(&self, folder: &Path) {
        if is_folder(folder) {
            let folder = folder.display();
            (self.say)(&format!(
                "sync: {folder}: the folder holds none of its notes, and nothing is read or sent until a note is in it again"
            ));
        }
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
        unsent: &[Id],
    ) -> Result<()> {
        let folder = folder.canonicalize()?;
        let within = folder.strip_prefix(&vault.root)?;
        for local in sent {
            if local.actor != ActorKind::Agent || unsent.contains(&local.file) {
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

/// An error while a teammate's change waits, or a note here is `unread` by the index, so that the
/// folder is tried again.
fn all_done(state: &State, log: Id, unread: bool) -> Result<()> {
    ensure!(
        state.waiting(log)?.is_empty(),
        "a teammate's change could not be written yet"
    );
    ensure!(!unread, "a note brain has not read yet was not sent");
    Ok(())
}

/// Whether the relay or the log turned this computer away, which the team log explains.
fn refused(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref(),
        Some(SyncError::Removed | SyncError::Refused(_))
    )
}
