use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::fold::fold_str;
use crate::{SEPARATOR, SEPARATORS};

/// The signs a list's points are drawn with.
const BULLETS: &str = r"*+\-\x{2022}\x{2023}\x{2043}\x{2219}\x{22c5}\x{25a0}\x{25a1}\x{25aa}\x{25ab}\x{25b8}\x{25ba}\x{25cb}\x{25cf}\x{25e6}\x{b7}";

/// What rules are drawn with, beyond the joining signs and the bullets.
const DRAWN: &str = r"=~#|<>`\x{2500}-\x{259f}";

/// A line of joining signs, rules and bullets alone.
static RULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("^[{SEPARATOR}{DRAWN}{BULLETS}]*$")).expect("a fixed pattern")
});

static BULLET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^\s*[{BULLETS}]\s+")).expect("a fixed pattern"));

static LETTER_OR_DIGIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]").expect("a fixed pattern"));

/// Every break an editor shows, or two names would read as one.
pub(crate) const BREAKS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// A folded entry without its list's point: the sign is no part of the name.
pub(crate) fn unbulleted(folded: &str) -> Cow<'_, str> {
    BULLET.replace(folded, "")
}

/// Why a list cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    NoEntry,
    Nul,
}

/// One step of the trie every entry of a list is kept in.
#[derive(Default)]
pub(crate) struct Node {
    /// The next character of a part.
    pub next: HashMap<char, usize>,
    /// Where the next part starts, after a gap or none.
    pub join: Option<usize>,
    /// Where the next part starts, after a gap: between two single letters.
    pub apart: Option<usize>,
    pub ends: bool,
    /// Whether the path here crosses a gap. Before one, a place is reached from one start alone.
    pub gapped: bool,
}

/// The folded form of a line that is an entry. Its list's point is cut once folded, so a full width
/// sign or one behind an unseen character is cut too.
pub(crate) fn entry_form(line: &str) -> Option<String> {
    let folded = fold_str(line);
    let folded = unbulleted(&folded);
    (!RULE.is_match(&folded)).then(|| folded.into_owned())
}

/// The entries of one list.
pub struct Names {
    /// The trie, its root first.
    pub(crate) nodes: Vec<Node>,
    /// Each entry as it is written, to build a matcher without some of them.
    pub(crate) entries: Vec<String>,
}

impl Names {
    /// The entries of `text`, one a line.
    pub fn from_list(text: &str) -> Result<Names, Unusable> {
        let mut names = Names::empty();
        names.add_list(text)?;
        Ok(names)
    }

    /// No entry yet.
    pub(crate) fn empty() -> Names {
        Names {
            nodes: vec![Node::default()],
            entries: Vec::new(),
        }
    }

    /// Adds the entries of `text`, which must give one, new or held already.
    pub(crate) fn add_list(&mut self, text: &str) -> Result<(), Unusable> {
        if text.contains('\0') {
            return Err(Unusable::Nul);
        }
        let mut any = false;
        for line in text.split(BREAKS) {
            let written = line.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
            if written.starts_with('#') {
                continue;
            }
            any |= self.add_entry(line);
        }
        any.then_some(()).ok_or(Unusable::NoEntry)
    }

    /// Adds one entry, a `#` at its start and all, and whether it is one.
    pub(crate) fn add_entry(&mut self, entry: &str) -> bool {
        let Some(form) = entry_form(entry) else {
            return false;
        };
        self.add(&parts(&form));
        self.entries.push(entry.to_string());
        true
    }

    fn add(&mut self, parts: &[&str]) {
        // Two single letters need something between them, or "I.T." is the word "it".
        let letter = |p: &&str| p.chars().count() == 1 && p.chars().all(char::is_alphabetic);
        let initials = parts.len() == 2 && parts.iter().all(letter);
        let mut at = 0;
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                at = self.step(at, |node, new| {
                    let gap = if initials {
                        &mut node.apart
                    } else {
                        &mut node.join
                    };
                    *gap.get_or_insert(new)
                });
                self.nodes[at].gapped = true;
            }
            for c in part.chars() {
                at = self.step(at, |node, new| *node.next.entry(c).or_insert(new));
            }
        }
        self.nodes[at].ends = true;
    }

    /// Follows the edge `edge` takes from `at`, adding the node it leads to if it is new.
    fn step(&mut self, at: usize, edge: impl FnOnce(&mut Node, usize) -> usize) -> usize {
        let new = self.nodes.len();
        let to = edge(&mut self.nodes[at], new);
        if to == new {
            let gapped = self.nodes[at].gapped;
            self.nodes.push(Node {
                gapped,
                ..Node::default()
            });
        }
        to
    }
}

/// The parts of an entry, split where signs may join them. An entry with no letter or digit is one
/// part, as written, and so is a single letter with signs, or "A+" would be every "a".
pub(crate) fn parts(entry: &str) -> Vec<&str> {
    let written = entry.trim();
    if !LETTER_OR_DIGIT.is_match(written) {
        return vec![written];
    }
    let parts: Vec<&str> = SEPARATORS
        .split(written)
        .filter(|p| !p.is_empty())
        .collect();
    match parts[..] {
        [one] if one.chars().count() == 1 => vec![written],
        _ => parts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Edge;
    use crate::find::tests::assert_in;

    fn unusable(list: &str) -> Option<Unusable> {
        Names::from_list(list).err()
    }

    #[test]
    fn comment_and_rule_lines_are_no_entry() {
        assert_eq!(unusable("# Zorb\n---\n\u{2022}\n"), Some(Unusable::NoEntry));
        assert_eq!(unusable(""), Some(Unusable::NoEntry));
        assert_in(
            "\u{feff}  # x\nZorb",
            Edge::Inside,
            &["zorb"],
            &["# x", "x"],
        );
        assert_in("a\rZorb", Edge::Word, &["a", "zorb"], &[]);
        assert_in("a\r\nZorb", Edge::Word, &["a", "zorb"], &[]);
    }

    #[test]
    fn a_bullet_before_a_name_is_no_part_of_it() {
        assert_in(
            "* Zorblat\n  \u{2022} Quillon\n\u{b7}\tGlobex",
            Edge::Word,
            &["zorblat", "quillon", "globex"],
            &[],
        );
        assert_in(
            "\u{25cf} Zorblat\n\u{25aa} Quillon\n\u{200b}\u{2022} Globex\n\u{ff0a} Initech",
            Edge::Word,
            &["zorblat", "quillon", "globex", "initech"],
            &[],
        );
        assert_in("- X\n+ A+", Edge::Word, &["x", "a+"], &[]);
    }

    #[test]
    fn a_line_of_rules_or_of_nothing_seen_is_no_entry() {
        for line in [
            " \t",
            "- - _ __",
            "\u{1}\u{7f}",
            ". / + ' = * ~ # | < >",
            " . / + ' = * ~ | < >",
            "\u{2013}\u{2014}\u{2011}\u{2212}",
            "```",
            "\u{2500}\u{2502}\u{2550}\u{259f}",
            "\u{2022}\u{2023}\u{2043}\u{25e6}\u{b7}",
            "\u{2019}\u{2019}",
            "\u{200b}\u{ad}\u{feff}",
        ] {
            let list = format!("Zorb\n{line}");
            let text = format!("a {line} b");
            assert_eq!(unusable(line), Some(Unusable::NoEntry), "{line:?}");
            assert!(
                !Names::from_list(&list)
                    .expect("Zorb is a name")
                    .is_in(text.as_bytes(), Edge::Inside)
                    .expect("a short text"),
                "should not match {line:?}"
            );
        }
    }

    /// A full width rule is one once its signs are made plain.
    #[test]
    fn a_line_of_look_alike_rules_is_no_entry() {
        assert_eq!(unusable("\u{ff1d}\u{ff1d}"), Some(Unusable::NoEntry));
        assert_in("Zorb\n\u{ff1d}\u{ff1d}", Edge::Inside, &[], &["a == b"]);
    }

    #[test]
    fn a_nul_makes_the_list_unusable() {
        assert_eq!(unusable("Zorb\0"), Some(Unusable::Nul));
        assert_eq!(unusable("# \0\nZorb"), Some(Unusable::Nul));
    }
}
