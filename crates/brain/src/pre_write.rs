//! `brain hook pre-write`: a `Write` or an `Edit` by hand into the vault or a memory folder,
//! refused before it happens. A new file is refused, and so is any change to a memory index. A
//! change to another file that exists passes, so a correction is never blocked. It reads the path
//! of those two tools and nothing else: a write from a shell is not seen.
//!
//! A path is judged where it lands. A memory folder is one by its written name too, so one that is
//! a link to somewhere else is still kept. Not a reflex: nothing is recorded.

use std::path::{Component, Path, PathBuf};

use brain_note::norm::fold;
use brain_note::{Layout, floor, mark};
use serde::Deserialize;
use serde_json::json;

use crate::callers;
use crate::config::Config;
use crate::memory_trim::INDEX;
use crate::setup;

/// A longer path is taken by its words: no file system opens one, and looking for each of its
/// parts would outlast the hook.
const LONGEST: usize = 4096;

/// As many links as Linux follows, so a link to itself ends.
const LINKS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Memory,
    Vault,
}

#[derive(Deserialize)]
struct Payload {
    tool_name: String,
    tool_input: Input,
    #[serde(default)]
    cwd: PathBuf,
}

#[derive(Deserialize)]
struct Input {
    file_path: PathBuf,
}

/// The refusal of the call in `payload`, or none when it may go on. A payload of another shape
/// passes: what cannot be read is not refused.
pub fn say(home: &Path, config: Option<&Config>, payload: &str) -> anyhow::Result<Option<String>> {
    let Ok(call) = serde_json::from_str::<Payload>(payload) else {
        return Ok(None);
    };
    if !matches!(call.tool_name.as_str(), "Write" | "Edit") {
        return Ok(None);
    }
    let followed = config.and_then(|c| c.memory.projects.clone());
    let running = callers::claude_folder()?.join("projects");
    let kept = Kept::new(
        home,
        config.map(|c| c.vault.as_path()),
        &[followed.unwrap_or_default(), running],
    );
    let path = match call.tool_input.file_path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => call.cwd.join(&call.tool_input.file_path),
    };
    Ok(kept.refuses(&path).map(refusal))
}

/// The folders kept, each under both its names: as written, and as the file system names it.
struct Kept {
    home: Vec<PathBuf>,
    vault: Vec<PathBuf>,
    /// Folders that hold a folder for each project, besides those in `~/.claude` and its like.
    projects: Vec<PathBuf>,
}

impl Kept {
    fn new(home: &Path, vault: Option<&Path>, projects: &[PathBuf]) -> Kept {
        // An empty path would hold every other.
        let names = |p: &Path| match p.as_os_str().is_empty() {
            true => Vec::new(),
            false => vec![words(p), lands(p)],
        };
        Kept {
            home: names(home),
            vault: vault.map(names).unwrap_or_default(),
            projects: projects.iter().flat_map(|p| names(p)).collect(),
        }
    }

    /// Why a write to `path` is refused, if it is. `..` after a link can be read by the words or by
    /// where the link leads, and brain cannot tell which the tool does, so each is judged.
    fn refuses(&self, path: &Path) -> Option<Kind> {
        let written = words(path);
        let landed = [lands(&written), lands(path)];
        let new = |p: &Path| !p.is_file();
        let memory = |p: &PathBuf| self.memory(p).is_some_and(|index| index || new(p));
        if landed.iter().chain([&written]).any(memory) {
            return Some(Kind::Memory);
        }
        let vault = |p: &PathBuf| self.in_vault(p) && new(p);
        landed.iter().any(vault).then_some(Kind::Vault)
    }

    /// Whether `path` is an index, when it is in a memory folder: `<projects>/<project>/memory`.
    fn memory(&self, path: &Path) -> Option<bool> {
        let in_home = self.home.iter().filter_map(|h| {
            let mut parts = path.strip_prefix(h).ok()?.components();
            let config = fold(&parts.next()?.as_os_str().to_string_lossy());
            let config = config == ".claude" || config.starts_with(".claude-");
            (config && is(parts.next()?, "projects")).then_some(parts.as_path())
        });
        let elsewhere = self.projects.iter();
        let elsewhere = elsewhere.filter_map(|p| path.strip_prefix(p).ok());
        let kept = in_home.chain(elsewhere).any(|rest| {
            let mut parts = rest.components().skip(1);
            parts.next().is_some_and(|p| is(p, "memory")) && parts.next().is_some()
        });
        let name = fold(&path.file_name()?.to_string_lossy());
        // `_index_*`, and the `_brain_*` files the trim moves lines into.
        kept.then(|| name == fold(INDEX) || name.starts_with('_'))
    }

    /// Whether brain reads the file at `path` in the vault: what its walk does not leave out, and
    /// the two dot files of its own.
    fn in_vault(&self, path: &Path) -> bool {
        self.vault.iter().any(|v| {
            let Ok(rel) = path.strip_prefix(v) else {
                return false;
            };
            let Some(name) = rel.file_name() else {
                return false;
            };
            let name = fold(&name.to_string_lossy());
            let own = name == floor::FILE || (name == mark::MARK && rel.components().count() == 1);
            // One of brain's own is left out only for a folder it is in.
            let asked = match own {
                true => rel.with_file_name("a"),
                false => rel.to_path_buf(),
            };
            !Layout::default().leaves_out(&asked)
        })
    }
}

/// Whether a part of a path is `name`, in any case.
fn is(part: Component, name: &str) -> bool {
    fold(&part.as_os_str().to_string_lossy()) == name
}

/// `path` with its `.` and `..` taken out by its words alone.
fn words(path: &Path) -> PathBuf {
    let mut at = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            // `pop` leaves a root where it is.
            Component::ParentDir => _ = at.pop(),
            part => at.push(part),
        }
    }
    at
}

/// `path` where the file system puts it: links followed, one to a file that is not there yet too,
/// since a write through it makes that file. What is not there keeps its words.
fn lands(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..=LINKS {
        if at.as_os_str().len() > LONGEST {
            break;
        }
        at = setup::resolved(&at);
        let (Ok(to), Some(folder)) = (at.read_link(), at.parent()) else {
            break;
        };
        at = folder.join(to);
    }
    words(&at)
}

/// The hook's answer for a refusal.
fn refusal(kind: Kind) -> String {
    let reason = match kind {
        Kind::Memory => {
            "brain keeps this memory folder: do not add a file to it or change its index by hand. Tell the person what you wanted to save."
        }
        Kind::Vault => {
            "brain keeps this notes folder: do not add a file to it by hand. Add a note with the capture tool or `brain add`."
        }
    };
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
    .to_string()
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    /// A made home folder, as the file system names it.
    fn home() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        (dir, home)
    }

    fn kept(home: &Path) -> Kept {
        Kept::new(home, Some(&home.join("notes")), &[home.join("cc/projects")])
    }

    /// Each of `paths` under `home` is judged as `kind`.
    fn all(home: &Path, kind: Option<Kind>, paths: &[&str]) {
        let kept = kept(home);
        for path in paths {
            assert_eq!(kept.refuses(&home.join(path)), kind, "{path}");
        }
    }

    fn made(home: &Path, path: &str) {
        write_atomic(home, Path::new(path), b"words", Privacy::Normal).unwrap();
    }

    #[test]
    fn a_memory_folder_is_only_one_of_claude_codes_own_places() {
        let (_dir, home) = home();
        let refused = [
            ".claude/projects/p/memory/x.md",
            ".claude/projects/p/memory/sub/x.md",
            ".claude-alt/projects/p/memory/x.md",
            "cc/projects/p/memory/x.md",
        ];
        all(&home, Some(Kind::Memory), &refused);
        let passed = [
            "dev/projects/foo/memory/cache.rs",
            "subprojects/app/memory/pool.rs",
            ".claude/projects/p/other/x.md",
            ".claude/plugins/p/memory/x.md",
            ".claude/projects/a/b/memory/x.md",
            ".claudette/projects/p/memory/x.md",
            "dev/.claude/projects/p/memory/x.md",
            "cc/projects-old/p/memory/x.md",
        ];
        all(&home, None, &passed);
    }

    #[test]
    fn a_file_that_exists_can_be_changed_and_a_memory_index_cannot() {
        let (_dir, home) = home();
        let memory = ".claude/projects/p/memory";
        for name in ["x.md", "MEMORY.md", "_index_user.md", "_brain_project.md"] {
            made(&home, &format!("{memory}/{name}"));
        }
        // In the vault these names are no index.
        made(&home, "notes/MEMORY.md");
        made(&home, "notes/_index_user.md");
        let passed = [
            ".claude/projects/p/memory/x.md",
            "notes/MEMORY.md",
            "notes/_index_user.md",
        ];
        all(&home, None, &passed);
        let refused = ["MEMORY.md", "_index_user.md", "_brain_project.md"];
        for name in refused {
            all(&home, Some(Kind::Memory), &[&format!("{memory}/{name}")]);
        }
    }

    #[test]
    fn what_the_walk_of_the_vault_leaves_out_is_open() {
        let (_dir, home) = home();
        let refused = [
            "notes/a.md",
            "notes/x/a.md",
            "notes/_a.md",
            "notes/a.pdf",
            "notes/_list.txt",
        ];
        all(&home, Some(Kind::Vault), &refused);
        let passed = [
            "notes/_ops/a.md",
            "notes/x/_drafts/a.md",
            "notes/_archive/a.md",
            "notes/.obsidian/app.json",
            "notes/.gitignore",
            "notes/x/.a.md",
            "notes backup/a.md",
            "shop/a.md",
        ];
        all(&home, None, &passed);
    }

    #[test]
    fn a_dot_file_brain_keeps_in_the_vault_is_refused_where_brain_reads_it() {
        let (_dir, home) = home();
        let refused = [
            "notes/.brain",
            "notes/.brain-floor.toml",
            "notes/x/.brain-floor.toml",
        ];
        all(&home, Some(Kind::Vault), &refused);
        let passed = ["notes/x/.brain", "notes/_ops/.brain-floor.toml"];
        all(&home, None, &passed);
    }

    #[test]
    fn a_name_brain_keeps_is_that_name_in_any_case() {
        let (_dir, home) = home();
        let vault = ["notes/.BRAIN", "notes/x/.Brain-Floor.toml"];
        all(&home, Some(Kind::Vault), &vault);
        made(&home, ".claude/projects/p/memory/memory.md");
        let memory = [
            ".claude/projects/p/memory/memory.md",
            ".Claude/Projects/p/Memory/x.md",
        ];
        all(&home, Some(Kind::Memory), &memory);
    }

    #[test]
    fn a_memory_folder_in_the_vault_is_a_memory_folder() {
        let (_dir, home) = home();
        made(&home, ".claude/projects/p/memory/MEMORY.md");
        made(&home, "cc/projects/p/memory/MEMORY.md");
        let kept = Kept::new(&home, Some(&home), &[home.join("cc/projects")]);
        for folder in [".claude/projects", "cc/projects"] {
            for name in ["MEMORY.md", "x.md"] {
                let path = home.join(folder).join("p/memory").join(name);
                assert_eq!(kept.refuses(&path), Some(Kind::Memory), "{path:?}");
            }
        }
        assert_eq!(kept.refuses(&home.join("a.md")), Some(Kind::Vault));
    }

    #[test]
    fn a_folder_with_no_name_keeps_nothing() {
        let (_dir, home) = home();
        let kept = Kept::new(&home, Some(Path::new("")), &[PathBuf::new()]);
        // From the root: the made home is in a dot folder, which would pass by itself.
        let root = home.ancestors().last().unwrap();
        for path in ["shop/a.md", "memory/x.md"] {
            assert_eq!(kept.refuses(&root.join(path)), None, "{path}");
        }
    }

    #[test]
    fn two_dots_are_taken_out_and_stop_at_the_root() {
        let (_dir, home) = home();
        let refused = ["notes/new/../a.md", "shop/new/../../notes/./a.md"];
        all(&home, Some(Kind::Vault), &refused);
        let passed = [
            "notes/new/../../a.md",
            ".claude/projects/p/memory/new/../../x.md",
        ];
        all(&home, None, &passed);
        let root = home.ancestors().last().unwrap();
        assert_eq!(words(&root.join("../../a/./b/../c")), root.join("a/c"));
    }

    #[test]
    fn a_path_too_long_to_open_is_taken_by_its_words() {
        let (_dir, home) = home();
        let long = "a/".repeat(100_000);
        all(&home, Some(Kind::Vault), &[&format!("notes/{long}b.md")]);
        all(&home, None, &[&format!("shop/{long}b.md")]);
    }

    #[test]
    fn the_refusal_names_only_what_exists() {
        let memory = refusal(Kind::Memory);
        assert!(memory.contains("Tell the person what you wanted to save"));
        assert!(!memory.contains('`'), "{memory}");
        let vault = refusal(Kind::Vault);
        assert!(vault.contains("the capture tool"), "{vault}");
        let mut commands = vault.split("`brain ").skip(1).peekable();
        assert!(commands.peek().is_some(), "{vault}");
        for command in commands {
            let name = command.split([' ', '`']).next().unwrap();
            assert!(crate::cli::is_command(name), "no command `{name}`");
        }
    }
}
