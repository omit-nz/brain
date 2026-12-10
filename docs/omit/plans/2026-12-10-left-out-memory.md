# A left out folder leaves out its memory: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A folder given to `brain transcripts skip` gives brain no auto-memory, and the copies it already gave are archived at the next pass.

**Architecture:** The list of left out folders stays where it is, in the sessions store. One name rule beside `under` says whether a Claude Code project folder belongs to a left out folder. `memory::sources`, the one function both memory readers call, takes the list and passes those projects over; the follow pass hands the same projects to the one archive gate as due at once.

**Tech Stack:** Rust, the `brain` and `brain-index` crates, `cargo nextest` through `scripts/test.sh`.

**Spec:** `docs/omit/specs/2026-12-10-other-ai-tools-design.md`, Part 1 only. Parts 2 and 3 get their own plan.

## Global Constraints

- "A second list of left out folders." is an anti-goal (spec, Anti-goals). No new config key, table or file holds folders.
  Guard: test: `a_left_out_folder_gives_no_memory` skips with `brain transcripts skip` alone and asserts on memory; it cannot pass if memory reads another list. Task 2.
- Both readers leave out alike: the follow pass and `brain import`.
  Guard: test: `a_left_out_folder_gives_no_memory` and test: `an_import_leaves_out_a_left_out_folder`. Task 2.
- Fail closed: a sessions store that is there and cannot be read copies nothing and fails the pass; no store is an empty list and creates none.
  Guard: test: `an_unreadable_skip_list_copies_nothing` and test: `no_sessions_store_leaves_nothing_out_and_makes_none`. Task 2.
- brain deletes no note: copies are archived through `archive_due`, never removed.
  Guard: test: `skipping_a_folder_archives_the_memory_it_gave` asserts the file is in the archive. Task 3.
- No dash (U+2013, U+2014) or emoji in sources or docs. Guard: the existing `brain-repo-rules` test over `src` and `docs`.

Codebase care:
- Architecture doc: `ARCHITECTURE.md` (the paragraphs on `brain memory follow` and on past sessions move with this change, Task 4).
- Patterns: the memory walk reports what it passes over through `skipped.push((format!("memory/{name}"), Skip::Link))` (`crates/brain/src/import/memory.rs`); a left out project is reported the same way with a new reason. Session stores open through `crate::sessions::open` and `Sessions::open_existing` (`crates/brain-index/src/sessions.rs:164-175`); no new opener.
- Invariants:
  - One archive gate. Prevents a second path that moves copies without a record. Binds: T3.
  - A copy the person edited is never archived (`entry.copy.accepts`). Prevents losing their words. Binds: T3.
  - A project not read this pass has nothing gone (`Look.unread`). Prevents archiving on a read error. Binds: T3: a left out project is due by its own reason and is never put in `unread`.
  - Layers: `brain-note` below `brain-index` below `brain`. Prevents an upward dependency. Binds: T1 (the rule lives in `brain-index`, the reason in `brain-note`).
- Registry classes: none read beyond the repo's `CODING_STANDARDS.md`; the executor reads it before Task 1.
- Docs that move: `docs/sessions.md`, `docs/memory.md`, `ARCHITECTURE.md`, the `skip` help text and setup's leave out question.

## Review Focus

- A folder whose name holds a dash: `/work/kiln` skipped also leaves out `/work/kiln-shed`. Expected: it is left out and the pass names it with the folder that did it. Pinned in Task 1 (`a_dashed_sibling_is_left_out_too`) and Task 2 (the reason text).
- Skipping the only project that has copies. Expected: its copies are archived, the pass does not bail with "holds no memory file". Pinned in Task 3.
- A copy the person edited, in a project then left out. Expected: kept and no longer followed, as for a gone source. Pinned in Task 3 (`an_edited_copy_survives_its_folder_being_left_out`).
- Unskip. Expected: the archived copy returns at the next pass. Pinned in Task 3 (`an_unskipped_folder_gives_its_memory_again`).
- A skip typed through a link or another spelling. Expected: left out, since every stored spelling is tried. Pinned in Task 2 (the test skips through a symlink, as `a_left_out_project_is_not_read` does).

## Second executor

none

## Not Built

- Deleting archived copies for good: brain archives and the person removes (spec, Part 1, "Copies already made").
- A status command listing left out projects: the pass report carries it (spec, Part 1, "Which project").
- Parts 2 and 3 of the spec: their own plan.

## Live check

- [after merge: Robin] On the Mac with the release installed: `brain memory run` after `brain transcripts skip` of a scratch folder that has a project with one memory names that project as left out, and `brain search` for the memory's marker word finds nothing.

## Handoffs

- chief of staff (chief-inbox): the pull request number and its head-pinned label line.

## Library contract

none

---

### Task 1: The name rule

**Files:**
- Modify: `crates/brain-index/src/sessions.rs` (beside `under`, line 640)
- Modify: `crates/brain-note/src/vault.rs` (the `Skip` enum, line 16)
- Test: `crates/brain-index/tests/it/sessions.rs`

**Interfaces:**
- Produces: `pub fn project_under(project: &str, folder: &Path) -> bool` in `brain_index::sessions`; `Skip::LeftOut(PathBuf)` in `brain_note`, holding the folder that left the project out.

- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/sessions.rs`:

```rust
#[test]
fn a_project_is_named_for_its_folder() {
    let f = Path::new("/work/kiln");
    assert!(project_under("-work-kiln", f));
    assert!(project_under("-work-kiln--claude-worktrees-a", f));
    assert!(!project_under("-work-kil", f));
    assert!(!project_under("-work-kilns", f));
    assert!(!project_under("", f));
}

#[test]
fn a_dashed_sibling_is_left_out_too() {
    // The name cannot tell `/` from `-`, and the wide reading is the safe one.
    assert!(project_under("-work-kiln-shed", Path::new("/work/kiln")));
}

#[test]
fn a_folder_with_dots_and_spaces_names_its_project() {
    assert!(project_under("-Users-a-b-my-notes-v2", Path::new("/Users/a.b/my notes/v2")));
}
```

- [ ] **Step 2: Run** `scripts/test.sh -p brain-index a_project_is_named a_dashed_sibling a_folder_with_dots`. Expected: does not compile, `project_under` not found.
- [ ] **Step 3: Implement `project_under`**: the folder's path as a string with every character that is not an ASCII letter or digit turned into `-`; true when `project` equals it or starts with it followed by `-`. An empty folder form is false. Add `Skip::LeftOut(PathBuf)` and its words wherever `Skip` is turned into text (follow the compiler): "left out with <folder>".
- [ ] **Step 4: Run** the same command, then `scripts/test.sh -p brain-index -p brain-note`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: a project folder's name says whether its folder is left out`.

### Task 2: Both memory readers pass over a left out project

**Files:**
- Modify: `crates/brain/src/sessions/mod.rs` (a reader beside `open`, line 115)
- Modify: `crates/brain/src/import/memory.rs` (`sources`, line 26)
- Modify: `crates/brain/src/import/follow.rs` (the call at line 105)
- Modify: `crates/brain/src/import/mod.rs` (the call at line 433 and its callers, for the list)
- Test: `crates/brain/tests/it/follow.rs`

**Interfaces:**
- Consumes: `project_under`, `Skip::LeftOut`, `Sessions::open_existing`, `Sessions::skipped() -> anyhow::Result<Vec<PathBuf>>` (`crates/brain-index/src/sessions.rs:599`).
- Produces: `pub fn left_out(dirs: &Dirs) -> anyhow::Result<Vec<PathBuf>>` in `crate::sessions`: every stored skip; an empty list when the store's file does not exist, without creating it; an error when it exists and cannot be read. `memory::sources(root, dst_folder, left_out: &[PathBuf], skipped)`: a project for which any folder gives `project_under` is pushed as `(format!("memory/{name}"), Skip::LeftOut(folder))` and not read.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/follow.rs`, with the file's own helpers (`following`, `pass`, `copy`, `import`). A project name is given to `Projects::write` as `"<project>/<file>"` the way the existing tests do; the folder skipped is a real folder made in the test, and the project is named by the form Task 1 fixes.
  - `a_left_out_folder_gives_no_memory`: three projects, for a folder `kiln`, a worktree `kiln/.claude/worktrees/a` and a sibling `glaze`, one memory each; `brain transcripts skip` through a symlink to `kiln`; one pass. Asserts: no copy for the first two, a copy for `glaze`, and the pass output holds "left out with" and the folder.
  - `an_import_leaves_out_a_left_out_folder`: the same skip, then the file's `import` helper over the projects folder. Asserts no copy for `kiln`.
  - `no_sessions_store_leaves_nothing_out_and_makes_none`: a home where sessions were never switched on; one pass copies a memory, and `transcripts.db` does not exist after it (the name through `brain_index::files`, never a literal).
  - `an_unreadable_skip_list_copies_nothing`: the store's file replaced by bytes that are not a database; the pass fails, no copy is made.
- [ ] **Step 2: Run** `scripts/test.sh -p brain a_left_out_folder_gives an_import_leaves_out no_sessions_store an_unreadable_skip_list`. Expected: the first, second and fourth FAIL (copies are made); the third passes already and stays as the pin.
- [ ] **Step 3: Implement** `left_out`, the new parameter, and both callers reading the list once a pass before the walk.
- [ ] **Step 4: Run** the same command, then `scripts/test.sh -p brain follow import sessions`. Expected: PASS.
- [ ] **Step 5: Commit** `fix: a left out folder gives brain no auto-memory`.

### Task 3: Copies already made are archived at once, and come back on unskip

**Files:**
- Modify: `crates/brain/src/import/follow.rs` (the bail at 106-112, `Look` at 496, `archive_due` at 507)
- Test: `crates/brain/tests/it/follow.rs`

**Interfaces:**
- Consumes: the `Skip::LeftOut` entries Task 2 leaves in `skipped`.
- Produces: `Look.left_out: Vec<String>`, the `memory/<project>/` prefix of each left out project. In `archive_due` a followed key under one is due on this pass, with no `missing` wait, and is never treated as `unread`.

- [ ] **Step 1: Write the failing tests**:
  - `skipping_a_folder_archives_the_memory_it_gave`: one project only, one pass makes the copy; skip; one pass. Asserts `archived(&h, name)` is true, `copy` is `None`, a search for the memory's word finds nothing, and the pass did not fail. Red today: the copy stays.
  - `an_edited_copy_survives_its_folder_being_left_out`: as above with the copy edited before the skip. Asserts the copy is still there with the person's words and the pass names it as kept.
  - `an_unskipped_folder_gives_its_memory_again`: skip, pass, `brain transcripts unskip`, pass. Asserts the copy is back with the source's text.
  - `a_left_out_project_beside_a_gone_one_waits_for_neither`: two projects with copies, one skipped and one whose source file is removed; after one pass the first is archived and the second is not (it still needs its second pass).
- [ ] **Step 2: Run** `scripts/test.sh -p brain skipping_a_folder an_edited_copy_survives_its_folder an_unskipped_folder a_left_out_project_beside`. Expected: FAIL, the first with the copy still present or with "holds no memory file".
- [ ] **Step 3: Implement**: the bail fires only when no project was left out; `Look.left_out` is filled from `skipped`; `archive_due` pushes those keys as due before the `missing` test. A returned source already moves its file back (the existing reconcile), so unskip needs no new code; the test proves it.
- [ ] **Step 4: Run** `scripts/test.sh -p brain follow`. Expected: PASS, every existing follow test included.
- [ ] **Step 5: Commit** `fix: skipping a folder archives the memory copies it gave`.

### Task 4: The pin, the words and the docs

**Files:**
- Modify: `crates/brain/src/sessions/mod.rs` (the `Skip` help at line 70, the reply at 485, the status line at 816)
- Modify: `crates/brain/src/setup.rs` (the leave out question, lines 298-300)
- Modify: `docs/sessions.md`, `docs/memory.md`, `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/sessions.rs`, `crates/brain/tests/it/follow.rs`

- [ ] **Step 1: Write the tests**:
  - `a_session_kept_under_another_config_folder_is_never_read` (sessions.rs): a session file under `<user>/.claude-other/projects/-work-kiln/s1.jsonl`; `transcripts run`; `found(&h, word)` is empty. Passes today; its comment says it pins the fact a no-copy promise rests on, and that reading `CLAUDE_CONFIG_DIR` must face it. To see it red, point the test's file at `<user>/.claude/projects` once and watch it fail, then restore.
  - `a_memory_kept_under_another_config_folder_is_never_copied` (follow.rs): the same for a memory, with `<user>/.claude/projects` followed.
  - `skip_says_the_memory_goes_too` (sessions.rs): the reply to `transcripts skip` holds "its memory copies are archived" and the archive's folder; `transcripts status` holds "left out, with its memory:". Red today.
- [ ] **Step 2: Run** `scripts/test.sh -p brain a_session_kept_under a_memory_kept_under skip_says`. Expected: the two pins PASS, the third FAILS.
- [ ] **Step 3: Implement** the words: `skip`'s help "Leave out the sessions and auto-memory of a folder and everything under it, and drop what its sessions gave"; the reply adds one sentence saying its memory copies are archived at the next pass and where; the status line becomes `left out, with its memory: <folder>`; setup's question names memory too. Update the three docs to say the same, and `ARCHITECTURE.md` that the memory pass reads the left out list from the sessions store and fails closed.
- [ ] **Step 4: Run** `scripts/test.sh`. Expected: PASS whole, `brain-repo-rules` included. Then `cargo clippy --workspace --all-targets -- -D warnings`. Expected: clean.
- [ ] **Step 5: Commit** `docs: a left out folder's memory is left out too, said where the person reads it`.

The omit upkeep fence parses the line `left out: <folder>` from `brain transcripts status`. Task 4 changes it. The fence spec's builder is told through its own plan to match both forms.
