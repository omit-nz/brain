//! What a commercial caller writes is read as at least its tier. A write through brain's own tools
//! records its stamp before the file is made, keyed by the file's path, so the file is never there
//! unstamped; a file a tool writes itself is stamped by the tool's hook after the save. Editing a
//! note changes no stamp, and the index pass puts a path stamp on the note's identity too, so a
//! rename keeps it. A consumer's writes, the person's and those of a caller brain cannot place carry none.

use std::io;
use std::path::Path;

use anyhow::Context;
use brain_index::stamps::Keyed;
use brain_index::store::Store;
use brain_index::{Asker, Index};
use brain_note::floor::Tier;
use brain_note::rel_key;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_new, wait_at_gate};

/// The tier a write by `asker` is stamped with: none for a consumer, the person and a caller brain
/// cannot place.
pub fn tier_of(asker: &Asker) -> Option<Tier> {
    match asker {
        Asker::Tool(caller) if caller.tier > Tier::Consumer => Some(caller.tier),
        _ => None,
    }
}

/// Records that the file to be made at `key`, a path in the vault, is read as at least `tier`.
/// Whether this made the stamp.
pub fn intend(store: &Store, key: &str, tier: Tier) -> anyhow::Result<bool> {
    store.stamp(key, Keyed::Path, tier)
}

/// What a write by one caller stamps its files with.
pub struct Hold {
    store: Store,
    tier: Tier,
}

impl Hold {
    /// The stamp for a write by `asker`, none when its writes carry none. A store that cannot be
    /// opened refuses the write: no file is made unstamped.
    pub fn of(data: &Path, asker: &Asker) -> anyhow::Result<Option<Hold>> {
        tier_of(asker).map(|tier| Hold::at(data, tier)).transpose()
    }

    /// The stamp for a file that carries `tier`: what a caller of it writes, or what quotes it.
    pub fn at(data: &Path, tier: Tier) -> anyhow::Result<Hold> {
        let store = Store::open(data).context("recording what this file is read as")?;
        Ok(Hold { store, tier })
    }

    pub fn tier(&self) -> Tier {
        self.tier
    }
}

/// `create_new`, for a file written for the caller `hold` is of: the stamp is taken first, and
/// taken back when the write failed and left no file. A name seen to be taken is `AlreadyExists`
/// without a stamp, so the stamp of another file at that path is never raised.
pub fn create(
    hold: Option<&Hold>,
    root: &Path,
    rel: &Path,
    bytes: &[u8],
    privacy: Privacy,
) -> io::Result<()> {
    let Some(hold) = hold else {
        return create_new(root, rel, bytes, privacy);
    };
    if root.join(rel).exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let key = rel_key(rel);
    let made = intend(&hold.store, &key, hold.tier).map_err(io::Error::other)?;
    // A test takes the name here, as another writer can.
    wait_at_gate("BRAIN_TEST_STAMPED_GATE");
    let result = create_new(root, rel, bytes, privacy);
    // A name taken since the look holds another writer's file, which may be read as this stamp
    // too: the stamp stays.
    let failed = result
        .as_ref()
        .is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists);
    if failed && made {
        hold.store.unstamp(&key).map_err(io::Error::other)?;
    }
    result
}

/// Stamps the file the tool behind `caller` saved at `rel`, a note of the vault: by its path, and
/// by the identity of the note the index has there, if any. The index may not have seen what is
/// at the path yet, so the path is stamped whatever it says. A stamp is only ever raised. A hook's
/// failure is heard by no one, and a store that cannot be asked places no caller, so a save it
/// cannot stamp now is kept for the next pass.
pub fn saved(dirs: &Dirs, caller: Option<&str>, asker: &Asker, rel: &Path) -> anyhow::Result<()> {
    let key = rel_key(rel);
    if stamp_saved(&dirs.data, asker, &key).is_err()
        && let Some(caller) = caller
    {
        brain_index::stamps::owe(&dirs.data, caller, &key)?;
    }
    Ok(())
}

fn stamp_saved(data: &Path, asker: &Asker, key: &str) -> anyhow::Result<()> {
    // Opened whoever asks: with a store that cannot be asked, the asker was never placed.
    let store = Store::open(data)?;
    let Some(tier) = tier_of(asker) else {
        return Ok(());
    };
    intend(&store, key, tier)?;
    let note = Index::open(data)
        .ok()
        .and_then(|index| index.note_at(key).ok().flatten());
    if let Some(id) = note {
        store.stamp(&id, Keyed::Note, tier)?;
    }
    Ok(())
}
