//! The bridge from the bare-binary layout. A bundle release keeps a plain `brain` at its root, for
//! the updaters and the doors that know no bundle; started there, it moves the install into the
//! bundle and runs as the bundle's binary.
//!
//! An updater from before the bundle installs a `Brain.app` it never checked, so none is run or
//! pointed at until `approved` has asked it. Every door takes its path from `chosen`, through
//! `update::program`, and `settle` keeps the link and the login item on the same one.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use brain_platform::fs::{self, Privacy, write_atomic};
use brain_platform::{process, service};

use super::Code;
use crate::out::terminal;

/// Which bundle brain last passed, kept beside `brain-current`, where no release archive writes.
const PASSED: &str = "bundle.passed";

/// The brain of the release folder `release` to run and to point at: its bundle's once that is
/// approved, else the one at its root.
pub(super) fn chosen(release: &Path) -> PathBuf {
    let (root, _) = super::brains(release);
    if super::installed_bundle(release).is_none() {
        return root;
    }
    approved(release, asked(cfg!(debug_assertions)).as_ref()).unwrap_or_else(|why| {
        let said = format!(
            "brain: Brain.app is not used, so brain runs from {}: {why}",
            root.display()
        );
        eprintln!("{}", terminal(&said));
        root
    })
}

/// What a bundle's signature is asked before it is run: what an update asks. A debug build has no
/// bundle signed so, and asks only where a test says.
fn asked(debug: bool) -> Option<Code> {
    let checks = !debug || std::env::var_os("BRAIN_TEST_BUNDLE_SIGNED").is_some();
    checks
        .then(super::shipped_trust)
        .and_then(|trust| trust.code)
}

/// The bundle's brain of `release`, when it may be run and pointed at: the release is signed as
/// `code` asks an update to be, and then that brain runs. A pass is kept for that very file and
/// question, so only the first door to meet a release waits; a refusal is asked again.
pub fn approved(release: &Path, code: Option<&Code>) -> Result<PathBuf, String> {
    let (_, inside) = super::brains(release);
    let passing = fs::file_stamp(&inside)
        .ok()
        .map(|stamp| format!("{stamp:?} {}", code.map_or("", |c| &c.brain)));
    let beside = release.parent().unwrap_or(release);
    if passing.is_some() && std::fs::read_to_string(beside.join(PASSED)).ok() == passing {
        return Ok(inside);
    }
    if let Some(code) = code {
        super::meets(release, code).map_err(|e| e.to_string())?;
    }
    runs(&inside)?;
    // A pass that cannot be kept is asked again by the next door.
    if let Some(passing) = passing {
        let _ = write_atomic(
            beside,
            Path::new(PASSED),
            passing.as_bytes(),
            Privacy::Private,
        );
    }
    Ok(inside)
}

/// Whether `brain` runs: macOS kills one its provisioning profile does not allow, which no
/// signature check asks.
fn runs(brain: &Path) -> Result<(), String> {
    let status = Command::new(brain)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{} does not run ({status})", brain.display())),
        Err(e) => Err(format!("{} does not run: {e}", brain.display())),
    }
}

/// Points `~/.local/bin/brain` and the login item at the brain the install under `bin` is run as,
/// where either runs the other of its two, so they and every door agree. Returns that brain.
pub fn settle(bin: &Path) -> PathBuf {
    settle_release(&super::install_dir(bin))
}

fn settle_release(release: &Path) -> PathBuf {
    let chosen = chosen(release);
    let (root, inside) = super::brains(release);
    let other = if chosen == root { inside } else { root };
    if let Some(home) = std::env::home_dir()
        && let Err(e) = service::repoint(&home, &other, &chosen)
    {
        let said = format!(
            "brain: could not point the link and login item at {}: {e}",
            chosen.display()
        );
        eprintln!("{}", terminal(&said));
    }
    chosen
}

/// Replaces this process with the bundle's brain, same arguments and standard streams, after
/// pointing the person's link and login item at it. Returns when this is no release folder's root
/// brain, or there is no bundle to be run beside it, and this one runs on.
pub fn enter_bundle() {
    let Ok(this) = std::env::current_exe().and_then(|e| e.canonicalize()) else {
        return;
    };
    let Some(release) = this
        .parent()
        .filter(|release| this == super::brains(release).0)
    else {
        return;
    };
    let chosen = settle_release(release);
    if chosen == this {
        return;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let why = process::replace(&chosen, &args);
    eprintln!("brain: could not start {}: {why}", chosen.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A release build asks the signature wherever this system checks one. The tests build for
    /// debug, so they are handed the answer.
    #[test]
    fn a_release_build_asks_a_bundle_what_an_update_asks() {
        let checks = brain_platform::codesign::CHECKS_RELEASES;
        assert_eq!(asked(false).is_some(), checks);
        assert!(asked(true).is_none());
    }
}
