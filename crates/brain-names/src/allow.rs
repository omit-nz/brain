//! `--allow`: one name cleared for one input. An allow line never clears a label, and clears an
//! entry only where the content holds the name as the line writes it, standing alone.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::find::Edge;
use unicode_normalization::UnicodeNormalization;

use crate::fold::{Folded, UNSEEN, readings as readings_of, variants};
use crate::list::Names;
use crate::records::key;
use crate::sources::Source;

/// What a copy of an allowed name may not touch: with one of these beside it, it is part of a
/// longer word, address or escape.
static TOUCHES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}\p{N}\p{M}\p{Pd}\x{2212}._\\&%]").expect("a fixed pattern")
});

const SHAPE: &str = "has a line that is not a label, a tab, a name and at most a tab and a line";

/// One allow line, its label aside.
struct Line {
    /// The name as written: a copy is these characters and no others.
    name: String,
    /// The only line it is cleared on, trimmed.
    on: Option<String>,
}

/// The lines of an allow file that name one entry.
struct Entry {
    key: Vec<String>,
    lines: Vec<Line>,
}

/// The lines of an allow file, under their labels.
pub struct Allow {
    labels: HashMap<Vec<u8>, Vec<Entry>>,
}

impl Allow {
    pub fn parse(text: &str) -> Result<Allow, &'static str> {
        let mut labels: HashMap<Vec<u8>, Vec<Entry>> = HashMap::new();
        for written in text.lines() {
            if written.starts_with('#') || written.trim().is_empty() {
                continue;
            }
            let mut columns = written.splitn(3, '\t');
            let label = columns
                .next()
                .filter(|label| !label.is_empty())
                .ok_or(SHAPE)?;
            let filled = |column: &str| {
                let column = column.trim();
                (!column.is_empty())
                    .then(|| column.to_string())
                    .ok_or(SHAPE)
            };
            let name = filled(columns.next().ok_or(SHAPE)?)?;
            let on = columns.next().map(filled).transpose()?;
            let entries = labels.entry(label.as_bytes().to_vec()).or_default();
            let key = key(&name);
            let line = Line { name, on };
            match entries.iter_mut().find(|entry| entry.key == key) {
                Some(entry) => entry.lines.push(line),
                None => entries.push(Entry {
                    key,
                    lines: vec![line],
                }),
            }
        }
        Ok(Allow { labels })
    }
}

/// One label of the allow file. A file may name far more labels than one call has.
struct Label<'a> {
    allowed: &'a [Entry],
}

/// The matchers of the sources and of an allow file, built once for every input of a call.
pub struct Judge<'a> {
    sources: Vec<&'a Names>,
    /// Every entry of every source, under the key an allow line names it by.
    entries: Vec<(Vec<String>, &'a str)>,
    /// A matcher of each entry some line allows, by its key.
    allowed: HashMap<&'a [String], Names>,
    /// Every entry no line allows. Built once, since a build a label is slow over a long list.
    unallowed: OnceCell<Names>,
    labels: HashMap<&'a [u8], Label<'a>>,
    edge: Edge,
}

impl<'a> Judge<'a> {
    /// An error for any source that cannot be used.
    pub fn new(
        sources: &'a [Source],
        allow: &'a Allow,
        edge: Edge,
    ) -> Result<Judge<'a>, &'static str> {
        let sources: Vec<&Names> = sources
            .iter()
            .map(|source| source.names.as_ref().map_err(|why| *why))
            .collect::<Result<_, _>>()?;
        // Only an allow line needs an entry's key.
        let keyed = if allow.labels.is_empty() {
            &[]
        } else {
            &sources[..]
        };
        let entries: Vec<_> = keyed
            .iter()
            .flat_map(|names| &names.entries)
            .map(|entry| (key(entry), entry.as_str()))
            .collect();
        let mut matchers: HashMap<&'a [String], Names> = allow
            .labels
            .values()
            .flatten()
            .map(|entry| (&entry.key[..], Names::empty()))
            .collect();
        for (key, entry) in &entries {
            if let Some(names) = matchers.get_mut(&key[..]) {
                names.add_entry(entry);
            }
        }
        let labels = allow
            .labels
            .iter()
            .map(|(label, allowed)| (&label[..], Label { allowed }))
            .collect();
        Ok(Judge {
            sources,
            entries,
            allowed: matchers,
            unallowed: OnceCell::new(),
            labels,
            edge,
        })
    }

    fn unallowed(&self) -> &Names {
        self.unallowed.get_or_init(|| {
            let mut names = Names::empty();
            for (key, entry) in &self.entries {
                if !self.allowed.contains_key(&key[..]) {
                    names.add_entry(entry);
                }
            }
            names
        })
    }

    /// Whether an input names an entry, in its label or its content. A label or content too long
    /// to read is an error, which a guard refuses on.
    pub fn named(&self, label: &[u8], content: &[u8]) -> Result<bool, &'static str> {
        let listed = self.labels.get(label);
        let any = |readings: &[Folded]| {
            self.sources
                .iter()
                .any(|names| names.any_reads(readings, self.edge))
        };
        let in_label = any(&variants(label)?);
        let readings = variants(content)?;
        // The label is matched against every entry: no allow line clears it.
        let Some(listed) = listed else {
            return Ok(in_label || any(&readings));
        };
        if in_label {
            return Ok(true);
        }
        // Clearing a copy adds no name, so a clean input needs no matcher of its label.
        if !any(&readings) {
            return Ok(false);
        }
        if self.unallowed().any_reads(&readings, self.edge) {
            return Ok(true);
        }
        // An entry another label's lines allow and this one's do not.
        let mine = |key: &[String]| listed.allowed.iter().any(|entry| entry.key == key);
        if self
            .allowed
            .iter()
            .any(|(key, names)| !mine(key) && names.any_reads(&readings, self.edge))
        {
            return Ok(true);
        }
        for entry in listed.allowed {
            let names = &self.allowed[&entry.key[..]];
            // Clearing adds no name, so one not there needs no second reading.
            if !names.any_reads(&readings, self.edge) {
                continue;
            }
            let blanked = blank(content, &entry.lines);
            if blanked == content || names.any_reads(&readings_of(&blanked), self.edge) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// `content` with every copy `lines` clears replaced by U+FFFD.
fn blank(content: &[u8], lines: &[Line]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len());
    for text in content.split_inclusive(|&byte| byte == b'\n') {
        let mut cleared = vec![false; text.len()];
        for line in lines {
            let elsewhere = line
                .on
                .as_ref()
                .is_some_and(|on| String::from_utf8_lossy(text).trim() != on);
            if elsewhere {
                continue;
            }
            let name = line.name.as_bytes();
            for (at, found) in text.windows(name.len()).enumerate() {
                let end = at + name.len();
                if found == name && alone(&text[..at], &text[end..]) {
                    cleared[at..end].fill(true);
                }
            }
        }
        for (at, &byte) in text.iter().enumerate() {
            if !cleared[at] {
                out.push(byte);
            } else if at == 0 || !cleared[at - 1] {
                out.extend_from_slice("\u{fffd}".as_bytes());
            }
        }
    }
    out
}

/// Whether neither side of a copy touches it, passing over what does not show.
fn alone(before: &[u8], after: &[u8]) -> bool {
    let shows = |c: &char| *c != '\0' && !UNSEEN.is_match(c.encode_utf8(&mut [0; 4]));
    // Read in its plain form, or a fullwidth dot would not touch.
    let touches = |n: char| TOUCHES.is_match(n.encode_utf8(&mut [0; 4]));
    let free = |c: Option<char>| c.is_none_or(|c| !std::iter::once(c).nfkc().any(touches));
    // `;` and `}` end an escape, so before a copy they may be the letter it runs on from.
    let before = last_first(before).find(shows);
    !matches!(before, Some(';' | '}')) && free(before) && free(first_first(after).find(shows))
}

/// What a byte that is not UTF-8 reads as here. It may be any sign of another encoding, so it is a
/// letter, which touches.
const UNKNOWN: char = 'x';

/// The characters of `bytes` from the start, decoded as they are asked for.
fn first_first(mut bytes: &[u8]) -> impl Iterator<Item = char> {
    std::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        // Four bytes at most are looked at, or a long line would be read again for each sign.
        let found = (1..=bytes.len().min(4))
            .find_map(|long| str::from_utf8(&bytes[..long]).ok()?.chars().next());
        bytes = &bytes[found.map_or(1, char::len_utf8)..];
        Some(found.unwrap_or(UNKNOWN))
    })
}

/// The characters of `bytes` from the end, decoded as they are asked for.
fn last_first(mut bytes: &[u8]) -> impl Iterator<Item = char> {
    std::iter::from_fn(move || {
        let last = bytes.len().checked_sub(1)?;
        let found = (1..=bytes.len().min(4)).find_map(|long| {
            let text = str::from_utf8(&bytes[bytes.len() - long..]).ok()?;
            text.chars().next()
        });
        bytes = &bytes[..bytes.len() - found.map_or(bytes.len() - last, char::len_utf8)];
        Some(found.unwrap_or(UNKNOWN))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::{MOST_BYTES, TOO_LONG};
    use crate::list::Names;

    fn sources(list: &str) -> Vec<Source> {
        vec![Source {
            shown: "test".into(),
            names: Names::from_list(list).map_err(|_| "holds no name"),
            values: Vec::new(),
            unnamed: 0,
            pathed: 0,
        }]
    }

    #[test]
    fn no_entry_is_keyed_without_an_allow_line() {
        let sources = sources("Zorblat\n");
        let none = Allow::parse("").unwrap();
        let judge = Judge::new(&sources, &none, Edge::Inside).unwrap();
        assert!(judge.entries.is_empty());
        assert!(judge.named(b"a", b"Zorblat").unwrap());
    }

    #[test]
    fn a_clean_input_of_an_allowed_label_builds_nothing() {
        let sources = sources("Zorblat\nQuillon\n");
        let allow = Allow::parse("a\tZorblat\n").unwrap();
        let judge = Judge::new(&sources, &allow, Edge::Inside).unwrap();
        assert!(!judge.named(b"a", b"a job").unwrap());
        assert!(judge.unallowed.get().is_none());
    }

    /// Whether each content, under its label, is named.
    #[track_caller]
    fn assert_named(list: &str, allow: &str, inputs: &[(&str, &str, bool)]) {
        let sources = sources(list);
        let allow = Allow::parse(allow).expect("a usable allow file");
        let judge = Judge::new(&sources, &allow, Edge::Inside).expect("usable sources");
        for (label, content, named) in inputs {
            assert_eq!(
                judge.named(label.as_bytes(), content.as_bytes()),
                Ok(*named),
                "{label:?} {content:?}"
            );
        }
    }

    /// Quadratic reading of what follows a copy runs past the test runner's time limit.
    #[test]
    fn a_long_line_after_an_allowed_name_is_read_once() {
        let content = format!("Zorblat{}", "\0".repeat(2_000_000));
        assert_named("Zorblat", "a.txt\tZorblat\n", &[("a.txt", &content, false)]);
    }

    /// The mark put over a cleared copy is longer than a short name.
    #[test]
    fn clearing_a_short_name_often_does_not_make_an_input_too_long() {
        let content = "X ".repeat(2_200_000);
        assert_named("X", "a.md\tX\n", &[("a.md", &content, false)]);
    }

    #[test]
    fn a_fullwidth_dot_or_underscore_touches_as_a_plain_one_does() {
        assert_named(
            "Zorb",
            "a.md\tZorb\n",
            &[
                ("a.md", "Zorb\u{ff0e}example", true),
                ("a.md", "Zorb\u{ff3f}x", true),
            ],
        );
    }

    /// Chosen: an everyday word stands in paths and scopes. A web address refuses by its dot.
    #[test]
    fn a_word_is_cleared_beside_an_at_or_a_slash() {
        assert_named(
            "Zorb",
            "a.md\tZorb\n",
            &[("a.md", "@Zorb/kit and src/Zorb/a", false)],
        );
    }

    /// A matcher of every other entry built for each label runs past the runner's time limit.
    #[test]
    fn many_allowed_labels_over_a_long_list_are_judged_in_time() {
        let list: String = (0..3000)
            .map(|n| format!("Zorblat{n} Widgets\nQuill{n} Vantor\n"))
            .collect();
        let allow: String = (0..3200)
            .map(|n| format!("f{n}\tZorblat1 Widgets\n"))
            .collect();
        let sources = sources(&list);
        let allow = Allow::parse(&allow).expect("a usable allow file");
        let judge = Judge::new(&sources, &allow, Edge::Inside).expect("usable sources");
        for n in 0..3200 {
            let label = format!("f{n}");
            assert_eq!(
                judge.named(label.as_bytes(), b"Zorblat1 Widgets"),
                Ok(false)
            );
        }
    }

    #[test]
    fn an_allow_line_clears_its_own_entry_alone() {
        assert_named(
            "Zorb\nZorb Holdings",
            "# why\n\na.txt\tZorb\n",
            &[
                ("a.txt", "Zorb", false),
                ("a.txt", "the (Zorb) job", false),
                ("a.txt", "Zorb Holdings", true),
                ("a.txt", "Zorb.example", true),
                ("b.txt", "Zorb", true),
                ("a.txt", "Zorb and ZORB", true),
            ],
        );
    }

    #[test]
    fn a_third_column_clears_that_line_alone() {
        assert_named(
            "Zorb",
            "a.txt\tZorb\tsee Zorb here\r\n",
            &[
                ("a.txt", "  see Zorb here\t\r\nnothing", false),
                ("a.txt", "see Zorb here\nand Zorb there", true),
                ("a.txt", "and Zorb there", true),
            ],
        );
    }

    #[test]
    fn a_path_is_never_cleared() {
        assert_named(
            "Zorb",
            "zorb/a.txt\tZorb\nZorb\tZorb\n",
            &[("zorb/a.txt", "a job", true), ("Zorb", "a job", true)],
        );
    }

    #[test]
    fn two_allowed_names_do_not_clear_each_other() {
        assert_named(
            "Zorb\nZorb Holdings",
            "a\tZorb\na\tZorb Holdings\tZorb Holdings is the supplier\n",
            &[
                ("a", "Zorb Holdings is the supplier", false),
                ("a", "the Zorb Holdings invoice", true),
            ],
        );
        assert_named(
            "Zorb\nZorb Holdings",
            "a\tZorb\na\tZorb Holdings\n",
            &[
                ("a", "Zorb Holdings", false),
                ("a", "Zorb HOLDINGS", true),
                ("a", "Zorb\nHoldings", true),
            ],
        );
    }

    #[test]
    fn a_copy_inside_a_longer_token_is_not_cleared() {
        let touched = [
            "Zorb\u{200b}s",
            "s\u{ad}Zorb",
            "Zorb\0s",
            "Zorbs",
            "1Zorb",
            "Zorb\u{301}",
            "Zorb&#46;example",
            "Zorb%2Eexample",
            "Zorb\u{2013}x",
            "x\u{2212}Zorb",
            "Zorb-",
            ".Zorb",
            "Zorb_x",
            "\\Zorb",
            "my&#115;Zorb",
            "www&#46;Zorb",
            "www&#x2e;Zorb",
            "my\\u{73}Zorb",
            "a&amp;Zorb",
        ];
        for content in touched {
            assert_named("Zorb", "a\tZorb\n", &[("a", content, true)]);
        }
        // Before a copy these end an escape. After one they only punctuate.
        assert_named("Zorb", "a\tZorb\n", &[("a", "Zorb; {Zorb}", false)]);
        let sources = sources("Zorb");
        let allow = Allow::parse("a\tZorb\n").expect("a usable allow file");
        let judge = Judge::new(&sources, &allow, Edge::Inside).expect("usable sources");
        assert_eq!(
            judge.named(b"a", b"Zorb\x96x"),
            Ok(true),
            "a byte that is no UTF-8"
        );
        assert_eq!(judge.named(b"a", b"Zorb\x00\n(Zorb)\x00"), Ok(false));
    }

    #[test]
    fn a_line_of_another_shape_cannot_be_used() {
        for text in ["Zorb", "a\t", "\tZorb", "a\t \tline", "a\tZorb\t"] {
            assert!(Allow::parse(text).is_err(), "{text:?}");
        }
        assert!(Allow::parse("#a\n\n  \na\tZorb\tx\ty\n").is_ok());
    }

    #[test]
    fn a_source_that_cannot_be_used_is_an_error() {
        let sources = sources("---");
        let allow = Allow::parse("").expect("an empty file allows nothing");
        assert_eq!(
            Judge::new(&sources, &allow, Edge::Inside).err(),
            Some("holds no name")
        );
    }

    #[test]
    fn a_text_too_long_to_read_is_an_error_cleared_or_not() {
        let sources = sources("Zorb");
        let allow = Allow::parse("a\tZorb\n").expect("a usable allow file");
        let judge = Judge::new(&sources, &allow, Edge::Inside).expect("usable sources");
        let long = vec![b' '; MOST_BYTES + 1];
        for label in [&b"a"[..], b"b"] {
            assert_eq!(judge.named(label, &long), Err(TOO_LONG));
        }
    }

    #[test]
    fn the_matcher_of_the_rest_is_built_only_when_an_input_has_a_listed_label() {
        let sources = sources("Zorb");
        let allow = Allow::parse("a\tZorb\n").expect("a usable allow file");
        let judge = Judge::new(&sources, &allow, Edge::Inside).expect("usable sources");
        assert_eq!(judge.named(b"c", b"a job"), Ok(false));
        assert!(judge.unallowed.get().is_none());
        assert_eq!(judge.named(b"a", b"Zorb"), Ok(false));
        assert!(judge.unallowed.get().is_some());
    }
}
