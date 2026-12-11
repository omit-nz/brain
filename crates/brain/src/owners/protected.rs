//! The files an owner run may not change: what an agent loads as its instructions, settings and
//! tools, and what CI runs. This is the one place brain names them, and it never writes one: a run
//! that changes one has the change undone. The repo rule that no source names `CLAUDE.md` exempts
//! this file by name for that reason.

/// Protected wherever they stand in the tree; a name ending in `/` is a folder and all it holds.
#[expect(dead_code, reason = "the after-run check reads it from a later task")]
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
#[expect(dead_code, reason = "the after-run check reads it from a later task")]
pub const TOP: [&str; 1] = [".github/workflows/"];
