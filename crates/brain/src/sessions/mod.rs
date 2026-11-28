//! Past Claude Code sessions: their files read in place, never written, into a store of their
//! own (`brain_index::sessions`). The daemon reads a batch at a time, newest first, and the
//! `brain transcripts` commands say what is read.

mod parse;

use std::collections::BTreeSet;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain::fence::{TITLE_CHARS, escape};
pub use brain_index::sessions::{DAYS, Switch as Recorded};
use brain_index::sessions::{Deleted, Sessions, Settings, Switch, Taken, Which};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, archive_name, is_link, rename_within, write_atomic};
use clap::{Args, Subcommand};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::cli::{self, plural};
use crate::out::terminal;

/// How much of the session files one pass reads: whole files until this is passed.
pub const BATCH_BYTES: u64 = 8 * 1024 * 1024;

/// A file is read once it has not changed for this long, so no half answer is taken and the
/// question being asked now is never its own result.
const QUIET: SignedDuration = SignedDuration::from_secs(10 * 60);

const STORE: &str = "transcripts.db";

const BEST_EFFORT: &str = "A turn that looks like it holds a key is left out, but that check is \
                           best effort: it misses some keys, any written in plain prose among them.";

const STAYS: &str = "What stays: Claude Code's own session files, your notes and memories, and any \
                     later session that quotes what is deleted.";

/// The preview's full list, in brain's data folder.
const PREVIEW: &str = "transcripts-delete-preview.txt";
/// The folders and sessions a preview names, and how much of each: it stays short whatever the
/// size of what is named.
const NAMED: usize = 10;
const NAME_CHARS: usize = 60;

const PREVIEW_CHARS: usize = 300;

#[derive(Subcommand)]
pub enum TranscriptsAction {
    /// What is read, from where, and how much is held.
    Status,
    /// Read past sessions, newest first, while the daemon runs.
    On,
    /// Read no session any more; what was read stays, unused, until the window passes.
    Off,
    /// Stop reading for now.
    Pause,
    /// Read again after a pause.
    Resume,
    /// Keep this many days of sessions (7 to 365).
    Keep { days: u16 },
    /// Leave out the sessions of a folder and everything under it, and drop what it gave.
    Skip { folder: PathBuf },
    /// Read a left out folder again.
    Unskip { folder: PathBuf },
    /// Whether what a session's agents said is read too.
    Agents { switch: crate::cli::Switch },
    /// Read every session file that is due now, without waiting for the daemon.
    Run,
    /// Search what was said in past sessions.
    Search {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Set the store aside and start an empty one with reading off.
    Reset,
    /// Take a session, or the days from one to another, out of the store for good. Only says what
    /// it would take until `--apply`.
    Delete(DeleteArgs),
}

#[derive(Args)]
pub struct DeleteArgs {
    /// A session's id, as a search names it.
    #[arg(long, required_unless_present = "from", conflicts_with_all = ["from", "to", "folder"])]
    session: Option<String>,
    /// The first day to take.
    #[arg(long, requires = "to")]
    from: Option<Date>,
    /// The last day to take.
    #[arg(long, requires = "from")]
    to: Option<Date>,
    /// Take only those days' sessions of this folder.
    #[arg(long, requires = "from")]
    folder: Option<PathBuf>,
    /// Delete it, rather than say what would be.
    #[arg(long)]
    apply: bool,
}

/// Where Claude Code keeps its sessions.
pub fn projects() -> anyhow::Result<PathBuf> {
    let home = std::env::home_dir().context("this computer names no home folder")?;
    Ok(home.join(".claude").join("projects"))
}

pub fn open(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Sessions> {
    let path = dirs.data.join(STORE);
    Sessions::open(&path, now, env!("CARGO_PKG_VERSION"))
        .with_context(|| format!("opening {}", path.display()))
}

/// What one pass read.
#[derive(Debug, Default)]
pub struct Passed {
    pub added: usize,
    pub withheld: usize,
    pub files: usize,
    /// Files due and not tried: what the next pass has to do.
    pub left: usize,
    pub failed: Vec<(PathBuf, String)>,
}

impl Passed {
    fn line(&self) -> String {
        format!(
            "read {}: {}, {} left out for what looks like a key, {} still to read",
            plural(self.files, "session file"),
            plural(self.added, "exchange"),
            plural(self.withheld, "turn"),
            self.left
        )
    }

    pub fn failures(&self) -> impl Iterator<Item = String> {
        self.failed
            .iter()
            .map(|(path, why)| format!("could not read {}: {why}", path.display()))
    }

    /// The daemon's line, when it read something.
    pub fn news(&self) -> Option<String> {
        (self.files > 0).then(|| format!("sessions: {}", self.line()))
    }
}

/// A session file, as it was when listed.
struct SessionFile {
    path: PathBuf,
    /// Its size and the time it last changed, in nanoseconds.
    state: (u64, i64),
    /// One of an agent's, under a session's own folder.
    nested: bool,
}

/// Every session file under `projects`: `<project>/<session>.jsonl`, and with `agents` every
/// file under `<project>/<session>/`. A link is passed over. A folder that cannot be listed is
/// put in `failed`.
fn listed(projects: &Path, agents: bool, failed: &mut Vec<(PathBuf, String)>) -> Vec<SessionFile> {
    let mut files = Vec::new();
    // Folders still to look in, with how deep each is: 0 the projects folder, 1 a project.
    let mut folders = vec![(projects.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && depth == 0 => break,
            Err(e) => {
                failed.push((folder, e.to_string()));
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if is_link(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if depth == 0 || agents {
                    folders.push((path, depth + 1));
                }
            } else if depth > 0 && path.extension().is_some_and(|e| e == "jsonl") {
                let Some(modified) = meta
                    .modified()
                    .ok()
                    .and_then(|m| Timestamp::try_from(m).ok())
                else {
                    continue;
                };
                files.push(SessionFile {
                    path,
                    state: (meta.len(), modified.as_nanosecond() as i64),
                    nested: depth > 1,
                });
            }
        }
    }
    files
}

/// The files due: in the window, quiet, and not as they were when last read; newest first.
fn due(
    store: &Sessions,
    settings: &Settings,
    projects: &Path,
    now: Timestamp,
    failed: &mut Vec<(PathBuf, String)>,
) -> anyhow::Result<Vec<SessionFile>> {
    let window = SignedDuration::from_hours(24 * i64::from(settings.days));
    let oldest = now.checked_sub(window)?.as_nanosecond();
    let quiet = now.checked_sub(QUIET)?.as_nanosecond();
    let mut files = Vec::new();
    for file in listed(projects, settings.agents, failed) {
        let changed = i128::from(file.state.1);
        if changed >= oldest
            && changed <= quiet
            && store.read_state(&file.path)? != Some(file.state)
        {
            files.push(file);
        }
    }
    files.sort_by(|a, b| (b.state.1, &a.path).cmp(&(a.state.1, &b.path)));
    Ok(files)
}

fn reading(settings: &Settings) -> &'static str {
    match settings.switch {
        Some(Switch::On) if settings.paused => "paused",
        Some(Switch::On) => "on",
        _ => "off",
    }
}

/// One pass: what is older than the window is dropped, and then, when reading is on, the files
/// due are read whole until `budget` bytes are passed, always at least one.
pub fn pass(dirs: &Dirs, projects: &Path, now: Timestamp, budget: u64) -> anyhow::Result<Passed> {
    let mut store = open(dirs, now)?;
    store.prune(now)?;
    let settings = store.settings()?;
    let mut out = Passed::default();
    if reading(&settings) != "on" {
        return Ok(out);
    }
    let files = due(&store, &settings, projects, now, &mut out.failed)?;
    let total = files.len();
    let mut bytes = 0;
    for (tried, file) in files.into_iter().enumerate() {
        if bytes >= budget {
            out.left = total - tried;
            break;
        }
        let read = fs::File::open(&file.path)
            .and_then(|f| parse::parse(BufReader::new(f), settings.agents, file.nested));
        let parsed = match read {
            Ok(parsed) => parsed,
            Err(e) => {
                out.failed.push((file.path, e.to_string()));
                continue;
            }
        };
        bytes += file.state.0;
        match store.take_file(&file.path, file.state, &parsed)? {
            Taken::Off => break,
            Taken::Read { stored, .. } => {
                out.files += 1;
                out.added += stored;
                out.withheld += parsed.withheld;
            }
        }
    }
    Ok(out)
}

/// What `brain status` says of past sessions.
#[derive(Debug, serde::Serialize)]
pub struct Held {
    reading: &'static str,
    exchanges: usize,
    sessions: usize,
    withheld: usize,
    to_read: usize,
}

pub fn held(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Held> {
    let store = open(dirs, now)?;
    let settings = store.settings()?;
    let counts = store.counts()?;
    let reading = reading(&settings);
    let to_read = if reading == "on" {
        due(&store, &settings, &projects()?, now, &mut Vec::new())?.len()
    } else {
        0
    };
    Ok(Held {
        reading,
        exchanges: counts.exchanges,
        sessions: counts.sessions,
        withheld: counts.withheld,
        to_read,
    })
}

impl Held {
    pub fn lines(&self) -> Vec<String> {
        let reading = match self.reading {
            "on" => "read while the daemon runs",
            other => other,
        };
        let mut lines = vec![format!(
            "sessions: {} from {}, {} left out for what looks like a key (a best-effort check); \
             {reading}",
            plural(self.exchanges, "exchange"),
            plural(self.sessions, "session"),
            plural(self.withheld, "turn"),
        )];
        if self.to_read > 0 {
            lines.push(format!(
                "{} still to read",
                plural(self.to_read, "session file")
            ));
        }
        if self.exchanges > 0 {
            lines.push("exchanges outlive their session files until the window passes".into());
        }
        lines
    }
}

/// The line for a store that cannot be read.
pub fn unreadable(e: &anyhow::Error) -> String {
    format!("sessions: unreadable ({e:#}); `brain transcripts reset` sets it aside")
}

pub fn command(dirs: &Dirs, now: Timestamp, action: TranscriptsAction) -> anyhow::Result<()> {
    if let TranscriptsAction::Reset = action {
        return reset(dirs, now);
    }
    let mut store = open(dirs, now)?;
    let said = match action {
        TranscriptsAction::Status => status(dirs, &store, now)?,
        TranscriptsAction::On => {
            store.set_switch(Switch::On)?;
            format!(
                "brain reads past sessions from {}: the last {} days, newest first, while its \
                 daemon runs. {BEST_EFFORT} `brain transcripts off` stops.",
                projects()?.display(),
                store.settings()?.days
            )
        }
        TranscriptsAction::Off => {
            store.set_switch(Switch::Off)?;
            "brain reads no session any more; what it read stays, unused, until the window passes, \
             or until `brain transcripts delete` takes it out."
                .into()
        }
        TranscriptsAction::Pause => {
            store.set_paused(true)?;
            "reading sessions is paused; `brain transcripts resume` goes on.".into()
        }
        TranscriptsAction::Resume => {
            store.set_paused(false)?;
            "reading sessions is no longer paused.".into()
        }
        TranscriptsAction::Keep { days } => {
            store.set_days(days)?;
            format!(
                "brain keeps {} days of sessions; older ones are dropped at its next pass.",
                store.settings()?.days
            )
        }
        TranscriptsAction::Skip { folder } => {
            let mut dropped = 0;
            for folder in spellings(&folder)? {
                dropped += store.skip(&folder)?;
            }
            format!(
                "left out from now on; {} dropped.",
                plural(dropped, "exchange")
            )
        }
        TranscriptsAction::Unskip { folder } => {
            for folder in spellings(&folder)? {
                store.unskip(&folder)?;
            }
            "no longer left out; it is read again at the next pass.".into()
        }
        TranscriptsAction::Agents { switch } => match switch {
            cli::Switch::On => {
                store.set_agents(true)?;
                store.forget_reads()?;
                "what agents said is read too; every session file is read again.".into()
            }
            cli::Switch::Off => {
                store.set_agents(false)?;
                format!(
                    "what agents said is no longer read; {} dropped.",
                    plural(store.drop_agents()?, "exchange")
                )
            }
        },
        TranscriptsAction::Run => {
            drop(store);
            return run(dirs, now);
        }
        TranscriptsAction::Search { text } => search(&store, &text.join(" "))?,
        TranscriptsAction::Delete(args) => delete(dirs, &mut store, now, args)?,
        TranscriptsAction::Reset => unreachable!("taken above, before the store is opened"),
    };
    println!("{}", terminal(&said));
    Ok(())
}

fn delete(
    dirs: &Dirs,
    store: &mut Sessions,
    now: Timestamp,
    args: DeleteArgs,
) -> anyhow::Result<String> {
    let which = match (&args.session, args.from, args.to) {
        (Some(session), _, _) => vec![Which::Session(session.clone())],
        (None, Some(from), Some(to)) => match &args.folder {
            Some(folder) => spellings(folder)?
                .into_iter()
                .map(|folder| Which::Days {
                    from,
                    to,
                    folder: Some(folder),
                })
                .collect(),
            None => vec![Which::Days {
                from,
                to,
                folder: None,
            }],
        },
        _ => bail!("name a --session, or the days with --from and --to"),
    };
    let mut all = Deleted::default();
    let mut sessions = BTreeSet::new();
    for which in &which {
        let one = match args.apply {
            true => store.delete(which, now)?,
            false => store.preview(which)?,
        };
        all.exchanges += one.exchanges;
        all.log_kept |= one.log_kept;
        sessions.extend(one.sessions);
        for (folder, n) in one.by_folder {
            *all.by_folder.entry(folder).or_insert(0) += n;
        }
    }
    all.sessions = sessions.into_iter().collect();
    let size = format!(
        "{} from {}",
        plural(all.exchanges, "exchange"),
        plural(all.sessions.len(), "session")
    );
    if !args.apply {
        return preview(dirs, &size, &all);
    }
    // The calls that were answered from it go too, named as a reply named them.
    let named: BTreeSet<String> = all
        .sessions
        .iter()
        .chain(&args.session)
        .map(|id| {
            let id: String = id.chars().take(TITLE_CHARS).collect();
            format!("session:{}", escape(&id))
        })
        .collect();
    brain_reflex::purge(&dirs.data, &named.into_iter().collect::<Vec<_>>())
        .context("deleted, but the calls that named it could not be purged from the traces")?;
    let mut lines = vec![
        format!("deleted {size}; it is not read again."),
        STAYS.into(),
    ];
    if all.log_kept {
        lines.push(
            "another program has the store open, so deleted words may stay in its log until that \
             one closes."
                .into(),
        );
    }
    Ok(lines.join("\n"))
}

/// What a delete would take: totals and a few names, with the whole list in a file.
fn preview(dirs: &Dirs, size: &str, all: &Deleted) -> anyhow::Result<String> {
    let folders: Vec<String> = all
        .by_folder
        .iter()
        .map(|(folder, n)| format!("{folder} ({n})"))
        .collect();
    let list = format!(
        "{size}\n\nfolders:\n{}\n\nsessions:\n{}\n",
        folders.join("\n"),
        all.sessions.join("\n")
    );
    write_atomic(
        &dirs.data,
        Path::new(PREVIEW),
        list.as_bytes(),
        Privacy::Private,
    )?;
    // The end of a name is what tells two apart.
    let short = |name: &String| {
        let over = name.chars().count().saturating_sub(NAME_CHARS);
        match over {
            0 => name.clone(),
            _ => format!("...{}", name.chars().skip(over).collect::<String>()),
        }
    };
    let some = |names: &[String]| {
        let mut out: Vec<String> = names.iter().take(NAMED).map(short).collect();
        if names.len() > NAMED {
            out.push(format!("and {} more", names.len() - NAMED));
        }
        out.join(", ")
    };
    Ok(format!(
        "{size} would be deleted (nothing deleted).\nfolders: {}\nsessions: {}\nthe full list: {}\n\
         {STAYS}\nRun it again with --apply to delete them and keep them from being read again.",
        some(&folders),
        some(&all.sessions),
        dirs.data.join(PREVIEW).display()
    ))
}

/// What the switch is recorded as, opening no store that is not there.
pub fn recorded(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Settings>> {
    if !dirs.data.join(STORE).exists() {
        return Ok(None);
    }
    Ok(Some(open(dirs, now)?.settings()?))
}

/// The agent files there are, counted by name: none is opened.
pub fn agent_files() -> anyhow::Result<usize> {
    let files = listed(&projects()?, true, &mut Vec::new());
    Ok(files.iter().filter(|f| f.nested).count())
}

/// What `brain setup` was told or answered about past sessions.
#[derive(Default)]
pub struct Choices {
    pub switch: Option<cli::Switch>,
    pub days: Option<u16>,
    pub leave_out: Vec<PathBuf>,
    pub agents: Option<cli::Switch>,
}

/// Stores what setup chose, everything before the switch, so no pass reads what was just left
/// out, and says what comes of it.
pub fn choose(dirs: &Dirs, now: Timestamp, choices: &Choices) -> anyhow::Result<String> {
    let mut store = open(dirs, now)?;
    if let Some(days) = choices.days {
        store.set_days(days)?;
    }
    for folder in &choices.leave_out {
        for folder in spellings(folder)? {
            store.skip(&folder)?;
        }
    }
    match choices.agents {
        Some(cli::Switch::On) if !store.settings()?.agents => {
            store.set_agents(true)?;
            store.forget_reads()?;
        }
        Some(cli::Switch::Off) => {
            store.set_agents(false)?;
            store.drop_agents()?;
        }
        _ => {}
    }
    match choices.switch {
        Some(cli::Switch::On) => store.set_switch(Switch::On)?,
        Some(cli::Switch::Off) => store.set_switch(Switch::Off)?,
        None => {}
    }
    let settings = store.settings()?;
    if settings.switch != Some(Switch::On) {
        return Ok("Past sessions: not read; `brain transcripts on` reads them.".into());
    }
    let mut line = format!(
        "Past sessions: the last {} days are read, newest first, while brain's daemon runs. \
         {BEST_EFFORT} `brain transcripts off` stops.",
        settings.days
    );
    if !settings.agents {
        line.push_str(&format!(
            " What agents said is not read ({} there); `brain transcripts agents on` reads it.",
            plural(agent_files()?, "agent file")
        ));
    }
    Ok(line)
}

/// A folder as given and as the computer resolves it, since a session records the latter.
fn spellings(folder: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let given = std::path::absolute(folder)?;
    let mut out = vec![given.clone()];
    if let Ok(real) = given.canonicalize()
        && real != given
    {
        out.push(real);
    }
    Ok(out)
}

fn status(dirs: &Dirs, store: &Sessions, now: Timestamp) -> anyhow::Result<String> {
    let settings = store.settings()?;
    let projects = projects()?;
    let mut lines = vec![
        format!(
            "reading: {}, from {}",
            reading(&settings),
            projects.display()
        ),
        format!("kept: {} days", settings.days),
    ];
    // Counted by name alone: none is opened.
    let agents = listed(&projects, true, &mut Vec::new())
        .iter()
        .filter(|f| f.nested)
        .count();
    lines.push(format!(
        "agents: {}; {} there",
        if settings.agents {
            "read"
        } else {
            "not read (`brain transcripts agents on` reads them)"
        },
        plural(agents, "agent file")
    ));
    for folder in store.skipped()? {
        lines.push(format!("left out: {}", folder.display()));
    }
    lines.extend(held(dirs, now)?.lines());
    Ok(lines.join("\n"))
}

fn run(dirs: &Dirs, now: Timestamp) -> anyhow::Result<()> {
    let projects = projects()?;
    let mut total = Passed::default();
    loop {
        let passed = pass(dirs, &projects, now, BATCH_BYTES)?;
        total.added += passed.added;
        total.withheld += passed.withheld;
        total.files += passed.files;
        total.left = passed.left;
        // A file that cannot be read is tried again by each pass, and said once.
        for failed in passed.failed {
            if !total.failed.iter().any(|(path, _)| *path == failed.0) {
                total.failed.push(failed);
            }
        }
        if passed.left == 0 || passed.files == 0 {
            break;
        }
    }
    let mut lines = vec![total.line()];
    lines.extend(total.failures());
    println!("{}", terminal(&lines.join("\n")));
    Ok(())
}

fn search(store: &Sessions, query: &str) -> anyhow::Result<String> {
    let judge = brain_index::embed::runtime().is_ok();
    let hits = store.search(query, 10, judge)?;
    if hits.is_empty() {
        return Ok("nothing said in a past session answers that.".into());
    }
    let mut lines = Vec::new();
    for hit in hits {
        let words = hit.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let preview: String = words.chars().take(PREVIEW_CHARS).collect();
        lines.push(format!(
            "{}  {}{}  {}\n  {}\n  {preview}",
            hit.at.to_zoned(TimeZone::system()).date(),
            hit.session,
            if hit.agent { " (agent)" } else { "" },
            hit.cwd.as_deref().unwrap_or("(no folder)"),
            hit.title.as_deref().unwrap_or("(no title)"),
        ));
    }
    Ok(lines.join("\n"))
}

/// Moves the store aside, whole, and starts an empty one with reading recorded off.
fn reset(dirs: &Dirs, now: Timestamp) -> anyhow::Result<()> {
    let day = now.to_zoned(TimeZone::system()).date();
    let name = format!("transcripts-set-aside-{day}.db");
    let aside = archive_name(&dirs.data, Path::new(&name), Path::new(""), |_| false);
    let mut moved = false;
    for end in ["", "-wal", "-shm"] {
        let from = format!("{STORE}{end}");
        if !dirs.data.join(&from).exists() {
            continue;
        }
        let to = format!("{}{end}", aside.display());
        rename_within(&dirs.data, Path::new(&from), Path::new(&to))
            .with_context(|| format!("setting aside {}", dirs.data.join(&from).display()))?;
        moved = true;
    }
    open(dirs, now)?.set_switch(Switch::Off)?;
    let kept = match moved {
        true => format!("the old store is at {}. ", dirs.data.join(&aside).display()),
        false => String::new(),
    };
    println!(
        "{}",
        terminal(&format!(
            "{kept}A new store is in place and reading sessions is off; `brain transcripts on` \
             reads them again."
        ))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, set_modified, write_atomic};
    use serde_json::json;

    use super::*;

    struct Home {
        dir: tempfile::TempDir,
        dirs: Dirs,
        now: Timestamp,
    }

    impl Home {
        fn new() -> Home {
            let dir = tempfile::tempdir().unwrap();
            let dirs = Dirs::from_home(dir.path());
            let now = SystemClock.now();
            open(&dirs, now).unwrap().set_switch(Switch::On).unwrap();
            Home { dir, dirs, now }
        }

        /// A session of one question about `word`, last changed `ago` hours ago.
        fn session(&self, name: &str, word: &str, ago: i64) {
            let rel = PathBuf::from(format!("projects/p/{name}.jsonl"));
            let record = json!({
                "type": "user", "uuid": name, "sessionId": name,
                "timestamp": self.now.to_string(),
                "message": {"role": "user", "content": format!("the {word} glaze")}
            });
            let text = format!("{record}\n");
            write_atomic(self.dir.path(), &rel, text.as_bytes(), Privacy::Private).unwrap();
            let at = self
                .now
                .checked_sub(SignedDuration::from_hours(ago))
                .unwrap();
            set_modified(self.dir.path(), &rel, at.into()).unwrap();
        }

        fn pass(&self, budget: u64) -> Passed {
            let projects = self.dir.path().join("projects");
            pass(&self.dirs, &projects, self.now, budget).unwrap()
        }

        fn found(&self, word: &str) -> bool {
            let store = open(&self.dirs, self.now).unwrap();
            !store.search(word, 5, false).unwrap().is_empty()
        }
    }

    /// A reset records the no, so nothing later takes it for never asked.
    #[test]
    fn a_reset_records_reading_off() {
        let h = Home::new();
        reset(&h.dirs, h.now).unwrap();
        let settings = open(&h.dirs, h.now).unwrap().settings().unwrap();
        assert_eq!(settings.switch, Some(Switch::Off));
    }

    #[test]
    fn newest_files_are_read_first() {
        let h = Home::new();
        h.session("s1", "celadon", 3);
        h.session("s2", "tenmoku", 1);
        h.session("s3", "shino", 2);
        let first = h.pass(1);
        assert_eq!((first.files, first.left), (1, 2));
        assert!(h.found("tenmoku") && !h.found("shino") && !h.found("celadon"));
        h.pass(1);
        assert!(h.found("shino") && !h.found("celadon"));
    }

    #[test]
    fn a_file_over_the_batch_is_read_and_the_pass_moves_on() {
        let h = Home::new();
        h.session("s1", "celadon", 2);
        h.session("s2", "tenmoku", 1);
        // Each is longer than the budget: one a pass, until none is left.
        assert_eq!(h.pass(10).files, 1);
        let second = h.pass(10);
        assert_eq!((second.files, second.left), (1, 0));
        let third = h.pass(10);
        assert_eq!((third.files, third.left), (0, 0));
    }
}
