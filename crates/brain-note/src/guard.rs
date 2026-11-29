//! What a write put wrong in a note, and the fix to offer. A guard reports only what the write
//! added, never what the note already held, and never decides whether the write happens.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde::Deserialize;

use crate::frontmatter::{FmError, Frontmatter, Split, Value, key_of, text_of};
use crate::prose::prose_lines;

/// A line over this many characters is offered as the part round its first dash.
const LONG: usize = 200;
const ROUND: usize = 60;

/// Where a dash is not the writer's own: inline code, a wikilink, a link's target, a bare address.
static MASKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"``(?:[^`]|`[^`])*``|`[^`]*`|\[\[[^\]]*\]\]|\]\([^)]*\)|[A-Za-z][A-Za-z0-9+.-]*://\S+",
    )
    .expect("the pattern is fixed")
});

/// The rules the person switched on. The ones brain needs to read a note are always on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rules {
    pub dashes: bool,
    /// Keys that must be there and not empty.
    pub require: Vec<String>,
}

/// One hunk of Claude Code's `structuredPatch`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    pub old_start: usize,
    pub new_start: usize,
    /// Each line after a space, `-` or `+`.
    pub lines: Vec<String>,
}

pub enum Wrote<'a> {
    New,
    Patch(&'a [Hunk]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// Counted from 1 in the file.
    pub line: usize,
    pub problem: Problem,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    Unclosed,
    Twice(String),
    Date,
    Review,
    Kind,
    Missing(String),
    Dash { old: String, new: Option<String> },
}

/// A line a write added or took out.
struct Change<'a> {
    added: bool,
    /// Where it is in the note now; for a line taken out, the line that follows the gap.
    new: usize,
    old: usize,
    text: &'a str,
}

fn changes(hunk: &Hunk) -> Vec<Change<'_>> {
    let (mut old, mut new) = (hunk.old_start, hunk.new_start);
    let mut out = Vec::new();
    for line in &hunk.lines {
        let mut chars = line.chars();
        let (mark, text) = (chars.next(), chars.as_str().trim_end_matches('\r'));
        match mark {
            Some('+') => {
                out.push(Change {
                    added: true,
                    new,
                    old,
                    text,
                });
                new += 1;
            }
            Some('-') => {
                out.push(Change {
                    added: false,
                    new,
                    old,
                    text,
                });
                old += 1;
            }
            // `\ No newline at end of file` is about the line before it, and is not one.
            Some('\\') => {}
            _ => {
                old += 1;
                new += 1;
            }
        }
    }
    out
}

fn is_fence(line: &str) -> bool {
    line.trim_end() == "---"
}

pub fn check(text: &str, wrote: &Wrote<'_>, rules: &Rules) -> Vec<Finding> {
    let split = Split::parse(text);
    let hunks: &[Hunk] = match wrote {
        Wrote::New => &[],
        Wrote::Patch(hunks) => hunks,
    };
    let changed: Vec<Vec<Change>> = hunks.iter().map(changes).collect();
    let all = || changed.iter().flatten();
    let new = matches!(wrote, Wrote::New);
    // A write that made or unmade the block answers for all of it.
    let whole =
        new || all().any(|c| is_fence(c.text) && if c.added { c.new == 1 } else { c.old == 1 });
    let mut out = Vec::new();
    match &split.fm {
        Err(FmError::Unclosed) => {
            if new || all().any(|c| is_fence(c.text)) {
                out.push(Finding {
                    line: 1,
                    problem: Problem::Unclosed,
                });
            }
        }
        Err(_) => {}
        Ok(fm) => frontmatter(fm.as_ref(), whole, all(), rules, &mut out),
    }
    if rules.dashes {
        let body_after = text[..text.len() - split.body.len()].matches('\n').count();
        let reached: Option<HashSet<usize>> = (!new).then(|| {
            let count = |lines: &[Change], added: bool| -> usize {
                let of = lines.iter().filter(|c| c.added == added);
                of.map(|c| unmasked(c.text).len()).sum()
            };
            changed
                .iter()
                .filter(|hunk| count(hunk, true) > count(hunk, false))
                .flat_map(|hunk| hunk.iter().filter(|c| c.added).map(|c| c.new))
                .collect()
        });
        for (i, line) in prose_lines(split.body) {
            let at = body_after + i + 1;
            if reached.as_ref().is_some_and(|r| !r.contains(&at)) {
                continue;
            }
            if let Some(dashes) = dash_line(line) {
                let (old, new) = dashes.shown(line);
                out.push(Finding {
                    line: at,
                    problem: Problem::Dash { old, new },
                });
            }
        }
    }
    out.sort_by_key(|f| f.line);
    out
}

fn frontmatter<'a>(
    fm: Option<&Frontmatter>,
    whole: bool,
    changed: impl Iterator<Item = &'a Change<'a>>,
    rules: &Rules,
    out: &mut Vec<Finding>,
) {
    let keys: Vec<(usize, &str)> = fm.map(|f| f.keys().collect()).unwrap_or_default();
    let close = fm.map_or(0, Frontmatter::close_line);
    // The keys the write added a line for, and those it added or took out a line of. A line
    // that is not a key's own belongs to the nearest key above it.
    let (mut written, mut touched) = (BTreeSet::new(), BTreeSet::new());
    for c in changed {
        let inside = c.new >= 2 && (c.new < close || (!c.added && c.new == close));
        if !inside {
            continue;
        }
        let above = |(line, _): &&(usize, &str)| match c.added {
            true => *line <= c.new,
            false => *line < c.new,
        };
        let own = key_of(c.text);
        let Some(key) = own.or_else(|| keys.iter().rev().find(above).map(|(_, k)| *k)) else {
            continue;
        };
        if c.added {
            written.insert(key.to_string());
        }
        touched.insert(key.to_string());
    }
    let mut report = |line, problem| out.push(Finding { line, problem });
    let lines_of = |key: &str| -> Vec<usize> {
        let hits = keys.iter().filter(|(_, k)| *k == key);
        hits.map(|(line, _)| *line).collect()
    };
    for (i, (line, key)) in keys.iter().enumerate() {
        let second = keys[..i].iter().filter(|(_, k)| k == key).count() == 1;
        if second && (whole || written.contains(*key)) {
            report(*line, Problem::Twice(key.to_string()));
        }
    }
    if let Some(fm) = fm {
        for key in ["date", "review", "kind"] {
            let [line] = lines_of(key)[..] else {
                continue;
            };
            if !(whole || written.contains(key)) {
                continue;
            }
            let value = fm.get(key);
            let empty = value == Some(Value::Text(String::new()));
            let text = text_of(value);
            let bad = match key {
                // Read as `Note::parse` reads them.
                "date" => text
                    .and_then(|t| t.get(..10)?.parse::<Date>().ok())
                    .is_none()
                    .then_some(Problem::Date),
                "review" => text
                    .and_then(|t| t.parse::<Date>().ok())
                    .is_none()
                    .then_some(Problem::Review),
                _ => (!empty && !matches!(text.as_deref(), Some("knowledge" | "rule" | "history")))
                    .then_some(Problem::Kind),
            };
            if let Some(problem) = bad {
                report(line, problem);
            }
        }
    }
    for key in &rules.require {
        let missing = match fm.and_then(|f| f.get(key)) {
            None => true,
            Some(Value::List(items)) => items.is_empty(),
            Some(value @ Value::Text(_)) => {
                text_of(Some(value)).is_none_or(|t| t.trim().is_empty())
            }
            Some(Value::Conflict | Value::Other) => false,
        };
        if missing && (whole || touched.contains(key)) {
            report(1, Problem::Missing(key.clone()));
        }
    }
}

/// Where the dashes of a line are, outside the places a dash is not the writer's own. A line
/// that names its source or its relations has none.
fn unmasked(line: &str) -> Vec<(usize, char)> {
    let start = line.trim_start();
    if ["Source:", "Sources:", "Related:"]
        .iter()
        .any(|p| start.starts_with(p))
    {
        return Vec::new();
    }
    let masks: Vec<Range<usize>> = MASKS.find_iter(line).map(|m| m.range()).collect();
    line.char_indices()
        .filter(|(_, c)| matches!(c, '\u{2013}' | '\u{2014}'))
        .filter(|(at, _)| !masks.iter().any(|m| m.contains(at)))
        .collect()
}

struct Edit {
    over: Range<usize>,
    with: &'static str,
}

/// The fix for the dash at `at`, if what is round it says what it should be.
fn offer(line: &str, at: usize, dash: char) -> Option<Edit> {
    let after = at + dash.len_utf8();
    let (left, right) = (line[..at].trim_end(), line[after..].trim_start());
    let (l, r) = (left.chars().next_back()?, right.chars().next());
    let spaced = left.len()..line.len() - right.len();
    if l == '|' && r.is_none_or(|r| r == '|') {
        return Some(Edit {
            over: at..after,
            with: "-",
        });
    }
    let r = r?;
    // An en dash between numbers is a range however it is spaced; an em dash only when close.
    if l.is_ascii_digit() && r.is_ascii_digit() && (dash == '\u{2013}' || spaced == (at..after)) {
        return Some(Edit {
            over: spaced,
            with: "-",
        });
    }
    let ends = |c: char| c.is_alphanumeric() || ")]}\"'`*_\u{2019}\u{201d}".contains(c);
    let opens = |c: char| c.is_alphanumeric() || "([{\"'`*_\u{2018}\u{201c}".contains(c);
    (ends(l) && opens(r)).then_some(Edit {
        over: spaced,
        with: ", ",
    })
}

struct Dashes {
    first: usize,
    /// One for each dash, only when every dash has one.
    edits: Option<Vec<Edit>>,
}

fn dash_line(line: &str) -> Option<Dashes> {
    let found = unmasked(line);
    let first = found.first()?.0;
    let edits = found.iter().map(|&(at, c)| offer(line, at, c)).collect();
    Some(Dashes { first, edits })
}

fn applied(line: &str, edits: &[Edit]) -> String {
    let mut out = line.to_string();
    for edit in edits.iter().rev() {
        out.replace_range(edit.over.clone(), edit.with);
    }
    out
}

impl Dashes {
    /// The line and what it should be; for a long line, the part round the first dash, with
    /// only that one fixed.
    fn shown(&self, line: &str) -> (String, Option<String>) {
        if line.chars().count() <= LONG {
            let new = self.edits.as_deref().map(|e| applied(line, e));
            return (line.to_string(), new);
        }
        let starts: Vec<usize> = line.char_indices().map(|(i, _)| i).collect();
        let dash = starts.partition_point(|&i| i < self.first);
        let from = starts[dash.saturating_sub(ROUND)];
        let to = starts.get(dash + 1 + ROUND).copied().unwrap_or(line.len());
        let new = self.edits.as_deref().and_then(|edits| {
            let first = edits.first()?;
            (from <= first.over.start && first.over.end <= to).then(|| {
                let (before, after) = (&line[from..first.over.start], &line[first.over.end..to]);
                format!("{before}{}{after}", first.with)
            })
        });
        (line[from..to].to_string(), new)
    }
}

/// A caller's words with every offered dash fix made.
#[derive(Debug, Default, PartialEq)]
pub struct Fixed {
    pub text: String,
    /// The line, counted from 1 in the words, as it was and as it is.
    pub changed: Vec<(usize, String, String)>,
    /// The lines left holding a dash, there being no fix to offer.
    pub left: Vec<(usize, String)>,
}

/// `text` is all body: words are never read as frontmatter.
pub fn fix_dashes(text: &str) -> Fixed {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let mut out = Fixed::default();
    for (i, line) in prose_lines(text) {
        let Some(dashes) = dash_line(line) else {
            continue;
        };
        let (old, new) = dashes.shown(line);
        match &dashes.edits {
            Some(edits) => {
                let end = lines[i][line.len()..].to_string();
                lines[i] = applied(line, edits) + &end;
                out.changed.push((i + 1, old, new.unwrap_or_default()));
            }
            None => out.left.push((i + 1, old)),
        }
    }
    out.text = lines.concat();
    out
}
