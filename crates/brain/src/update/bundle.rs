//! The app bundle a release may hold, checked before it is installed.

use std::path::{Path, PathBuf};

use super::{BUNDLE, Code};

/// Every file under `dir`, refusing a link anywhere: codesign follows a link, but the swap
/// installs the link itself.
fn files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let kind = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .file_type();
    if kind.is_symlink() {
        return Err(format!(
            "{} is not a plain file in the release",
            dir.display()
        ));
    }
    if !kind.is_dir() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        files(&entry.path(), out)?;
    }
    Ok(())
}

/// The code of the bundle in `release` that must be asked a requirement, when it holds one: each
/// file beside its main executable and each library, then the bundle itself. `codesign --deep`
/// is not relied on to ask the requirement of nested code, so each is asked by itself.
pub(super) fn signed<'a>(
    release: &Path,
    code: &'a Code,
    main_name: &str,
) -> Result<Vec<(PathBuf, &'a str)>, String> {
    let bundle = release.join(BUNDLE);
    if std::fs::symlink_metadata(&bundle).is_err() {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    files(&bundle, &mut all)?;
    let contents = bundle.join("Contents");
    let main = contents.join("MacOS").join(main_name);
    let mut out: Vec<(PathBuf, &str)> = all
        .into_iter()
        .filter(|f| {
            f.starts_with(contents.join("MacOS")) || f.starts_with(contents.join("Frameworks"))
        })
        .filter(|f| *f != main)
        .map(|f| (f, code.runtime.as_str()))
        .collect();
    out.push((bundle, code.brain.as_str()));
    Ok(out)
}
