//! Whether a change was written by brain's own hook or `capture`, or by anything else. A write is
//! labelled `Agent` when it was recorded and `Unrecorded` otherwise; nothing says a person typed it.

use anyhow::Result;
use brain_platform::dirs::Dirs;
use brain_seal::ActorKind;

/// Keeps a mark in `sync.db` that `path` was written with `hash`, for the next sync pass to find.
/// It opens `sync.db` with `State::open_for_mark`, which waits at most 50 ms for it, and otherwise
/// drops the mark, which then reads `Unrecorded`. The pass that pushes the file forgets the mark
/// for the hash it pushed (`State::forget_agent_write(path, hash)`), so a later write keeps its own.
pub fn record_agent_write(dirs: &Dirs, path: &str, hash: [u8; 32]) -> Result<()> {
    let _ = (dirs, path, hash);
    todo!("Task 11")
}

/// The label of a change to `path` that left it holding `hash`.
pub fn actor_of(dirs: &Dirs, path: &str, hash: [u8; 32]) -> Result<ActorKind> {
    let _ = (dirs, path, hash);
    todo!("Task 11")
}

#[cfg(test)]
mod frozen {
    use super::*;

    #[test]
    fn a_write_is_recorded_by_path_and_hash() {
        let _: fn(&Dirs, &str, [u8; 32]) -> Result<()> = record_agent_write;
        let _: fn(&Dirs, &str, [u8; 32]) -> Result<ActorKind> = actor_of;
    }
}
