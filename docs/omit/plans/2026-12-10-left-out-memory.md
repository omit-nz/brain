# A left out folder leaves out its memory: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A folder given to `brain transcripts skip` gives brain no auto-memory, and the copies it already gave are archived at the next pass.

**Architecture:** The list of left out folders stays where it is, in the sessions store. One name function, moved out of `brief.rs` where it is written inline today, gives Claude Code's project folder name for a folder; one rule beside `under` says whether a project folder belongs to a left out folder. `memory::sources`, the one function both memory copiers call, takes the list and passes those projects over; the follow pass hands the same projects to the one archive gate as due at once. The trim of a long memory index, the third thing that reads the folder, takes the same list.

**Tech Stack:** Rust, the `brain` and `brain-index` crates, `cargo nextest` through `scripts/test.sh`.

**Spec:** `docs/omit/specs/2026-12-10-other-ai-tools-design.md`, Part 1 only. Parts 2 and 3 get their own plan.

## Global Constraints

- "A second list of left out folders." (spec:59) is an anti-goal. No new config key, table or file holds folders.
  Guard: test: `a_left_out_folder_gives_no_memory` skips with `brain transcripts skip` alone and asserts on memory. Task 2.
- Every reader of the folder leaves out alike: the follow pass, `brain import` and the memory trim (spec, Part 1, first paragraph).
  Guard: test: `a_left_out_folder_gives_no_memory`, test: `an_import_leaves_out_a_left_out_folder` and test: `a_left_out_project_is_never_trimmed`. Task 2.
- "A store that is there and cannot be read copies nothing and is a failed pass, which the daemon tries again." (spec:70), and the sentence before it on a store that is not there yet; three properties:
  - no store is an empty list. Guard: test: `no_sessions_store_leaves_nothing_out_and_makes_none` (a memory is copied). Task 2.
  - no store is not created by the memory pass. Guard: the same test asserts the sessions store's file does not exist after the pass. Task 2.
  - a store that is there and cannot be read copies nothing and fails the pass. Guard: test: `an_unreadable_skip_list_copies_nothing`. Task 2.
  - the daemon tries a failed pass again: existing, the memory pass runs every minute whatever the last one returned (`daemon.rs:344-365`, the failure logged at `daemon.rs:708`); this plan adds no retry and no guard of its own.
- brain deletes no note: copies are archived through `archive_due`, never removed.
  Guard: test: `skipping_a_folder_archives_the_memory_it_gave` asserts the file is in the archive. Task 3.
- `brain transcripts status` keeps its `left out: <folder>` line byte for byte (spec, Part 1, "Which project"); omit's upkeep check and `crates/brain/tests/it/setup.rs:898` read it.
  Guard: the existing assertion at `setup.rs:898`, and test: `skip_says_the_memory_goes_too` asserts the status line too. Task 4.
- No dash (U+2013, U+2014) or emoji in sources or docs. Guard: the existing `brain-repo-rules` test over `src` and `docs`.

Codebase care:
- Architecture doc: `ARCHITECTURE.md` (the paragraphs on `brain memory follow` and on past sessions move with this change, Task 4).
- Patterns: the memory walk reports what it passes over through `skipped.push((format!("memory/{name}"), Skip::Link))` (`crates/brain/src/import/memory.rs`); `Skip::describe` is `reason: detail`, counted by the reason before the colon (`crates/brain-note/src/vault.rs:59`). Session stores open through `Sessions::open_existing` (`crates/brain-index/src/sessions.rs:175-184`); no new opener. The sessions store's file is the private `STORE` (`crates/brain/src/sessions/mod.rs:36`); tests write its literal name under the home's `data` folder, as every existing test does (`crates/brain/tests/it/sessions.rs:455`).
- Invariants:
  - One archive gate. Prevents a second path that moves copies without a record. Binds: T3.
  - A copy the person edited is never archived (`entry.copy.accepts`). Prevents losing their words. Binds: T3.
  - A project not read this pass has nothing gone (`Look.unread`). Prevents archiving on a read error. Binds: T3: a left out project is due by its own reason and is never put in `unread`.
  - The "holds no memory file" bail still fires when copies of projects that are not left out exist and no source does (a vanished or unmounted folder). Prevents archiving everything when the folder is gone. Binds: T3.
  - One spelling of the project name rule. Prevents `brief.rs` and the memory readers naming a project differently. Binds: T1.
  - Layers: `brain-note` below `brain-index` below `brain`. Binds: T1.
- Registry classes: `CODING_STANDARDS.md` rule 2 ("A config or state change is safe while the last released daemon still runs"): the skip list is not new and the 0.8.0 memory pass never reads it, so the last release cannot see the change; what it does do is in Old daemon below. The executor reads `CODING_STANDARDS.md` and runs `omit-run standards .` before Task 1.
- Docs that move: `docs/sessions.md`, `docs/memory.md`, `docs/commands.md` (line 19, `transcripts skip`), `plugin/setup.md` (line 10, the leave out question of the guided setup), `ARCHITECTURE.md`, the `skip` help text and setup's leave out question.

## Old daemon

A 0.8.0 daemon left running after the new binary is on disk still copies a left out folder's memory every minute and moves an archived copy back (`Archive::restore`), until it is restarted. `brain update` restarts it on macOS (`cli.rs:1683`); a fresh install over a running daemon does not (`scripts/install.sh`), and `brain setup` says so (`setup.rs:245-250`). Once the new daemon runs, its first pass archives again. Task 4 writes this in `docs/memory.md` beside the line that already says to restart after an update (`docs/memory.md:7`) and in `ARCHITECTURE.md`. It is a Live check item, since no test can run the released binary.

## Where a memory's words land

| landing | when a folder is left out | why |
|---|---|---|
| vault copy `working-memory/<project>/` made by the follow pass | moved to the archive at the next pass | Task 3 |
| vault copy made by `brain import --memory <another folder>` | stays until the person removes it: its record names that folder, not the followed one, and the gate archives only the followed folder's copies (`follow.rs:523-525`) | said in `docs/memory.md` (Task 4) |
| `<data>/memory-trim/<project>/`, the trim's own copies of files it rewrote before the skip | stay until the person removes them: they are what `brain memory trim undo` puts back; none is made after the skip | Task 2 stops new ones; said in `docs/memory.md` (Task 4) |
| a `MEMORY.md` the person listed under `[connect] indexes` | still read at each session's start and traced up to 30 days (`brief.rs:75-100`): they named that file themselves | said in `docs/memory.md` (Task 4) |
| `_archive/working-memory/<project>/` | stays until the person removes it | spec, Part 1, "Copies already made"; `skip` says where |
| index rows and full text | deleted by the reindex the same pass runs (`reindex.rs:465`) | asserted by the search in Task 3's first test |
| import ledger, archive records | no words; the entry goes with the archive | existing |
| follow trace (`traces.db`) | the copy's text stays up to 30 days from its run, then the hourly prune takes it | existing retention, `docs/traces.md:13`; said in `docs/memory.md` (Task 4). [gate: scope] whether a left out folder's traces must go at once is the maintainer's call, asked at the Friday checkpoint |
| vectors | stay; not text, and never removed for any note today | said in `docs/memory.md` |
| what a session was shown when a search answered from the copy | stays: a hook's trace of it up to 30 days (`docs/traces.md:10`), and that session's own saved words in `transcripts.db` while its folder is read | brain follows no quote of a note into the sessions that read it, for any note; said in `docs/memory.md` (Task 4) |
| `activity.db` | counts, a gap's question words and a reported miss in the session's own words (`docs/usage.md:23-25`); brain writes no note's text there itself | existing |
| `store.db` and its 7 daily copies | the path, no words; hashed 7 days after the note is gone | existing |

## Review Focus

- A folder whose name holds a dash: `/work/kiln` skipped also leaves out `/work/kiln-shed`. Expected: left out, and the pass names it with the folder that did it. Pinned in Task 1 (`a_dashed_sibling_is_left_out_too`) and Task 2 (the reason text).
- A left out folder inside a repository. Expected: `skip` says its memory is the repository's and stays, names the repository, and the pass still copies it. Pinned in Task 4 (`skipping_a_folder_inside_a_repository_says_its_memory_stays`).
- Skipping the only project that has copies. Expected: archived, no "holds no memory file" bail. Pinned in Task 3. And the other way: one project left out, another's sources vanished. Expected: the bail, nothing archived. Pinned in Task 3 (`a_vanished_folder_still_bails_beside_a_left_out_project`).
- A copy the person edited, in a project then left out. Expected: kept, no longer followed. Pinned in Task 3.
- A left out project whose `memory` folder is a link, or missing. Expected: reported as left out, never as a link, and its copies still archived. Pinned in Task 2 (`a_left_out_project_is_reported_before_its_links`).

## Second executor

none

## Not Built

- Deleting archived copies for good: brain archives and the person removes (spec, Part 1).
- A project name longer than 130 characters or from a folder with a letter outside ASCII: not seen on disk, and "the rule claims nothing about them" (spec, Part 1).
- Leaving out the memory of a folder inside a repository: it is the repository's (spec, Part 1, "Where Claude Code keeps a memory"). The same holds for a worktree that sits in a left out plain folder while its main repository is elsewhere: its memory is under that repository's project, and `docs/memory.md` says so (Task 4).
- Removing the trim's copies of a project left out later: they are the undo, and the person removes them.
- Purging a left out folder's follow traces at once: see the landings table.
- Parts 2 and 3 of the spec: their own plan.

## Live check

- [after merge: the maintainer] With the release installed and the daemon restarted: `brain memory run` after `brain transcripts skip` of a scratch folder that has a project with one memory names that project as left out, and `brain search` for the memory's marker word finds nothing.
- [after merge: the maintainer] The old daemon: with a 0.8.0 daemon still running, the same skip is undone within a minute (the copy returns); after `brain update` or a restart it stays archived. Recorded in `ARCHITECTURE.md` with its date.

## Handoffs

- chief of staff (chief-inbox): the pull request number and its head-pinned label line, and the trace question from the landings table.

## Library contract

Claude Code's project folder naming, read off disk on 10 Dec 2026 (1,092 project folders with sessions, each matched against the working folders its sessions record):

| question | answer | where read |
|---|---|---|
| How is a project folder named? | the working folder's path with every character that is not an ASCII letter or digit turned into one `-`, nothing collapsed | all 1,092 names matched |
| a dot inside a name | `/private/tmp/ll-probe.T4KmMm` gives `-private-tmp-ll-probe-T4KmMm` | on disk |
| an underscore | `/private/tmp/ios-app-evals/iteration-4/_grade/f4d30cc6` gives `-private-tmp-ios-app-evals-iteration-4--grade-f4d30cc6` | on disk |
| a space | `/Users/a/Downloads/Claude Data Dec 30 2025/r2` gives `-Users-a-Downloads-Claude-Data-Dec-30-2025-r2` (the user's name shortened here) | on disk |
| a leading dot | `/Users/a/.config/rex` gives `-Users-a--config-rex` | on disk |
| Where is a memory kept? | under the project of the working folder's root (the nearest `.git` above it; a worktree's main repository): of 242 project folders with a `memory` folder, none was a worktree's | on disk; `crates/brain/src/brief.rs:185-202` |

---

### Task 1: The name function and the rule

**Files:**
- Modify: `crates/brain-index/src/sessions.rs` (beside `under`, line 640)
- Modify: `crates/brain/src/brief.rs` (the inline mapping at 169-173 calls the new function; `project_root` at 185 becomes `pub(crate)`)
- Modify: `crates/brain-note/src/vault.rs` (the `Skip` enum, line 16, and `describe`)
- Test: `crates/brain-index/tests/it/sessions.rs`

**Interfaces:**
- Produces: `pub fn project_name(folder: &Path) -> String` and `pub fn project_under(project: &str, folder: &Path) -> bool` in `brain_index::sessions`; `Skip::LeftOut(PathBuf)` in `brain_note`, described as `left out: <folder>`; `pub(crate) fn project_root(cwd: &Path) -> PathBuf` in `crate::brief`, unchanged in body.

- [ ] **Step 1: Write the failing tests** in `crates/brain-index/tests/it/sessions.rs`:

```rust
#[test]
fn a_project_is_named_as_claude_code_names_it() {
    // Pairs read off real project folders, 10 Dec 2026.
    for (folder, name) in [
        ("/private/tmp/ll-probe.T4KmMm", "-private-tmp-ll-probe-T4KmMm"),
        ("/private/tmp/ios-app-evals/iteration-4/_grade/f4d30cc6", "-private-tmp-ios-app-evals-iteration-4--grade-f4d30cc6"),
        ("/Users/a/Downloads/Claude Data Dec 30 2025/r2", "-Users-a-Downloads-Claude-Data-Dec-30-2025-r2"),
        ("/Users/a/.config/rex", "-Users-a--config-rex"),
        // A folder typed with a trailing separator names the same project.
        ("/work/kiln/", "-work-kiln"),
    ] {
        assert_eq!(project_name(Path::new(folder)), name);
    }
}

#[test]
fn a_project_belongs_to_its_folder_and_what_is_below_it() {
    let f = Path::new("/work/kiln");
    assert!(project_under("-work-kiln", f));
    assert!(project_under("-work-kiln-glazes-2026", f));
    assert!(!project_under("-work-kil", f));
    assert!(!project_under("-work-kilns", f));
    assert!(!project_under("", f));
    assert!(!project_under("-work-kiln", Path::new("")));
}

#[test]
fn a_dashed_sibling_is_left_out_too() {
    // The name cannot tell `/` from `-`, and the wide reading is the safe one.
    assert!(project_under("-work-kiln-shed", Path::new("/work/kiln")));
}
```

- [ ] **Step 2: Run** `scripts/test.sh -p brain-index a_project_is_named a_project_belongs a_dashed_sibling`. Expected: does not compile, the two functions are not found.
- [ ] **Step 3: Implement** both. `project_name` drops trailing separators, then maps each character as `brief.rs` does today (`std::path::absolute` keeps a trailing slash, and a skip of a folder that does not exist is stored only under that spelling). `project_under` as: the project equals `project_name(folder)` or starts with it followed by `-`; an empty name is false. Replace the inline mapping in `brief.rs` with a call. Add `Skip::LeftOut(PathBuf)` and its `describe` arm.
- [ ] **Step 4: Run** the same command, then `scripts/test.sh -p brain-index -p brain-note` and `scripts/test.sh -p brain brief`. Expected: PASS, the brief tests unchanged.
- [ ] **Step 5: Commit** `refactor: one function names a folder's Claude Code project, and a rule says what a left out folder covers`.

### Task 2: Every reader of the folder passes over a left out project

**Files:**
- Modify: `crates/brain/src/sessions/mod.rs` (a reader beside `open`, line 115)
- Modify: `crates/brain/src/import/memory.rs` (`sources`, line 26)
- Modify: `crates/brain/src/import/follow.rs` (the call at line 105)
- Modify: `crates/brain/src/import/mod.rs` (`sources` at 433, `plan` and `apply` at 505 and 521)
- Modify: `crates/brain/src/cli.rs` (`import_learning_loop`, 2000-2006, reads the list and passes it; `classify` beside it takes the parameter too)
- Modify: `crates/brain/src/memory_trim.rs` (`projects`, line 111, and its two callers at 265 and 333)
- Test: `crates/brain/tests/it/follow.rs`, `crates/brain/tests/it/memory_trim.rs`

**Interfaces:**
- Consumes: `project_under`, `project_name`, `Skip::LeftOut`, `Sessions::open_existing`, `Sessions::skipped() -> anyhow::Result<Vec<PathBuf>>` (`crates/brain-index/src/sessions.rs:599`).
- Produces: `pub fn left_out(dirs: &Dirs) -> anyhow::Result<Vec<PathBuf>>` in `crate::sessions`: every stored skip; empty when the store's file does not exist, without creating it; an error when it exists and cannot be opened. It opens the store as `sessions::open` does (`sessions/mod.rs:115`), with the clock read there for `now`; opening can migrate the store, so the memory pass may write it, under the busy wait every opener has (`db.rs:51`). `memory_trim::projects(followed, left_out: &[PathBuf])` drops every project a left out folder covers, so the trim neither plans, rewrites nor copies its files, and an unreadable list fails the trim pass as it fails the copy. `memory::sources(root, dst_folder, left_out: &[PathBuf], skipped)`: for each project folder the left out test comes first, before the link test and the `is_dir` test; a project for which any folder gives `project_under` is pushed as `(format!("memory/{name}"), Skip::LeftOut(folder))` and not read. Test helpers in `follow.rs`: `Projects::write_in(&self, project: &str, name: &str, text: &str)`, `copy_in(h, project, name) -> Option<String>`, `archived_in(h, project, name) -> bool`; the existing `write`, `copy` and `archived` call them with `"-proj"`.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/follow.rs`. A skipped folder is a real folder the test makes; its project is `project_name(&folder.canonicalize())`, and the rule itself is pinned by Task 1's literal pairs.
  - `a_left_out_folder_gives_no_memory`: folders `kiln`, `kiln/glazes` and `glaze`, a project and one memory each; `brain transcripts skip` through a symlink to `kiln`; one pass. Asserts: no copy for the first two, a copy for `glaze`, and the pass output holds `skipped: memory/<kiln's project>: left out: ` and the folder.
  - `an_import_leaves_out_a_left_out_folder`: the same skip, then the file's `import` helper over the projects folder. Asserts no copy for `kiln`.
  - `a_left_out_project_is_reported_before_its_links`: the left out project's `memory` is a symlink, and a second left out project has no `memory` folder; the pass reports both as `left out`, neither as a link.
  - `no_sessions_store_leaves_nothing_out_and_makes_none`: a home where sessions were never switched on; one pass copies a memory, and `h.home.path().join("data/transcripts.db")` does not exist after it.
  - `an_unreadable_skip_list_copies_nothing`, in this order, since the helpers that switch following on assert a clean pass: follow the folder, write a new memory, write the sessions store's file as bytes that are not a database, then `h.brain().args(["memory", "run"]).output()`. It exits non-zero and the new memory has no copy.
  - `a_left_out_project_is_never_trimmed` (memory_trim.rs): a project with an index long enough to trim, its folder skipped, trimming on; after a pass the index is byte for byte what it was and `data/memory-trim` holds nothing for that project. Red today: the index is trimmed and copied.
- [ ] **Step 2: Run** `scripts/test.sh -p brain a_left_out_folder_gives an_import_leaves_out a_left_out_project_is no_sessions_store an_unreadable_skip_list`. Expected: `no_sessions_store_leaves_nothing_out_and_makes_none` passes already and stays as the pin; the others FAIL (copies are made, the index is trimmed).
- [ ] **Step 3: Implement** `left_out`, the new parameter, the helpers, and every caller reading the list once a pass before the walk.
- [ ] **Step 4: Run** the same command, then `scripts/test.sh -p brain follow import sessions memory_trim`. Expected: PASS.
- [ ] **Step 5: Commit** `fix: a left out folder gives brain no auto-memory`.

### Task 3: Copies already made are archived at once, and come back on unskip

**Files:**
- Modify: `crates/brain/src/import/follow.rs` (the bail at 106-112, `unread` at 130-134, `Look` at 496, `archive_due` at 507)
- Modify: `crates/brain/src/import/mod.rs` (`holds_memory_of`, 254)
- Test: `crates/brain/tests/it/follow.rs`

**Interfaces:**
- Consumes: the `Skip::LeftOut` entries Task 2 leaves in `skipped`.
- Produces: `Look.left_out: Vec<String>`, the `memory/<project>/` prefix of each left out project. A `LeftOut` key never enters `unread`. In `archive_due` a key under a `left_out` prefix is due on this pass, tested before `unread` and before `missing`, and only when it passes the tests every followed key passes today: it starts `memory/`, `entry.from` is the followed folder and `entry.of(of)` holds (`follow.rs:523-525`). `holds_memory_of` takes the prefixes and counts only copies outside them. When the bail does fire (every source outside the left out projects is gone), nothing changes, the left out copies included; they are archived at the first pass that does not bail.

- [ ] **Step 1: Write the failing tests**:
  - `skipping_a_folder_archives_the_memory_it_gave`: one project only, one pass makes the copy; skip; one pass. Asserts `archived_in` is true, `copy_in` is `None`, `brain search` for the memory's word finds nothing, and the pass exits clean.
  - `an_edited_copy_survives_its_folder_being_left_out`: the copy edited before the skip. Asserts it is still there with the person's words and the pass names it as kept.
  - `an_unskipped_folder_gives_its_memory_again`: skip, pass, and there `archived_in` is true and `copy_in` is `None` (the assertion that is red today); the source's words are changed while it is left out; `brain transcripts unskip`, pass. Asserts the copy is back and holds the new words.
  - `a_left_out_project_beside_a_gone_one_is_archived_alone`: two projects with copies, one skipped, the other holding two memories of which one source file is removed (a source is still found, so the bail does not fire); after one pass the skipped project's copy is archived and the removed memory's copy is not, since it has been missing once.
  - `a_vanished_folder_still_bails_beside_a_left_out_project`: two projects with copies, one skipped; the other's whole project folder is removed. The pass says nothing changed and holds no memory file, and the second project's copy is not archived on this or the next pass.
- [ ] **Step 2: Run** `scripts/test.sh -p brain skipping_a_folder an_edited_copy_survives_its_folder an_unskipped_folder a_left_out_project_beside a_vanished_folder_still`. Expected: the first four FAIL, the first with the copy still present or with "holds no memory file"; the fifth passes already (today's bail) and must still pass after Step 3.
- [ ] **Step 3: Implement** as Interfaces says. A returned source already moves its file back (`Archive::restore`), so unskip needs no new code; the test proves it.
- [ ] **Step 4: Run** `scripts/test.sh -p brain follow`. Expected: PASS, every existing follow test included.
- [ ] **Step 5: Commit** `fix: skipping a folder archives the memory copies it gave`.

### Task 4: The pins, the words and the docs

**Files:**
- Modify: `crates/brain/src/sessions/mod.rs` (the `Skip` help at line 70, the reply at 482-489)
- Modify: `crates/brain/src/setup.rs` (the leave out question, lines 298-300)
- Modify: `docs/sessions.md`, `docs/memory.md`, `docs/commands.md`, `plugin/setup.md`, `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/sessions.rs`, `crates/brain/tests/it/follow.rs`

**Interfaces:**
- Consumes: `crate::brief::project_root`, `Config::find(dirs)` (not `load`, which errors when there is no config yet, `config.rs:335`), `config.memory.projects`, `Vault::open(&config.vault)` and `vault.layout.archive`.

- [ ] **Step 1: Write the tests**:
  - `a_session_kept_under_another_config_folder_is_never_read` (sessions.rs): a session file under `<user>/.claude-other/projects/-work-kiln/s1.jsonl`; `h.brain().args(["transcripts", "run"]).env("CLAUDE_CONFIG_DIR", <user>/.claude-other)`; `found(&h, word)` is empty. Passes today. Its comment says it pins the fact a no-copy promise rests on. To see it red: move the file under `<user>/.claude/projects`, watch it fail, move it back.
  - `a_memory_kept_under_another_config_folder_is_never_copied` (follow.rs): `<user>/.claude/projects` followed, a memory under `<user>/.claude-other/projects/-proj/memory`, the pass run with the same variable; no copy. To see it red: follow `<user>/.claude-other/projects` once, watch it fail, restore.
  - `skip_says_the_memory_goes_too` (sessions.rs): with memory followed, the reply to `transcripts skip` holds "its auto-memory is left out too" and the path `<vault>/_archive/working-memory`; `transcripts status` still holds exactly `left out: <folder>`. Red today.
  - `skip_help_names_auto_memory` (sessions.rs): `brain transcripts skip --help` holds the word `auto-memory`. Red today. Another tool reads this word to tell whether the installed brain leaves memory out, so it is pinned like the status line.
  - `skip_with_no_notes_folder_still_says_memory_is_left_out` (sessions.rs): before `init`, and again with a config file that cannot be read, the reply holds "its auto-memory is left out too" and names no folder, and the command exits clean. A notes folder is set when the config is found and `Vault::open` of its vault succeeds; in every other case the reply stops at that sentence, since the skip is already stored and must not be reported as an error.
  - `skipping_a_folder_inside_a_repository_says_its_memory_stays` (sessions.rs): a folder under one that holds a `.git` folder; the reply names the repository and says its memory is kept with it; a pass still copies the repository's memory.
- [ ] **Step 2: Run** `scripts/test.sh -p brain a_session_kept_under a_memory_kept_under skip_says skip_with_no_notes skip_help_names skipping_a_folder_inside`. Expected: the two pins PASS, the other four FAIL.
- [ ] **Step 3: Implement** the words. `skip`'s help: "Leave out the sessions and auto-memory of a folder and everything under it, and drop what its sessions gave". The reply adds one sentence: its auto-memory is left out too, and, when a notes folder is set and memory is followed, that copies already made move to `<archive folder>` at the next pass and stay there until removed. When `project_root(folder)` is another folder, one more sentence names it and says the memory is that repository's and stays. Setup's question and `plugin/setup.md` name memory too (check the two tests that read it, `tests/it/setup.rs:1030` and `1075`). `docs/memory.md` gains: what is left out and what is not (a folder inside a repository; a worktree whose repository is elsewhere; a copy made by importing another folder; the trim's undo copies; an index the person listed under `[connect] indexes`), where the archive is, that a follow trace keeps a copy's text up to 30 days, that a session already shown the copy keeps what it was shown, that a pass which stops at "holds no memory file" archives nothing that pass, that an old daemon undoes a skip until restarted, and that `transcripts reset` on a store it cannot read loses the list. `ARCHITECTURE.md`: the memory pass and the trim read the left out list from the sessions store, may migrate that store when they open it, and fail closed.
- [ ] **Step 4: Run** `scripts/test.sh`. Expected: PASS whole. Then `cargo clippy --workspace --all-targets -- -D warnings`. Expected: clean.
- [ ] **Step 5: Commit** `docs: a left out folder's memory is left out too, said where the person reads it`.
