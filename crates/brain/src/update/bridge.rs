//! The bridge from the bare-binary layout. A bundle release keeps a plain `brain` at its root, for
//! the updaters and the doors that know no bundle; started there, it moves the install into the
//! bundle and runs as the bundle's binary.

use std::path::PathBuf;

use brain_platform::{process, service};

use super::BUNDLE;

/// The bundle's binary, when this process runs the one beside its `Brain.app`.
fn beside_bundle() -> Option<(PathBuf, PathBuf)> {
    let root = std::env::current_exe()
        .and_then(|e| e.canonicalize())
        .ok()?;
    let inside = root
        .parent()?
        .join(BUNDLE)
        .join("Contents/MacOS")
        .join(root.file_name()?);
    brain_platform::process::is_executable(&inside).then_some((root, inside))
}

/// Replaces this process with the bundle's brain, same arguments and standard streams, after
/// pointing the person's link and login item at it. Returns when there is no bundle beside this
/// binary, or it could not be started, and this one runs on.
pub fn enter_bundle() {
    let Some((root, inside)) = beside_bundle() else {
        return;
    };
    // Nothing is moved onto a bundle that does not run: the root brain still works.
    let runs = || {
        std::process::Command::new(&inside)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success())
    };
    if let Some(home) = std::env::home_dir() {
        match service::repoint(&home, &root, &inside, runs) {
            Ok(true) => {}
            Ok(false) => {
                eprintln!(
                    "brain: {} does not run, so this brain stays",
                    inside.display()
                );
                return;
            }
            Err(e) => eprintln!("brain: could not move the install into {BUNDLE}: {e}"),
        }
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let why = process::replace(&inside, &args);
    eprintln!("brain: could not start {}: {why}", inside.display());
}
