//! The rooms that must not see a client's name, and the lists that say which names those are:
//! `rooms-guard.toml` beside the config. It is a file of its own because a release that does not
//! know a key of `config.toml` drops it when it saves one, which would switch the guard off.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, bail};
use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::room::{UNSEEN, check_room};

pub(crate) const FILE: &str = "rooms-guard.toml";

/// What may stand between the parts of a name, any number of times.
const SEPARATOR: &str = r"[\s_\p{Pd}\p{Cc}\x{2212}]";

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
        // The parser's own words quote the file, so they are not passed on.
        let Ok(rules) = toml::from_str::<Rules>(&text) else {
            return broken("it needs guarded and names_lists, and nothing else, as lists");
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

    /// Why no post can be judged, when the file cannot be used.
    pub fn broken(&self) -> Option<&str> {
        match &self.0 {
            State::Broken(why) => Some(why),
            _ => None,
        }
    }

    /// Refuses a post into `room` when anything in `said` names a listed client, or when the room
    /// is guarded and that cannot be told. The refusal names the list, never the word.
    pub fn check(&self, room: &str, said: &[&str]) -> anyhow::Result<()> {
        let rules = match &self.0 {
            State::Open => return Ok(()),
            State::Broken(why) => bail!("refused: {why}"),
            State::Rules(rules) if !rules.guards(room) => return Ok(()),
            State::Rules(rules) => rules,
        };
        let said: Vec<String> = said.iter().map(|s| seen(s)).collect();
        for pattern in &rules.names_lists {
            for list in lists(pattern)? {
                let unusable = || {
                    format!(
                        "refused: {} is missing, empty or unreadable",
                        list.display()
                    )
                };
                let text = fs::read_to_string(&list).ok().with_context(unusable)?;
                let names = matcher(&text).with_context(unusable)?;
                if said.iter().any(|s| names.is_match(s)) {
                    bail!("refused: names a client in {}", list.display());
                }
            }
        }
        Ok(())
    }
}

/// `text` as a reader sees it: without what does not show, then with accents in one form.
fn seen(text: &str) -> String {
    UNSEEN.replace_all(text, "").nfc().collect()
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
    let unread = || format!("refused: {shown} cannot be listed, so no name is known");
    let mut found = Vec::new();
    for entry in fs::read_dir(&before).with_context(unread)? {
        let entry = entry.with_context(unread)?;
        if !entry.file_type().with_context(unread)?.is_file() {
            found.push(entry.path().join(&after));
        }
    }
    anyhow::ensure!(
        !found.is_empty(),
        "refused: {shown} matches no folder, so no name is known"
    );
    found.sort();
    Ok(found)
}

/// Every name of one list as one pattern; none when the list holds no name. A name matches as a
/// whole word in any case, its parts joined by any separators or by nothing.
fn matcher(list: &str) -> Option<Regex> {
    let names: Vec<String> = list
        .lines()
        .filter_map(|line| {
            let line = seen(line);
            let parts: Vec<String> = SEPARATORS
                .split(&line)
                .filter(|p| !p.is_empty())
                .map(regex::escape)
                .collect();
            (!parts.is_empty()).then(|| parts.join(&format!("{SEPARATOR}*")))
        })
        .collect();
    if names.is_empty() {
        return None;
    }
    let edge = r"[^\p{L}\p{N}]";
    Regex::new(&format!(
        r"(?i)(?:\A|{edge})(?:{})(?:\z|{edge})",
        names.join("|")
    ))
    .ok()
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
        matcher(list).unwrap().is_match(&seen(text))
    }

    #[test]
    fn the_matcher_agrees_with_the_shared_fixture() {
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
        // A line of punctuation alone is no name.
        assert!(!hits(list, "a rule\n---\nand more"));
        assert!(matcher("---\n \n").is_none());
    }
}
