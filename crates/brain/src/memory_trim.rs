//! `brain memory trim`: keeps each followed project's memory index under what Claude Code loads,
//! once the person has said yes. Which lines move is `brain_note::memory_trim`; this reads and
//! writes the folders, keeps the copies and asks the question.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Context;
use brain_index::sessions::project_under;
use brain_note::memory_trim::{self as trim, BrainFiles, Facts, Group, Plan};
use brain_note::{Skip, holds_secret};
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

use crate::cli::plural;
use crate::config::Config;
use crate::import::trim_facts;
use crate::sessions::left_out;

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
    /// Tagged projects whose moved lines came back, with how many entries each put back and
    /// dropped.
    put_back: Vec<(String, usize, usize)>,
    /// Projects whose index stays over the trigger.
    over: Vec<String>,
    skipped: Vec<String>,
    /// Projects not looked at because the person left their folder out.
    left_out: Vec<String>,
    /// Files of brain's names that brain does not take back.
    not_ours: Vec<String>,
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
        lines.extend(self.put_back.iter().map(|(p, n, _)| match n {
            0 => format!(
                "memory trim: {p}: it says no-ai, so brain took its own files away, with no line \
                 to put back, and moves none"
            ),
            _ => format!(
                "memory trim: {p}: it says no-ai, so brain put back {} and moves none",
                plural(*n, "line")
            ),
        }));
        lines.extend(self.over.iter().map(|p| {
            format!("memory trim: {p}: the index is still long, and brain moves no more of it")
        }));
        lines.extend(self.skipped.iter().map(|s| left_alone(s)));
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// What a typed command adds for the projects left out. The daemon's turn stays quiet.
    fn left_out_lines(&self) -> impl Iterator<Item = String> {
        self.left_out.iter().map(|project| left_alone(project))
    }
}

fn left_alone(what: &str) -> String {
    format!("memory trim: left alone: {what}")
}

/// The projects a pass looks at, and those it leaves for the person's skip list.
struct Projects {
    open: Vec<(String, PathBuf)>,
    left_out: Vec<String>,
}

/// Each project under `followed` with a memory folder, none reached through a link. One under a
/// folder the person left out is only named.
fn projects(dirs: &Dirs, followed: &Path) -> anyhow::Result<Projects> {
    let skips = left_out(dirs)?;
    let mut out = Projects {
        open: Vec::new(),
        left_out: Vec::new(),
    };
    let read = fs::read_dir(followed).with_context(|| format!("reading {}", followed.display()))?;
    for entry in read {
        let project = entry?.path();
        let dir = project.join("memory");
        if is_link(&project) || is_link(&dir) || !dir.is_dir() {
            continue;
        }
        let name = project.file_name().unwrap_or_default().to_string_lossy();
        match skips.iter().find(|folder| project_under(&name, folder)) {
            Some(folder) => out.left_out.push(format!(
                "{name}: {}",
                Skip::LeftOut(folder.clone()).describe()
            )),
            None => out.open.push((name.into_owned(), dir)),
        }
    }
    out.open.sort();
    out.left_out.sort();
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

/// What the memory `name` in `dir` says; `None` when it is gone. One that is a link, which the
/// import does not read either, or that cannot be read is there, and its line stays.
fn facts(dir: &Path, name: &str) -> Option<Facts> {
    let path = dir.join(name);
    match (!is_link(&path)).then(|| fs::read(&path)) {
        Some(Ok(bytes)) => Some(trim_facts(&String::from_utf8_lossy(&bytes), name)),
        Some(Err(e)) if e.kind() == ErrorKind::NotFound => None,
        _ => Some(Facts {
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
    let projects = projects(dirs, followed)?;
    out.left_out = projects.left_out;
    for (project, dir) in projects.open {
        let (index, files) = match open(&dir) {
            Ok(Some(read)) => read,
            Ok(None) => continue,
            Err(why) => {
                out.skipped.push(format!("{project}: {why}"));
                continue;
            }
        };
        out.not_ours.extend(trim::not_ours(&files).map(|g| {
            format!(
                "{project}: {} does not begin with brain's first line",
                g.file()
            )
        }));
        // A tagged index is a source like any other: none of its lines goes into a file that does
        // not say it, and what moved before the tag was written comes back.
        if tagged(&index) {
            let Some(plan) = trim::undo(&index, &files) else {
                // One short enough to need no trim has nothing to be told of.
                if trim::over(&index) {
                    out.skipped
                        .push(format!("{project}: it says no-ai, so its lines stay in it"));
                }
                continue;
            };
            if let Err(e) = write(dirs, &project, &dir, &index, &files, &plan) {
                out.skipped.push(format!("{project}: {e:#}"));
                continue;
            }
            out.put_back.push((project, plan.moved, plan.dropped));
            continue;
        }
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
    record(dirs, &out.changed, &out.put_back);
    Ok(out)
}

fn trimmed(dirs: &Dirs, followed: &Path) -> anyhow::Result<Pass> {
    pass(dirs, followed, planned)
}

/// Records what changed as counts: no line and no file name.
fn record(dirs: &Dirs, changed: &[(String, usize, usize)], put_back: &[(String, usize, usize)]) {
    if changed.is_empty() && put_back.is_empty() {
        return;
    }
    let mut run = brain_reflex::record(&dirs.data, "memory trim");
    let steps = changed.iter().map(|c| ("trim", c));
    for (step, (project, moved, dropped)) in steps.chain(put_back.iter().map(|c| ("put back", c))) {
        let _ = run.span(Kind::Step, step, |run| {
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

/// Whether an index says `no-ai`, or may.
fn tagged(index: &str) -> bool {
    brain_note::kept_from_ai(&brain_note::Split::parse(index))
}

/// What a pass would do in `dir`.
fn planned(dir: &Path, index: &str, files: &BrainFiles) -> Option<Plan> {
    trim::plan(index, files, &|name| facts(dir, name))
}

/// Whether a pass would move a line out of any project's index.
fn any_to_move(dirs: &Dirs, followed: &Path) -> anyhow::Result<bool> {
    Ok(projects(dirs, followed)?.open.iter().any(|(_, dir)| {
        let Ok(Some((index, files))) = open(dir) else {
            return false;
        };
        !tagged(&index) && planned(dir, &index, &files).is_some_and(|plan| plan.moved > 0)
    }))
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
    pub fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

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
            && dialog::can_ask()
            && self.asking.is_none()
            && !self.no_window
            && !another_window
            && due
            && any_to_move(dirs, &followed)?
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
    let done = trimmed(dirs, &followed)?;
    let mut said = done
        .said()
        .unwrap_or_else(|| "memory trim: on; every index is short enough".to_string());
    for line in done.left_out_lines() {
        said.push('\n');
        said.push_str(&line);
    }
    Ok(said)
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
    let back = done.moved + done.put_back.iter().map(|(_, n, _)| n).sum::<usize>();
    let mut said = format!("memory trim: off; {back} lines put back");
    let left = done.skipped.iter().chain(&done.not_ours);
    for line in left.map(|l| left_alone(l)).chain(done.left_out_lines()) {
        said.push('\n');
        said.push_str(&line);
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

    fn put(dir: &Path, name: &str, text: &str) {
        write_atomic(dir, Path::new(name), text.as_bytes(), Privacy::Normal).unwrap();
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    /// A followed folder with one memory folder, whose index lists 200 feedback memories with no
    /// day of their own.
    struct Long {
        _home: tempfile::TempDir,
        dirs: Dirs,
        followed: PathBuf,
        memory: PathBuf,
    }

    fn long_index() -> Long {
        let home = tempfile::tempdir().unwrap();
        let followed = home.path().join("projects");
        let memory = followed.join("p").join("memory");
        let mut index = String::new();
        for i in 0..200 {
            let name = format!("feedback_{i:03}.md");
            put(home.path(), &format!("projects/p/memory/{name}"), "rule\n");
            index.push_str(&format!("- [{i}]({name}): rule {i}\n"));
        }
        put(&memory, INDEX, &index);
        Long {
            dirs: Dirs::from_home(home.path()),
            _home: home,
            followed,
            memory,
        }
    }

    /// A pass during which a session saves `name`, after brain has read it and before it writes.
    fn pass_with_a_save(long: &Long, name: &str, saved: &str) -> Pass {
        pass(&long.dirs, &long.followed, |dir, index, files| {
            let plan = planned(dir, index, files);
            put(dir, name, saved);
            plan
        })
        .unwrap()
    }

    #[test]
    fn an_index_saved_since_it_was_read_stops_the_pass() {
        let long = long_index();
        let done = pass_with_a_save(&long, INDEX, "a session's index\n");
        assert_eq!((done.moved, done.changed.len()), (0, 0));
        assert!(
            done.skipped[0].contains("MEMORY.md changed since it was read"),
            "{:?}",
            done.skipped
        );
        assert_eq!(read(&long.memory, INDEX), "a session's index\n");
    }

    #[test]
    fn a_file_of_brains_saved_since_it_was_read_is_not_written_over() {
        let long = long_index();
        trimmed(&long.dirs, &long.followed).unwrap();
        let file = Group::Feedback.file();
        // A moved memory is gone, so brain's file is due a rewrite.
        remove(&long.memory.join("feedback_000.md")).unwrap();
        let done = pass_with_a_save(&long, file, "a session's words\n");
        assert!(
            done.skipped[0].contains("changed since it was read"),
            "{:?}",
            done.skipped
        );
        assert_eq!(read(&long.memory, file), "a session's words\n");
    }

    #[test]
    fn a_file_of_brains_saved_since_it_was_read_is_not_removed() {
        let long = long_index();
        trimmed(&long.dirs, &long.followed).unwrap();
        let file = Group::Feedback.file();
        for i in 0..200 {
            remove(&long.memory.join(format!("feedback_{i:03}.md"))).unwrap();
        }
        let saved = format!("{}a session's line\n", read(&long.memory, file));
        pass_with_a_save(&long, file, &saved);
        // The pass got past the index, to the files that go.
        assert!(!read(&long.memory, INDEX).contains(file));
        assert_eq!(read(&long.memory, file), saved);
    }

    #[test]
    fn a_memory_says_its_kind_and_whether_its_line_stays() {
        let dir = tempfile::tempdir().unwrap();
        let said = |name: &str, memory: &str| {
            put(dir.path(), name, memory);
            let facts = facts(dir.path(), name).unwrap();
            (facts.group, facts.pinned)
        };
        let moves = |group| (Some(group), false);
        let top = "---\ntype: reference\n---\n";
        assert_eq!(said("a.md", top), moves(Group::Reference));
        let under = "---\nmetadata:\n  type: project\n---\n";
        assert_eq!(said("b.md", under), moves(Group::Project));
        // The type is asked first, and the name only where there is none.
        assert_eq!(
            said("feedback_c.md", "---\ntype: user\n---\n"),
            (None, false)
        );
        assert_eq!(said("feedback_d.md", "words\n"), moves(Group::Feedback));
        let untyped = "---\nname: e\n---\n";
        assert_eq!(said("project-e.md", untyped), moves(Group::Project));
        assert_eq!(said("f.md", "words\n"), (None, false));
        let pinned = (Some(Group::Feedback), true);
        assert_eq!(said("feedback_g.md", "---\npinned: true\n---\n"), pinned);
        let under = "---\nmetadata:\n  pinned: true\n---\n";
        assert_eq!(said("feedback_h.md", under), pinned);
    }

    #[test]
    fn a_memory_that_cannot_be_read_is_there_and_its_line_stays() {
        let long = long_index();
        // A folder under a memory's name is there, and reading it fails.
        let unreadable = |name: &str| {
            remove(&long.memory.join(name)).unwrap();
            create_dir_private(&long.memory.join(name)).unwrap();
        };
        unreadable("feedback_000.md");
        trimmed(&long.dirs, &long.followed).unwrap();
        assert!(read(&long.memory, INDEX).contains("(feedback_000.md)"));
        unreadable("feedback_001.md");
        assert_eq!(trimmed(&long.dirs, &long.followed).unwrap().dropped, 0);
        assert!(read(&long.memory, Group::Feedback.file()).contains("(feedback_001.md)"));
    }

    #[test]
    fn a_file_set_aside_keeps_its_line_whatever_it_says() {
        let long = long_index();
        let area = "---\ntype: project\nmodified: 2020-01-01\n---\n";
        put(&long.memory, "_index_project.md", area);
        let line = "- [area](_index_project.md): a hand file\n";
        let index = format!("{line}{}", read(&long.memory, INDEX));
        put(&long.memory, INDEX, &index);
        assert!(trimmed(&long.dirs, &long.followed).unwrap().moved > 0);
        assert!(read(&long.memory, INDEX).contains(line));
        assert!(!long.memory.join(Group::Project.file()).exists());
    }
}
