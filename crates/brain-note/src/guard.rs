//! What a write put wrong in a note, and the fix to offer. A guard reports only what the write
//! added, never what the note already held, and never decides whether the write happens.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde::Deserialize;

use crate::frontmatter::{
    FmError, Frontmatter, Split, Value, continues, is_fence, key_of, text_of,
};
use crate::prose::prose_lines;

/// A line over this many characters is offered as the part round its first dash.
const LONG: usize = 200;
const ROUND: usize = 60;

/// Where a dash is not the writer's own: inline code, a wikilink, a link's target or label, a
/// bare address, an HTML comment or code element.
static MASKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"``(?:[^`]|`[^`])*``|`[^`]*`|\[\[[^\]]*\]\]|\]\((?:[^()]|\([^()]*\))*\)",
        r"|(?:[A-Za-z][A-Za-z0-9+.-]*://|www\.)\S+",
        r"|<!--(?s:.*?)-->|<code\b[^>]*>(?s:.*?)</code>|<pre\b[^>]*>(?s:.*?)</pre>|\]\[[^\]]*\]"
    ))
    .expect("the pattern is fixed")
});

/// What marks a line as a quote, a list item, a task or a callout: no words of its own.
static MARKERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\s*>)*\s*(?:(?:[-*+]|\d+[.)])\s+)?(?:\[[^\]]\]\s+|\[![^\]]*\][+-]?\s*)?")
        .expect("the pattern is fixed")
});

/// What puts a line inside a quote, in a list item or not.
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\s*(?:(?:[-*+]|\d+[.)])\s+)?>)+").expect("the pattern is fixed")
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
    /// The nearest key the hunk shows above the line, on the line's own side of the change.
    under: Option<&'a str>,
}

fn changes(hunk: &Hunk) -> Vec<Change<'_>> {
    let (mut old, mut new) = (hunk.old_start, hunk.new_start);
    let mut out = Vec::new();
    let (mut old_key, mut new_key) = (None, None);
    for line in &hunk.lines {
        let mut chars = line.chars();
        let (mark, text) = (chars.next(), chars.as_str().trim_end_matches('\r'));
        match mark {
            Some('+') => {
                new_key = key_of(text).or(new_key);
                out.push(Change {
                    added: true,
                    new,
                    old,
                    text,
                    under: new_key,
                });
                new += 1;
            }
            Some('-') => {
                old_key = key_of(text).or(old_key);
                out.push(Change {
                    added: false,
                    new,
                    old,
                    text,
                    under: old_key,
                });
                old += 1;
            }
            // `\ No newline at end of file` is about the line before it, and is not one.
            Some('\\') => {}
            _ => {
                old_key = key_of(text).or(old_key);
                new_key = key_of(text).or(new_key);
                old += 1;
                new += 1;
            }
        }
    }
    out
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
        let before = text[..text.len() - split.body.len()].matches('\n').count();
        let body = prose_of(split.body);
        let reached: Option<HashSet<usize>> = (!new).then(|| {
            let prose: HashSet<usize> = body.iter().map(|l| before + l.at + 1).collect();
            changed
                .iter()
                .filter(|hunk| {
                    // Of what was added only the body's words count, not code. What was taken
                    // out counts wherever it was, which errs to saying nothing.
                    let count = |added: bool| -> usize {
                        let of = hunk.iter().filter(|c| c.added == added && c.new > before);
                        of.filter(|c| !added || prose.contains(&c.new))
                            .map(|c| unmasked(c.text, &masks(c.text)).len())
                            .sum()
                    };
                    count(true) > count(false)
                })
                .flat_map(|hunk| hunk.iter().filter(|c| c.added).map(|c| c.new))
                .collect()
        });
        for line in &body {
            let at = before + line.at + 1;
            if reached.as_ref().is_some_and(|r| !r.contains(&at)) {
                continue;
            }
            if let Some(dashes) = dash_line(line) {
                let (old, new) = dashes.shown(line.text);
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
        // A blank line or a comment is no part of any key.
        if key_of(c.text).is_none() && !continues(c.text) {
            continue;
        }
        let Some(key) = c
            .under
            .or_else(|| keys.iter().rev().find(above).map(|(_, k)| *k))
        else {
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
            let blank = value == Some(Value::Text(String::new()));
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
                // No kind at all, however that is written, reads as knowledge.
                _ => match text.as_deref() {
                    Some("" | "knowledge" | "rule" | "history") => None,
                    Some(t) if t.starts_with('#') => None,
                    None if blank => None,
                    _ => Some(Problem::Kind),
                },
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

/// A line of a body outside its code blocks, with the parts of it no dash rule reads.
struct Prose<'a> {
    /// Counted from 0 in the body.
    at: usize,
    text: &'a str,
    masks: Vec<Range<usize>>,
}

fn masks(text: &str) -> Vec<Range<usize>> {
    MASKS.find_iter(text).map(|m| m.range()).collect()
}

/// The lines of `body` that are words. A fence inside a quote is a fence still, and code, a
/// link or a name may run over the lines of one paragraph.
fn prose_of(body: &str) -> Vec<Prose<'_>> {
    let lines: Vec<&str> = body.lines().collect();
    let unquoted: Vec<&str> = lines
        .iter()
        .map(|l| QUOTED.find(l).map_or(*l, |m| &l[m.end()..]))
        .collect();
    let joined = unquoted.join("\n");
    let words: Vec<usize> = prose_lines(&joined).map(|(i, _)| i).collect();
    let mut out = Vec::with_capacity(words.len());
    let mut from = 0;
    while from < words.len() {
        let mut to = from + 1;
        while to < words.len()
            && words[to] == words[to - 1] + 1
            && !unquoted[words[to - 1]].trim().is_empty()
        {
            to += 1;
        }
        let paragraph: Vec<&str> = words[from..to].iter().map(|&i| lines[i]).collect();
        let found = masks(&paragraph.join("\n"));
        // The masks are in order, so each line starts where the one before left off.
        let (mut start, mut next) = (0, 0);
        for (&at, &text) in words[from..to].iter().zip(&paragraph) {
            let end = start + text.len();
            while found.get(next).is_some_and(|m| m.end <= start) {
                next += 1;
            }
            let masks = found[next..]
                .iter()
                .take_while(|m| m.start < end)
                .map(|m| m.start.saturating_sub(start)..m.end.min(end) - start)
                .collect();
            out.push(Prose { at, text, masks });
            start = end + 1;
        }
        from = to;
    }
    out
}

/// Where the dashes of a line are, outside `masks`. A line that names its source or its
/// relations has none.
fn unmasked(line: &str, masks: &[Range<usize>]) -> Vec<(usize, char)> {
    let start = line.trim_start();
    if ["Source:", "Sources:", "Related:"]
        .iter()
        .any(|p| start.starts_with(p))
    {
        return Vec::new();
    }
    line.char_indices()
        .filter(|(_, c)| matches!(c, '\u{2013}' | '\u{2014}'))
        .filter(|(at, _)| {
            let next = masks.partition_point(|m| m.end <= *at);
            !masks.get(next).is_some_and(|m| m.contains(at))
        })
        .collect()
}

/// How many dashes of `line` the dash rule would read.
pub fn unmasked_dashes(line: &str) -> usize {
    unmasked(line, &masks(line)).len()
}

/// Indented as code is, and not a list item, which is indented to nest it.
fn may_be_code(line: &str) -> bool {
    let text = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - text.len()];
    let item = MARKERS.find(text).is_some_and(|m| !m.is_empty());
    (indent.contains('\t') || indent.len() >= 4) && !item
}

struct Edit {
    over: Range<usize>,
    with: &'static str,
}

/// The fix for the dash at `at`, if what is round it says what it should be.
fn offer(line: &str, at: usize, dash: char) -> Option<Edit> {
    let after = at + dash.len_utf8();
    let (left, right) = (line[..at].trim_end(), line[after..].trim_start());
    let words = MARKERS.find(line).map_or(0, |m| m.end());
    let (l, r) = (
        left.get(words..)?.chars().next_back()?,
        right.chars().next(),
    );
    let spaced = left.len()..line.len() - right.len();
    // The part shown holds all a fix takes out, so one that takes out more than a line's worth
    // is not offered.
    if spaced.len() > LONG {
        return None;
    }
    if l == '|' && r.is_none_or(|r| r == '|') {
        return Some(Edit {
            over: at..after,
            with: "-",
        });
    }
    let r = r?;
    // Close on one side only: a minus sign, or something brain cannot punctuate.
    if (spaced.start < at) != (spaced.end > after) {
        return None;
    }
    // A straight quote ends words only with some before it, and opens them only with some after.
    let straight = |c: char| matches!(c, '"' | '\'' | '`');
    let words_in = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
    if (straight(l) && !words_in(left.chars().rev().nth(1)))
        || (straight(r) && !words_in(right.chars().nth(1)))
    {
        return None;
    }
    let ends = |c: char| c.is_alphanumeric() || ")]}\"'`*_\u{2019}\u{201d}".contains(c);
    let opens = |c: char| c.is_alphanumeric() || "([{\"'`*_\u{2018}\u{201c}".contains(c);
    // An en dash between numbers is a range however it is spaced, and a close one joins any two
    // words; an em dash is a range only between numbers it is close to.
    let close = spaced == (at..after);
    let digits = l.is_ascii_digit() && r.is_ascii_digit();
    let joins = (dash == '\u{2013}' && (close || digits)) || (close && digits);
    (ends(l) && opens(r)).then_some(Edit {
        over: spaced,
        with: if joins { "-" } else { ", " },
    })
}

struct Dashes {
    first: usize,
    /// One for each dash, only when every dash has one.
    edits: Option<Vec<Edit>>,
}

fn dash_line(line: &Prose<'_>) -> Option<Dashes> {
    let found = unmasked(line.text, &line.masks);
    let first = found.first()?.0;
    // What may be code is said, and never rewritten.
    let edits = (!may_be_code(line.text))
        .then(|| {
            found
                .iter()
                .map(|&(at, c)| offer(line.text, at, c))
                .collect()
        })
        .flatten();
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
        let mut from = starts[dash.saturating_sub(ROUND)];
        let mut to = starts.get(dash + 1 + ROUND).copied().unwrap_or(line.len());
        // The part shown holds the whole of the fix it offers.
        let edit = self.edits.as_deref().and_then(<[Edit]>::first);
        if let Some(edit) = edit {
            from = from.min(edit.over.start);
            to = to.max(edit.over.end);
        }
        let new = edit.map(|edit| {
            let (before, after) = (&line[from..edit.over.start], &line[edit.over.end..to]);
            format!("{before}{}{after}", edit.with)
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
    for words in prose_of(text) {
        let (i, line) = (words.at, words.text);
        let Some(dashes) = dash_line(&words) else {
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
