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
use brain_note::floor::floors_enabled;
use brain_note::{Split, Value};
use brain_platform::dirs::Dirs;
use brain_platform::editor;
use brain_platform::fs::is_link;

use crate::callers::{Asker, Sight};
use crate::config::Config;
use crate::extension;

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

/// The folder this run of `brain meet` writes into. `--no-ai` is brain's own and is taken out of
/// what the extension is given.
pub fn notes_dir(
    dirs: &Dirs,
    config: &Config,
    args: &mut Vec<OsString>,
) -> anyhow::Result<PathBuf> {
    let given = args.len();
    args.retain(|a| a != "--no-ai");
    // `retry` writes up held calls, deletes their audio and says how many there were. brain-meet
    // holds `check` and `drop` to a terminal itself.
    if floors_enabled() && args.first().is_some_and(|a| a == "retry") && !typing() {
        bail!("brain meet retry writes up held recordings, so run it in a terminal");
    }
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
    if !typing() {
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

/// Whether someone can type to this run: stdin is a terminal. A test types into a pipe in a debug
/// build.
fn typing() -> bool {
    let faked = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_TERMINAL").is_some();
    faked || std::io::stdin().is_terminal()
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

/// Every meeting note in the vault that `sight` sees, and for the person the held ones too,
/// newest first.
fn all(dirs: &Dirs, config: &Config, asker: &Asker, sight: &Sight) -> Vec<Meeting> {
    // A held note was kept from every AI, so only the person is told of it.
    let held = asker.is_person().then(|| held(dirs));
    let mut found: Vec<Meeting> = held
        .into_iter()
        .chain([readable(config)])
        .filter(|folder| !is_link(folder))
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| !is_link(path))
        // A held note is in no folder of the vault, so no floor is on it.
        .filter(|path| {
            path.strip_prefix(&config.vault)
                .map_or(true, |rel| sight.sees(rel))
        })
        .filter_map(|path| Meeting::named(&path))
        .collect();
    found.sort_by(|a, b| (&b.stamp, b.nth).cmp(&(&a.stamp, a.nth)));
    found
}

/// `brain meetings`: date, time and length, and nothing a meeting holds.
pub fn list(dirs: &Dirs, config: &Config, asker: &Asker, sight: &Sight) {
    let meetings = all(dirs, config, asker, sight);
    if meetings.is_empty() {
        println!("{}", sight.none("no meetings yet"));
    }
    for (i, meeting) in meetings.iter().enumerate() {
        println!("{}", meeting.line(i + 1));
    }
}

/// `brain meetings open`: the nth newest, in TextEdit.
pub fn open(
    dirs: &Dirs,
    config: &Config,
    asker: &Asker,
    sight: &Sight,
    n: u32,
) -> anyhow::Result<()> {
    let meetings = all(dirs, config, asker, sight);
    let meeting = usize::try_from(n)
        .ok()
        .and_then(|n| meetings.get(n.checked_sub(1)?))
        .with_context(|| {
            let none = format!("there is no meeting {n}; `brain meetings` lists them");
            sight.none(&none).to_string()
        })?;
    // Debug builds only, so no installed brain can be told to run something on a transcript.
    let instead = cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_OPEN"))
        .flatten()
        .map(PathBuf::from);
    editor::open_text(instead.as_deref(), &meeting.path).context("opening the meeting")
}
