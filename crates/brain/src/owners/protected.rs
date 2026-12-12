//! The files an owner run may not change: what an agent loads as its instructions, settings and
//! tools, and what CI runs. This is the one place brain names them, and it never writes one: a run
//! that commits a change to one is blocked and none of its commits come back. The repo rule that
//! no source names `CLAUDE.md` exempts this file by name for that reason.
//!
//! The rule that decides a name: a file belongs here when a tool reads it and either runs a command
//! on the person's machine from it, or takes it as what an agent is told to do. A name read from
//! any folder goes in `ANY_DEPTH`; one only read at the repository's top goes in `TOP`.

use std::path::{Component, Path};

/// Protected wherever they stand in the tree; a name ending in `/` is a folder and all it holds.
pub const ANY_DEPTH: [&str; 12] = [
    ".claude/",
    ".codex/",
    ".cursor/",
    ".cursorrules",
    ".envrc",
    ".mcp.json",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
    "CONTEXT.md",
    "GEMINI.md",
];

/// Protected at the repository's top only.
pub const TOP: [&str; 5] = [
    ".github/",
    ".devcontainer/",
    ".pre-commit-config.yaml",
    ".vscode/tasks.json",
    "lefthook.yml",
];

/// `name` folded as APFS compares names, so another case, a long s or a Kelvin sign matches.
pub fn fold(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether the path `name`, relative to a repository's top, is one a run may not change: a folder
/// of `TOP` or the hooks folder as a file or a folder (and the folder above one that ends in `_`,
/// where the hook scripts of husky stand), a name of `ANY_DEPTH` at any depth.
pub fn protected(name: &str, tracked_hooks: Option<&str>) -> bool {
    let name = fold(name);
    let name = name.trim_end_matches('/');
    ANY_DEPTH.iter().any(|p| {
        name.split('/')
            .any(|part| part == fold(p.trim_end_matches('/')))
    }) || top_names(tracked_hooks).any(|p| {
        let p = fold(p.trim_end_matches('/'));
        name.strip_prefix(&p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Whether `name` is a folder that holds a protected name of the top or the hooks folder: a link
/// there would make that name resolve elsewhere, past the check.
pub fn above_protected(name: &str, tracked_hooks: Option<&str>) -> bool {
    let name = fold(name);
    let name = name.trim_end_matches('/');
    top_names(tracked_hooks).any(|p| {
        fold(p.trim_end_matches('/'))
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The names `protected` reads from the top of the repository: `TOP`, the hooks folder, and the
/// folder above one that ends in `_`.
fn top_names(tracked_hooks: Option<&str>) -> impl Iterator<Item = &str> {
    TOP.iter()
        .copied()
        .chain(tracked_hooks)
        .chain(tracked_hooks.and_then(|h| h.strip_suffix("/_")))
}

/// The folder below `top` that `core.hooksPath = set` names, as git reads it: `.`, `..` and doubled
/// slashes gone. `None` for a path that leaves `top` or names `top` itself.
pub fn hooks_folder(top: &Path, set: &str) -> Option<String> {
    let joined = top.join(set);
    let mut parts = Vec::new();
    for c in joined.strip_prefix(top).ok()?.components() {
        match c {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| {
        parts
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_matches_any_depth_the_top_and_a_tracked_hooks_folder() {
        let upper = format!("{}settings.json", ANY_DEPTH[0].to_uppercase());
        let nested = format!("new/{}", ANY_DEPTH[1]);
        for name in [
            "CONTEXT.md",
            "a/b/AGENTS.md",
            &upper,
            &nested,
            "AGENT\u{17f}.md",
            ".github/workflows/ci.yml",
            ".githooks/pre-commit",
            ".github/workflows",
            ".GitHub/Workflows/",
            ".github/workflows-old",
            ".githooks",
            "GEMINI.md",
            "pkg/gemini.md",
            ".cursor/rules/a.mdc",
            "a/.cursorrules",
            "a/b/.envrc",
            ".pre-commit-config.yaml",
            "lefthook.yml",
            ".vscode/tasks.json",
            ".devcontainer/devcontainer.json",
        ] {
            assert!(protected(name, Some(".githooks")), "{name}");
        }
        for name in [
            "node_modules/",
            "notes.md",
            "a/.github/workflows/ci.yml",
            ".githooks-old/x",
            "MYCONTEXT.md",
            "a/lefthook.yml",
            ".vscode/settings.json",
            "a/.devcontainer/x",
        ] {
            assert!(!protected(name, Some(".githooks")), "{name}");
        }
    }

    #[test]
    fn a_hooks_path_is_a_plain_folder_below_the_top_with_a_leading_dot_slash_gone() {
        let top = Path::new("/repo");
        assert_eq!(hooks_folder(top, ".githooks").as_deref(), Some(".githooks"));
        assert_eq!(
            hooks_folder(top, "./.githooks").as_deref(),
            Some(".githooks")
        );
        for set in ["../hooks", "/elsewhere/hooks", "a/../../b", "a/..", "."] {
            assert_eq!(hooks_folder(top, set), None, "{set}");
        }
    }

    #[test]
    fn a_hooks_path_git_reads_as_one_folder_is_one_folder_here() {
        let top = Path::new("/repo");
        for set in [
            "a/./b",
            "a//b",
            "x/../a/b",
            "./a/b/",
            "a/b/../b",
            "/repo/a/b",
            "/repo/./a/b",
        ] {
            assert_eq!(hooks_folder(top, set).as_deref(), Some("a/b"), "{set}");
        }
        let hooks = hooks_folder(top, "a/./b");
        assert!(protected("a/b/pre-commit", hooks.as_deref()));
    }

    #[test]
    fn a_folder_holding_a_protected_name_of_the_top_is_above_it() {
        for (name, hooks) in [
            (".vscode", None),
            (".VSCode/", None),
            ("a", Some("a/b")),
            ("a/b", Some("a/b/c")),
        ] {
            assert!(above_protected(name, hooks), "{name}");
        }
        for (name, hooks) in [
            (".vscode/tasks.json", None),
            (".vs", None),
            ("docs", Some("a/b")),
            ("a/b", Some("a/b")),
            ("src", None),
        ] {
            assert!(!above_protected(name, hooks), "{name}");
        }
    }

    #[test]
    fn the_folder_above_a_husky_hooks_folder_and_all_of_dot_github_are_protected() {
        for name in [
            ".husky/pre-commit",
            ".husky/_/husky.sh",
            ".github/actions/x/action.yml",
            ".github/copilot-instructions.md",
        ] {
            assert!(protected(name, Some(".husky/_")), "{name}");
        }
        assert!(!protected(".husky/pre-commit", None));
        assert!(!protected("a/.github/actions/x", None));
    }
}
