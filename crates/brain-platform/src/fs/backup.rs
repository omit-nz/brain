//! Keeping a folder out of backups, where the system has a mark for it.

use std::io;
use std::path::Path;

/// Keeps the folder `dir` out of Time Machine and other backups, with the sticky mark macOS sets
/// for `NSURLIsExcludedFromBackupKey`. The mark is on the folder, so a file made in it later is
/// covered too. Windows and Linux have no such mark, so there it does nothing.
pub fn exclude_from_backup(dir: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        // `addexclusion` without `-p` is the sticky, per item mark, which needs no administrator.
        let status = std::process::Command::new("/usr/bin/tmutil")
            .arg("addexclusion")
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "keeping {} out of backups failed",
                dir.display()
            )));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = dir;
    Ok(())
}
