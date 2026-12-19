//! Reading a log: the chain first, so nothing of a history the relay changed is judged at all.

use super::relay::Relay;
use super::{Pulled, SyncError, read, store};
use crate::keys::Keys;
use crate::state::State;

pub(super) fn pull(state: &State, relay: &Relay<'_>, keys: &Keys) -> Result<Pulled, SyncError> {
    let log = relay.log;
    let high = state.high_water(log).map_err(store)?;
    let cursor = state.cursor(log).map_err(store)?;
    // The entry at the high water is read again, so a head gone back or changed is seen.
    let after = high.map_or(0, |high| cursor.min(high.seq.saturating_sub(1)));
    let new = read::entries(relay, after)?;
    read::chain(&new, keys.org, log, after, high)?;
    todo!("Task 7: the entries judged against the roster")
}
