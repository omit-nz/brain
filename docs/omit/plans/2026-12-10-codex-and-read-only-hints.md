# Codex, and read only hints for ChatGPT: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `brain connect codex` registers the installed brain with Codex, and the five tools that change nothing a person can read back say so, so ChatGPT does not ask before each search.

**Architecture:** `connect.rs` already registers brain with Claude Code by running that tool's own command; the remove then add pair moves into one function both tools call, and Codex gets it without the plugin and hooks. The hints are an `annotations(...)` list on five `#[tool]` attributes in `mcp.rs`, pinned by the test that already pins the tool list.

**Tech Stack:** Rust, the `brain` crate, `rmcp` 3.11.0 (`Cargo.lock:2630`), `cargo nextest` through `scripts/test.sh`.

**Spec:** `docs/omit/specs/2026-12-10-other-ai-tools-design.md`, Parts 2 and 3. Part 1 has its own plan (`docs/omit/plans/2026-12-10-left-out-memory.md`) and ships first; the two plans both change `crates/brain/src/cli.rs` and `ARCHITECTURE.md`, in different places, so this branch is rebased on Part 1 once that merges.

## Global Constraints

- brain edits no file of Codex's (spec, Part 2, its third sentence).
  Guard: test: `connect_codex_writes_no_file`. Task 1.
- "A missing `codex` program is said plainly." (spec:83)
  Guard: test: `connect_names_codex_when_it_is_missing`. Task 1.
- "The remove's result is ignored, as it is for Claude Code (`connect.rs:36-42`), so a first connect with nothing to remove goes through." (spec:83)
  Guard: test: `connect_codex_carries_on_when_nothing_was_connected_before`. Task 1.
- "New door names for counts." (spec:51) is a non-goal: Codex comes in as `other`.
  Guard: test: `connect_registers_the_installed_brain_for_codex` asserts the words `mcp --door other`. Task 1.
- "Every other tool stays a write, so ChatGPT asks before a capture, a correction or a post." (spec:89)
  Guard: test: `the_server_lists_the_twenty_one_tools` asserts that the tools carrying the hint are exactly the five and that no other tool has an `annotations` key. Task 2.
- "Each of the five also carries `destructiveHint: false` and `openWorldHint: false`." (spec:89)
  Guard: the same test reads both fields on each of the five. Task 2.
- No dash (U+2013, U+2014) or emoji in sources or docs, and no help text holds the word "team". Guard: the existing `brain-repo-rules` test and test: `no_help_or_tool_speaks_of_a_team`.

Codebase care:
- Architecture doc: `ARCHITECTURE.md`. It says nothing of `connect` or of the tool list today, so both sentences go in the `brain` crate's bullet (line 15): how a tool is connected (Task 1) and which tools are read only and by what rule (Task 2).
- Patterns: a tool's own program is run by bare name and found on `PATH` (`Command::new("claude")`, `crates/brain/src/connect.rs:38`); the installed brain is found by `installed(dirs)` (`connect.rs:17-26`), never on `PATH`; a name is one word, `--as=<name>` (`connect.rs:47-48`). Tests stub the tool as a shell script alone on `PATH` (`crates/brain/tests/it/connect.rs:21-44`) and read the `calls` file it writes.
- Invariants:
  - A name is checked before any program runs (`connect.rs:31-33`). Prevents a bad name reaching a tool's config. Binds: T1.
  - brain writes no file of the tool it connects to. Prevents a config brain cannot undo. Binds: T1.
  - A tool is read only when, after it runs, no note, post, share, setting or mark that the person, another session or a later call can read back is different (spec, Part 3). The one record a search makes that a person can read is its own question in the gap list when no note answered it (`crates/brain/src/usage.rs:111-120`, shown by `brain gaps`); the spec names it and says why a search is still read only. Prevents a write that ChatGPT runs unasked. Binds: T2.
  - `no_model_endpoint_in_sources` (`crates/brain-repo-rules/tests/source.rs:834`) refuses a source that names the `claude` program together with a print flag. Binds: T1: `connect.rs` gains no such flag, and `codex` is run with `mcp` words only.
- Registry classes: the executor runs `omit-run standards .` and reads `CODING_STANDARDS.md` before Task 1.
- Docs that move: `ARCHITECTURE.md`; `docs/install.md` line 22, which says twenty tools where there are twenty one (Task 2 corrects the count and its list). The page that tells a person how to connect Codex and ChatGPT (named other-tools in the spec) is the third pull request, written after the proof, so no page names `brain connect codex` here; the test that reads the docs for commands (`cli.rs:2310`) checks commands, not their values, and passes without it.

## Review Focus

- `brain connect codex --index <folder>`. An index is what a Claude Code session starts with, and Codex has no such hook. Expected: refused before any program runs, with words that say so. Pinned in Task 1 (`connect_codex_refuses_an_index`).
- A name with a space, or one starting with a dash, given to `--as`. Expected: one word `--as=<name>` after `--door other`. Pinned in Task 1 (`connect_codex_as_registers_the_name`).
- `codex mcp add` failing. Expected: non-zero, no "can now search" line, and a message that brain is not connected to Codex. Pinned in Task 1 (`connect_codex_fails_when_codex_add_fails`).
- Someone later marks a writing tool read only. Expected: a test fails. Pinned in Task 2 (`a_read_only_tool_changes_nothing_a_person_reads`).
- A client that ignores annotations. Expected: nothing changes for it; the tool list, names and schemas are as before. Pinned in Task 2 (the existing assertions of `the_server_lists_the_twenty_one_tools` stay).

## Second executor

none

## Not Built

- Hooks for Codex: "Hooks for Codex (context at a session's start, the advice to search first)." is a non-goal (spec:50).
- The other-tools page of the spec and any README line: the third pull request, after the proof (spec, My calls).
- A hint on `room_read` and `tutorial`: both change what a later call is shown (spec, Part 3).
- `idempotentHint` and a tool `title`: the spec asks for three hints and no more.
- Connecting ChatGPT by a brain command: the connection is OpenAI's tunnel around `brain mcp --door other`, and brain gains nothing for it (spec, Part 3).

## Live check

- [the Saturday proof, before the final review: the lane that holds this plan] With the Codex CLI installed, `codex mcp add --help` and `codex mcp remove --help` take the words Task 1 sends (`mcp remove brain`; `mcp add brain -- <command and its words>`). If they differ, Task 1's words follow the installed CLI and its tests move with them. The CLI is not on the executor's machine before then, so Task 1 is written against OpenAI's page (Library contract).
- [the Saturday proof: the same lane] `brain connect codex` against a brain built from the branch under a scratch `BRAIN_HOME`: Codex lists brain, a question is answered from a named note, and the time from Codex starting brain to its first reply is under Codex's 10 second limit.
- [the Saturday proof: the same lane] The tunnel half of the spec's proof: OpenAI's `tunnel-client` starts the same scratch brain and holds its connection, as far as the maintainer's own OpenAI login allows; if the login cannot make a tunnel, that is written down as found.
- [after merge: the maintainer, at the first client's setup] In ChatGPT a search runs with no approval prompt and a capture asks first.

## Handoffs

- chief of staff (chief-inbox): the pull request number and its head-pinned label line.

## Library contract

Codex, from OpenAI's page as read on 10 Dec 2026 (learn.chatgpt.com/docs/extend/mcp) and from the open source CLI (github.com/openai/codex, codex-rs/cli/src/mcp_cmd.rs, read by this plan's reviewer on 10 Dec 2026). The CLI is not installed on the executor's machine, so the first Live check item confirms the installed version agrees:

| question | answer | where read |
|---|---|---|
| How is a local server added? | `codex mcp add <name> -- <command> [words]`, written to `~/.codex/config.toml` by Codex itself | OpenAI's page |
| How is one removed? | `codex mcp remove <name>` | OpenAI's page |
| What does remove do when the name is not there? | prints that no server of that name was found and exits 0; brain ignores its result either way | mcp_cmd.rs, `run_remove` |
| What shape does add take? | `codex mcp add [OPTIONS] <NAME> (--url <URL> or -- <COMMAND>...)`, the command a trailing list | mcp_cmd.rs, the add arguments |
| How long may a server take to start? | 10 seconds, and 60 a call | OpenAI's page |

rmcp 3.11.0, from its source:

| question | answer | library file:line |
|---|---|---|
| How does a tool take hints? | `#[tool(description = "...", annotations(read_only_hint = true, destructive_hint = false, open_world_hint = false))]` | rmcp-macros-3.11.0, src/tool.rs:55-76 and 145-181 |
| What do they serialise to? | `"annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false}` on the tool; a key left out is not sent | rmcp-3.11.0, src/model/tool.rs:50-92 |
| What does a tool with no `annotations(...)` send? | no `annotations` key | rmcp-3.11.0, src/model/tool.rs:31-33 |

---

### Task 1: `brain connect codex`

**Files:**
- Modify: `crates/brain/src/cli.rs` (`ConnectTool`, 544-548; the dispatch arm, 730-734)
- Modify: `crates/brain/src/connect.rs` (`claude_code`, 30-61)
- Modify: `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/connect.rs`

**Interfaces:**
- Produces: `ConnectTool::Codex`, doc comment "Codex, through `codex mcp add`.", value `codex`. `pub fn codex(dirs: &Dirs, name: Option<&str>, indexes: &[PathBuf]) -> anyhow::Result<()>` in `crate::connect`. One private function in `connect.rs` that both `claude_code` and `codex` call for the remove then add pair, so the order (remove with its result ignored and its output dropped, then add with its result checked) is written once; it takes the program, the words that follow both `mcp remove` and `mcp add` before the name (`--scope user` for Claude Code, none for Codex), the installed brain, the door word and the name, and returns the add's result (the error of a program that could not start, or its exit status) with no words of its own, so each caller keeps its own messages and the existing tests that pin Claude Code's (`tests/it/connect.rs:338`, `363`) pass unchanged.
- `codex` does, in order: check the name (`room::check_name`); refuse a non-empty `indexes` with "an index is what a Claude Code session starts with; Codex has none"; `installed(dirs)`; `codex mcp remove brain`; `codex mcp add brain -- <exe> mcp --door other [--as=<name>]`; print "Codex can now search your brain; start a new session." A `codex` that cannot be started: "running codex; is Codex installed and on your PATH?". A failed add: "codex mcp add failed (<status>); brain is not connected to Codex now, so run brain connect codex again". It writes no plugin and connects no hook.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/connect.rs`, each the twin of the Claude Code test named, with a stub `codex` made the way `stub_claude` and `claude_failing_on` make theirs. The two stub helpers and the `connect` helper (lines 36, 315 and 46) take the program's or the tool's name, and the existing call sites pass `claude` and `claude-code`:
  - `connect_registers_the_installed_brain_for_codex` (twin of line 55): the `calls` lines are exactly `mcp remove brain` and `mcp add brain -- <exe> mcp --door other`, in that order and no others; stdout is exactly the success line.
  - `connect_codex_as_registers_the_name` (twin of 408 and 496): with `--as "chief of staff"` the add's last word is `--as=chief of staff`; with `--as=-chief` it is `--as=-chief`.
  - `connect_codex_fails_when_codex_add_fails` (twin of 328): not success, stdout lacks "can now search", stderr holds "brain is not connected to Codex".
  - `connect_codex_carries_on_when_nothing_was_connected_before` (twin of 341): the stub's remove exits 1 and connect succeeds.
  - `connect_names_codex_when_it_is_missing` (twin of 355): an empty `PATH` folder; stderr holds "is Codex installed".
  - `connect_codex_refuses_without_an_install` (twin of 237): no installed brain; not success and the `calls` file is never made.
  - `connect_codex_refuses_a_bad_name_before_running_codex` (twin of 449).
  - `connect_codex_refuses_an_index`: `--index <a real folder>`; not success, stderr holds "Codex has none", `calls` is never made and the config holds no index.
  - `connect_codex_writes_no_file` (twin of 252): the stub's `HOME` stays empty, and `<data>/claude-plugin` is not made.
- [ ] **Step 2: Run** `scripts/test.sh -p brain connect_codex connect_registers_the_installed_brain_for_codex connect_names_codex`. Expected: FAIL, `codex` is not a value `connect` takes.
- [ ] **Step 3: Implement** as Interfaces says. `ARCHITECTURE.md`: where it says how brain registers with Claude Code, one sentence that Codex is registered the same way, by its own command, with no plugin or hook, as door `other`.
- [ ] **Step 4: Run** `scripts/test.sh -p brain connect`. Expected: PASS, every existing connect test included, their `calls` lines unchanged.
- [ ] **Step 5: Commit** `feat: brain connect codex registers the installed brain with Codex`.

### Task 2: Five tools say they are read only

**Files:**
- Modify: `crates/brain/src/mcp.rs` (the `#[tool(` lines of `search_my_brain` 899, `search_company` 912, `due` 1060, `setup` 1389, `room_list` 1473)
- Modify: `docs/install.md` (line 22), `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/mcp.rs` (`the_server_lists_the_twenty_one_tools`, 208-258, and one new test)

**Interfaces:**
- Produces: on those five and no other, `annotations(read_only_hint = true, destructive_hint = false, open_world_hint = false)` beside `description`. `setup` is among them because it takes no argument at all (`SetupArgs {}`, `mcp.rs:807-808`; the closure ignores what is sent, `mcp.rs:1391`), which is the condition the spec set for it (spec:89).

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/mcp.rs`:
  - In `the_server_lists_the_twenty_one_tools`: the sorted names of the tools whose `annotations.readOnlyHint` is `true` equal `["due", "room_list", "search_company", "search_my_brain", "setup"]`; each of those has `annotations.destructiveHint == false` and `annotations.openWorldHint == false`; every other tool has no `annotations` key.
  - `a_read_only_tool_changes_nothing_a_person_reads`: a home with notes, a room with a post and a shared folder. For every tool `tools/list` marks read only, the test holds one call in a table and fails with "<name> is marked read only and has no call here" for a tool it does not know, as `no_tool_can_flood_a_session` does (line 1815). It reuses the file's `each_tool` and `snapshot` helpers (lines 1860 and 1888), not a second table. One of the calls is a search no note answers, and one reader is named in the room's post, so the writes the rule is about would happen. Before and after the calls, the path and bytes of every file under the vault and under the home's data folder are the same, but for the stores the rule excepts by name: `activity.db`, `traces.db`, the index and the sessions store, with their `-wal` and `-shm` files. Within `activity.db` the test reads the `shown` table and asserts it has no new row, since that table is what `room_read` marks. It passes once the hints are on; the input that turns it red is a hint on `room_read` (a `shown` row), on `tutorial` (`setup.json` changes) or on any tool that writes a note.
- [ ] **Step 2: Run** `scripts/test.sh -p brain the_server_lists a_read_only_tool`. Expected: the first FAILs (no tool carries the hint); the second passes over an empty set and is the guard from Step 3 on.
- [ ] **Step 3: Implement** the five attributes. `docs/install.md` line 22: the count and its list match the twenty one tools. `ARCHITECTURE.md`: one sentence giving the read only rule and naming the five.
- [ ] **Step 4: Run** `scripts/test.sh -p brain mcp`, then `scripts/test.sh`, then `cargo clippy --workspace --all-targets -- -D warnings`. Expected: PASS whole, clippy clean.
- [ ] **Step 5: Commit** `feat: five tools that change nothing a person reads carry the read only hint`.

### Task 3: The live check with the installed tools

**Files:**
- Modify: `crates/brain/src/connect.rs` and `crates/brain/tests/it/connect.rs`, only if the installed Codex CLI's words differ from Task 1's.

- [ ] **Step 1: Run** the first three Live check items once the Codex CLI and `tunnel-client` are installed for the proof, which the maintainer allowed on 10 Dec. If neither is installed by the final review, stop and say so in chief-inbox; do not install anything else and do not skip the items. Record each as `Live check: <item>: <what was seen>`, with the Codex version and the measured time.
- [ ] **Step 2:** If the CLI's words differ, change Task 1's words and tests to match, run `scripts/test.sh -p brain connect`, and commit `fix: brain connect codex sends the words the Codex CLI takes`.
