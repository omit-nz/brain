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
use brain_platform::fs::is_link;

use crate::config::Config;
use crate::extension;

/// The extension that records meetings, the one extension brain treats specially.
pub const NAME: &str = "meet";

/// The folder of meeting notes in the vault, which a person's AI may read.
const FOLDER: &str = "meetings";

/// What brain-meet is asked to do besides record. None of these starts a call, so none asks.
const NOT_RECORDING: [&str; 4] = ["check", "permissions", "retry", "drop"];

const QUESTION: &str = "Is anyone on this call an omit client? [y/n] ";

pub fn held(dirs: &Dirs) -> PathBuf {
    extension::home(dirs, NAME).join("notes")
}

pub fn readable(config: &Config) -> PathBuf {
    config.vault.join(FOLDER)
}

/// Reading calls the iPhone recorded asks nobody anything, and chooses a folder per call, so brain gives
/// it both.
pub fn is_calls(args: &[OsString]) -> bool {
    args.first().is_some_and(|a| a == "calls")
}

/// The folder this run of `brain meet` writes into. `--no-ai` is brain's own and is taken out of
/// what the extension is given.
pub fn notes_dir(
    dirs: &Dirs,
    config: &Config,
    args: &mut Vec<OsString>,
) -> anyhow::Result<PathBuf> {
    if is_calls(args) {
        return Ok(readable(config));
    }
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
    /// Made from a call the iPhone recorded, not from a meeting `brain meet` recorded.
    call: bool,
    path: PathBuf,
}

impl Meeting {
    /// `YYYY-MM-DD-HHMM-meeting.md`, or with `-2` and on for later calls in the same minute, or
    /// `YYYY-MM-DD-HHMM-call-<8 hex digits>.md` for a call the iPhone recorded.
    fn named(path: &Path) -> Option<Meeting> {
        let name = path.file_name()?.to_str()?.strip_suffix(".md")?;
        let (stamp, nth, call) = match name.split_once("-meeting") {
            Some((stamp, "")) => (stamp, 1, false),
            Some((stamp, rest)) => (stamp, rest.strip_prefix('-')?.parse().ok()?, false),
            None => {
                let (stamp, id) = name.split_once("-call-")?;
                let shaped = id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit());
                shaped.then_some((stamp, 1, true))?
            }
        };
        let shaped = stamp.len() == 15
            && stamp.char_indices().all(|(i, c)| match i {
                4 | 7 | 10 => c == '-',
                _ => c.is_ascii_digit(),
            });
        shaped.then(|| Meeting {
            stamp: stamp.to_string(),
            nth,
            call,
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
        let source = if self.call { "  call" } else { "" };
        format!(
            "{n}  {day} {}:{}  {minutes} min{source}",
            &time[1..3],
            &time[3..]
        )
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
    // Newest first; a call and a meeting in one minute keep one order, whatever the folder lists first.
    found.sort_by(|a, b| {
        (&b.stamp, b.nth, b.call, b.path.file_name()).cmp(&(
            &a.stamp,
            a.nth,
            a.call,
            a.path.file_name(),
        ))
    });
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
