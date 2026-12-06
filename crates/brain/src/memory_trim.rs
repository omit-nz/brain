//! `brain memory trim`: keeps each followed project's memory index under what Claude Code loads,
//! once the person has said yes. Which lines move is `brain_note::memory_trim`; this reads and
//! writes the folders, keeps the copies and asks the question.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Context;
use brain_note::holds_secret;
use brain_note::memory_trim::{self as trim, BrainFiles, Facts, Group, Plan};
use brain_platform::clock::Clock;
use brain_platform::dialog::{self, Answer, Ask};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{
    Lock, Privacy, create_dir_private, create_new, is_link, remove, replace_unchanged, write_atomic,
};
use brain_reflex::trace::{Call, Kind, Reply};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::Config;
use crate::import::trim_facts;

/// The person's answer. A file of its own, so a release that cannot read it changes no index.
const STATE: &str = "memory-trim.json";
/// Held by whoever reads the answer and acts on it.
const LOCK: &str = "memory-trim.lock";
/// The folder of copies, in the data folder.
const COPIES: &str = "memory-trim";
/// How many copies of one file are kept: the first, and the newest after it.
const KEPT: usize = 20;
const ASK_AGAIN: SignedDuration = SignedDuration::from_hours(30 * 24);
const INDEX: &str = "MEMORY.md";

const TITLE: &str = "brain";
const QUESTION: &str = "Claude Code only loads the start of a project's memory index, and one \
    of yours is near or past that point. May brain keep your indexes under it? Older lines move \
    into files beside the index, which a session reads only when it looks. brain keeps a copy \
    first.";
const YES: &str = "Move older lines";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    on: Option<bool>,
    /// The followed folder a yes was given for.
    folder: Option<PathBuf>,
    asked_at: Option<Timestamp>,
}

impl State {
    fn read(dirs: &Dirs) -> anyhow::Result<State> {
        let path = dirs.data.join(STATE);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("reading {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    fn save(&self, dirs: &Dirs) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        write_atomic(&dirs.data, Path::new(STATE), &text, Privacy::Private)?;
        Ok(())
    }
}

/// What one look over the followed projects did.
#[derive(Debug, Default)]
struct Pass {
    moved: usize,
    dropped: usize,
    /// The projects changed, with how many entries each moved and dropped.
    changed: Vec<(String, usize, usize)>,
    /// Projects whose index stays over the trigger.
    over: Vec<String>,
    skipped: Vec<String>,
}

impl Pass {
    fn said(&self) -> Option<String> {
        let mut lines = Vec::new();
        if !self.changed.is_empty() {
            lines.push(format!(
                "memory trim: {} moved, {} dropped, in {} projects",
                self.moved,
                self.dropped,
                self.changed.len()
            ));
        }
        lines.extend(self.over.iter().map(|p| {
            format!("memory trim: {p}: the index is still long, and brain may move no more of it")
        }));
        lines.extend(
            self.skipped
                .iter()
                .map(|s| format!("memory trim: left alone: {s}")),
        );
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// Each project under `followed` with a memory folder, none reached through a link.
fn projects(followed: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    let read = fs::read_dir(followed).with_context(|| format!("reading {}", followed.display()))?;
    for entry in read {
        let project = entry?.path();
        let dir = project.join("memory");
        if is_link(&project) || is_link(&dir) || !dir.is_dir() {
            continue;
        }
        let name = project.file_name().unwrap_or_default();
        out.push((name.to_string_lossy().into_owned(), dir));
    }
    out.sort();
    Ok(out)
}

/// A file's words; `None` when it is not there.
fn text(path: &Path) -> Result<Option<String>, String> {
    if is_link(path) {
        return Err("it holds a link".to_string());
    }
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "a file in it is not UTF-8".to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("a file in it cannot be read: {e}")),
    }
}

/// A memory folder's index and brain's files beside it; `None` with no index. One that looks
/// like it holds a credential is left alone, so that no copy ever holds one.
fn open(dir: &Path) -> Result<Option<(String, BrainFiles)>, String> {
    let Some(index) = text(&dir.join(INDEX))? else {
        return Ok(None);
    };
    let mut files = BrainFiles::new();
    for group in Group::ALL {
        files.extend(text(&dir.join(group.file()))?.map(|t| (group, t)));
    }
    if std::iter::once(&index)
        .chain(files.values())
        .any(|t| holds_secret(t))
    {
        return Err("it looks like it holds a key or password".to_string());
    }
    Ok(Some((index, files)))
}

/// What the memory `name` in `dir` says; `None` when it is gone. One that cannot be read is
/// there, and its line stays.
fn facts(dir: &Path, name: &str) -> Option<Facts> {
    match fs::read(dir.join(name)) {
        Ok(bytes) => Some(trim_facts(&String::from_utf8_lossy(&bytes), name)),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(_) => Some(Facts {
            group: None,
            day: None,
            pinned: true,
        }),
    }
}

/// Keeps `bytes` as the newest copy of `name`, unless the newest already is them.
fn copy(dirs: &Dirs, project: &str, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let folder = dirs.data.join(COPIES).join(project);
    create_dir_private(&folder)?;
    let prefix = format!("{name}.");
    let mut copies = BTreeMap::new();
    for entry in fs::read_dir(&folder)? {
        let file = entry?.file_name().to_string_lossy().into_owned();
        if let Some(n) = file
            .strip_prefix(&prefix)
            .and_then(|n| n.parse::<u64>().ok())
        {
            copies.insert(n, file);
        }
    }
    let newest = copies.last_key_value();
    if let Some((_, file)) = newest
        && fs::read(folder.join(file))? == bytes
    {
        return Ok(());
    }
    let next = newest.map_or(1, |(n, _)| n + 1);
    let file = format!("{prefix}{next:06}");
    create_new(&folder, Path::new(&file), bytes, Privacy::Private)?;
    // The first stays: it is the file as it was before brain.
    let over = (copies.len() + 1).saturating_sub(KEPT);
    for old in copies.values().skip(1).take(over) {
        remove(&folder.join(old))?;
    }
    Ok(())
}

/// Writes a plan: copies first, then brain's files, then the index, and last the files that go.
/// Each write happens only over what was read.
fn write(
    dirs: &Dirs,
    project: &str,
    dir: &Path,
    index: &str,
    files: &BrainFiles,
    plan: &Plan,
) -> anyhow::Result<()> {
    copy(dirs, project, INDEX, index.as_bytes())?;
    for group in plan.files.keys() {
        if let Some(old) = files.get(group) {
            copy(dirs, project, group.file(), old.as_bytes())?;
        }
    }
    let replace = |name: &str, old: &str, new: &str| {
        replace_unchanged(
            dir,
            Path::new(name),
            |now| now == Some(old.as_bytes()),
            new.as_bytes(),
            Privacy::Normal,
        )
    };
    for (group, new) in &plan.files {
        match (files.get(group), new) {
            (Some(old), Some(new)) => replace(group.file(), old, new)?,
            (None, Some(new)) => {
                create_new(
                    dir,
                    Path::new(group.file()),
                    new.as_bytes(),
                    Privacy::Normal,
                )?;
            }
            (_, None) => {}
        }
    }
    if plan.index != index {
        replace(INDEX, index, &plan.index)?;
    }
    for (group, new) in &plan.files {
        let path = dir.join(group.file());
        if new.is_none() && text(&path).ok().flatten().as_ref() == files.get(group) {
            remove(&path)?;
        }
    }
    Ok(())
}

/// One look over every project, each planned by `how`. The caller holds the lock.
fn pass(
    dirs: &Dirs,
    followed: &Path,
    how: impl Fn(&Path, &str, &BrainFiles) -> Option<Plan>,
) -> anyhow::Result<Pass> {
    let mut out = Pass::default();
    for (project, dir) in projects(followed)? {
        let (index, files) = match open(&dir) {
            Ok(Some(read)) => read,
            Ok(None) => continue,
            Err(why) => {
                out.skipped.push(format!("{project}: {why}"));
                continue;
            }
        };
        let Some(plan) = how(&dir, &index, &files) else {
            if trim::over(&index) {
                out.over.push(project);
            }
            continue;
        };
        if let Err(e) = write(dirs, &project, &dir, &index, &files, &plan) {
            out.skipped.push(format!("{project}: {e:#}"));
            continue;
        }
        if plan.over {
            out.over.push(project.clone());
        }
        out.moved += plan.moved;
        out.dropped += plan.dropped;
        out.changed.push((project, plan.moved, plan.dropped));
    }
    record(dirs, &out.changed);
    Ok(out)
}

fn trimmed(dirs: &Dirs, followed: &Path) -> anyhow::Result<Pass> {
    pass(dirs, followed, |dir, index, files| {
        trim::plan(index, files, &|name| facts(dir, name))
    })
}

/// Records what changed as counts: no line and no file name.
fn record(dirs: &Dirs, changed: &[(String, usize, usize)]) {
    if changed.is_empty() {
        return;
    }
    let mut run = brain_reflex::record(&dirs.data, "memory trim");
    for (project, moved, dropped) in changed {
        let _ = run.span(Kind::Step, "trim", |run| {
            let request = json!({ "project": project });
            let counts = json!({ "moved": moved, "dropped": dropped });
            let _ = run.call(Call::new(Kind::Read, "counts", &request), || {
                Ok(Reply::new(counts))
            });
            Ok(())
        });
    }
    if let Err(e) = run.finish() {
        eprintln!("brain: this memory trim was not fully traced: {e}");
    }
}

/// Whether any project's index is past the trigger.
fn any_over(followed: &Path) -> anyhow::Result<bool> {
    Ok(projects(followed)?
        .iter()
        .any(|(_, dir)| matches!(open(dir), Ok(Some((index, _))) if trim::over(&index))))
}

/// The window open about trimming, and the followed folder it asks for.
struct Asking {
    folder: PathBuf,
    answer: Receiver<io::Result<Answer>>,
}

/// The daemon's side of trimming.
#[derive(Default)]
pub struct Trimmer {
    asking: Option<Asking>,
    /// A window failed to open; the next daemon tries again.
    no_window: bool,
}

impl Trimmer {
    /// One look, which never waits: the open window's answer, then a pass where there is a yes,
    /// or else the question when it is due. Says what there is to say.
    pub fn turn(
        &mut self,
        dirs: &Dirs,
        now: Timestamp,
        another_window: bool,
    ) -> anyhow::Result<Option<String>> {
        let Some(followed) = Config::load(dirs)?.memory.projects else {
            return Ok(None);
        };
        let Some(_held) = Lock::try_acquire(&dirs.data.join(LOCK))? else {
            return Ok(None);
        };
        let mut state = State::read(dirs)?;
        if let Some(asking) = self.asking.take() {
            match asking.answer.try_recv() {
                Err(TryRecvError::Empty) => self.asking = Some(asking),
                // A yes that comes after a typed off or undo changes nothing.
                Ok(Ok(Answer::Yes)) if state.on != Some(false) => {
                    state.on = Some(true);
                    state.folder = Some(asking.folder);
                    state.save(dirs)?;
                }
                Ok(Ok(_)) => {}
                failed => {
                    self.no_window = true;
                    state.asked_at = None;
                    state.save(dirs)?;
                    if let Ok(Err(e)) = failed {
                        return Err(e).context("the question's window did not open");
                    }
                }
            }
        }
        if state.on == Some(true) && state.folder.as_ref() == Some(&followed) {
            return Ok(trimmed(dirs, &followed)?.said());
        }
        let due = state
            .asked_at
            .is_none_or(|at| now.duration_since(at) >= ASK_AGAIN);
        if state.on != Some(false)
            && self.asking.is_none()
            && !self.no_window
            && !another_window
            && due
            && any_over(&followed)?
        {
            state.asked_at = Some(now);
            state.save(dirs)?;
            let (tx, answer) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(dialog::ask(&Ask::Confirm {
                    title: TITLE,
                    text: QUESTION,
                    yes: YES,
                }));
            });
            self.asking = Some(Asking {
                folder: followed,
                answer,
            });
        }
        Ok(None)
    }
}

/// `brain memory trim on`: the yes, typed, and one pass now.
pub fn on(dirs: &Dirs, clock: &dyn Clock) -> anyhow::Result<String> {
    let followed = Config::load(dirs)?
        .memory
        .projects
        .context("brain follows no auto-memory; run `brain memory follow <projects folder>`")?;
    let _held = Lock::acquire(&dirs.data.join(LOCK))?;
    let state = State {
        on: Some(true),
        folder: Some(followed.clone()),
        asked_at: Some(clock.now()),
    };
    state.save(dirs)?;
    let said = trimmed(dirs, &followed)?.said();
    Ok(said.unwrap_or_else(|| "memory trim: on; every index is short enough".to_string()))
}

/// `brain memory trim off`.
pub fn off(dirs: &Dirs) -> anyhow::Result<String> {
    let _held = Lock::acquire(&dirs.data.join(LOCK))?;
    let mut state = State::read(dirs).unwrap_or_default();
    state.on = Some(false);
    state.save(dirs)?;
    Ok("memory trim: off; brain moves nothing more and does not ask again".to_string())
}

/// `brain memory trim undo`: every moved line back in its index, and trimming off.
pub fn undo(dirs: &Dirs) -> anyhow::Result<String> {
    let _held = Lock::acquire(&dirs.data.join(LOCK))?;
    let mut state = State::read(dirs).unwrap_or_default();
    let followed = match state.folder.clone() {
        Some(folder) => Some(folder),
        None => Config::load(dirs)?.memory.projects,
    };
    state.on = Some(false);
    state.save(dirs)?;
    let Some(followed) = followed else {
        return Ok("memory trim: off; brain has moved nothing".to_string());
    };
    let done = pass(dirs, &followed, |_, index, files| trim::undo(index, files))?;
    let mut said = format!("memory trim: off; {} lines put back", done.moved);
    for left in &done.skipped {
        said.push_str(&format!("\nmemory trim: left alone: {left}"));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_copy_and_the_newest_are_kept_and_a_repeat_makes_none() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        for i in 0..30 {
            copy(&dirs, "p", INDEX, format!("{i}").as_bytes()).unwrap();
            copy(&dirs, "p", INDEX, format!("{i}").as_bytes()).unwrap();
        }
        let mut kept: Vec<u32> = fs::read_dir(dirs.data.join(COPIES).join("p"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .map(|n| n.parse().unwrap())
            .collect();
        kept.sort_unstable();
        let newest: Vec<u32> = std::iter::once(0).chain(11..30).collect();
        assert_eq!(kept, newest);
    }
}
