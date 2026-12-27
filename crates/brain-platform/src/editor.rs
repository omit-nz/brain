//! Opening a person's file in an app on their computer, or a fixed page of brain's in their
//! browser, so brain never has to print it.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OPEN: &str = "/usr/bin/open";

/// The program run in place of macOS's `open`: `BRAIN_OPEN`, read in debug builds only, so no
/// installed brain can be told to run another program on a file or a page.
fn stand_in() -> Option<PathBuf> {
    cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_OPEN"))
        .flatten()
        .map(PathBuf::from)
}

/// Opens `file` in TextEdit, named because the default app for markdown can be an editor with an
/// AI of its own.
pub fn open_text(file: &Path) -> io::Result<()> {
    launch(
        stand_in().as_deref(),
        &[OsStr::new("-a"), OsStr::new("TextEdit"), file.as_os_str()],
        "brain meetings open is macOS only",
    )
}

/// Opens `page`, a fixed `https://` address brain names, in the person's browser. Anything else is
/// refused, so no caller can open a file or an app this way.
pub fn open_page(page: &str) -> io::Result<()> {
    page_by(stand_in().as_deref(), page)
}

fn page_by(instead: Option<&Path>, page: &str) -> io::Result<()> {
    if !page.starts_with("https://") || page.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "brain opens only an https address",
        ));
    }
    launch(
        instead,
        &[OsStr::new(page)],
        "brain opens pages on macOS only",
    )
}

/// Runs `open`, or `instead`, with `args`; `elsewhere` is the refusal on a system with no `open`.
/// It reads nothing and prints nothing but its own errors. Panics on an `instead` that is not a
/// full path.
fn launch(instead: Option<&Path>, args: &[&OsStr], elsewhere: &str) -> io::Result<()> {
    let program = match instead {
        Some(program) => program,
        None if cfg!(target_os = "macos") => Path::new(OPEN),
        None => return Err(io::Error::new(io::ErrorKind::Unsupported, elsewhere)),
    };
    let status = Command::new(crate::process::full(program))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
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
            let e = page_by(Some(program), page).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{page}");
        }
        page_by(Some(program), "https://brain.omit.nz/setup#ready").unwrap();
    }
}
