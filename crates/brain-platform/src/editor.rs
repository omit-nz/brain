//! Opening a person's file in an app on their computer, so brain never has to print it.

use std::io;
use std::path::Path;
use std::process::Command;

const OPEN: &str = "/usr/bin/open";

/// Opens `file` in TextEdit, named because the default app for markdown can be an editor with an
/// AI of its own. `instead` is run with the same arguments in place of macOS's `open`.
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
    let status = Command::new(program)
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

/// Opens `page`, a fixed `https://` address brain names, in the person's browser. Anything else is
/// refused, so no caller can open a file or an app this way. `instead` is run in place of macOS's
/// `open`.
pub fn open_page(instead: Option<&Path>, page: &str) -> io::Result<()> {
    if !page.starts_with("https://") || page.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "brain opens only an https address",
        ));
    }
    let program = match instead {
        Some(program) => program,
        None if cfg!(target_os = "macos") => Path::new(OPEN),
        None => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "brain opens pages on macOS only",
            ));
        }
    };
    let status = Command::new(program)
        .arg(page)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Only a fixed https address opens: never a file, an app or another scheme.
    #[test]
    fn a_page_that_is_not_https_is_refused() {
        // On macOS as on Linux; macOS has no /bin/true.
        let program = Path::new("/usr/bin/true");
        for page in [
            "http://brain.omit.nz/setup",
            "file:///etc/passwd",
            "/Applications/Terminal.app",
            "-a Terminal",
            "https://brain.omit.nz/setup extra",
            "https://brain.omit.nz/\nsetup",
        ] {
            let e = open_page(Some(program), page).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{page}");
        }
        open_page(Some(program), "https://brain.omit.nz/setup#ready").unwrap();
    }
}
