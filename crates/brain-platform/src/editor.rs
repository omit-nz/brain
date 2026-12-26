//! Opening a person's file in an app on their computer, so brain never has to print it.

use std::io;
use std::path::Path;
use std::process::Command;

const OPEN: &str = "/usr/bin/open";

/// Opens `file` in TextEdit, named because the default app for markdown can be an editor with an
/// AI of its own. `instead` is run with the same arguments in place of macOS's `open`.
/// Panics on an `instead` that is not a full path.
pub fn open_text(instead: Option<&Path>, file: &Path) -> io::Result<()> {
    let program = match instead {
        Some(program) => program,
        None if cfg!(target_os = "macos") => Path::new(OPEN),
        None => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "brain meetings open is macOS only",
            ));
        }
    };
    let status = Command::new(crate::process::full(program))
        .args(["-a", "TextEdit"])
        .arg(file)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{} failed ({status})",
            program.display()
        )))
    }
}
