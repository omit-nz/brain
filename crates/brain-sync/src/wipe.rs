//! What a removed computer does: delete the copies it received that still match what sync last
//! wrote, and report it. Never on a refusal alone, and never on a folder `Revoke` of an owner.

use std::path::PathBuf;

use anyhow::Result;
use brain_note::Vault;
use brain_seal::Receipt;
use brain_wire::Id;

use crate::keys::Keys;
use crate::state::State;

/// Records that the wipe has started, then for each folder deletes each received file that still
/// matches, writes counts to `sync-wipe.log` (no names), drops the rows, merge bases and mapping,
/// and leaves the seed, which the caller forgets last (`Keys::forget`, on the `Secrets` it holds)
/// once this has returned for a whole computer. A folder that is away is waited for.
pub fn wipe(state: &State, vault: &Vault, folders: &[(Id, PathBuf)], keys: &Keys) -> Result<()> {
    let _ = (state, vault, folders, keys);
    todo!("Task 14")
}

/// The receipt of `log`'s wipe, built from the record in `sync.db`, none when there is none.
pub fn receipt(state: &State, keys: &Keys, log: Id) -> Result<Option<Receipt>> {
    let _ = (state, keys, log);
    todo!("Task 14")
}
