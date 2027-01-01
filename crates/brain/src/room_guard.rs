//! The rooms that must not see a client's name, and the lists that say which names those are,
//! which the work graph must hold in no room's case:
//! `rooms-guard.toml` beside the config, and the sources of `names.toml` when that is there too.
//! It is a file of its own because a release that does not
//! know a key of `config.toml` drops it when it saves one, which would switch the guard off.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail};
use brain_names::{Listed, SOURCES_FILE, Said, Source, UNREAD, Wanted, error_line, expand, load};
use serde::Deserialize;

use crate::names_seen;
use crate::records::records;
use crate::room::check_room;

pub(crate) const FILE: &str = "rooms-guard.toml";
const EMPTY: &str =
    "guarded and names_lists each need an entry, or names.toml in place of names_lists";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rules {
    guarded: Vec<String>,
    #[serde(default)]
    names_lists: Vec<PathBuf>,
    /// Where `names.toml` is looked for, at each guarded post.
    #[serde(skip)]
    config: PathBuf,
    /// Where the client records are read from, at each guarded post.
    #[serde(skip)]
    data: PathBuf,
}

impl Rules {
    fn has_sources(&self) -> bool {
        // Of the link itself, so a dangling one is a file that cannot be read, not no file.
        !fs::symlink_metadata(self.config.join(SOURCES_FILE))
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    }

    /// The sources of `names.toml`, or why they cannot be told. Called only where the file was
    /// seen, so one gone since is an error, never no source.
    fn sources(&self) -> anyhow::Result<Vec<Source>> {
        load(&Wanted {
            config: Some(&self.config),
            lists: &[],
            rev: None,
            records: &|| records(&self.data),
        })
    }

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
    pub fn load(config_dir: &Path, data_dir: &Path) -> Guard {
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
        let mut rules = match toml::from_str::<Rules>(&text) {
            Ok(rules) => rules,
            Err(e) => {
                let at = error_line(&text, &e)
                    .map_or(String::new(), |line| format!("line {line} is not read: "));
                return broken(&format!(
                    "{at}it holds guarded and names_lists, each a list, and nothing else, and a \
                     Windows path goes in single quotes"
                ));
            }
        };
        rules.config = config_dir.to_path_buf();
        rules.data = data_dir.to_path_buf();
        if rules.guarded.is_empty() || (rules.names_lists.is_empty() && !rules.has_sources()) {
            return broken(EMPTY);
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

    /// Whether the guard file gave rules, so that `status` speaks of the names for them.
    pub fn has_rules(&self) -> bool {
        matches!(self.0, State::Rules(_))
    }

    /// What `brain status` says of the guard: which rooms it holds, each list it cannot use, as
    /// the guard file writes it, or why it holds every room. Nothing without a guard file.
    pub fn status(&self) -> Vec<String> {
        let rules = match &self.0 {
            State::Open => return Vec::new(),
            State::Broken(why) => return vec![format!("brain posts in no room: {why}")],
            State::Rules(rules) => rules,
        };
        // Looked for once, so it cannot be there for one question and gone for the next.
        let there = rules.has_sources();
        if rules.names_lists.is_empty() && !there {
            return vec![format!(
                "brain posts in no room: {FILE} cannot be used: {EMPTY}"
            )];
        }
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
        let mut stops = Vec::new();
        let mut gaps = Vec::new();
        if there {
            match names_seen::usable(&rules.config, &rules.data) {
                Ok(sources) => {
                    gaps.extend(sources.iter().filter_map(Source::gap));
                    match names_seen::memory_line(&rules.data, &sources) {
                        Some((line, true)) => stops.push(line),
                        Some((line, false)) => lines.push(line),
                        None => {}
                    }
                }
                Err(unusable) => stops = unusable,
            }
        } else if names_seen::remembered(&rules.data) {
            stops.push(format!("{SOURCES_FILE} is missing"));
        }
        lines.extend(
            stops
                .iter()
                .map(|why| format!("no post goes into them: {why}")),
        );
        lines.extend(gaps);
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
        self.judge(Some(room), said)
    }

    /// `check` for `room`, or with none for the work graph, which no room's being unguarded
    /// excuses.
    fn judge(&self, room: Option<&str>, said: &[&str]) -> anyhow::Result<()> {
        let rules = match &self.0 {
            State::Open => return Ok(()),
            State::Broken(why) => bail!("refused: {why}"),
            State::Rules(rules) => rules,
        };
        // Looked for once, so it cannot be there for one question and gone for the next.
        let there = rules.has_sources();
        if rules.names_lists.is_empty() && !there {
            bail!("refused: {FILE} cannot be used: {EMPTY}");
        }
        if room.is_some_and(|room| !rules.guards(room)) {
            return Ok(());
        }
        let said = Said::new(said).map_err(|why| anyhow!("refused: {why}"))?;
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
        if !there {
            if names_seen::remembered(&rules.data) {
                bail!("refused: {SOURCES_FILE} is missing, and names were checked from it before");
            }
            return Ok(());
        }
        let sources = rules.sources().map_err(|e| anyhow!("refused: {e}"))?;
        let mut matchers = Vec::new();
        for source in &sources {
            let shown = &source.shown;
            match &source.names {
                Err(why) => bail!("refused: {shown} {why}"),
                Ok(names) => matchers.push((shown, names)),
            }
        }
        names_seen::gate(&rules.data, &sources).map_err(|why| anyhow!("refused: {why}"))?;
        for (shown, names) in matchers {
            if said.holds(names) {
                bail!("refused: names a client in {shown}");
            }
        }
        Ok(())
    }
}

impl brain_work::Names for Guard {
    fn refuse(&self, said: &[&str]) -> anyhow::Result<()> {
        self.judge(None, said)
    }
}

/// The names of the list at `list`, or why it has none.
fn listed(list: &Path) -> Result<Listed, &'static str> {
    Listed::from_list(&fs::read_to_string(list).map_err(|_| UNREAD)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file can go between the load and a later look, which no command can be made to do.
    #[test]
    fn a_names_toml_gone_after_load_refuses() {
        let guard = Guard(State::Rules(std::sync::Arc::new(Rules {
            guarded: vec!["bot-inbox".into()],
            names_lists: Vec::new(),
            config: PathBuf::from("no-such-folder"),
            data: PathBuf::from("no-such-folder"),
        })));
        for room in ["bot-inbox", "squads"] {
            assert!(guard.check(room, &["a job"]).is_err(), "{room}");
        }
        assert!(guard.status()[0].contains("brain posts in no room"));
    }
}
