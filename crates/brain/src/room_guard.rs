//! The rooms that must not see a client's name, and the lists that say which names those are:
//! `rooms-guard.toml` beside the config. It is a file of its own because a release that does not
//! know a key of `config.toml` drops it when it saves one, which would switch the guard off.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::bail;
use brain_names::{Listed, Said, UNREAD, expand};
use serde::Deserialize;

use crate::room::check_room;

pub(crate) const FILE: &str = "rooms-guard.toml";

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

    /// What `brain status` says of the guard: which rooms it holds, each list it cannot use, as
    /// the guard file writes it, or why it holds every room. Nothing without a guard file.
    pub fn status(&self) -> Vec<String> {
        let rules = match &self.0 {
            State::Open => return Vec::new(),
            State::Broken(why) => return vec![format!("brain posts in no room: {why}")],
            State::Rules(rules) => rules,
        };
        let mut lines = vec![format!(
            "brain refuses listed names in: {}",
            rules.guarded.join(", ")
        )];
        for pattern in &rules.names_lists {
            match expand(pattern) {
                Err(e) => lines.push(e.to_string()),
                Ok(found) => {
                    let whys: BTreeSet<&str> =
                        found.iter().filter_map(|list| listed(list).err()).collect();
                    lines.extend(
                        whys.iter().map(|why| {
                            format!("no post goes into them: {} {why}", pattern.display())
                        }),
                    );
                }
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
        let rules = match &self.0 {
            State::Open => return Ok(()),
            State::Broken(why) => bail!("refused: {why}"),
            State::Rules(rules) if !rules.guards(room) => return Ok(()),
            State::Rules(rules) => rules,
        };
        let said = Said::new(said).map_err(|why| anyhow::anyhow!("refused: {why}"))?;
        for pattern in &rules.names_lists {
            let shown = pattern.display();
            for list in expand(pattern)? {
                let names = match listed(&list) {
                    Ok(names) => names,
                    Err(why) => {
                        bail!("refused: a list of {shown} {why}")
                    }
                };
                if names.is_in(&said) {
                    bail!("refused: names a client in {shown}");
                }
            }
        }
        Ok(())
    }
}

/// The names of the list at `list`, or why it has none.
fn listed(list: &Path) -> Result<Listed, &'static str> {
    Listed::from_list(&fs::read_to_string(list).map_err(|_| UNREAD)?)
}
