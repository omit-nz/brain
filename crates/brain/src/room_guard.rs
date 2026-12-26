//! The rooms that must not see a client's name, and the lists that say which names those are:
//! `rooms-guard.toml` beside the config. It is a file of its own because a release that does not
//! know a key of `config.toml` drops it when it saves one, which would switch the guard off.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, bail};
use brain_platform::fs::entries_but_files;
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::room::{UNSEEN, check_room};

pub(crate) const FILE: &str = "rooms-guard.toml";

/// What may stand between the parts of a name, any number of times.
const SEPARATOR: &str = r"[\s_\p{Pd}\p{Cc}\x{2212}./+'\x{2019}]";
/// What may stand against either end of one: nothing that carries a word on.
const EDGE: &str = r"[^\p{L}\p{N}\p{M}]";
/// Room for a compiled list of some thousands of names.
const PATTERN_BYTES: usize = 1 << 28;

static SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("{SEPARATOR}+")).expect("a fixed pattern"));

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rules {
    guarded: Vec<String>,
    names_lists: Vec<PathBuf>,
}

impl Rules {
    fn guards(&self, room: &str) -> bool {
        self.guarded.iter().any(|g| match g.strip_suffix('*') {
            Some(start) => room.starts_with(start),
            None => room == g,
        })
    }
}

/// With no file nothing is guarded. A file that cannot be used cannot say which rooms it guards,
/// so it refuses every post.
#[derive(Debug, Clone, Default)]
pub struct Guard(State);

#[derive(Debug, Clone, Default)]
enum State {
    #[default]
    Open,
    Rules(std::sync::Arc<Rules>),
    Broken(String),
}

impl Guard {
    pub fn load(config_dir: &Path) -> Guard {
        let path = config_dir.join(FILE);
        let broken = |why: &str| {
            Guard(State::Broken(format!(
                "{} cannot be used: {why}",
                path.display()
            )))
        };
        // Of the link itself, so a dangling one is a file that cannot be read, not no file.
        if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            return Guard::default();
        }
        let Ok(text) = fs::read_to_string(&path) else {
            return broken("it cannot be read");
        };
        // The parser's own words quote the file, so only the line is passed on. A missing key is
        // the whole file's fault and has no line.
        let rules = match toml::from_str::<Rules>(&text) {
            Ok(rules) => rules,
            Err(e) => {
                let at = e
                    .span()
                    .filter(|_| !e.message().starts_with("missing field"));
                let at = at.map_or(String::new(), |s| {
                    format!(
                        "line {} is not read: ",
                        1 + text[..s.start].matches('\n').count()
                    )
                });
                return broken(&format!(
                    "{at}it holds guarded and names_lists, each a list, and nothing else, and a \
                     Windows path goes in single quotes"
                ));
            }
        };
        if rules.guarded.is_empty() || rules.names_lists.is_empty() {
            return broken("guarded and names_lists each need an entry");
        }
        let is_pattern = |g: &String| {
            let start = g.strip_suffix('*').unwrap_or(g);
            check_room(start).is_ok()
        };
        if !rules.guarded.iter().all(is_pattern) {
            return broken("guarded holds room names, each may end in *");
        }
        Guard(State::Rules(rules.into()))
    }

    /// What `brain status` says of the guard: which rooms it holds, each list it cannot use, by
    /// its full path, or why it holds every room. Nothing without a guard file.
    pub fn status(&self) -> Vec<String> {
        let rules = match &self.0 {
            State::Open => return Vec::new(),
            State::Broken(why) => {
                return vec![format!(
                    "brain posts in no room, and the work graph takes no change: {why}"
                )];
            }
            State::Rules(rules) => rules,
        };
        let mut lines = vec![format!(
            "brain refuses listed names in: {}",
            rules.guarded.join(", ")
        )];
        for pattern in &rules.names_lists {
            match lists(pattern) {
                Err(e) => lines.push(e.to_string()),
                Ok(found) => lines.extend(found.iter().filter_map(|list| {
                    let why = names(list).err()?;
                    Some(format!(
                        "no post goes into them, and the work graph takes no change: {} {why}",
                        list.display()
                    ))
                })),
            }
        }
        lines
            .iter()
            .map(|l| l.replace(char::is_control, " "))
            .collect()
    }

    /// Refuses a post into `room` when anything in `said` names a listed client, or when the room
    /// is guarded and that cannot be told. The refusal names the list as the guard file writes
    /// it, never the word and never a folder a `*` stands for: the poster may be the very reader
    /// the room is kept from.
    pub fn check(&self, room: &str, said: &[&str]) -> anyhow::Result<()> {
        match &self.0 {
            State::Rules(rules) if !rules.guards(room) => Ok(()),
            _ => self.check_listed(said),
        }
    }

    /// `check` for what no room excuses: the work graph and the posts it holds never name a listed
    /// client, wherever they are read.
    pub fn check_listed(&self, said: &[&str]) -> anyhow::Result<()> {
        let rules = match &self.0 {
            State::Open => return Ok(()),
            State::Broken(why) => bail!("refused: {why}"),
            State::Rules(rules) => rules,
        };
        let said: Vec<String> = said.iter().flat_map(|s| seen(s)).collect();
        for pattern in &rules.names_lists {
            let shown = pattern.display();
            for list in lists(pattern)? {
                let names = match names(&list) {
                    Ok(names) => names,
                    Err(why) => {
                        bail!("refused: a list of {shown} {why}")
                    }
                };
                if said.iter().any(|s| names.is_match(s)) {
                    bail!("refused: names a client in {shown}");
                }
            }
        }
        Ok(())
    }
}

impl brain_work::Names for Guard {
    fn refuse(&self, said: &[&str]) -> anyhow::Result<()> {
        self.check_listed(said)
    }
}

/// The pattern of the list at `list`, or why it has none.
fn names(list: &Path) -> Result<Regex, &'static str> {
    const UNREAD: &str = "is missing, empty or unreadable";
    matcher(&fs::read_to_string(list).map_err(|_| UNREAD)?)
}

/// `text` as a reader sees it, without what does not show, in both normal forms: the composed
/// one, and the one that also turns look-alike letters into plain ones. Neither is enough alone,
/// since a sign such as a trade mark turns into letters that run on from the name.
fn seen(text: &str) -> [String; 2] {
    let shown = UNSEEN.replace_all(text, "");
    [shown.nfc().collect(), shown.nfkc().collect()]
}

/// The files `pattern` names: itself, or with a `*` part, one for each entry there that is not a
/// plain file, a link included.
fn lists(pattern: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let shown = pattern.display();
    anyhow::ensure!(
        pattern.is_absolute(),
        "refused: {shown} is not a full path, so no name is known"
    );
    let parts: Vec<Component> = pattern.components().collect();
    let Some(star) = parts.iter().position(|p| p.as_os_str() == "*") else {
        return Ok(vec![pattern.to_path_buf()]);
    };
    let before: PathBuf = parts[..star].iter().collect();
    let after: PathBuf = parts[star + 1..].iter().collect();
    let mut found = entries_but_files(&before)
        .with_context(|| format!("refused: {shown} cannot be listed, so no name is known"))?;
    anyhow::ensure!(
        !found.is_empty(),
        "refused: {shown} matches no folder, so no name is known"
    );
    found.sort();
    Ok(found.into_iter().map(|at| at.join(&after)).collect())
}

/// One name as a pattern, its parts joined by any separators or by nothing. A name of two single
/// letters needs one between them, or "I.T." would be the word "it". None for a line of
/// separators alone.
fn pattern_of(line: &str) -> Option<String> {
    let parts: Vec<&str> = SEPARATORS.split(line).filter(|p| !p.is_empty()).collect();
    let initials = parts.len() == 2 && parts.iter().all(|p| p.chars().count() == 1);
    let join = format!("{SEPARATOR}{}", if initials { "+" } else { "*" });
    let parts: Vec<String> = parts.iter().map(|p| regex::escape(p)).collect();
    (!parts.is_empty()).then(|| parts.join(&join))
}

/// Every name of one list as one pattern. A name matches as a whole word in any case.
fn matcher(list: &str) -> Result<Regex, &'static str> {
    let mut names: Vec<String> = list
        .lines()
        .flat_map(seen)
        .filter_map(|line| pattern_of(&line))
        .collect();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err("is missing, empty or unreadable");
    }
    RegexBuilder::new(&format!(
        r"(?i)(?:\A|{EDGE})(?:{})(?:\z|{EDGE})",
        names.join("|")
    ))
    .size_limit(PATTERN_BYTES)
    .build()
    .map_err(|_| "holds more names than brain can match")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Fixture {
        names: Vec<String>,
        #[serde(rename = "match")]
        hit: Vec<String>,
        miss: Vec<String>,
    }

    fn hits(list: &str, text: &str) -> bool {
        let names = matcher(list).unwrap();
        seen(text).iter().any(|s| names.is_match(s))
    }

    #[test]
    fn the_matcher_gives_the_fixtures_answers() {
        let f: Fixture =
            serde_json::from_str(include_str!("../tests/fixtures/client-names.json")).unwrap();
        let list = f.names.join("\r\n");
        for text in &f.hit {
            assert!(hits(&list, text), "should match {text:?}");
        }
        for text in &f.miss {
            assert!(!hits(&list, text), "should not match {text:?}");
        }
    }

    #[test]
    fn the_matcher_reads_past_what_the_eye_does() {
        let list = "acme widgets\n---\n";
        for text in [
            "ac\u{200b}me widgets",
            "acme\u{2011}widgets",
            "acme\u{2013}widgets",
            "acme\u{2212}widgets",
            "acme\u{1}widgets",
            "acme\nwidgets",
        ] {
            assert!(hits(list, text), "should match {text:?}");
        }
        for text in [
            "acme.widgets",
            "acme/widgets",
            "\u{ff21}\u{ff43}\u{ff4d}\u{ff45} widgets",
        ] {
            assert!(hits(list, text), "should match {text:?}");
        }
        assert!(hits("acme widgets", "acme+widgets"));
        // A sign that turns into letters in one normal form does not carry the name's word on.
        for text in [
            "Zorblat\u{2122} order",
            "Zorblat\u{2120}",
            "\u{b4}Zorblat\u{b4}",
            "\u{a8}zorblat",
        ] {
            assert!(hits("Zorblat", text), "should match {text:?}");
        }
        // Single letters are one name only with something between them, or "I.T." is "it".
        assert!(hits("I.T.", "ask I.T today"));
        assert!(!hits("I.T.", "leave it there"));
        assert!(hits("J.S. Holdings", "for JS Holdings"));
        assert!(hits("I.B.M.", "IBM rang"));
        assert!(hits("Acme Co.", "for acme co today"));
        assert!(hits("O'Brien", "O\u{2019}Brien rang"));
        assert!(hits("O'Brien", "obrien.md"));
        // A vowel sign belongs to its word, so the name is not whole inside a longer one.
        assert!(!hits(
            "\u{0930}\u{093e}\u{092e}",
            "\u{0930}\u{093e}\u{092e}\u{0940}"
        ));
        // A line of punctuation alone is no name.
        assert!(!hits(list, "a rule\n---\nand more"));
        assert!(matcher("---\n \n").is_err());
    }

    #[test]
    fn a_long_list_is_still_matched() {
        let list: String = (0..3000)
            .map(|n| format!("alpha{n} beta{n} gamma{n} delta{n}\n"))
            .collect();
        assert!(hits(&list, "alpha2999 beta2999 gamma2999 delta2999"));
    }
}
