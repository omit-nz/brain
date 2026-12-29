//! The check that keeps a brain started by a test or a live check inside the system's temporary
//! folder. `main` asks it in a debug build alone, so no release reads any of this.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use anyhow::Context;

use crate::dirs::Dirs;

/// The one folder such a brain may use, the system's temporary folder. A harness sets it on every
/// brain it starts: `confined` in brain's tests, and `scripts/throwaway.py` for a live check.
pub const MARK: &str = "BRAIN_TEST_TEMP";

/// What `cargo nextest` sets on a test, which every process the test starts inherits.
const NEXTEST: &str = "NEXTEST";

/// `MARK`'s value for a brain this process starts.
pub fn temp() -> PathBuf {
    let temp = std::env::temp_dir();
    let home = std::env::home_dir().and_then(|home| home.canonicalize().ok());
    // One that is not there is no home folder: what is wrong with it is for its first use to say.
    let is_or_holds_a_home = temp
        .canonicalize()
        .is_ok_and(|temp| home.as_ref() == Some(&temp) || holds_own_home(&temp));
    assert!(
        !is_or_holds_a_home,
        "the temporary folder is or holds your own home folder: set TMPDIR (TEMP on Windows) to \
         another"
    );
    temp
}

/// Whether `folder`, which `canonicalize` gave, is or holds the account's own home folder. On macOS
/// and Linux only: Windows gives none, so there this one check does nothing.
fn holds_own_home(folder: &Path) -> bool {
    crate::service::user_database_home()
        .and_then(|home| home.canonicalize().ok())
        .is_some_and(|home| home.starts_with(folder))
}

/// Why this brain must not run, or nothing for one no test started and for one in folders of its
/// own.
pub fn check() -> anyhow::Result<()> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let Some(temp) = set(MARK) else {
        anyhow::ensure!(
            set(NEXTEST).is_none(),
            "refusing to run in a test that did not name the temporary folder: start brain with \
             `confined` in crates/brain/tests/it/main.rs"
        );
        return Ok(());
    };
    let temp = Path::new(&temp)
        .canonicalize()
        .ok()
        .filter(|temp| temp.parent().is_some())
        .filter(|temp| !holds_own_home(temp))
        .with_context(|| {
            format!(
                "refusing to run in a test: {MARK} must name the system's temporary folder, not \
                 the root of a disk or a folder that is or holds your own home folder"
            )
        })?;

    let home = std::env::home_dir().unwrap_or_default();
    let mut kept = vec![("HOME (USERPROFILE on Windows)", home)];
    // A `BRAIN_HOME` brain cannot use is brain's own to refuse.
    if let Ok(dirs) = Dirs::resolve() {
        kept.extend(set("BRAIN_HOME").map(|folder| ("BRAIN_HOME", folder.into())));
        kept.extend([("BRAIN_HOME", dirs.data), ("BRAIN_HOME", dirs.config)]);
    }
    for name in ["HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        kept.extend(set(name).map(|folder| (name, folder.into())));
    }
    for (name, folder) in kept {
        anyhow::ensure!(
            inside(&folder, &temp),
            "refusing to run in a test on {}, which is not inside the temporary folder {}: set \
             {name} to a folder in it",
            folder.display(),
            temp.display()
        );
    }
    Ok(())
}

/// Whether `path` lies strictly inside `folder`, which `canonicalize` gave, links followed and by
/// the disk's own spelling. The part that is not there yet can only be taken by name, so a `..` in
/// it is refused, as is a link that leads nowhere.
fn inside(path: &Path, folder: &Path) -> bool {
    let missing = |p: &Path| {
        p.symlink_metadata()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    };
    path.ancestors()
        .find(|there| !missing(there))
        .and_then(|there| {
            let rest = path.strip_prefix(there).ok()?;
            let plain = rest.components().all(|c| matches!(c, Component::Normal(_)));
            plain.then_some(there.canonicalize().ok()?.join(rest))
        })
        .is_some_and(|real| real.starts_with(folder) && real != folder)
}
