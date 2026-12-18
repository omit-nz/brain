//! The joining, removal, wipe and recovery interfaces as the plan freezes them: names and
//! signatures. The behaviour comes with Tasks 10, 14 and 16, and nothing here calls it.

use std::path::PathBuf;

use anyhow::Result;
use brain_note::Vault;
use brain_seal::{Folder, Receipt, Team};
use brain_sync::join::{Approved, Approving, Invite, JoinError, Joining, Pending};
use brain_sync::keys::{Access, Keys};
use brain_sync::recovery;
use brain_sync::remove::{Finding, Removal, audit, remove_device, remove_from_folder};
use brain_sync::wipe::{receipt, wipe};
use brain_sync::{State, Transport};
use brain_wire::{Id, RecoveryState};

type Folders<'a> = &'a [(Id, PathBuf)];

#[test]
fn joining_has_two_sides_and_a_welcome_at_the_end() {
    let _ = Invite {
        relay: "https://relay.example".into(),
        org: Id([1; 16]),
        log: None,
        ticket: "t".into(),
        inviter: [2; 32],
        genesis: [3; 32],
    };
    let _ = JoinError::Expired;
    let _ = Joining::start;
    let _ = Joining::poll;
    let _ = Joining::finish;
    let _ = Approving::open;
    let _ = Approving::challenge;
    let _ = Approving::approve;
    let _ = Approving::resume;
    let _ = |approved: Approved| match approved {
        Approved::Welcome(welcome) => welcome.request,
        Approved::Waiting(Pending { request, .. }) => request,
    };
}

#[test]
fn removal_and_the_wipe_keep_their_signatures() {
    let _ = Removal {
        done: vec![],
        waiting: vec![],
    };
    let _ = Finding::RevokeWithoutNewEpoch {
        folder: Id([0; 16]),
    };
    let _ = remove_device;
    let _ = remove_from_folder;
    let _: fn(&Team, &[Folder]) -> Vec<Finding> = audit;
    let _: fn(&State, &Vault, Folders<'_>, &Keys) -> Result<()> = wipe;
    let _: fn(&State, &Keys, Id) -> Result<Option<Receipt>> = receipt;
}

#[test]
fn a_recovery_is_started_vetoed_and_released() {
    let _ = recovery::start;
    let _ = recovery::veto;
    let _ = recovery::release;
    let _: fn(&dyn Transport, &Access) -> Result<RecoveryState> = recovery::status;
}
