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
}

fn target(line: &str) -> Option<&str> {
    let (_, link) = line.strip_prefix("- [")?.split_once("](")?;
    let (target, _) = link.split_once(')')?;
    let beside = !target.contains(['/', '\\']) && !target.starts_with('.');
    (beside && target.ends_with(".md") && target != "MEMORY.md").then_some(target)
}

/// The entries of `lines`, none from inside a code fence or an HTML comment.
fn entries<'a>(lines: &[&'a str]) -> Vec<Entry<'a>> {
    let mut out: Vec<Entry<'a>> = Vec::new();
    let (mut fenced, mut comment, mut under) = (false, false, false);
    for (i, &line) in lines.iter().enumerate() {
        let hidden = fenced || comment;
        let bare = line.trim_start();
        if comment {
            comment = !line.contains("-->");
        } else if bare.starts_with("```") || bare.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced {
            comment = line
                .rfind("<!--")
                .is_some_and(|at| !line[at..].contains("-->"));
        }
        if under && line.starts_with([' ', '\t']) && !bare.is_empty() {
            if let Some(entry) = out.last_mut() {
                entry.lines.end = i + 1;
                entry.nested |= bare.starts_with("- [");
            }
            continue;
        }
        let found = target(line).filter(|_| !hidden && !comment);
        under = found.is_some();
        out.extend(found.map(|target| Entry {
            lines: i..i + 1,
            target,
            nested: false,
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
    let listed: BTreeSet<&str> = found.iter().map(|e| e.target).collect();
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
        let (rest, gone) = without(rest, |t| listed.contains(t) || memory(t).is_none());
        dropped.extend(gone);
        bodies.insert(group, (first.to_string(), rest));
    }

    let mut movable: Vec<(Option<Date>, usize, Group)> = found
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.nested && !e.target.starts_with('_'))
        .filter_map(|(at, e)| {
            let facts = memory(e.target).filter(|f| !f.pinned)?;
            let group = facts.group.filter(|g| bodies.contains_key(g))?;
            Some((facts.day, at, group))
        })
        .collect();
    // Oldest first; a memory with no day of its own counts as the newest.
    movable.sort_by_key(|&(day, at, _)| (day.is_none(), day, at));

    let pointer_at = |group: Group| rows.iter().position(|l| l.trim_end() == group.pointer());
    let mut moved: BTreeMap<Group, Vec<String>> = BTreeMap::new();
    let filled = |group: Group, moved: &BTreeMap<Group, Vec<String>>| {
        let body = bodies.get(&group);
        moved.contains_key(&group) || body.is_some_and(|(_, rest)| !rest.trim().is_empty())
    };
    let mut gone = BTreeSet::new();
    if over(index) {
        let (mut count, mut bytes) = (rows.len(), index.len());
        for (_, at, group) in movable {
            // What the pointers still to come add, and those about to leave take away.
            let (mut more, mut weight, mut fewer, mut lighter) = (0, 0, 0, 0);
            for &g in bodies.keys() {
                match (filled(g, &moved), pointer_at(g)) {
                    (true, None) => {
                        more += 1;
                        weight += g.pointer().len() + eol.len();
                    }
                    (false, Some(i)) => {
                        fewer += 1;
                        lighter += rows[i].len();
                    }
                    _ => {}
                }
            }
            if count + more - fewer <= TO_LINES && bytes + weight - lighter <= TO_BYTES {
                break;
            }
            let range = found[at].lines.clone();
            let block = rows[range.clone()].concat();
            count -= range.len();
            bytes -= block.len();
            gone.extend(range);
            moved.entry(group).or_default().push(block);
        }
    }

    let mut pointers = String::new();
    for &group in bodies.keys() {
        match (filled(group, &moved), pointer_at(group)) {
            (true, None) => append(&mut pointers, group.pointer(), eol),
            (false, Some(i)) => {
                gone.insert(i);
            }
            _ => {}
        }
    }
    // New pointers go above the first entry, or at the end of an index with none.
    let first = found.first().map_or(rows.len(), |e| e.lines.start);
    let mut out = String::new();
    for i in 0..=rows.len() {
        if i == first && !pointers.is_empty() {
            append(&mut out, &pointers, eol);
        }
        if let Some(row) = rows.get(i).filter(|_| !gone.contains(&i)) {
            out.push_str(row);
        }
    }

    let mut changed = BTreeMap::new();
    for (&group, (header, rest)) in &bodies {
        let new = filled(group, &moved).then(|| {
            let mut text = format!("{header}{rest}");
            for block in moved.get(&group).into_iter().flatten() {
                append(&mut text, block, eol);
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

/// Puts what brain's files hold back at the end of the index, but for the memories it lists
/// already, and takes brain's pointers and files away. `None` when brain has nothing here.
pub fn undo(index: &str, files: &BrainFiles) -> Option<Plan> {
    let rows = lines(index);
    let listed: BTreeSet<&str> = entries(&rows).iter().map(|e| e.target).collect();
    let eol = eol_of(index);
    let mut out: String = rows
        .iter()
        .filter(|row| !Group::ALL.iter().any(|g| row.trim_end() == g.pointer()))
        .copied()
        .collect();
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
