//! The files an owner run may not change: what an agent loads as its instructions, settings and
//! tools, and what CI runs. This is the one place brain names them, and it never writes one: a run
//! that commits a change to one is blocked and none of its commits come back. The repo rule that
//! no source names `CLAUDE.md` exempts this file by name for that reason.

use std::path::{Component, Path};

/// Protected wherever they stand in the tree; a name ending in `/` is a folder and all it holds.
pub const ANY_DEPTH: [&str; 8] = [
    ".claude/",
    ".codex/",
    ".mcp.json",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
    "CONTEXT.md",
];

/// Protected at the repository's top only.
pub const TOP: [&str; 1] = [".github/workflows/"];

/// `name` folded as APFS compares names, so another case, a long s or a Kelvin sign matches.
pub fn fold(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether the path `name`, relative to a repository's top, is one a run may not change: a folder
/// of `TOP` or the hooks folder as a file or a folder, a name of `ANY_DEPTH` at any depth.
pub fn protected(name: &str, tracked_hooks: Option<&str>) -> bool {
    let name = fold(name);
    let name = name.trim_end_matches('/');
    ANY_DEPTH.iter().any(|p| {
        name.split('/')
            .any(|part| part == fold(p.trim_end_matches('/')))
    }) || TOP.iter().copied().chain(tracked_hooks).any(|p| {
        let p = fold(p.trim_end_matches('/'));
        name.strip_prefix(&p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// The folder below `top` that `core.hooksPath = set` names, as a plain relative path with a leading
/// `./` gone; `None` for a path that leaves `top` or is not a plain one.
pub fn hooks_folder(top: &Path, set: &str) -> Option<String> {
    top.join(set)
        .strip_prefix(top)
        .ok()
        .filter(|rel| rel.components().all(|c| matches!(c, Component::Normal(_))))
        .map(|rel| rel.to_string_lossy().into_owned())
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
            ".githooks",
        ] {
            assert!(protected(name, Some(".githooks")), "{name}");
        }
        for name in [
            "node_modules/",
            "notes.md",
            "a/.github/workflows/ci.yml",
            ".githooks-old/x",
            ".github/workflows-old",
            "MYCONTEXT.md",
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
        for set in ["../hooks", "/elsewhere/hooks", "a/../b"] {
            assert_eq!(hooks_folder(top, set), None, "{set}");
        }
    }
}
