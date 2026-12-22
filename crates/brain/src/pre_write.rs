//! `brain hook pre-write`: a write by hand into the vault or a memory folder, refused before it
//! happens. A memory folder is `<root>/<project>/memory`, where the root is `projects` in a Claude
//! Code config folder directly in home (`~/.claude`, `~/.claude-<name>`) or the projects folder
//! brain follows. The vault and any more folders come from the config. There is no way to switch
//! it off: the config only names more folders and the paths inside them that stay open. What the
//! walk of the vault skips (dot files, dot and underscore folders) is open, but for the `.brain` and
//! `.brain-floor.toml` brain itself reads there.
//!
//! A new file is refused, and so is an edit of a memory index (`MEMORY.md`, or a name that starts
//! with `_`). Any other `Edit`, and a `Write` over a file that exists, pass: a correction is never
//! blocked until brain has a command for it. A shell command is read in `shell`, as a net for the
//! obvious writes, not a wall.

mod shell;

use std::path::Path;

use brain_note::{Layout, floor, mark};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::memory_trim::INDEX;
use crate::setup;

/// Where a protected path is, so the refusal fits it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Memory,
    Vault,
    /// A folder the config names.
    Folder,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Pass,
    Deny(Kind),
}

/// What is protected, each folder as text with `/` between its parts, under every name it has:
/// as written and as the file system names it.
pub struct Guard {
    home: Vec<String>,
    vault: Vec<String>,
    /// The projects folder brain follows.
    projects: Vec<String>,
    more: Vec<String>,
    except: Vec<String>,
}

impl Guard {
    /// A folder with no root, or named from `~`, is under home. An empty entry names nothing.
    pub fn new(
        home: &Path,
        vault: Option<&Path>,
        projects: Option<&Path>,
        more: &[impl AsRef<Path>],
        except: &[impl AsRef<Path>],
    ) -> Guard {
        let names = |p: &Path| {
            if p.as_os_str().is_empty() {
                return Vec::new();
            }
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
        let all = |ps: &[_]| ps.iter().flat_map(|p: &&Path| names(p)).collect();
        let more: Vec<&Path> = more.iter().map(AsRef::as_ref).collect();
        let except: Vec<&Path> = except.iter().map(AsRef::as_ref).collect();
        Guard {
            home: names(home),
            vault: vault.map(names).unwrap_or_default(),
            projects: projects.map(names).unwrap_or_default(),
            more: all(&more),
            except: all(&except),
        }
    }

    /// The kind of folder a written path is in, by its words and as the file system names it.
    /// A path that is open by either name is open.
    /// `..` after a link leaves the folder the link leads to, so a path with one is judged both by
    /// its words and as it stands.
    fn at(&self, given: &str, resolve: &dyn Fn(&str) -> String) -> Option<Kind> {
        let path = normalise(given);
        let as_it_stands = || self.led(&path, given, resolve);
        let kind = self.led(&path, &path, resolve);
        kind.or_else(|| given.contains("..").then(as_it_stands).flatten())
    }

    /// The kind for `path` and for where `to` leads.
    fn led(&self, path: &str, to: &str, resolve: &dyn Fn(&str) -> String) -> Option<Kind> {
        let real = absolute(to).then(|| normalise(&slashed(&resolve(to))));
        let names = || std::iter::once(path).chain(real.as_deref());
        if names().any(|p| self.except.iter().any(|f| below(p, f).is_some())) {
            return None;
        }
        // The file system's name for it, when that is in the vault, says whether brain keeps it.
        let in_vault = |p| self.vault.iter().find_map(|f| below(p, f));
        let open = names()
            .filter_map(in_vault)
            .next_back()
            .is_some_and(skipped);
        names().find_map(|p| self.kind_of(p, open))
    }

    /// `open` says the path is one the walk of the vault skips, so the vault does not keep it.
    fn kind_of(&self, path: &str, open: bool) -> Option<Kind> {
        let under = |folders: &[String]| folders.iter().any(|f| below(path, f).is_some());
        if !open && under(&self.vault) {
            return Some(Kind::Vault);
        }
        // What is below a projects root: `<project>/memory`, and anything inside it.
        let claude = self.home.iter().filter_map(|h| {
            let (config, rest) = below(path, h)?.split_once('/')?;
            let config = config == ".claude" || config.starts_with(".claude-");
            config.then_some(rest)?.strip_prefix("projects/")
        });
        let followed = self.projects.iter().filter_map(|p| below(path, p));
        let memory = claude.chain(followed).any(|rest| {
            let mut parts = rest.split('/');
            parts.next().is_some_and(|p| !p.is_empty()) && parts.next() == Some("memory")
        });
        if memory {
            return Some(Kind::Memory);
        }
        under(&self.more).then_some(Kind::Folder)
    }
}

/// What is below `folder` in `path`, when `path` is in it: empty for the folder itself.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(folder).filter(|_| !folder.is_empty())?;
    match rest {
        "" => Some(""),
        rest => rest.strip_prefix('/'),
    }
}

/// Whether the walk of the vault skips a path in it. A name that is no note's (`_ops`) is taken for
/// a folder: the walk reads no other file either. brain's own mark and floor files are kept where
/// the folder they are in is.
fn skipped(rel: &str) -> bool {
    let rel = Path::new(rel);
    if rel == Path::new(mark::MARK) || rel.file_name().is_some_and(|n| n == floor::FILE) {
        return Layout::default().leaves_out(rel.parent().unwrap_or(rel), true);
    }
    let folder = rel.extension().is_none_or(|e| e != "md");
    Layout::default().leaves_out(rel, folder)
}

/// Whether a path in a memory folder is one of its indexes: `MEMORY.md`, or a file brain moved
/// lines into (`_index_*`, `_brain_*`).
fn index(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name == INDEX || name.starts_with('_')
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

/// The decision on one call. `exists` says whether a path, as the payload gives it, is a file. A
/// payload of another shape, or a tool it does not know, passes: it cannot refuse what it cannot
/// read.
pub fn decide(
    guard: &Guard,
    payload: &str,
    exists: impl Fn(&str) -> bool,
    resolve: impl Fn(&str) -> String,
) -> Decision {
    let Ok(p) = serde_json::from_str::<Payload>(payload) else {
        return Decision::Pass;
    };
    let given = p.tool_input.get("file_path").and_then(Value::as_str);
    let judged = given.map(|g| {
        let path = normalise(&slashed(g));
        let kind = guard.at(&slashed(g), &resolve);
        (kind, kind == Some(Kind::Memory) && index(&path))
    });
    match (p.tool_name.as_str(), given, judged) {
        (_, _, Some((None, _))) => Decision::Pass,
        ("Write", Some(given), Some((Some(kind), index))) if index || !exists(given) => {
            Decision::Deny(kind)
        }
        ("Edit" | "MultiEdit", _, Some((Some(kind), true))) => Decision::Deny(kind),
        ("Bash", _, _) => match p.tool_input.get("command").and_then(Value::as_str) {
            Some(command) => shell::judge(guard, command, &p.cwd, &resolve)
                .map_or(Decision::Pass, Decision::Deny),
            None => Decision::Pass,
        },
        _ => Decision::Pass,
    }
}

/// The hook's answer for a refusal.
pub fn deny_json(kind: Kind) -> String {
    let reason = match kind {
        Kind::Memory => {
            "brain keeps this memory folder: do not write, edit, move or remove its files or its index by hand. Tell the person what you wanted to save."
        }
        Kind::Vault => {
            "brain keeps this vault: add a note with `brain add` or the capture tool, and change one with the correct tool. Do not write into it by hand. brain has no command yet to remove or move a note: leave it and tell the person."
        }
        Kind::Folder => {
            "brain keeps this folder: do not write, move or remove its files by hand. Tell the person what you wanted to save."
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
/// it was, so a folder reached through a link is the folder it is. A link to a file that is not
/// there yet is that file: a write through it makes it.
pub fn resolved(path: &str) -> String {
    if path.len() > LONGEST {
        return path.to_string();
    }
    let mut at = setup::resolved(Path::new(path));
    // As many as Linux follows, so a link to itself ends.
    for _ in 0..40 {
        let (Ok(to), Some(folder)) = (at.read_link(), at.parent()) else {
            break;
        };
        at = setup::resolved(&folder.join(to));
    }
    at.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
