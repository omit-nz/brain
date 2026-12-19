//! A log as the control entries this computer holds say it is, read again from `sync.db` alone:
//! what a wipe and a removal judge by, with no request sent.

use brain_seal::{Anchor, EpochKey, Folder, Team};
use brain_wire::{Entry, Id};

use super::replay::{Replay, Roster};
use super::{SyncError, store};
use crate::keys::Keys;
use crate::state::State;

/// The state the held control entries leave, and the last key of the log this computer holds.
pub(crate) struct Held {
    pub team: Option<Team>,
    pub folder: Option<Folder>,
    pub last_key: Option<(u32, EpochKey)>,
}

/// `log` as the entries held say it is. A folder log is judged against the team log held, or for
/// a partner against the folder it was given. Nothing held is nothing known: every field none.
pub(crate) fn held(state: &State, keys: &Keys, log: Id) -> Result<Held, SyncError> {
    let team = super::pull::team(state, keys)?;
    let entries = state.control(log).map_err(store)?;
    let entries: Vec<&Entry> = entries.iter().collect();
    let anchor = match &team {
        Some(team) if log != keys.org => Anchor::Team(team),
        _ => Anchor::Pinned(keys.genesis),
    };
    let replay = match entries.is_empty() {
        true => None,
        false => Replay::new(&entries, &keys.seed, keys.org, anchor)?,
    };
    let Some(mut replay) = replay else {
        return Ok(Held {
            team: team.clone(),
            folder: None,
            last_key: None,
        });
    };
    for entry in &entries {
        replay.step(entry);
    }
    let last_key = replay.last_key();
    let folder = match replay.roster {
        Some(Roster::Folder(folder)) => Some(*folder),
        _ => None,
    };
    Ok(Held {
        team,
        folder,
        last_key,
    })
}
