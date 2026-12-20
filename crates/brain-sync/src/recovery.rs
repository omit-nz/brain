//! A team recovered with the kit, after the relay's delay and unless an owner vetoes it.

use anyhow::Result;
use brain_wire::RecoveryState;

use crate::keys::{Access, Keys};
use crate::transport::Transport;

/// Starts a recovery with the kit's key; every member is told while it waits.
pub fn start(transport: &dyn Transport, access: &Access, keys: &Keys) -> Result<RecoveryState> {
    let _ = (transport, access, keys);
    todo!("Task 16")
}

/// An owner ends it.
pub fn veto(transport: &dyn Transport, access: &Access) -> Result<RecoveryState> {
    let _ = (transport, access);
    todo!("Task 16")
}

/// Takes the recovery once the delay has passed: the kit becomes Admin and the lost computer is
/// removed with a new kit.
pub fn release(transport: &dyn Transport, access: &Access, keys: &Keys) -> Result<()> {
    let _ = (transport, access, keys);
    todo!("Task 16")
}

/// Whether a recovery waits and when its release is first taken.
pub fn status(transport: &dyn Transport, access: &Access) -> Result<RecoveryState> {
    let _ = (transport, access);
    todo!("Task 16")
}
