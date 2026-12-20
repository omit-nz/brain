//! Meetings: where a note goes, and with it who may read it, and `brain meetings`, which lists
//! them and opens one without printing a name or a word of it.
//!
//! A note under the vault is an ordinary private note: the person's own search finds it, and so
//! does an AI answering from their notes. A note held under brain's data folder is read by
//! nothing, since the index only ever walks the vault.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain_note::{Split, Value};
use brain_platform::dirs::Dirs;
use brain_platform::editor;
use brain_platform::fs::{self, is_link};
use brain_platform::{process, service};

use crate::cli;
use crate::config::Config;
use crate::extension;
use crate::out::terminal;

/// The extension that records meetings, the one extension brain treats specially.
pub const NAME: &str = "meet";

/// The folder of meeting notes in the vault, which a person's AI may read.
const FOLDER: &str = "meetings";

/// What brain-meet is asked to do besides record. None of these starts a call, so none asks.
const NOT_RECORDING: [&str; 3] = ["check", "retry", "drop"];

const QUESTION: &str = "Is anyone on this call an omit client? [y/n] ";

pub fn held(dirs: &Dirs) -> PathBuf {
    extension::home(dirs, NAME).join("notes")
}

pub fn readable(config: &Config) -> PathBuf {
    config.vault.join(FOLDER)
}

/// The vault folder `brain meet watch` writes into when the call is not held. It asks no question,
/// since nobody is there to answer one.
fn watched(config: &Config) -> anyhow::Result<PathBuf> {
    if !config.vault.is_dir() {
        bail!(
            "brain meet watch writes into your notes folder, and there is none at {}",
            config.vault.display()
        );
    }
    Ok(readable(config))
}

/// `brain meet watch --install`: has launchd run the watch now and at every login, once brain meet
/// at `program`, given `env`, says it can watch.
pub fn install(
    dirs: &Dirs,
    program: &Path,
    env: &[(&str, Option<OsString>)],
) -> anyhow::Result<()> {
    anyhow::ensure!(
        service::SUPPORTED,
        "brain meet watch --install makes a launchd agent, which is macOS only; run `brain meet watch` in a terminal instead"
    );
    let exe = cli::installed(dirs)?;
    // brain meet owns what a usable consent source is, so it is asked before launchd is handed a
    // watch that would exit at once, every 30 seconds.
    let checked = process::with_env(program, env)
        .args(["watch", "--check"])
        .status()
        .with_context(|| format!("starting {}", program.display()))?;
    anyhow::ensure!(
        checked.success(),
        "brain meet cannot watch with these settings, so nothing was installed"
    );
    let log = cli::load_agent(
        service::MEET_WATCH_LABEL,
        "meet-watch.log",
        |log, brain_home| service::meet_watch_plist(&exe, log, brain_home),
    )?;
    println!(
        "{}",
        terminal(&format!(
            "brain meet watch is running and starts at every login; its log is {}",
            log.display()
        ))
    );
    Ok(())
}

/// What `brain meet` is given beyond what every extension is: the folder a held call's note goes
/// to, brain itself, and the consent source when config names one. One with no value is taken out
/// of what brain meet inherits, so only brain and its config say it.
pub fn env(dirs: &Dirs, config: &Config) -> anyhow::Result<Vec<(&'static str, Option<OsString>)>> {
    let held = held(dirs);
    fs::create_dir_private(&held).with_context(|| format!("creating {}", held.display()))?;
    let brain = std::env::current_exe().context("finding brain")?;
    let watch = config.meetings.watch.as_ref();
    Ok(vec![
        ("BRAIN_HELD", Some(held.into())),
        ("BRAIN_BIN", Some(brain.into())),
        ("BRAIN_WATCH_URL", watch.map(|w| w.url.clone().into())),
        (
            "BRAIN_WATCH_TOKEN_FILE",
            watch.map(|w| w.token_file.clone().into()),
        ),
        ("BRAIN_PEOPLE", Some("1".into())),
    ])
}

/// Has brain meet, when it is installed, cut back what its watch left, since no watch may start
/// again to do it. Nothing is asked or written up.
pub fn settle(dirs: &Dirs) {
    let Some(program) = extension::find(dirs, NAME) else {
        return;
    };
    let work = extension::home(dirs, NAME).join("work");
    let done = process::with_env(&program, &[("BRAIN_WORK", Some(work.into()))])
        .arg("settle")
        .output();
    // What it prints is swallowed: an older brain meet answers a word it lacks with its usage.
    if !done.is_ok_and(|done| done.status.success()) {
        println!("brain meet could not cut back what its watch left; run brain meet retry");
    }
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
    let no_ai = args.len() < given;
    if args.first().is_some_and(|a| a == "watch") {
        if config.meetings.watch.is_none() {
            bail!(
                "brain meet watch needs [meetings.watch], with url and token_file, in config.toml"
            );
        }
        // Private unless the person said their AI may read their meetings.
        return if no_ai || !config.meetings.ai {
            Ok(held(dirs))
        } else {
            watched(config)
        };
    }
    let held_back = no_ai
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
            "n" | "no" => return Ok(false),
            _ => {}
        }
    }
}

/// A meeting note, as much of it as is ever said aloud.
struct Meeting {
    /// `YYYY-MM-DD-HHMM`, from the file's name.
    stamp: String,
    /// Which of the calls in that minute this was.
    nth: u32,
    path: PathBuf,
}

impl Meeting {
    /// `YYYY-MM-DD-HHMM-meeting.md`, or with `-2` and on for later calls in the same minute.
    fn named(path: &Path) -> Option<Meeting> {
        let name = path.file_name()?.to_str()?.strip_suffix(".md")?;
        let (stamp, rest) = name.split_once("-meeting")?;
        let shaped = stamp.len() == 15
            && stamp.char_indices().all(|(i, c)| match i {
                4 | 7 | 10 => c == '-',
                _ => c.is_ascii_digit(),
            });
        let nth = match rest {
            "" => 1,
            rest => rest.strip_prefix('-')?.parse().ok()?,
        };
        shaped.then(|| Meeting {
            stamp: stamp.to_string(),
            nth,
            path: path.to_path_buf(),
        })
    }

    fn minutes(&self) -> Option<u32> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        match Split::parse(&text).fm.ok()??.get("minutes")? {
            Value::Text(v) => v.trim().parse().ok(),
            _ => None,
        }
    }

    fn line(&self, n: usize) -> String {
        let (day, time) = self.stamp.split_at(10);
        let minutes = self
            .minutes()
            .map_or_else(|| "?".to_string(), |m| m.to_string());
        format!("{n}  {day} {}:{}  {minutes} min", &time[1..3], &time[3..])
    }
}

/// Every meeting note, held or in the vault, newest first.
fn all(dirs: &Dirs, config: &Config) -> Vec<Meeting> {
    let mut found: Vec<Meeting> = [held(dirs), readable(config)]
        .iter()
        .filter(|folder| !is_link(folder))
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| !is_link(path))
        .filter_map(|path| Meeting::named(&path))
        .collect();
    found.sort_by(|a, b| (&b.stamp, b.nth).cmp(&(&a.stamp, a.nth)));
    found
}

/// `brain meetings`: date, time and length, and nothing a meeting holds.
pub fn list(dirs: &Dirs, config: &Config) {
    let meetings = all(dirs, config);
    if meetings.is_empty() {
        println!("no meetings yet");
    }
    for (i, meeting) in meetings.iter().enumerate() {
        println!("{}", meeting.line(i + 1));
    }
}

/// `brain meetings open`: the nth newest, in TextEdit.
pub fn open(dirs: &Dirs, config: &Config, n: u32) -> anyhow::Result<()> {
    let meetings = all(dirs, config);
    let meeting = usize::try_from(n)
        .ok()
        .and_then(|n| meetings.get(n.checked_sub(1)?))
        .with_context(|| format!("there is no meeting {n}; `brain meetings` lists them"))?;
    // Debug builds only, so no installed brain can be told to run something on a transcript.
    let instead = cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_OPEN"))
        .flatten()
        .map(PathBuf::from);
    editor::open_text(instead.as_deref(), &meeting.path).context("opening the meeting")
}
