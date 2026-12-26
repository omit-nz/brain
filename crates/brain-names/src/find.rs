use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::SEPARATORS;
use crate::fold::{Folded, variants};
use crate::list::Names;

/// What carries a word on.
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{M}]").expect("a fixed pattern"));

fn is_word(c: char) -> bool {
    WORD.is_match(c.encode_utf8(&mut [0; 4]))
}

/// What a gap between two parts holds so far.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Gap {
    /// Nothing, or joining signs on one line.
    Open,
    /// A line break just passed: a diff's `+` and `-` signs may come next.
    Break,
    /// The start of a line: white space and the signs that start a quoted line alone.
    LineStart,
    /// A line break and joining signs alone.
    Wrapped,
    /// Some other sign, so it stays on one line.
    Signs,
}

impl Gap {
    /// The gap with `c` added, or None where `c` cannot be in it.
    fn over(self, c: char) -> Option<Gap> {
        if is_word(c) {
            return None;
        }
        let breaks = matches!(c, '\n' | '\r');
        let joins = SEPARATORS.is_match(c.encode_utf8(&mut [0; 4]));
        let quotes = c.is_whitespace() || matches!(c, '>' | '#' | '*' | '|');
        match self {
            Gap::Signs => (!breaks).then_some(Gap::Signs),
            _ if breaks => Some(Gap::Break),
            Gap::Break | Gap::LineStart if matches!(c, '+' | '-') => Some(Gap::Break),
            Gap::Break | Gap::LineStart if quotes => Some(Gap::LineStart),
            Gap::Break | Gap::LineStart | Gap::Wrapped => joins.then_some(Gap::Wrapped),
            Gap::Open if joins => Some(Gap::Open),
            Gap::Open => Some(Gap::Signs),
        }
    }
}

/// A node, the gap being walked if any, and the place in the text.
type State = (usize, Option<Gap>, usize);

/// The states walked from the starts of one line.
#[derive(Default)]
struct Walked {
    line: u32,
    states: HashSet<State>,
}

impl Walked {
    /// Whether no earlier start of `line` walked `state`. Starts come in the order of their lines,
    /// so a new line forgets the last one's states and no more than one line's are kept.
    fn is_new(&mut self, state: State, line: u32) -> bool {
        if line != self.line {
            self.line = line;
            // A new set, not a cleared one: clearing costs the room the longest line took.
            self.states = HashSet::new();
        }
        self.states.insert(state)
    }
}

/// Where a name may match: anywhere, also inside a longer word, or as whole words only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Inside,
    Word,
}

impl Names {
    /// The numbers of the lines of `text` on which a name starts, sorted, from 1.
    /// A text too long to read is an error, which a guard refuses on.
    pub fn find(&self, text: &[u8], edge: Edge) -> Result<Vec<u32>, &'static str> {
        let readings = variants(text)?;
        let lines: BTreeSet<u32> = readings
            .iter()
            .flat_map(|reading| self.lines_in(reading, edge))
            .collect();
        Ok(lines.into_iter().collect())
    }

    /// The line of each place in `reading` where a name starts, found as they are asked for.
    pub(crate) fn lines_in(&self, reading: &Folded, edge: Edge) -> impl Iterator<Item = u32> {
        let mut walked = Walked::default();
        // Passed over before anything is kept: most characters start no entry, and every list
        // walks the whole of a post.
        let first = &self.nodes[0].next;
        let starts = (0..reading.chars.len()).filter(|&at| first.contains_key(&reading.chars[at]));
        // A line is given once, and the rest of it is passed over.
        let mut given = None;
        starts.filter_map(move |start| {
            let bounded = edge == Edge::Inside || start == 0 || !is_word(reading.chars[start - 1]);
            let line = reading.lines[start];
            let found = given != Some(line)
                && bounded
                && self.starts_at(&reading.chars, start, edge, line, &mut walked);
            found.then(|| {
                given = Some(line);
                line
            })
        })
    }

    /// Whether an entry matches `chars` from `start`, on `line`. A state an earlier start of the
    /// same line walked is not walked again: it gave that line, or nothing. So a long run of signs
    /// is walked once, not once from every place in it.
    fn starts_at(
        &self,
        chars: &[char],
        start: usize,
        edge: Edge,
        line: u32,
        walked: &mut Walked,
    ) -> bool {
        let mut stack: Vec<State> = vec![(0, None, start)];
        while let Some(state) = stack.pop() {
            let (at, gap, place) = state;
            let node = &self.nodes[at];
            if node.gapped && !walked.is_new(state, line) {
                continue;
            }
            let c = chars.get(place).copied();
            if node.ends && (edge == Edge::Inside || !c.is_some_and(is_word)) {
                return true;
            }
            if let Some(&to) = c.and_then(|c| node.next.get(&c)) {
                stack.push((to, None, place + 1));
            }
            if let Some(to) = node.join {
                stack.push((to, Some(Gap::Open), place));
            }
            if let Some(to) = node.apart
                && let Some(begun) = c.and_then(|c| Gap::Open.over(c))
            {
                stack.push((to, Some(begun), place + 1));
            }
            if let Some(longer) = gap.zip(c).and_then(|(gap, c)| gap.over(c)) {
                stack.push((at, Some(longer), place + 1));
            }
        }
        false
    }

    pub fn is_in(&self, text: &[u8], edge: Edge) -> Result<bool, &'static str> {
        Ok(self.any_reads(&variants(text)?, edge))
    }

    /// Whether any reading of one text holds an entry.
    pub(crate) fn any_reads(&self, readings: &[Folded], edge: Edge) -> bool {
        readings
            .iter()
            .any(|reading| self.lines_in(reading, edge).next().is_some())
    }
}

#[cfg(test)]
pub(crate) mod tests;
