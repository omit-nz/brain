//! Past sessions of Claude Code, Codex CLI and Antigravity CLI: their files read in place, never
//! written, into a store of their own (`brain_index::sessions`). The daemon reads a batch at a
//! time, newest first, and the `brain transcripts` commands say what is read.

mod parse;
mod source;

use std::collections::BTreeSet;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain::brief::project_root;
use brain::fence::{TITLE_CHARS, escape};
use brain_index::infer::InferClient;
use brain_index::rerank::Reranker;
pub use brain_index::sessions::{DAYS, Switch as Recorded, project_name, project_under};
use brain_index::sessions::{
    Deleted, Removed, Sessions, Settings, Switch, Taken, Which, day_of, under,
};
use brain_note::Vault;
use brain_note::memory_trim::is_memory;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, archive_name, is_link, write_atomic};
use clap::{Args, Subcommand};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

pub use self::source::{DEFAULT_ROOTS, TranscriptSource, sources};
use self::source::{SessionFile, listed};
use crate::cli::{self, plural};
use crate::config::Config;
use crate::import::left_out_by;
use crate::out::terminal;

/// How much of the session files one pass reads: whole files until this is passed.
pub const BATCH_BYTES: u64 = 8 * 1024 * 1024;

/// A changed file is read again once the copy held is this old, so a session still being worked
/// in is known to other sessions, and a long one is not read whole on every pass. A half answer
/// held is replaced when its exchange is read again.
const AGAIN: SignedDuration = SignedDuration::from_secs(5 * 60);

const BEST_EFFORT: &str = "A turn that looks like it holds a key is left out, but that check is \
                           best effort: it misses some keys, any written in plain prose among them.";

const STAYS: &str = "What stays: your AI tools' own session files, your notes and memories, and \
                     any later session that quotes what is deleted.";

const LOG_KEPT: &str = "another program has the store open, so deleted words may stay in its \
                        log until that one closes.";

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
    /// Leave out the sessions and auto-memory of a folder and everything under it, and drop
    /// what its sessions gave.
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

/// Where Claude Code keeps its projects, whose auto-memory brain can follow.
pub fn projects() -> anyhow::Result<PathBuf> {
    let home = std::env::home_dir().context("this computer names no home folder")?;
    Ok(home.join(".claude").join("projects"))
}

pub fn open(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Sessions> {
    Sessions::open(&dirs.data, now, env!("CARGO_PKG_VERSION")).context("opening past sessions")
}

/// The folders left out, of sessions and auto-memory alike: none before there is a record. An
/// error while a record waits for a writer, whose upgrade may refuse the folder, so a command that
/// writes notes asks this first, whether or not it leaves anything out.
pub fn left_out(dirs: &Dirs) -> anyhow::Result<Vec<PathBuf>> {
    brain_index::sessions::skipped_in(&dirs.data).context("reading the folders left out")
}

/// The store, for where the person last typed: `None` while reading is off or paused, and until
/// the person has answered whether to read at all.
pub fn typing(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<Sessions>> {
    let store = Sessions::open_existing(&dirs.data, now, env!("CARGO_PKG_VERSION"))
        .context("opening past sessions")?;
    Ok(match store {
        Some(store) if reading(&store.settings()?) == "on" => Some(store),
        _ => None,
    })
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
    /// What is said of a purge an earlier delete still owes and this pass could not do.
    pub unpurged: Option<String>,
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
            .chain(self.unpurged.clone())
    }

    /// The daemon's line, when it read something.
    pub fn news(&self) -> Option<String> {
        (self.files > 0).then(|| format!("sessions: {}", self.line()))
    }
}

/// The files due: in the window, not as they were when last read, and never read or read from a
/// copy `AGAIN` old; newest first.
fn due<'a>(
    store: &Sessions,
    settings: &Settings,
    sources: &'a [TranscriptSource],
    now: Timestamp,
    failed: &mut Vec<(PathBuf, String)>,
) -> anyhow::Result<Vec<SessionFile<'a>>> {
    let window = SignedDuration::from_hours(24 * i64::from(settings.days));
    let oldest = now.checked_sub(window)?.as_nanosecond();
    let again = now.checked_sub(AGAIN)?.as_nanosecond();
    let mut files = Vec::new();
    for file in listed(sources, settings.agents, failed) {
        if i128::from(file.state.1) < oldest {
            continue;
        }
        let held = store.read_state(&file.path)?;
        if held.is_none_or(|held| held != file.state && i128::from(held.1) <= again) {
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
pub fn pass(
    dirs: &Dirs,
    sources: &[TranscriptSource],
    now: Timestamp,
    budget: u64,
) -> anyhow::Result<Passed> {
    let mut store = open(dirs, now)?;
    store.prune(now)?;
    // Each pass writes the copy of the fences again, for a change that could not reach it.
    store.reconcile()?;
    let settings = store.settings()?;
    let mut out = Passed {
        unpurged: settle_deleted(dirs, &store).err().map(|e| unpurged(&e)),
        ..Passed::default()
    };
    // Whether or not reading is on: the file may be gone by the time it is.
    bury(&mut store, sources, now, &mut out.failed)?;
    // Burying scrubs again, so what stands is said after it.
    say_unscrubbed(&store);
    if reading(&settings) != "on" {
        return Ok(out);
    }
    let files = due(&store, &settings, sources, now, &mut out.failed)?;
    let total = files.len();
    let mut bytes = 0;
    for (tried, file) in files.into_iter().enumerate() {
        if bytes >= budget {
            out.left = total - tried;
            break;
        }
        let read = file.lines().and_then(|lines| {
            let text = BufReader::new(fs::File::open(&file.path)?);
            Ok(parse::parse(text, lines, settings.agents, file.nested)?)
        });
        let parsed = match read {
            Ok(parsed) => parsed,
            Err(e) => {
                out.failed.push((file.path, format!("{e:#}")));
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

fn ids_in(
    file: &SessionFile,
    taken: impl Fn(Option<Timestamp>, Option<&str>) -> bool,
    ids: &mut BTreeSet<String>,
) -> anyhow::Result<()> {
    let lines = file.lines()?;
    let text = BufReader::new(fs::File::open(&file.path)?);
    Ok(parse::record_ids(text, lines, taken, ids)?)
}

/// Takes the record ids of every changed file of a deleted session, before any file is read: what
/// was said after the delete is refused in a copy too, and a copy may be newer than what it
/// copies.
fn bury(
    store: &mut Sessions,
    sources: &[TranscriptSource],
    now: Timestamp,
    failed: &mut Vec<(PathBuf, String)>,
) -> anyhow::Result<()> {
    let deleted = store.deleted_sessions()?;
    if deleted.is_empty() {
        return Ok(());
    }
    for file in listed(sources, true, &mut Vec::new()) {
        if !file.session().is_some_and(|s| deleted.contains(&s))
            || store.buried(&file.path)? == Some(file.state)
        {
            continue;
        }
        let mut ids = BTreeSet::new();
        match ids_in(&file, |_, _| true, &mut ids) {
            Ok(()) => store.bury(&file.path, file.state, &ids, now)?,
            Err(e) => failed.push((file.path, format!("{e:#}"))),
        }
    }
    Ok(())
}

/// What the session files hold of what a delete names, whether or not brain has read them.
#[derive(Default)]
struct Gone {
    records: BTreeSet<String>,
    files: usize,
    unread: Vec<(PathBuf, String)>,
}

fn gone(sources: &[TranscriptSource], which: &Which) -> anyhow::Result<Gone> {
    let mut out = Gone::default();
    for file in listed(sources, true, &mut out.unread) {
        let read = match which {
            Which::Session(session) => {
                if file.session().as_ref() != Some(session) {
                    continue;
                }
                ids_in(&file, |_, _| true, &mut out.records)
            }
            Which::Days { from, to, folders } => {
                // Days with no folder hold by their dates alone, which a copy keeps.
                let changed = Timestamp::from_nanosecond(file.state.1.into())?;
                if folders.is_empty() || day_of(changed) < *from {
                    continue;
                }
                let taken = |at: Option<Timestamp>, cwd: Option<&str>| {
                    at.is_some_and(|at| (*from..=*to).contains(&day_of(at)))
                        && cwd.is_some_and(|cwd| folders.iter().any(|f| under(cwd, f)))
                };
                ids_in(&file, taken, &mut out.records)
            }
        };
        out.files += 1;
        if let Err(e) = read {
            out.unread.push((file.path, format!("{e:#}")));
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
        due(&store, &settings, &sources()?, now, &mut Vec::new())?.len()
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
    format!("sessions: unreadable ({e:#})")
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
                folders(&sources()?),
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
            let removed = leave_out(&mut store, &folder)?;
            let said = format!(
                "left out from now on; {} dropped.\n{}",
                plural(removed.exchanges, "exchange"),
                memory_said(dirs, &folder, &store.skipped()?)?
            );
            finished(said, &removed)?
        }
        TranscriptsAction::Unskip { folder } => {
            for folder in spellings(&folder)? {
                store.unskip(&folder)?;
            }
            "no longer left out; it is read again at the next pass.".into()
        }
        TranscriptsAction::Agents { switch } => {
            let removed = switch_agents(&mut store, switch)?;
            match switch {
                cli::Switch::On => {
                    "what agents said is read too; every session file is read again.".into()
                }
                cli::Switch::Off => {
                    let said = format!(
                        "what agents said is no longer read; {} dropped.",
                        plural(removed.exchanges, "exchange")
                    );
                    finished(said, &removed)?
                }
            }
        }
        TranscriptsAction::Run => {
            drop(store);
            return run(dirs, now);
        }
        TranscriptsAction::Search { text } => search(dirs, &store, &text.join(" "))?,
        TranscriptsAction::Delete(args) => delete(dirs, &mut store, now, args)?,
        TranscriptsAction::Reset => unreachable!("taken above, before the store is opened"),
    };
    println!("{}", terminal(&said));
    // A change that drops words says this itself, and has failed by here.
    say_unscrubbed(&store);
    Ok(())
}

/// What `skip` says of the folder's auto-memory. The skip is stored by now, so a config or notes
/// folder that cannot be read only leaves the archive unnamed.
fn memory_said(dirs: &Dirs, folder: &Path, left_out: &[PathBuf]) -> anyhow::Result<String> {
    // Claude Code keeps one memory for a whole repository, wherever in it the session is.
    let named = spellings(folder)?;
    let given = std::path::absolute(folder)?;
    let real = real_spellings(&given).into_iter().next().unwrap_or(given);
    let root = project_root(&real);
    let project = project_name(&root);
    let stays = root != real && !left_out.iter().any(|f| project_under(&project, f));
    let config = Config::find(dirs).ok().flatten();
    let followed = config.as_ref().and_then(|c| c.memory.projects.clone());
    let mut said = if stays {
        format!(
            "Claude Code's memory for {} is kept with the repository {}, so that memory stays; \
             leave out the repository to leave it out.",
            real.display(),
            root.display()
        )
    } else {
        let mut said = "its auto-memory is left out too".to_string();
        let archive = config
            .filter(|_| followed.is_some())
            .and_then(|config| Vault::open(&config.vault).ok())
            .map(|vault| {
                let layout = &vault.layout;
                vault.root.join(&layout.archive).join(&layout.memory)
            });
        if let Some(archive) = archive {
            said.push_str(&format!(
                "; copies brain made from the folder it follows, and you have not edited, move to \
                 {} at the next pass and stay there until you remove them",
                archive.display()
            ));
        }
        said.push('.');
        said
    };
    // The reply speaks of the folder's own memory only where that goes.
    let spoken_of: &[PathBuf] = if stays { &[] } else { &named };
    if let Some(line) = followed.and_then(|f| also_left_out(&f, &named, spoken_of)) {
        said.push('\n');
        said.push_str(&line);
    }
    Ok(said)
}

/// The line naming what of the followed memory leaving `folders` out takes in, beside the own
/// projects of `spoken_of`: the folders below, any a dash makes read like one, and any whose
/// memory, or one file of it, is a link into one of those.
fn also_left_out(followed: &Path, folders: &[PathBuf], spoken_of: &[PathBuf]) -> Option<String> {
    let from = followed.canonicalize().ok()?;
    let mut names: Vec<String> = fs::read_dir(&from)
        .ok()?
        .flatten()
        .flat_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let memory = entry.path().join("memory");
            if !memory.is_dir() || spoken_of.iter().any(|f| project_name(f) == name) {
                Vec::new()
            } else if left_out_by(&from, &name, &memory, folders).is_some() {
                vec![name]
            } else if is_link(&entry.path()) || is_link(&memory) {
                // The pass reads no file behind a link, so none of them is one it archives.
                Vec::new()
            } else {
                linked_into(&from, &name, &memory, folders)
            }
        })
        .collect();
    names.sort();
    (!names.is_empty()).then(|| format!("also left out: the memory of {}.", names.join(", ")))
}

/// The `<project>/<file>` of each memory file in `memory` that is a link into a left out project.
fn linked_into(from: &Path, name: &str, memory: &Path, folders: &[PathBuf]) -> Vec<String> {
    fs::read_dir(memory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            (is_memory(&file)
                && is_link(&entry.path())
                && left_out_by(from, name, &entry.path(), folders).is_some())
            .then(|| format!("{name}/{file}"))
        })
        .collect()
}

fn with_log_kept(said: String, log_kept: bool) -> String {
    match log_kept {
        true => format!("{said}\n{LOG_KEPT}"),
        false => said,
    }
}

/// What is said of a change after which a kept file may still hold what it took.
fn unfinished(why: &str) -> String {
    format!("a kept file may still hold the words, and brain tries again at its next pass ({why}).")
}

/// Says why a kept file may still hold what was taken, where the run goes on.
fn say_unscrubbed(store: &Sessions) {
    if let Some(why) = store.unscrubbed() {
        eprintln!("{}", terminal(&format!("brain: {}", unfinished(why))));
    }
}

/// `said` of a change that dropped words, an error when a kept file could not be scrubbed.
fn finished(said: String, removed: &Removed) -> anyhow::Result<String> {
    let said = with_log_kept(said, removed.log_kept);
    if let Some(why) = &removed.unscrubbed {
        bail!("{said}\nnot finished: {}", unfinished(why));
    }
    Ok(said)
}

fn delete(
    dirs: &Dirs,
    store: &mut Sessions,
    now: Timestamp,
    args: DeleteArgs,
) -> anyhow::Result<String> {
    let which = match (&args.session, args.from, args.to) {
        (Some(session), _, _) => Which::Session(session.clone()),
        (None, Some(_), Some(to)) if to > day_of(now) => bail!(
            "--to is later than today: nothing said on a day to come would ever be read again"
        ),
        (None, Some(from), Some(to)) => Which::Days {
            from,
            to,
            folders: args
                .folder
                .as_deref()
                .map(spellings)
                .transpose()?
                .unwrap_or_default(),
        },
        _ => bail!("name a --session, or the days with --from and --to"),
    };
    let gone = gone(&sources()?, &which)?;
    let all = match args.apply {
        true => store
            .delete(&which, &gone.records, now)
            // A refused delete still tries what an earlier one owes.
            .inspect_err(|_| {
                if let Err(e) = settle_deleted(dirs, store) {
                    eprintln!("{}", terminal(&format!("brain: {}", unpurged(&e))));
                }
            })?,
        false => store.preview(&which, &gone.records)?,
    };
    let size = format!(
        "{} from {}",
        plural(all.exchanges, "exchange"),
        plural(all.sessions.len(), "session")
    );
    let mut notes = covered(args.session.as_deref(), &gone, &all);
    if args.to.is_some_and(|to| to == day_of(now)) {
        notes.push(
            "today is among them: what is said later today in what this names is not read either."
                .into(),
        );
    }
    if !args.apply {
        let mut said = preview(dirs, &size, &all)?;
        for note in notes {
            said.push('\n');
            said.push_str(&note);
        }
        return Ok(said);
    }
    // That a session runs, what it follows, what it staged. Cleared by the delete only: one still
    // running writes them again.
    for id in all.sessions.iter().chain(&args.session) {
        crate::push::remove_session_files(&dirs.data, id);
    }
    let purged = settle_deleted(dirs, store);
    // The list a preview left names what is now gone.
    if dirs.data.join(PREVIEW).exists() {
        write_atomic(&dirs.data, Path::new(PREVIEW), b"", Privacy::Private)?;
    }
    let done = match &all.unscrubbed {
        None => format!("deleted {size}; it is not read again."),
        Some(why) => format!(
            "the delete of {size} is not finished: {} What was named is not read again.",
            unfinished(why)
        ),
    };
    let mut lines = vec![done];
    if let Err(e) = &purged {
        lines.push(unpurged(e));
    }
    lines.push(STAYS.into());
    lines.extend(notes);
    let said = with_log_kept(lines.join("\n"), all.log_kept);
    ensure!(all.unscrubbed.is_none() && purged.is_ok(), said);
    Ok(said)
}

/// Purges the calls that were answered from each session a delete took. A session stays owed
/// until its purge is done, for a later delete or pass.
fn settle_deleted(dirs: &Dirs, store: &Sessions) -> anyhow::Result<()> {
    let owed = store.purge_owed()?;
    // Named as a reply named them.
    let named = owed.iter().map(|id| {
        let id: String = id.chars().take(TITLE_CHARS).collect();
        format!("session:{}", escape(&id))
    });
    brain_reflex::purge(&dirs.data, &named.collect::<Vec<_>>())?;
    store.purged(&owed)
}

fn unpurged(why: &anyhow::Error) -> String {
    format!(
        "the calls that named what was deleted could not be purged from the traces, and brain \
         tries again at its next pass ({why:#})."
    )
}

/// What a delete reaches beyond what was named, and what it cannot reach.
fn covered(session: Option<&str>, gone: &Gone, all: &Deleted) -> Vec<String> {
    let mut notes = Vec::new();
    if session.is_some() {
        if gone.files == 0 && all.exchanges == 0 {
            notes.push("no session file and nothing stored has that id.".into());
        } else if gone.files == 0 {
            notes.push(
                "its session file is gone, so a copy of it that brain never read could still be \
                 read."
                    .into(),
            );
        }
        // Said whatever is stored: the other side of a copy may not have been read yet.
        notes.push(
            "a session resumed or forked from another shares its history, which goes with it, from \
             the other one too."
                .to_string(),
        );
    }
    let unread = gone.unread.iter().take(NAMED).map(|(path, why)| {
        format!(
            "could not read {}: {why}; a copy of what it holds may still be read.",
            path.display()
        )
    });
    notes.extend(unread);
    notes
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

/// What the switch is recorded as, making nothing before a writer has.
pub fn recorded(dirs: &Dirs) -> anyhow::Result<Option<Settings>> {
    brain_index::sessions::recorded(&dirs.data)
}

/// The folders sessions are read from, named for a person.
fn folders(sources: &[TranscriptSource]) -> String {
    let named: Vec<String> = sources
        .iter()
        .map(|s| s.root.display().to_string())
        .collect();
    named.join(", ")
}

/// The agent files there are among `sources`, counted by name: none is opened.
pub fn agent_files(sources: &[TranscriptSource]) -> usize {
    let files = listed(sources, true, &mut Vec::new());
    files.iter().filter(|f| f.nested).count()
}

/// What `brain setup` was told or answered about past sessions.
#[derive(Default)]
pub struct Choices {
    pub switch: Option<cli::Switch>,
    pub days: Option<u16>,
    pub leave_out: Vec<PathBuf>,
    pub agents: Option<cli::Switch>,
}

impl Choices {
    /// Whether the person gave any.
    pub fn any(&self) -> bool {
        self.switch.is_some()
            || self.days.is_some()
            || !self.leave_out.is_empty()
            || self.agents.is_some()
    }
}

/// Stores what setup chose, everything before the switch, so no pass reads what was just left
/// out, and says what comes of it. `followed` is the folder whose memory is copied, if one is.
pub fn choose(
    dirs: &Dirs,
    now: Timestamp,
    sources: &[TranscriptSource],
    followed: Option<&Path>,
    choices: &Choices,
) -> anyhow::Result<String> {
    let mut store = open(dirs, now)?;
    if let Some(days) = choices.days {
        store.set_days(days)?;
    }
    let mut dropped = Removed::default();
    let mut named = Vec::new();
    for folder in &choices.leave_out {
        add_dropped(&mut dropped, leave_out(&mut store, folder)?);
        named.extend(spellings(folder)?);
    }
    let taken = followed
        .and_then(|f| also_left_out(f, &named, &named))
        .map(|line| format!("\n{line}"))
        .unwrap_or_default();
    match choices.agents {
        // Ticked already: nothing new to read the files again for.
        Some(cli::Switch::On) if store.settings()?.agents => {}
        Some(switch) => add_dropped(&mut dropped, switch_agents(&mut store, switch)?),
        None => {}
    }
    match choices.switch {
        Some(cli::Switch::On) => store.set_switch(Switch::On)?,
        Some(cli::Switch::Off) => store.set_switch(Switch::Off)?,
        None => {}
    }
    dropped.unscrubbed = store.unscrubbed().map(str::to_owned);
    let settings = store.settings()?;
    if settings.switch != Some(Switch::On) {
        let said = "Past sessions: not read; `brain transcripts on` reads them.";
        return Ok(noted(format!("{said}{taken}"), &dropped));
    }
    let mut line = format!(
        "Past sessions: the last {} days are read, newest first, while brain's daemon runs. \
         {BEST_EFFORT} `brain transcripts off` stops.",
        settings.days
    );
    if !settings.agents {
        line.push_str(&format!(
            " What agents said is not read ({} there); `brain transcripts agents on` reads it.",
            plural(agent_files(sources), "agent file")
        ));
    }
    line.push_str(&taken);
    Ok(noted(line, &dropped))
}

/// `finished` for a run that goes on to other things: it is said, not failed.
fn noted(said: String, removed: &Removed) -> String {
    finished(said, removed).unwrap_or_else(|e| e.to_string())
}

/// Adds what a later change dropped to what earlier ones did. Each scrubs every kept file again,
/// so the latest says what is left undone.
fn add_dropped(all: &mut Removed, later: Removed) {
    all.exchanges += later.exchanges;
    all.log_kept |= later.log_kept;
    all.unscrubbed = later.unscrubbed;
}

/// Leaves `folder` out under each of its spellings, and says what that dropped.
fn leave_out(store: &mut Sessions, folder: &Path) -> anyhow::Result<Removed> {
    let mut all = Removed::default();
    for folder in spellings(folder)? {
        add_dropped(&mut all, store.skip(&folder)?);
    }
    Ok(all)
}

/// Ticks what agents said, so every file is read again to find it, or unticks it and drops it.
/// Only unticking removes anything.
fn switch_agents(store: &mut Sessions, switch: cli::Switch) -> anyhow::Result<Removed> {
    match switch {
        cli::Switch::On => {
            store.set_agents(true)?;
            store.forget_reads()?;
            Ok(Removed::default())
        }
        cli::Switch::Off => {
            let fenced = store.set_agents(false)?;
            let dropped = store.drop_agents()?;
            Ok(Removed {
                // Dropping anything clears the log again, after the fence did.
                log_kept: match dropped.exchanges {
                    0 => fenced.log_kept,
                    _ => dropped.log_kept,
                },
                unscrubbed: fenced.unscrubbed,
                ..dropped
            })
        }
    }
}

/// A folder as given and as the computer resolves it, since a session records the latter.
fn spellings(folder: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let given = std::path::absolute(folder)?;
    let mut out = vec![given.clone()];
    for spelling in real_spellings(&given) {
        if !out.contains(&spelling) {
            out.push(spelling);
        }
    }
    Ok(out)
}

/// The spellings of the folder `given` leads to, the one to say first; none for a folder that is
/// not there.
fn real_spellings(given: &Path) -> Vec<PathBuf> {
    let Ok(real) = given.canonicalize() else {
        return Vec::new();
    };
    // Windows resolves to a verbatim path, which no session records; without the prefix it
    // carries the case the folder has on disk.
    let plain = real.to_str().and_then(plain).map(PathBuf::from);
    plain.into_iter().chain([real]).collect()
}

/// A Windows verbatim path as it is written elsewhere.
fn plain(path: &str) -> Option<String> {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => Some(format!(r"\\{share}")),
        None => path.strip_prefix(r"\\?\").map(str::to_string),
    }
}

fn status(dirs: &Dirs, store: &Sessions, now: Timestamp) -> anyhow::Result<String> {
    let settings = store.settings()?;
    let sources = sources()?;
    let mut lines = vec![
        format!(
            "reading: {}, from {}",
            reading(&settings),
            folders(&sources)
        ),
        format!("kept: {} days", settings.days),
    ];
    lines.push(format!(
        "agents: {}; {} there",
        if settings.agents {
            "read"
        } else {
            "not read (`brain transcripts agents on` reads them)"
        },
        plural(agent_files(&sources), "agent file")
    ));
    for folder in store.skipped()? {
        lines.push(format!("left out: {}", folder.display()));
    }
    lines.extend(held(dirs, now)?.lines());
    Ok(lines.join("\n"))
}

fn run(dirs: &Dirs, now: Timestamp) -> anyhow::Result<()> {
    let sources = sources()?;
    let mut total = Passed::default();
    loop {
        let passed = pass(dirs, &sources, now, BATCH_BYTES)?;
        total.added += passed.added;
        total.withheld += passed.withheld;
        total.files += passed.files;
        total.left = passed.left;
        total.unpurged = passed.unpurged;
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

/// The Claude Code session brain runs in, as Claude Code names it to its tools: a search of
/// past sessions leaves it out.
pub fn asking() -> Option<String> {
    std::env::var("CLAUDE_CODE_SESSION_ID").ok()
}

fn search(dirs: &Dirs, store: &Sessions, query: &str) -> anyhow::Result<String> {
    let infer = InferClient::new(&dirs.data);
    let judge = infer.can_rerank().then_some(&infer as &dyn Reranker);
    let hits = store.search(query, 10, judge, asking().as_deref())?;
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

/// Moves what was said aside, to a store of its own, and records reading off.
fn reset(dirs: &Dirs, now: Timestamp) -> anyhow::Result<()> {
    let mut store = open(dirs, now)?;
    let day = now.to_zoned(TimeZone::system()).date();
    let name = format!("transcripts-set-aside-{day}.db");
    let aside = dirs.data.join(archive_name(
        &dirs.data,
        Path::new(&name),
        Path::new(""),
        |_| false,
    ));
    store
        .set_aside(&aside)
        .with_context(|| format!("setting aside {}", aside.display()))?;
    say_unscrubbed(&store);
    println!(
        "{}",
        terminal(&format!(
            "the old store is at {}. What was deleted stays deleted, and left out folders stay \
             left out. A new store is in place and reading sessions is off; `brain transcripts on` \
             reads them again.",
            aside.display()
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
            crate::usage::make(&dirs.data);
            open(&dirs, now).unwrap().set_switch(Switch::On).unwrap();
            Home { dir, dirs, now }
        }

        /// A session of one question about `word`, last changed `ago` minutes ago.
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
                .checked_sub(SignedDuration::from_mins(ago))
                .unwrap();
            set_modified(self.dir.path(), &rel, at.into()).unwrap();
        }

        fn pass(&self, budget: u64) -> Passed {
            let projects = TranscriptSource::claude_code(self.dir.path().join("projects"));
            pass(&self.dirs, &[projects], self.now, budget).unwrap()
        }

        fn found(&self, word: &str) -> bool {
            let store = open(&self.dirs, self.now).unwrap();
            !store.search(word, 5, None, None).unwrap().is_empty()
        }
    }

    /// The unticking itself finds the log kept, and the drop after it has nothing to take.
    #[test]
    fn an_unticking_says_a_reader_kept_the_log_when_no_agent_exchange_was_left() {
        let h = Home::new();
        h.session("s1", "celadon", 60);
        h.pass(u64::MAX);
        let mut store = open(&h.dirs, h.now).unwrap();
        let cache = h.dirs.data.join(brain_index::files::CACHE);
        let reader = brain_index::db::open_read_only(&cache).unwrap().unwrap();
        reader.execute_batch("BEGIN").unwrap();
        let held = "SELECT count(*) FROM session_exchanges";
        let exchanges: i64 = reader.query_row(held, [], |r| r.get(0)).unwrap();
        assert_eq!(exchanges, 1);

        let removed = switch_agents(&mut store, cli::Switch::Off).unwrap();

        assert_eq!((removed.exchanges, removed.log_kept), (0, true));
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
    fn a_verbatim_path_reads_as_one_a_session_records() {
        assert_eq!(plain(r"\\?\C:\Work\kiln").as_deref(), Some(r"C:\Work\kiln"));
        assert_eq!(plain(r"\\?\UNC\shed\kiln").as_deref(), Some(r"\\shed\kiln"));
        assert_eq!(plain("/work/kiln"), None);
    }

    #[test]
    fn newest_files_are_read_first() {
        let h = Home::new();
        h.session("s1", "celadon", 180);
        h.session("s2", "tenmoku", 60);
        h.session("s3", "shino", 120);
        let first = h.pass(1);
        assert_eq!((first.files, first.left), (1, 2));
        assert!(h.found("tenmoku") && !h.found("shino") && !h.found("celadon"));
        h.pass(1);
        assert!(h.found("shino") && !h.found("celadon"));
    }

    #[test]
    fn a_file_over_the_batch_is_read_and_the_pass_moves_on() {
        let h = Home::new();
        h.session("s1", "celadon", 120);
        h.session("s2", "tenmoku", 60);
        // Each is longer than the budget: one a pass, until none is left.
        assert_eq!(h.pass(10).files, 1);
        let second = h.pass(10);
        assert_eq!((second.files, second.left), (1, 0));
        let third = h.pass(10);
        assert_eq!((third.files, third.left), (0, 0));
    }

    /// A session still being worked in is read, so another session can learn of the work while
    /// it goes on.
    #[test]
    fn a_live_session_is_read_before_it_goes_quiet() {
        let h = Home::new();
        h.session("live", "celadon", 1);
        h.pass(BATCH_BYTES);
        assert!(h.found("celadon"));
    }

    /// A live session read lately waits for its next read, so a long one is not read whole on
    /// every pass; once that read is old enough, what was added since is read.
    #[test]
    fn a_live_session_is_read_again_once_its_read_is_old() {
        let mut h = Home::new();
        h.session("live", "celadon", 2);
        h.pass(BATCH_BYTES);
        h.session("live", "tenmoku", 1);
        assert_eq!(h.pass(BATCH_BYTES).files, 0);
        h.now = h.now.checked_add(SignedDuration::from_mins(5)).unwrap();
        assert_eq!(h.pass(BATCH_BYTES).files, 1);
        assert!(h.found("tenmoku"));
    }
}
