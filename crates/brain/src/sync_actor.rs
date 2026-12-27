//! Whether a change was written by brain's own hook or `capture`, or by anything else. A write is
//! labelled `Agent` when it was recorded and `Unrecorded` otherwise; nothing says a person typed it.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use brain_index::files;
use brain_note::{Vault, rel_key, under};
use brain_platform::dirs::Dirs;
use brain_seal::ActorKind;
use brain_sync::State;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::post_write::{note_at, text_arg, unquote};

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

/// The label of a change to `path` that left it holding `hash`. A later write that brings back
/// exactly the bytes of a marked one reads as `Agent` too.
pub fn actor_of(dirs: &Dirs, path: &str, hash: [u8; 32]) -> Result<ActorKind> {
    let db = dirs.data.join(files::SYNC);
    let marked = db.try_exists()? && State::open(&db)?.is_agent_write(path, hash)?;
    Ok(match marked {
        true => ActorKind::Agent,
        false => ActorKind::Unrecorded,
    })
}

/// Marks the note a post-write payload of either tool names, none where the hook read no payload.
/// It runs once the hook's words are out, so it takes nothing from the time they have.
pub fn hooked(read: Option<(Dirs, Arc<String>)>) {
    let Some((dirs, payload)) = read else {
        return;
    };
    let Ok(payload) = serde_json::from_str::<Value>(&payload) else {
        return;
    };
    let path = match payload["tool_input"]["file_path"].as_str() {
        Some(path) => path.to_string(),
        None => {
            let args = match &payload["toolCall"]["args"] {
                Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
                args => args.clone(),
            };
            let failed = payload["error"].as_str().is_some_and(|e| !e.is_empty());
            match text_arg(&args, &["Path", "TargetFile"]).filter(|_| !failed) {
                Some(path) => unquote(&path),
                None => return,
            }
        }
    };
    let Ok(Some(config)) = Config::find(&dirs) else {
        return;
    };
    let Ok(vault) = Vault::open(&config.vault) else {
        return;
    };
    if let Some(rel) = note_at(&vault, Path::new(&path)) {
        mark(&dirs, &vault, &rel);
    }
}

/// Marks the note at `rel` as it now stands, when sync could come to carry it: it is in a synced
/// folder, or in the inbox it may be kept from. A folder `sync.db` holds of another vault counts
/// by its path here, so a note no pass of this vault carries can be marked too. A mark is a label
/// on a later change, so failing to keep one is silent and never fails the write it is about.
pub fn mark(dirs: &Dirs, vault: &Vault, rel: &Path) {
    let _ = try_mark(dirs, vault, rel);
}

fn try_mark(dirs: &Dirs, vault: &Vault, rel: &Path) -> Result<()> {
    let db = dirs.data.join(files::SYNC);
    if !db.try_exists()? {
        return Ok(());
    }
    let state = State::open_for_mark(&db)?;
    if !under(rel, &vault.layout.inbox) && !synced(&state, &vault.root, &vault.root.join(rel))? {
        return Ok(());
    }
    let bytes = std::fs::read(vault.root.join(rel))?;
    state.record_agent_write(&rel_key(rel), Sha256::digest(bytes).into())
}

/// Whether `path` is in a synced folder. Which vault a row is of is not asked, which would take
/// the index and more than the hook's time: each is looked for in this one, and a mark is only a
/// label.
fn synced(state: &State, root: &Path, path: &Path) -> Result<bool> {
    let path = path.canonicalize()?;
    Ok(state.folders()?.iter().any(|(_, place)| {
        root.join(&place.path)
            .canonicalize()
            .is_ok_and(|folder| path.starts_with(folder))
    }))
}

/// Carries a mark from `from` to `to`, a note moved as it was.
pub fn moved(dirs: &Dirs, vault: &Vault, from: &Path, to: &Path) {
    let carried = || -> Result<bool> {
        let db = dirs.data.join(files::SYNC);
        if !db.try_exists()? {
            return Ok(false);
        }
        let hash = Sha256::digest(std::fs::read(vault.root.join(to))?).into();
        let state = State::open_for_mark(&db)?;
        let marked = state.is_agent_write(&rel_key(from), hash)?;
        if marked {
            state.forget_agent_write(&rel_key(from), hash)?;
        }
        Ok(marked)
    };
    if carried().is_ok_and(|marked| marked) {
        mark(dirs, vault, to);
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

#[cfg(test)]
mod tests {
    use brain_platform::dirs::Dirs;

    use super::*;

    fn dirs(data: &Path) -> Dirs {
        Dirs {
            config: data.join("config"),
            data: data.to_path_buf(),
            models: data.join("models"),
            bin: data.join("bin"),
        }
    }

    #[test]
    fn a_computer_in_no_team_reads_unrecorded_and_gets_no_sync_db() {
        let home = tempfile::tempdir().unwrap();
        let dirs = dirs(home.path());
        record_agent_write(&dirs, "a.md", [1; 32]).unwrap();
        assert_eq!(
            actor_of(&dirs, "a.md", [1; 32]).unwrap(),
            ActorKind::Unrecorded
        );
        assert!(!home.path().join(files::SYNC).exists());
    }

    #[test]
    fn a_marked_write_is_an_agents_and_another_is_not() {
        let home = tempfile::tempdir().unwrap();
        let dirs = dirs(home.path());
        State::open(&home.path().join(files::SYNC)).unwrap();
        record_agent_write(&dirs, "a.md", [1; 32]).unwrap();
        assert_eq!(actor_of(&dirs, "a.md", [1; 32]).unwrap(), ActorKind::Agent);
        assert_eq!(
            actor_of(&dirs, "a.md", [2; 32]).unwrap(),
            ActorKind::Unrecorded
        );
    }
}
