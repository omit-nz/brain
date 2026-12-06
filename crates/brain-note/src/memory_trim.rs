//! Which lines of a Claude Code memory index move into files beside it, so that the index stays
//! under what a session loads.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use jiff::civil::Date;

/// An index over either of these is trimmed. Both sit under where Claude Code asks a session to
/// compact it.
pub const MOST_LINES: usize = 155;
pub const MOST_BYTES: usize = 19_000;
/// What a trimmed index is brought down to.
const TO_LINES: usize = 135;
const TO_BYTES: usize = 16_500;
/// What Claude Code loads of an index.
const LOAD_LINES: usize = 200;
const LOAD_BYTES: usize = 25_000;

/// A kind of memory brain moves, each to a file of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Feedback,
    Project,
    Reference,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Feedback, Group::Project, Group::Reference];

    pub fn parse(kind: &str) -> Option<Group> {
        match kind {
            "feedback" => Some(Group::Feedback),
            "project" => Some(Group::Project),
            "reference" => Some(Group::Reference),
            _ => None,
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            Group::Feedback => "_brain_feedback.md",
            Group::Project => "_brain_project.md",
            Group::Reference => "_brain_reference.md",
        }
    }

    /// The first line of brain's file, by which brain knows it made it.
    fn header(self) -> &'static str {
        match self {
            Group::Feedback => {
                "# Feedback lines brain moved out of MEMORY.md (brain made this file)"
            }
            Group::Project => "# Project lines brain moved out of MEMORY.md (brain made this file)",
            Group::Reference => {
                "# Reference lines brain moved out of MEMORY.md (brain made this file)"
            }
        }
    }

    /// The line of the index that leads to brain's file.
    fn pointer(self) -> &'static str {
        match self {
            Group::Feedback => {
                "- [Older feedback rules](_brain_feedback.md): moved out so this index still loads; search it before work they may cover"
            }
            Group::Project => {
                "- [Older project lines](_brain_project.md): moved out so this index still loads; search it before starting or resuming work"
            }
            Group::Reference => {
                "- [Older reference lines](_brain_reference.md): moved out so this index still loads; search it when a tool or an error surprises you"
            }
        }
    }
}

/// What a memory file says that decides whether its line may move, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub group: Option<Group>,
    /// The memory's own day.
    pub day: Option<Date>,
    pub pinned: bool,
}

/// brain's files in one memory folder, as read.
pub type BrainFiles = BTreeMap<Group, String>;

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub index: String,
    /// Each of brain's files that changes; `None` is one to remove.
    pub files: BTreeMap<Group, Option<String>>,
    pub moved: usize,
    /// Entries of brain's files whose memory is gone, or is listed by the index again.
    pub dropped: usize,
    /// The index is still over the trigger.
    pub over: bool,
}

/// Whether an index is past what brain keeps it under.
pub fn over(index: &str) -> bool {
    lines(index).len() > MOST_LINES || index.len() > MOST_BYTES
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// One `- [` line that links a memory file beside it, with the indented lines under it.
struct Entry<'a> {
    lines: Range<usize>,
    target: &'a str,
    /// An indented line under it is an entry too.
    nested: bool,
    /// Its lines leave a code fence or an HTML comment open.
    open: bool,
}

/// Markdown in a memory folder, but for the index and hidden files.
fn markdown(name: &str) -> bool {
    name.ends_with(".md") && name != "MEMORY.md" && !name.starts_with('.')
}

/// Whether a file of this name in a memory folder is a memory: not one set aside with `_`.
pub fn is_memory(name: &str) -> bool {
    markdown(name) && !name.starts_with('_')
}

fn target(line: &str) -> Option<&str> {
    let (_, link) = line.strip_prefix("- [")?.split_once("](")?;
    let (target, _) = link.split_once(')')?;
    (!target.contains(['/', '\\']) && markdown(target)).then_some(target)
}

/// The run of backticks or tildes `bare` starts with, when it fences code: three or more, and
/// after backticks no other, which would make it code within a line.
fn fence(bare: &str) -> Option<&str> {
    let mark = bare.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = bare.trim_start_matches(mark);
    let run = bare.len() - after.len();
    (run >= 3 && !(mark == '`' && after.contains('`'))).then(|| &bare[..run])
}

/// The entries of `lines`, none from inside a code fence or an HTML comment.
fn entries<'a>(lines: &[&'a str]) -> Vec<Entry<'a>> {
    let mut out: Vec<Entry<'a>> = Vec::new();
    // The mark of the code fence that is open.
    let mut fenced: Option<&str> = None;
    let (mut comment, mut under) = (false, false);
    for (i, &line) in lines.iter().enumerate() {
        let hidden = fenced.is_some() || comment;
        let bare = line.trim_start();
        match fenced {
            _ if comment => comment = !line.contains("-->"),
            // A fence closes on its own mark, at least as long, with nothing after it.
            Some(open) => {
                let closes = fence(bare)
                    .is_some_and(|m| m.starts_with(open) && bare[m.len()..].trim().is_empty());
                fenced = fenced.filter(|_| !closes);
            }
            None => {
                fenced = fence(bare);
                comment = fenced.is_none()
                    && line
                        .rfind("<!--")
                        .is_some_and(|at| !line[at..].contains("-->"));
            }
        }
        if under && line.starts_with([' ', '\t']) && !bare.is_empty() {
            if let Some(entry) = out.last_mut() {
                entry.lines.end = i + 1;
                entry.nested |= bare.starts_with("- [");
                entry.open = fenced.is_some() || comment;
            }
            continue;
        }
        let found = target(line).filter(|_| !hidden && !comment);
        under = found.is_some();
        out.extend(found.map(|target| Entry {
            lines: i..i + 1,
            target,
            nested: false,
            open: false,
        }));
    }
    out
}

/// Adds `block` after `text`, never onto its last line, and ends it.
fn append(text: &mut String, block: &str, eol: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(eol);
    }
    text.push_str(block);
    if !block.ends_with('\n') {
        text.push_str(eol);
    }
}

fn eol_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// A brain file split into its first line and the rest, or `None` for a file brain did not make.
fn ours(group: Group, text: &str) -> Option<(&str, &str)> {
    let end = text.find('\n').map_or(text.len(), |at| at + 1);
    let (first, rest) = text.split_at(end);
    (first.trim_end() == group.header()).then_some((first, rest))
}

/// `body` without the entries `drop` picks, and those entries.
fn without(body: &str, drop: impl Fn(&str) -> bool) -> (String, Vec<String>) {
    let rows = lines(body);
    let gone: Vec<Range<usize>> = entries(&rows)
        .into_iter()
        .filter(|e| drop(e.target))
        .map(|e| e.lines)
        .collect();
    let kept = (0..rows.len())
        .filter(|i| !gone.iter().any(|r| r.contains(i)))
        .map(|i| rows[i])
        .collect();
    (kept, gone.into_iter().map(|r| rows[r].concat()).collect())
}

/// The entries each of brain's files takes from the index, as the lines they are on.
type Moved = BTreeMap<Group, Vec<Range<usize>>>;

/// One pass over a memory folder's index: brain's files are brought true to the memories, and an
/// index over the trigger gives up its oldest entries. `memory` answers `None` for a file that is
/// not there. `None` when nothing is to change.
pub fn plan(
    index: &str,
    files: &BrainFiles,
    memory: &dyn Fn(&str) -> Option<Facts>,
) -> Option<Plan> {
    let rows = lines(index);
    let found = entries(&rows);
    // How many entries list each memory.
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &found {
        *listed.entry(entry.target).or_default() += 1;
    }
    let eol = eol_of(index);

    // Each of brain's files once what is no longer true has left it. A file of brain's name that
    // brain did not make has no place here, so its kind stays in the index.
    let mut bodies: BTreeMap<Group, (String, String)> = BTreeMap::new();
    let mut dropped = Vec::new();
    for group in Group::ALL {
        let Some(text) = files.get(&group) else {
            bodies.insert(group, (format!("{}{eol}", group.header()), String::new()));
            continue;
        };
        let Some((first, rest)) = ours(group, text) else {
            continue;
        };
        let (rest, gone) = without(rest, |t| listed.contains_key(t) || memory(t).is_none());
        dropped.extend(gone);
        bodies.insert(group, (first.to_string(), rest));
    }

    let pointer_at = |group: Group| rows.iter().position(|l| l.trim_end() == group.pointer());
    let filled = |group: Group, moved: &Moved| {
        let body = bodies.get(&group);
        moved.contains_key(&group) || body.is_some_and(|(_, rest)| !rest.trim().is_empty())
    };
    // The pointers the index lacks once `moved` has left it, and the rows of those that then lead
    // nowhere.
    let pointers = |moved: &Moved| {
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        for &group in bodies.keys() {
            match (filled(group, moved), pointer_at(group)) {
                (true, None) => add.push(group),
                (false, Some(i)) => remove.push(i),
                _ => {}
            }
        }
        (add, remove)
    };

    let mut moved = Moved::new();
    if over(index) {
        // A memory listed twice stays: moved from one line, the other would read as the newer
        // one and the moved line would be dropped.
        let mut movable: Vec<(Option<Date>, usize, Group)> = found
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.nested && !e.open && is_memory(e.target) && listed[e.target] == 1)
            .filter_map(|(at, e)| {
                let facts = memory(e.target).filter(|f| !f.pinned)?;
                let group = facts.group.filter(|g| bodies.contains_key(g))?;
                Some((facts.day, at, group))
            })
            .collect();
        // Oldest first; a memory with no day of its own counts as the newest.
        movable.sort_by_key(|&(day, at, _)| (day.is_none(), day, at));

        // Takes the oldest out until the index is within `lines` and `bytes`. Where it cannot be,
        // the error is all of them out, or none when that leaves it no shorter and no smaller.
        let leave = |lines: usize, bytes: usize| {
            let (mut moved, mut next) = (Moved::new(), movable.iter());
            let (mut count, mut size) = (rows.len(), index.len());
            let mut unmoved = None;
            loop {
                let (add, remove) = pointers(&moved);
                let added: usize = add.iter().map(|g| g.pointer().len() + eol.len()).sum();
                let removed: usize = remove.iter().map(|&i| rows[i].len()).sum();
                let now = (count + add.len() - remove.len(), size + added - removed);
                if now.0 <= lines && now.1 <= bytes {
                    return Ok(moved);
                }
                let before = *unmoved.get_or_insert(now);
                let Some(&(_, at, group)) = next.next() else {
                    let gains = now.0 < before.0 || now.1 < before.1;
                    return Err(if gains { moved } else { Moved::new() });
                };
                let range = found[at].lines.clone();
                count -= range.len();
                size -= rows[range.clone()].concat().len();
                moved.entry(group).or_default().push(range);
            }
        };
        // A target out of reach takes no more out than the next one asks: the end of being over
        // the trigger, then all of the index loading.
        moved = leave(TO_LINES, TO_BYTES)
            .or_else(|_| leave(MOST_LINES, MOST_BYTES))
            .or_else(|_| leave(LOAD_LINES, LOAD_BYTES))
            .unwrap_or_else(|all| all);
    }

    let (add, remove) = pointers(&moved);
    let mut gone: BTreeSet<usize> = remove.into_iter().collect();
    gone.extend(moved.values().flatten().cloned().flatten());
    let mut new_pointers = String::new();
    for group in add {
        append(&mut new_pointers, group.pointer(), eol);
    }
    // New pointers go above the first entry, or at the end of an index with none.
    let first = found.first().map_or(rows.len(), |e| e.lines.start);
    let mut out = String::new();
    for i in 0..=rows.len() {
        if i == first && !new_pointers.is_empty() {
            append(&mut out, &new_pointers, eol);
        }
        if let Some(row) = rows.get(i).filter(|_| !gone.contains(&i)) {
            out.push_str(row);
        }
    }

    let mut changed = BTreeMap::new();
    for (&group, (header, rest)) in &bodies {
        let new = filled(group, &moved).then(|| {
            let mut text = format!("{header}{rest}");
            for range in moved.get(&group).into_iter().flatten() {
                append(&mut text, &rows[range.clone()].concat(), eol);
            }
            text
        });
        if new.as_ref() != files.get(&group) {
            changed.insert(group, new);
        }
    }
    let moved = moved.values().map(Vec::len).sum();
    finish(index, files, out, changed, moved, dropped)
}

/// The files of brain's names that do not begin with brain's line, which brain neither writes nor
/// takes back.
pub fn not_ours(files: &BrainFiles) -> impl Iterator<Item = Group> + '_ {
    files
        .iter()
        .filter(|&(&group, text)| ours(group, text).is_none())
        .map(|(&group, _)| group)
}

/// Puts what brain's files hold back at the end of the index, but for the memories it lists
/// already, and takes brain's pointers and files away. A file that is not brain's stays, and so
/// does its pointer. `None` when brain has nothing here to take back.
pub fn undo(index: &str, files: &BrainFiles) -> Option<Plan> {
    let rows = lines(index);
    let listed: BTreeSet<&str> = entries(&rows).iter().map(|e| e.target).collect();
    let eol = eol_of(index);
    let stay: Vec<Group> = not_ours(files).collect();
    let taken = |row: &str| {
        Group::ALL
            .iter()
            .any(|g| !stay.contains(g) && row.trim_end() == g.pointer())
    };
    let mut out: String = rows.iter().filter(|row| !taken(row)).copied().collect();
    let (mut changed, mut dropped, mut moved) = (BTreeMap::new(), Vec::new(), 0);
    for (&group, text) in files {
        let Some((_, rest)) = ours(group, text) else {
            continue;
        };
        let (rest, listed_again) = without(rest, |t| listed.contains(t));
        dropped.extend(listed_again);
        if !rest.trim().is_empty() {
            moved += entries(&lines(&rest)).len();
            append(&mut out, &rest, eol);
        }
        changed.insert(group, None);
    }
    finish(index, files, out, changed, moved, dropped)
}

/// The plan, when it changes something and holds every line that was read, but for brain's own
/// first lines and pointers and the entries it drops.
fn finish(
    index: &str,
    files: &BrainFiles,
    out: String,
    changed: BTreeMap<Group, Option<String>>,
    moved: usize,
    dropped: Vec<String>,
) -> Option<Plan> {
    if out == index && changed.is_empty() {
        return None;
    }
    let after = Group::ALL
        .into_iter()
        .filter_map(|g| match changed.get(&g) {
            Some(new) => new.as_deref(),
            None => files.get(&g).map(String::as_str),
        });
    let mut have: HashMap<&str, usize> = HashMap::new();
    for line in after
        .chain([out.as_str()])
        .chain(dropped.iter().map(String::as_str))
        .flat_map(str::lines)
    {
        *have.entry(line).or_default() += 1;
    }
    let own = |line: &str| {
        Group::ALL
            .iter()
            .any(|g| line.trim_end() == g.header() || line.trim_end() == g.pointer())
    };
    let whole = std::iter::once(index)
        .chain(files.values().map(String::as_str))
        .flat_map(str::lines)
        .filter(|line| !own(line))
        .all(|line| {
            let left = have.get_mut(line).filter(|n| **n > 0);
            left.map(|n| *n -= 1).is_some()
        });
    whole.then(|| Plan {
        over: over(&out),
        index: out,
        files: changed,
        moved,
        dropped: dropped.len(),
    })
}
