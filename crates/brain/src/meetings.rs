//! Where a meeting's note goes, and with it who may read it.
//!
//! A note under the vault is an ordinary private note: the person's own search finds it, and so
//! does an AI answering from their notes. A note held under brain's data folder is read by
//! nothing, since the index only ever walks the vault.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, bail};
use brain_platform::dirs::Dirs;

use crate::config::Config;
use crate::extension;

/// The extension that records meetings, the one extension brain treats specially.
pub const NAME: &str = "meet";

/// The folder of meeting notes in the vault, which a person's AI may read.
const FOLDER: &str = "meetings";

/// What brain-meet is asked to do besides record. None of these starts a call, so none asks.
const NOT_RECORDING: [&str; 3] = ["check", "retry", "drop"];

const QUESTION: &str = "Is anyone on this call an omit client? [y/N] ";

pub fn held(dirs: &Dirs) -> PathBuf {
    extension::home(dirs, NAME).join("notes")
}

pub fn readable(config: &Config) -> PathBuf {
    config.vault.join(FOLDER)
}

/// The folder this run of `brain meet` writes into. `--no-ai` is brain's own and is taken out of
/// what the extension is given.
pub fn notes_dir(
    dirs: &Dirs,
    config: &Config,
    args: &mut Vec<OsString>,
) -> anyhow::Result<PathBuf> {
    let given = args.len();
    args.retain(|a| a != "--no-ai");
    let held_back = args.len() < given
        || args
            .first()
            .is_some_and(|a| NOT_RECORDING.iter().any(|w| a == w))
        || !config.meetings.ai
        || client(&mut std::io::stdin().lock())?;
    Ok(if held_back {
        held(dirs)
    } else {
        readable(config)
    })
}

/// Asks whether a client is on the call. Only a person at a terminal answers, and only a yes or a
/// no is an answer: running out of input is neither.
fn client(input: &mut impl BufRead) -> anyhow::Result<bool> {
    // A test types into a pipe.
    let faked = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_TERMINAL").is_some();
    if !faked && !std::io::stdin().is_terminal() {
        bail!("brain meet asks a question first, so run it in a terminal");
    }
    loop {
        print!("{QUESTION}");
        std::io::stdout().flush()?;
        let mut line = String::new();
        if input.read_line(&mut line).context("reading the answer")? == 0 {
            bail!("no answer, so nothing was recorded");
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "" | "n" | "no" => return Ok(false),
            _ => {}
        }
    }
}
