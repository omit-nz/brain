//! The check that keeps a brain started by a test or a live check out of the folders of whoever
//! runs it. `main` asks it in a debug build alone, so no release reads any of this.

use std::path::{Path, PathBuf};

use crate::dirs::Dirs;

/// The folders of whoever runs the tests, one a line, their home first. A harness sets it on every
/// brain it starts: `confined` in brain's tests, and `scripts/throwaway.py` for a live check.
pub const MARK: &str = "BRAIN_TEST_REAL";

/// What `cargo nextest` sets on a test, which every process the test starts inherits.
const NEXTEST: &str = "NEXTEST";

const CLIENTS: [(&str, &str); 2] = [("CODEX_HOME", ".codex"), ("CLAUDE_CONFIG_DIR", ".claude")];

/// `MARK`'s value for a brain this process starts: the one it was given itself, or else its own
/// home folder and what brain and its clients keep.
pub fn real() -> String {
    if let Ok(told) = std::env::var(MARK) {
        return told;
    }
    let home = std::env::home_dir().unwrap_or_default();
    let mut found = vec![home.clone()];
    for dirs in [Dirs::resolve(), Dirs::of_the_account()]
        .into_iter()
        .flatten()
    {
        found.extend([dirs.data, dirs.config]);
    }
    for (name, folder) in CLIENTS {
        found.push(match std::env::var_os(name) {
            Some(set) if !set.is_empty() => PathBuf::from(set),
            _ => home.join(folder),
        });
    }
    let lines: Vec<_> = found.iter().map(|p| p.to_string_lossy()).collect();
    lines.join("\n")
}

/// Why this brain must not run, or nothing for one no test started and for one in folders of its
/// own.
pub fn check() -> anyhow::Result<()> {
    let Ok(real) = std::env::var(MARK) else {
        anyhow::ensure!(
            std::env::var_os(NEXTEST).is_none(),
            "refusing to run in a test that did not say whose folders to keep out of: start brain \
             with `confined` in crates/brain/tests/it/main.rs"
        );
        return Ok(());
    };
    let mut real = real.lines().map(|p| resolved(Path::new(p)));
    let home = real.next();
    let kept: Vec<_> = real.collect();
    let theirs = |path: &Path| {
        let path = resolved(path);
        kept.iter().any(|k| path.starts_with(k))
    };
    anyhow::ensure!(
        std::env::home_dir().map(|p| resolved(&p)) != home,
        "refusing to run in a test on your own home folder: set HOME (USERPROFILE on Windows) to a \
         temporary folder"
    );
    // A `BRAIN_HOME` brain cannot use is brain's own to refuse.
    if let Ok(dirs) = Dirs::resolve() {
        anyhow::ensure!(
            !theirs(&dirs.data) && !theirs(&dirs.config),
            "refusing to run in a test on your own store: set BRAIN_HOME to a temporary folder"
        );
    }
    for (name, _) in CLIENTS {
        anyhow::ensure!(
            !std::env::var_os(name).is_some_and(|p| theirs(Path::new(&p))),
            "refusing to run in a test on your own client's config: unset {name}, or set it to a \
             temporary folder"
        );
    }
    Ok(())
}

/// `path` with every link in the part of it that is there followed.
fn resolved(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|there| {
            let rest = path.strip_prefix(there).ok()?;
            Some(there.canonicalize().ok()?.join(rest))
        })
        .unwrap_or_else(|| path.to_path_buf())
}
