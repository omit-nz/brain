//! What a removed computer does: delete the copies it received that still match what sync last
//! wrote, and report it. Never on a refusal alone, and never on a folder `Revoke` of an owner.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use brain_note::Vault;
use brain_platform::fs::{Privacy, remove_unchanged, write_atomic};
use brain_seal::{Held, RECEIPT, Receipt, Role, Team};
use brain_wire::{Id, ReceiptBody};

use crate::folder::FolderError;
use crate::folder::names::{Shared, in_vault, sha, shared};
use crate::keys::{Access, Keys};
use crate::log::{self, SyncError};
use crate::state::{FileRow, Origin, State};
use crate::transport::Transport;

/// The counts of every wipe, one line each and no names, in the data folder.
pub const WIPE_LOG: &str = "sync-wipe.log";

/// Records that the wipe has started, then for each folder deletes each received file that still
/// matches, writes counts to `sync-wipe.log` (no names), drops the rows, merge bases and mapping,
/// and leaves the seed, which the caller forgets last (`Keys::forget`, on the `Secrets` it holds)
/// once this has returned for a whole computer. A folder that is away is waited for.
///
/// Only the control entries held decide, as the last pull left them: a folder is wiped when the
/// team log removed this computer, or when the folder log revoked it and it is not an owner's.
/// A refusal, a 403 or a forked log leaves no such entry, so it deletes nothing. Nothing is
/// deleted in a folder the person never said yes for: its files are left and counted.
///
/// A wipe already running is finished first, whatever the entries held say now: a later removal of
/// the same log starts its own once the receipt of this one is taken, and a later grant is applied
/// only then (`team::accept` and `folder::apply` refuse until it is).
pub fn wipe(state: &State, vault: &Vault, folders: &[(Id, PathBuf)], keys: &Keys) -> Result<()> {
    for (log, folder) in folders {
        if state.wipe(*log)?.is_none() {
            let Some(removal_seq) = removal(state, keys, *log)? else {
                continue;
            };
            state.start_wipe(*log, removal_seq)?;
        }
        wipe_folder(state, vault, *log, folder)?;
    }
    Ok(())
}

/// The receipt of `log`'s wipe, built from the record in `sync.db`, none when there is none.
pub fn receipt(state: &State, keys: &Keys, log: Id) -> Result<Option<Receipt>> {
    let Some(record) = state.wipe(log)? else {
        return Ok(None);
    };
    let held = log::held(state, keys, log).map_err(anyhow::Error::from)?;
    let device = held
        .team
        .as_ref()
        .and_then(|team| keys.device_in_team(team));
    let device = device.or_else(|| held.folder.as_ref().and_then(|f| keys.device_in_folder(f)));
    let device = device.context("no log held lists this computer")?;
    let identity = keys.seed.identity(keys.org.0);
    let unsigned = Receipt {
        device,
        log: log.0,
        removal_seq: record.removal_seq,
        accepted_ms: state.consent(log)?,
        deleted: record.deleted,
        left: record.left,
        waiting: record.waiting,
        at_ms: log::now_ms(),
        signature: identity.sign(RECEIPT, &[]),
    };
    Ok(Some(unsigned.sign(&identity)))
}

/// Seals `log`'s receipt under the last key of it this computer holds and posts it. True when the
/// relay took one. Once a wipe waits on nothing its record goes, and with it everything held of
/// the log; a wipe still waiting keeps it, and its next receipt replaces this one.
pub fn send_receipt(
    state: &State,
    transport: &dyn Transport,
    access: &Access,
    keys: &Keys,
    log: Id,
) -> Result<bool, SyncError> {
    let store = |e: anyhow::Error| SyncError::Store(format!("{e:#}"));
    let Some(receipt) = receipt(state, keys, log).map_err(store)? else {
        return Ok(false);
    };
    let held = log::held(state, keys, log)?;
    // A computer that never held a key of the log has nothing to seal for, and no copy to report.
    let Some((epoch, key)) = held.last_key else {
        return Ok(false);
    };
    let sealed = receipt.seal(keys.org.0, epoch, &key);
    log::post_receipt(transport, access, keys.org, log, &ReceiptBody { sealed })?;
    if receipt.waiting == 0 {
        state.finish_wipe(log, receipt.removal_seq).map_err(store)?;
        state.forget_log(log).map_err(store)?;
    }
    Ok(true)
}

/// The entry a wipe of `log` rests on, or none when the entries held do not remove this computer.
fn removal(state: &State, keys: &Keys, log: Id) -> Result<Option<u64>> {
    let held = log::held(state, keys, log).map_err(anyhow::Error::from)?;
    let me = keys.seed.access(keys.org.0).verifying_key().to_bytes();
    let team = held.team.as_ref();
    let from_team = team.and_then(|team| {
        let removed = team.removed().into_iter().find(|r| r.access == me);
        removed.map(|r| r.until_seq)
    });
    let member = held.folder.as_ref().and_then(|folder| {
        let members = folder.members().into_iter();
        members.into_iter().find(|m| m.access == me)
    });
    let revoked = match member.map(|m| m.right) {
        Some(Held::Removed { until_seq }) => Some(until_seq),
        _ => None,
    };
    Ok(match (from_team, revoked) {
        (_, Some(seq)) if from_team.is_some() || !team.is_some_and(|t| is_owner(t, me)) => {
            Some(seq)
        }
        // A team removal cuts the folder at the head the relay held then.
        (Some(_), None) => Some(state.high_water(log)?.map_or(0, |head| head.seq)),
        _ => None,
    })
}

/// Whether the team lists the computer with access key `me` as an owner's.
fn is_owner(team: &Team, me: [u8; 32]) -> bool {
    let people = team.people();
    team.computers().iter().any(|c| {
        c.device.access == me
            && people
                .iter()
                .any(|p| p.id == c.person && p.role == Role::Owner)
    })
}

fn wipe_folder(state: &State, vault: &Vault, log: Id, folder: &Path) -> Result<()> {
    let rows = state.files(log)?;
    let shared = match shared(vault, folder) {
        Ok(shared) => shared,
        // Its rows, its mapping and the seed stay; the wipe finishes when it is back.
        Err(FolderError::Away) => {
            let waiting = rows.iter().filter(|r| r.origin == Origin::Received).count();
            return state.wipe_counts(log, 0, count(waiting));
        }
        Err(FolderError::Io(e)) => return Err(e.into()),
        Err(FolderError::State(e)) => return Err(e),
    };
    let consented = state.consent(log)?.is_some();
    for row in rows {
        let deleted = consented && row.origin == Origin::Received && delete(vault, &shared, &row);
        state.wiped_file(log, row.file, deleted.then_some(row.path.as_str()))?;
    }
    // What is left is every file still there: its own, changed since, or added since.
    let left = files_in(&shared.at)?;
    state.wipe_counts(log, count(left), 0)?;
    note(state, log)?;
    state.forget_files(log)?;
    state.forget_wal()
}

/// Deletes a received file that still holds what sync wrote. One already gone counts as deleted
/// when sync had written it, since a wipe cut short after the delete finds it so.
fn delete(vault: &Vault, shared: &Shared, row: &FileRow) -> bool {
    let rel = in_vault(shared, &row.path);
    let unchanged = |now: &[u8]| sha(now) == row.body_hash;
    match remove_unchanged(&vault.root, &rel, &unchanged) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => row.written,
        // Changed since, or reached through a link: left.
        Err(_) => false,
    }
}

/// The plain files under `dir`, hidden ones and links aside.
fn files_in(dir: &Path) -> Result<usize> {
    let mut found = 0;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            found += files_in(&entry.path())?;
        } else if kind.is_file() {
            found += 1;
        }
    }
    Ok(found)
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Adds the wipe's counts to `sync-wipe.log`: the log id, which names nothing, and three numbers.
fn note(state: &State, log: Id) -> Result<()> {
    let record = state.wipe(log)?.context("a wipe with no record")?;
    let dir = state.data_dir()?;
    let mut text = match std::fs::read(dir.join(WIPE_LOG)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    text.extend(
        format!(
            "{} {} removal {} deleted {} left {}\n",
            log::now_ms(),
            log.hex(),
            record.removal_seq,
            record.deleted,
            record.left
        )
        .bytes(),
    );
    write_atomic(&dir, Path::new(WIPE_LOG), &text, Privacy::Private)?;
    Ok(())
}
