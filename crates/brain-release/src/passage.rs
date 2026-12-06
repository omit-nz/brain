//! A note cut into the passages a service answers with. Every passage's text is a slice of the
//! note, so what is served is what was approved. The publishing computer and the service both cut
//! with this, so they cut alike.

use std::ops::Range;
use std::path::Path;

use brain_note::{Note, Place, Split};

/// The most tokens a passage may be, its headline included, so the models read all of it with a
/// question beside it.
pub const PASSAGE_TOKENS: usize = 380;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage<'a> {
    /// The note's title.
    pub title: String,
    /// The headings the passage sits under, outermost first, parted by ` > `.
    pub heading: String,
    pub text: &'a str,
}

impl Passage<'_> {
    /// The title it is indexed under.
    pub fn headline(&self) -> String {
        headline(&self.title, &self.heading)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{path} line {line} has a word too long to serve")]
pub struct TooLong {
    pub path: String,
    pub line: usize,
}

/// Where a section too long to be one passage is parted, tried in this order.
const BREAKS: [fn(&str) -> Vec<usize>; 4] = [
    after_blank_lines,
    after_lines,
    after_sentences,
    after_spaces,
];

/// The passages of the note `raw` at `path`, `tokens` counting as the models do.
pub fn cut<'a>(
    path: &str,
    raw: &'a str,
    tokens: &dyn Fn(&str) -> usize,
) -> Result<Vec<Passage<'a>>, TooLong> {
    let title = Note::parse(Path::new(path), raw, Place::Kept).title;
    let body = Split::parse(raw).body;
    let start = raw.len() - body.len();
    let mut passages = Vec::new();
    for (heading, section) in sections(body, &title) {
        let headline = headline(&title, &heading);
        let fits = |text: &str| tokens(&format!("{headline}\n{text}")) <= PASSAGE_TOKENS;
        let mut parts = Vec::new();
        part(
            raw,
            start + section.start..start + section.end,
            &BREAKS,
            &fits,
            &mut parts,
        )
        .map_err(|at| TooLong {
            path: path.to_string(),
            line: 1 + raw[..at].matches('\n').count(),
        })?;
        passages.extend(parts.into_iter().map(|text| Passage {
            title: title.clone(),
            heading: heading.clone(),
            text,
        }));
    }
    Ok(passages)
}

fn headline(title: &str, heading: &str) -> String {
    match heading {
        "" => title.to_string(),
        _ => format!("{title}: {heading}"),
    }
}

/// Each run of lines between headings, with the path of headings above it. A line in a code fence
/// is never a heading, and a top heading that only repeats the title is left out of the path.
fn sections(body: &str, title: &str) -> Vec<(String, Range<usize>)> {
    let mut out = Vec::new();
    let mut open: Vec<(usize, &str)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let (mut from, mut at) = (0, 0);
    let path = |open: &[(usize, &str)]| {
        let named: Vec<&str> = open
            .iter()
            .filter(|(level, text)| !(*level == 1 && *text == title))
            .map(|(_, text)| *text)
            .collect();
        named.join(" > ")
    };
    for line in body.split_inclusive('\n') {
        let end = at + line.len();
        let marker = fence_marker(line);
        match (fence, marker) {
            (None, Some(opened)) => fence = Some((opened.0, opened.1)),
            (Some((c, n)), Some((d, m, true))) if c == d && m >= n => fence = None,
            (None, None) => {
                if let Some((level, text)) = heading(line) {
                    out.push((path(&open), from..at));
                    open.retain(|(above, _)| *above < level);
                    open.push((level, text));
                    from = end;
                }
            }
            _ => {}
        }
        at = end;
    }
    out.push((path(&open), from..at));
    out
}

/// A line that opens or closes a code fence: its mark, how many, and whether nothing follows, as
/// a closing fence needs.
fn fence_marker(line: &str) -> Option<(char, usize, bool)> {
    let line = line.trim();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = line.chars().take_while(|c| *c == mark).count();
    (run >= 3).then_some((mark, run, line.len() == run))
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    let text = line[level..].strip_prefix(' ')?;
    (1..=6).contains(&level).then(|| (level, text.trim()))
}

/// Puts `span` of `raw` into `out` as passages that fit, packing neighbouring pieces while they
/// do. `Err` holds where a piece starts that no break can make fit.
fn part<'a>(
    raw: &'a str,
    span: Range<usize>,
    breaks: &[fn(&str) -> Vec<usize>],
    fits: &dyn Fn(&str) -> bool,
    out: &mut Vec<&'a str>,
) -> Result<(), usize> {
    let whole = trimmed(&raw[span.clone()]);
    if whole.is_empty() {
        return Ok(());
    }
    if fits(whole) {
        out.push(whole);
        return Ok(());
    }
    let Some((first, rest)) = breaks.split_first() else {
        return Err(span.start + (raw[span.clone()].len() - raw[span].trim_start().len()));
    };
    let mut ends = first(&raw[span.clone()]);
    ends.push(span.len());
    // `packed` is where the passage being filled starts; `from` where the next piece does.
    let (mut packed, mut from) = (span.start, span.start);
    for end in ends.into_iter().map(|e| span.start + e) {
        if !fits(trimmed(&raw[packed..end])) {
            let held = trimmed(&raw[packed..from]);
            if !held.is_empty() {
                out.push(held);
            }
            packed = from;
            if !fits(trimmed(&raw[from..end])) {
                part(raw, from..end, rest, fits, out)?;
                packed = end;
            }
        }
        from = end;
    }
    let held = trimmed(&raw[packed..span.end]);
    if !held.is_empty() {
        out.push(held);
    }
    Ok(())
}

/// `text` without the blank lines before it or the space after it. The first line keeps its
/// indentation.
fn trimmed(text: &str) -> &str {
    let lead = text.len() - text.trim_start().len();
    let first = text[..lead].rfind('\n').map_or(0, |n| n + 1);
    text[first..].trim_end()
}

fn after_blank_lines(text: &str) -> Vec<usize> {
    let mut at = 0;
    text.split_inclusive('\n')
        .filter_map(|line| {
            at += line.len();
            line.trim().is_empty().then_some(at)
        })
        .collect()
}

fn after_lines(text: &str) -> Vec<usize> {
    text.match_indices('\n').map(|(i, _)| i + 1).collect()
}

fn after_sentences(text: &str) -> Vec<usize> {
    let mut ends: Vec<usize> = [". ", "? ", "! "]
        .iter()
        .flat_map(|mark| text.match_indices(mark).map(|(i, m)| i + m.len()))
        .collect();
    ends.sort_unstable();
    ends
}

fn after_spaces(text: &str) -> Vec<usize> {
    text.char_indices()
        .filter(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
        .collect()
}
