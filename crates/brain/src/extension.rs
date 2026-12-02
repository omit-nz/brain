//! `brain <name>`: a program the person installed in brain's data folder, run as one of brain's
//! own commands. Not to be mistaken for the Claude Code plugin in `plugin.rs`.
//!
//! The program is at `<data>/plugins/<name>/brain-<name>`, and finding it is the whole of
//! discovery. It is given the folder to write finished notes into (brain's choice, and with it who
//! may read them), a folder of its own to work in, and the person's name. It runs as the person:
//! this is not a sandbox.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::{fs, process};

use crate::cli;
use crate::config::Config;
use crate::meetings;

/// The folder that holds everything about the extension `name`.
pub fn home(dirs: &Dirs, name: &str) -> PathBuf {
    dirs.data.join("plugins").join(name)
}

/// The program `brain <name>` runs, when one is installed. brain's own commands always win.
pub fn find(dirs: &Dirs, name: &str) -> Option<PathBuf> {
    let plain = !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !plain || cli::is_command(name) {
        return None;
    }
    let program = home(dirs, name).join(format!("brain-{name}"));
    program.is_file().then_some(program)
}

/// Replaces brain with `program`, so Ctrl-C and the exit status are the extension's own. Returns
/// only when it could not be started.
pub fn run(
    dirs: &Dirs,
    name: &str,
    program: PathBuf,
    mut args: Vec<OsString>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let home = home(dirs, name);
    let notes = if name == meetings::NAME {
        meetings::notes_dir(dirs, &config, &mut args)?
    } else {
        home.join("notes")
    };
    let work = home.join("work");
    for folder in [&notes, &work] {
        fs::create_dir_private(folder).with_context(|| format!("creating {}", folder.display()))?;
    }
    let mut envs: Vec<(&str, OsString)> = vec![
        ("BRAIN_NOTES", notes.into()),
        ("BRAIN_WORK", work.into()),
        ("BRAIN_ME", config.me.clone().into()),
    ];
    if name == meetings::NAME && meetings::is_calls(&args) {
        let held = meetings::held(dirs);
        fs::create_dir_private(&held).with_context(|| format!("creating {}", held.display()))?;
        envs.push(("BRAIN_HELD", held.into()));
        envs.push(("BRAIN_BIN", std::env::current_exe()?.into()));
        envs.push((
            "BRAIN_AI",
            if config.meetings.ai { "1" } else { "0" }.into(),
        ));
    }
    let failed = process::replace_with(&program, &args, &envs);
    Err(anyhow::Error::new(failed).context(format!("starting {}", program.display())))
}
