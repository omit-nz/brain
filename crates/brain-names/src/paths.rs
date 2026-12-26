//! The files a list path of a config names.

use std::path::{Component, Path, PathBuf};

use anyhow::Context;
use brain_platform::fs::entries_but_files;

/// The files `pattern` names: itself, or with a `*` part, one for each entry there that is not a
/// plain file, a link included.
pub fn expand(pattern: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let shown = pattern.display();
    anyhow::ensure!(
        pattern.is_absolute(),
        "refused: {shown} is not a full path, so no name is known"
    );
    let parts: Vec<Component> = pattern.components().collect();
    let Some(star) = parts.iter().position(|p| p.as_os_str() == "*") else {
        return Ok(vec![pattern.to_path_buf()]);
    };
    let before: PathBuf = parts[..star].iter().collect();
    let after: PathBuf = parts[star + 1..].iter().collect();
    let mut found = entries_but_files(&before)
        .with_context(|| format!("refused: {shown} cannot be listed, so no name is known"))?;
    anyhow::ensure!(
        !found.is_empty(),
        "refused: {shown} matches no folder, so no name is known"
    );
    found.sort();
    Ok(found.into_iter().map(|at| at.join(&after)).collect())
}
