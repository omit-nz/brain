//! Whether a change was written by brain's own hook or `capture`, or by anything else. A write is
//! labelled `Agent` when it was recorded and `Unrecorded` otherwise; nothing says a person typed it.

use std::path::Path;

use anyhow::Result;
use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_seal::ActorKind;
use brain_sync::State;
use sha2::{Digest, Sha256};

/// Keeps a mark in `sync.db` that `path` was written with `hash`, for the next sync pass to find.
/// `path` is relative to the notes folder, as `brain_note::rel_key` spells it, and `hash` is the
/// SHA-256 of the bytes on disk. It opens `sync.db` with `State::open_for_mark`, which waits at
/// most 50 ms for it, and otherwise drops the mark, which then reads `Unrecorded`. A computer
/// with no `sync.db` is in no team, and gets none from a write. The pass that pushes the file
/// forgets the mark for the hash it pushed (`State::forget_agent_write(path, hash)`), so a later
/// write keeps its own.
pub fn record_agent_write(dirs: &Dirs, path: &str, hash: [u8; 32]) -> Result<()> {
    let db = dirs.data.join(files::SYNC);
    if !db.try_exists()? {
        return Ok(());
    }
    State::open_for_mark(&db)?.record_agent_write(path, hash)
}

/// The label of a change to `path` that left it holding `hash`.
pub fn actor_of(dirs: &Dirs, path: &str, hash: [u8; 32]) -> Result<ActorKind> {
    let marked = State::open(&dirs.data.join(files::SYNC))?.is_agent_write(path, hash)?;
    Ok(match marked {
        true => ActorKind::Agent,
        false => ActorKind::Unrecorded,
    })
}

/// Marks the note at `rel` of the notes folder `root` as it now stands. A mark is a label on a
/// later change, so failing to keep one never fails the write it is about.
pub fn mark(dirs: &Dirs, root: &Path, rel: &Path) {
    let marked = std::fs::read(root.join(rel))
        .map_err(anyhow::Error::from)
        .and_then(|bytes| {
            record_agent_write(
                dirs,
                &brain_note::rel_key(rel),
                Sha256::digest(bytes).into(),
            )
        });
    if let Err(why) = marked {
        eprintln!("brain: the write was not marked for sync: {why:#}");
    }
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
