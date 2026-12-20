//! `brain hook pre-write`: a write by hand into the vault or a memory folder, refused before it
//! happens, with the brain command that does it. A memory folder is any `projects/<project>/memory`
//! (every Claude Code config folder keeps its auto-memory there); the vault and any more folders
//! come from the config. There is no way to switch it off: the config only names more folders and
//! the paths inside them that stay open.
//!
//! An `Edit`, and a `Write` over a file that exists, pass and are counted: a correction is never
//! blocked until brain has a command for it. Everything else that writes there is refused: a new
//! file, and from a shell a redirect, `tee`, `sed -i`, `rm`, `mv`, `cp` and the like. The shell
//! command is read in `shell`.

mod shell;

use std::io::ErrorKind;
use std::path::Path;

use brain_platform::fs::{Privacy, write_atomic};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::setup;

/// Where a protected path is, so the refusal names the command that fits it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Memory,
    Vault,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Pass,
    /// Passed, and counted: an edit by hand into a folder of this kind.
    Counted(Kind),
    Deny(Kind),
}

/// What is protected.
pub struct Guard {
    pub home: String,
    pub vault: Vec<String>,
    pub more: Vec<String>,
    pub except: Vec<String>,
}

impl Guard {
    /// The paths as text with `/` between folders, as a shell command writes them. A folder that
    /// is reached through a link stands under both its names, and one named from `~`, or with no
    /// root at all, under home. An empty entry names nothing.
    pub fn new(
        home: &Path,
        vault: Option<&Path>,
        more: &[impl AsRef<Path>],
        except: &[impl AsRef<Path>],
    ) -> Guard {
        let names = |p: &Path| {
            let p = p.strip_prefix("~").unwrap_or(p);
            let p = if absolute(&slashed(&p.to_string_lossy())) {
                p.into()
            } else {
                home.join(p)
            };
            let text = normalise(&slashed(&p.to_string_lossy()));
            let real = normalise(&slashed(&resolved(&text)));
            let mut names = vec![text, real];
            names.dedup();
            names
        };
        let all = |ps: &[&Path]| {
            ps.iter()
                .filter(|p| !p.as_os_str().is_empty())
                .flat_map(|p| names(p))
                .collect::<Vec<_>>()
        };
        let more: Vec<&Path> = more.iter().map(AsRef::as_ref).collect();
        let except: Vec<&Path> = except.iter().map(AsRef::as_ref).collect();
        Guard {
            home: names(home).remove(0),
            vault: vault
                .filter(|p| !p.as_os_str().is_empty())
                .map(names)
                .unwrap_or_default(),
            more: all(&more),
            except: all(&except),
        }
    }

    fn expand(&self, text: &str) -> String {
        let mut text = slashed(text);
        for var in ["$HOME", "${HOME}"] {
            text = text.replace(var, &self.home);
        }
        if text == "~" || text.starts_with("~/") {
            text.replace_range(..1, &self.home);
        }
        text.replace(" ~/", &format!(" {}/", self.home))
            .replace("=~/", &format!("={}/", self.home))
            .replace("\"~/", &format!("\"{}/", self.home))
            .replace("'~/", &format!("'{}/", self.home))
    }

    fn roots(&self) -> impl Iterator<Item = &String> {
        self.vault
            .iter()
            .chain(&self.more)
            .filter(|r| !r.is_empty())
    }

    /// The kind of folder `text` names anywhere in it, the first it finds.
    fn names(&self, text: &str) -> Option<Kind> {
        let text = self.expand(text);
        let ends = |c: char| c.is_whitespace() || "\"';&|()<>,=`".contains(c);
        // Where the path that holds `at` ends, looking from `from`.
        let end = |from: usize| text[from..].find(ends).map_or(text.len(), |i| from + i);
        let starts = |at: usize| {
            let before = text[..at].char_indices().rfind(|(_, c)| ends(*c));
            before.map_or(0, |(i, c)| i + c.len_utf8())
        };
        // The quote a path that starts at `from` stands in: inside it a space is part of a name,
        // and only the closing quote ends the path.
        let quote = |from: usize| {
            text[..from]
                .chars()
                .next_back()
                .filter(|c| "'\"".contains(*c))
        };
        let close = |from: usize, at: usize| match quote(from) {
            Some(q) => text[at..].find(q).map_or(text.len(), |i| at + i),
            None => end(at),
        };
        let whole = |at: usize| {
            let before = text[..at].chars().next_back();
            before.is_none_or(|c| !(c.is_alphanumeric() || "-_.".contains(c)))
        };
        let in_roots = self.roots().flat_map(|root| {
            text.match_indices(root.as_str())
                .filter(|(at, _)| whole(*at))
                .filter(|(at, _)| {
                    let after = text[at + root.len()..].chars().next();
                    match quote(*at) {
                        Some(q) => after.is_none_or(|c| c == '/' || c == q),
                        None => after.is_none_or(|c| c == '/' || ends(c)),
                    }
                })
                .map(|(at, _)| (at, &text[at..close(at, at + root.len())]))
        });
        let in_projects = text.match_indices("projects/").map(|(at, _)| {
            let from = starts(at);
            (at, &text[from..close(from, at)])
        });
        in_roots
            .chain(in_projects)
            .filter_map(|(at, path)| Some((at, self.kind_of(path)?)))
            .min_by_key(|(at, _)| *at)
            .map(|(_, kind)| kind)
    }

    /// The kind of folder a written path is in, by its words and, from a root, as the file system
    /// names it: the config may hold the folder a link leads to, or the link. A path that is open
    /// by either name is open.
    fn at(&self, path: &str, resolve: &dyn Fn(&str) -> String) -> Option<Kind> {
        let real = absolute(path).then(|| slashed(&resolve(path)));
        let names = || std::iter::once(path).chain(real.as_deref());
        if names().any(|p| self.open(p)) {
            return None;
        }
        names().find_map(|p| self.kind_of(p))
    }

    /// Whether a path is under a folder that is open.
    fn open(&self, path: &str) -> bool {
        let path = normalise(&self.expand(path));
        self.except.iter().any(|folder| under(&path, folder))
    }

    /// The kind of folder one path is in.
    fn kind_of(&self, path: &str) -> Option<Kind> {
        let path = normalise(&self.expand(path));
        let under = |folder: &String| under(&path, folder);
        if self.except.iter().any(under) {
            return None;
        }
        if self.roots().any(under) {
            return Some(Kind::Vault);
        }
        let parts: Vec<&str> = path.split('/').collect();
        parts
            .windows(3)
            .any(|w| w[0] == "projects" && w[2] == "memory")
            .then_some(Kind::Memory)
    }
}

/// Whether a normalised path is a folder or inside it.
fn under(path: &str, folder: &str) -> bool {
    let rest = path.strip_prefix(folder);
    !folder.is_empty() && rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

fn slashed(text: &str) -> String {
    text.replace('\\', "/")
}

/// Whether a slashed path starts at a root or a drive.
fn absolute(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')
}

/// A slashed path with `.`, `..` and doubled or trailing `/` taken out, by its words alone.
fn normalise(path: &str) -> String {
    // `//` starts a share, or the form Windows resolves a path to.
    let root = ["//", "/"].into_iter().find(|r| path.starts_with(r));
    let root = root.unwrap_or("");
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if !root.is_empty() => {}
            part => parts.push(part),
        }
    }
    format!("{root}{}", parts.join("/"))
}

/// What Claude Code passes a `PreToolUse` hook.
#[derive(Deserialize)]
struct Payload {
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    cwd: String,
}

/// The decision on one call. `exists` says whether a path is a file, for a `Write`. A payload of
/// another shape, or a tool it does not know, passes: it cannot refuse what it cannot read.
pub fn decide(
    guard: &Guard,
    payload: &str,
    exists: impl Fn(&str) -> bool,
    resolve: impl Fn(&str) -> String,
) -> Decision {
    let Ok(p) = serde_json::from_str::<Payload>(payload) else {
        return Decision::Pass;
    };
    let path = p
        .tool_input
        .get("file_path")
        .and_then(Value::as_str)
        .map(|p| normalise(&slashed(p)));
    let path = path.as_deref();
    match (p.tool_name.as_str(), path) {
        ("Write", Some(path)) => match guard.at(path, &resolve) {
            None => Decision::Pass,
            Some(kind) if exists(path) => Decision::Counted(kind),
            Some(kind) => Decision::Deny(kind),
        },
        ("Edit", Some(path)) => guard
            .at(path, &resolve)
            .map_or(Decision::Pass, Decision::Counted),
        ("Bash", _) => match p.tool_input.get("command").and_then(Value::as_str) {
            Some(command) => shell::judge(guard, command, &p.cwd, &resolve)
                .map_or(Decision::Pass, Decision::Deny),
            None => Decision::Pass,
        },
        _ => Decision::Pass,
    }
}

const COUNTS: &str = "hand-edits.json";

/// Adds one to how many edits by hand passed into a folder of this kind: only the count, never
/// a path or a word. Two hooks at once can lose a count; nothing reads it for more than a rate.
pub fn count(data: &Path, kind: Kind) {
    let read = match std::fs::read(data.join(COUNTS)) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) => (e.kind() == ErrorKind::NotFound).then(Default::default),
    };
    // What cannot be read is left as it is, never started again from nothing.
    let Some(mut counts): Option<serde_json::Map<String, Value>> = read else {
        return;
    };
    let key = match kind {
        Kind::Memory => "memory",
        Kind::Vault => "vault",
    };
    let n = counts.get(key).and_then(Value::as_u64).unwrap_or(0) + 1;
    counts.insert(key.into(), n.into());
    if let Ok(bytes) = serde_json::to_vec(&counts) {
        let _ = write_atomic(data, Path::new(COUNTS), &bytes, Privacy::Private);
    }
}

/// The hook's answer for a refusal.
pub fn deny_json(kind: Kind) -> String {
    let reason = match kind {
        Kind::Memory => {
            "brain keeps this memory folder: write a memory with `brain memory add` (--type, --name, --title, --description, --folder, the words on standard input), which also puts its line in the right index. Do not write the file or an index by hand. brain has no command yet to remove or move these: leave them and tell the person."
        }
        Kind::Vault => {
            "brain keeps this vault: add a note with `brain add` or the capture tool, and change one with the correct tool. Do not write into it by hand. brain has no command yet to remove or move these: leave them and tell the person."
        }
    };
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
    .to_string()
}

/// Paths longer than this are taken as they are: no file system opens one, and following each of
/// its parts would run out of stack.
const LONGEST: usize = 4096;

/// `path` as the file system names it: the nearest folder that exists, with what is below it as
/// it was, so a folder reached through a link is the folder it is.
pub fn resolved(path: &str) -> String {
    if path.len() > LONGEST {
        return path.to_string();
    }
    setup::resolved(Path::new(path))
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests;
