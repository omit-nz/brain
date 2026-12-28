//! `brain sync verify --probe [--out DIR]`: seals a probe text as `Act::Probe`, which no
//! computer writes to disk, syncs it, fetches the stored blob and entry, and shows what the relay
//! holds and that it opens. It also checks no control entry holds a person, computer or folder
//! name.

use std::path::Path;

use anyhow::Result;
use brain_platform::dirs::Dirs;

/// One thing checked, and whether it held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub what: String,
    pub held: bool,
}

/// Runs the probe and returns every check, printing nothing. With `out` it writes the exact
/// uploaded bytes there. The command exits 1 if any check failed.
pub fn verify_probe(dirs: &Dirs, out: Option<&Path>) -> Result<Vec<Check>> {
    let _ = (dirs, out);
    todo!("Task 12")
}

#[cfg(test)]
mod frozen {
    use super::*;

    #[test]
    fn the_probe_returns_checks() {
        let _: fn(&Dirs, Option<&Path>) -> Result<Vec<Check>> = verify_probe;
    }
}
