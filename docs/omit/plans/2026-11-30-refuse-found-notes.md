# Refuse a folder of notes brain did not make: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Until 0.6.0, `brain init` and `brain setup` refuse a folder, other than the one already set up, that holds notes brain did not make, so no release before 0.6.0 writes ids into a person's own notes.

**Architecture:** One rule in the one place both commands make a vault, `setup::make_vault`: a folder is refused when the walk finds a note in it, unless it is the folder already configured or it holds brain's own layout (`0-inbox/` and `working-memory/`). "Brain's own layout" is the test `default_folder` already makes; it moves into `Layout` in `vault.rs`, case-folded like every other layout comparison, and both callers use it. Before the store there is nothing else that marks a note as brain's: every note carries an `id`, and captures carry nothing of their own.

**Tech Stack:** Rust, `brain-note` (`Vault::walk`, `Layout`), `brain` CLI, cargo nextest.

**Spec:** `docs/specs/2026-11-30-own-store.md` (the Releases row "next patch", call 11). This plan is the first of three: this patch, then 0.5.0 (the store) and 0.6.0 (finding a person's notes), each its own plan.

**Branch:** the code goes on a new branch off `origin/main` (0.2.16, `e7cf4f0`), not off `spec/own-store`. Line numbers below are `origin/main`'s. The spec and this plan stay on `spec/own-store`; read them from there.

## Global Constraints

- The Releases row for the next patch (spec:279), cited and not quoted because it carries the reply in double quotes, which a quote here cannot hold: until 0.6.0, `brain init` and `brain setup` refuse a folder, other than the one already set up, that holds notes brain did not make, saying "pointing brain at notes you already keep comes in a later release".
  - `brain init` refuses. Guard: test: `init_refuses_notes_brain_did_not_make` (T2).
  - `brain setup` refuses. Guard: test: `setup_refuses_notes_brain_did_not_make` (T2).
  - The folder already set up is not refused. Guard: test: `the_folder_already_set_up_is_taken_again_with_its_notes` (T2).
  - The reply carries those words. Guard: the same two refusal tests assert the phrase (T2).
- "**Until 0.6.0, `brain init` on notes you already keep refuses**, in one plain sentence, shipped as a patch now, since today it writes ids into them." (spec:325)
  - One sentence, which names `--vault` as the way on, as every `make_vault` refusal does. Guard: both refusal tests assert stderr is one line holding `--vault` (T2).
  - Shipped as a patch: the workspace version goes 0.2.16 to 0.2.17 with a `fix:` commit. Guard: CI's `semver` job, which refuses a version that is not the next one for its commits.
- "A brain already set up is unaffected." (spec:325) Guard: test: `the_folder_already_set_up_is_taken_again_with_its_notes` and test: `a_folder_laid_out_by_brain_is_taken` (T2).
- A refused run writes nothing: no config, no folder made in the refused folder, no note's bytes changed. Guard: both refusal tests compare every file's bytes and the folder's entries before and after, and assert no config (T2).
- No em-dashes, en-dashes or emojis in code, copy, commits or the PR. Guard: none mechanical in this repo; the task reviewer reads the diff for them.
- Commits and the PR carry no Claude attribution. Guard: Robin's commit hook denies them.

### Codebase care

- Layering: `ARCHITECTURE.md`. `brain-note` knows the vault's layout and walks it; `brain` (the CLI) decides what to refuse.
- Patterns:
  - A folder refusal is a `what` and one `bail!` in `make_vault` (`crates/brain/src/setup.rs:418-434`):
    ```rust
    if let Some(what) = what {
        bail!(
            "{} is {what}; brain writes an id into every note in its vault, so name your notes \
             folder with --vault",
            root.display()
        );
    }
    ```
    The new refusal sits after these, before anything is made.
  - Layout folders are compared only through `vault.rs`'s case-folding methods (`under`, `crates/brain-note/src/vault.rs`), held by the repo rule from #37 in `crates/brain-repo-rules/tests/source.rs`. The new `Layout::brains_own` lives in `vault.rs` and folds case the same way.
- Invariants:
  - A refused `init` or `setup` writes nothing into the folder or the config. Prevents: a half set up brain over a person's notes, and ids written into them by the daemon it starts. Binds: T2.
  - Layout folder names match in any case, through `vault.rs` only. Prevents: a `Working-Memory/` brain made on a Mac being refused on Linux, or a hard-coded `"0-inbox"` drifting from `Layout`. Binds: T1, T2.
- Registry classes:
  - `hostile-path` (defects.json): never follow a link. Binds T2: the check walks with `Vault::walk`, which follows no link, and opens with `Vault::open`, which refuses a root that is a link.
  - `CODING_STANDARDS.md`, "A config or state change is safe while the last released daemon still runs": not touched; no config key or meaning changes.
- Docs that move: `README.md:30` and `README.md:88` (T2).

## Review Focus

1. Notes only in folders the walk skips (`.obsidian/`, `_templates/`, `_archive/`): the folder is taken, since brain writes into nothing there. Pinned in T2: test: `a_folder_whose_notes_the_walk_skips_is_taken`.
2. The folder already set up, named again with another spelling (a trailing `/.`): it is the same folder and is taken. Pinned in T2, a case of test: `the_folder_already_set_up_is_taken_again_with_its_notes`. It turns red if the comparison drops `resolved`.
3. Brain's layout in another case (`0-Inbox/`, `Working-Memory/`), as a Mac leaves it and Linux reads it: still brain's. Pinned in T1: test: `brains_own_folds_case`, which reads the folder's entries, so it fails on a case-sensitive disk if the method joins and stats exact names.
4. A person's own folder that happens to have one of the two names (an `0-inbox/` of their own with notes, no `working-memory/`): not brain's, and refused. Pinned in T1 (`brains_own_needs_both_folders`) and in T2 as a case of test: `init_refuses_notes_brain_did_not_make`.
5. `setup` with a brain already set up, `--vault` naming a different folder that holds notes: refused, and the config still names the old folder. Pinned in T2, a case of test: `setup_refuses_notes_brain_did_not_make`. It turns red if "already set up" is read as "a config exists".

## Second executor

none

## Not Built

- An early refusal in guided setup at the folder answer, before the later questions: `make_vault` runs after them today, as the home folder refusal does. 0.3.0 (#33) rewrites guided setup, and refusing at the answer belongs there (Handoffs).
- A change to `plugin/setup.md`: its step 6 already tells the person what brain said, and the refusal is that sentence. 0.3.0 rewrites the flow.
- Any marker for notes brain made: that is the store's `made by brain` (0.5.0). Before it, the layout is all brain can tell.

## Live check

- [after merge: Robin] the 0.2.17 release, per `docs/release.md` step 5: an update from 0.2.16 on a Mac, then `brain init --me <you> --vault <a folder with one note>` refuses with the sentence and leaves the note as it was.

## Handoffs

- The sessions on `feat/guided-first-run` (#33), `feat/inbox-in-chat` (#35) and `feat/meet` (#34), via a post in room `squads` when the PR is queued: `make_vault` takes a third argument, `configured`; `init` and `setup` refuse a folder of notes brain did not make; a test that puts notes in a fresh folder before `init` now fails, and puts them after instead. #33 is asked to refuse at the folder answer in guided and auto setup.

## Library contract

none

---

### Task 1: Brain's own layout, case-folded, in one place

**Files:**
- Modify: `crates/brain-note/src/vault.rs` (`impl Layout`, beside `is_memory`)
- Modify: `crates/brain/src/setup.rs:387-407` (`default_folder`)
- Test: `crates/brain-note/tests/it/vault.rs`

**Interfaces:**
- Produces: `impl Layout { pub fn brains_own(&self, root: &Path) -> bool }`: whether `root` holds both `self.inbox` and `self.memory` as folders, names compared without case. An unreadable `root` is not brain's.

- [ ] **Step 1: Write the failing tests** in `crates/brain-note/tests/it/vault.rs`

```rust
#[test]
fn brains_own_folds_case() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("0-Inbox")).unwrap();
    fs::create_dir(root.path().join("Working-Memory")).unwrap();
    assert!(Layout::default().brains_own(root.path()));
}

#[test]
fn brains_own_needs_both_folders() {
    let root = tempfile::tempdir().unwrap();
    assert!(!Layout::default().brains_own(root.path()));
    fs::create_dir(root.path().join("0-inbox")).unwrap();
    assert!(!Layout::default().brains_own(root.path()));
    // A file by the name is not the folder.
    fs::write(root.path().join("working-memory"), "x").unwrap();
    assert!(!Layout::default().brains_own(root.path()));
}
```

Add `Layout` to the file's `use brain_note::{...}`.

- [ ] **Step 2: Run them to verify they fail**

Run: `scripts/test.sh -p brain-note brains_own`
Expected: FAIL to compile, "no method named `brains_own`".

- [ ] **Step 3: Implement `Layout::brains_own(&self, root: &Path) -> bool`** in `vault.rs`

Read `root`'s entries once; true when, for each of `inbox` and `memory`, an entry that is a directory matches it through the file's existing case-folding comparison (`under` on the entry's name, or the comparison it is built on). Not `root.join(..).is_dir()`, which is exact on a case-sensitive disk.

- [ ] **Step 4: Make `default_folder` use it**

In `crates/brain/src/setup.rs` `default_folder`, the `free` closure's second arm becomes `|| Layout::default().brains_own(root)` in place of the `["0-inbox", "working-memory"]` array. The empty-folder arm and the link arm stay.

- [ ] **Step 5: Run the tests to verify they pass**

Run: `scripts/test.sh -p brain-note -p brain-repo-rules && scripts/test.sh -p brain setup`
Expected: PASS, `a_brain_folder_setup_already_made_is_taken_again` among them.

- [ ] **Step 6: Commit**

```bash
git add crates/brain-note/src/vault.rs crates/brain-note/tests/it/vault.rs crates/brain/src/setup.rs
git commit -m "refactor: say whether a folder is laid out by brain in one place, case-folded"
```

### Task 2: init and setup refuse a folder of notes brain did not make (0.2.17)

**Files:**
- Modify: `crates/brain/src/setup.rs:141` (the `make_vault` call in `run`), `:414-449` (`make_vault` and its doc comment)
- Modify: `crates/brain/src/cli.rs:604-630` (`init`)
- Modify: `crates/brain/tests/it/main.rs:226-289` (`a_named_vault_holding_git_is_accepted`, `init_never_touches_existing_notes`)
- Test: `crates/brain/tests/it/main.rs`, `crates/brain/tests/it/setup.rs`
- Modify: `README.md:30`, `README.md:88`
- Modify: `Cargo.toml` (workspace version), `Cargo.lock`

**Interfaces:**
- Consumes: `Layout::brains_own(&self, root: &Path) -> bool` (T1); `Vault::open`, `Vault::walk`, `Entry::Note` (`brain-note`).
- Produces: `pub fn make_vault(root: &Path, named: bool, configured: Option<&Path>) -> anyhow::Result<Vault>`, `configured` being the vault the config names, if any. Its two callers: `setup::run` passes `before`'s vault, `cli::init` passes `Config::find(dirs)?`'s vault, read before `make_vault`.

- [ ] **Step 1: Write the failing tests**

In `crates/brain/tests/it/main.rs`, replace `init_never_touches_existing_notes` with:

```rust
/// Every file under `root`, with its bytes.
fn files(root: &Path) -> Vec<(PathBuf, Vec<u8>)>; // walkdir over everything, dot folders included, sorted

const LATER: &str = "pointing brain at notes you already keep comes in a later release";

/// Until 0.6.0: brain writes an id into every note in its vault, so a folder of notes brain did
/// not make is refused, named or the folder init runs in, and nothing is written.
#[test]
fn init_refuses_notes_brain_did_not_make() {
    for notes in [
        &[("a.md", "no frontmatter\n"), ("ideas/b.md", "---\ntitle: b\n---\nx\n")][..],
        &[("private/c.md", "pay\n")],
        // A folder of their own by one of brain's names is still theirs.
        &[("0-inbox/d.md", "draft\n")],
        // A notes folder synced with git is refused for its notes, not its `.git`.
        &[(".git/HEAD", "ref\n"), ("e.md", "e\n")],
    ] {
        for named in [true, false] {
            let h = Home::new();
            for (rel, text) in notes { h.put(rel, text); }
            let before = files(h.vault.path());
            // init named with --vault, and init run in the folder
            let out = /* brain init --me robin [--vault <vault>], current_dir vault */;
            assert_eq!(out.status.code(), Some(1));
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains(LATER) && err.contains("--vault"), "{err}");
            assert_eq!(err.trim_end().lines().count(), 1, "{err}");
            assert_eq!(files(h.vault.path()), before);
            assert!(!h.home.path().join("config").exists());
        }
    }
}
```

Red on the old code: init succeeds and makes `0-inbox/`.

Also in `main.rs`:
- `a_named_vault_holding_git_is_accepted` keeps its `.git` but puts no note; it asserts success and `0-inbox/` made. Its doc comment drops "holding a note".
- `the_folder_already_set_up_is_taken_again_with_its_notes`: `h.init()` over the empty vault, then `h.put("a.md", ..)`, then `init --vault <vault>` succeeds, and so does `init --vault <vault>/.`; `a.md`'s bytes unchanged. It turns red if `configured` is ignored.
- `a_folder_laid_out_by_brain_is_taken`: a fresh home, the vault holding 0-inbox/x.md, working-memory/y.md and a.md; `init --vault` succeeds. This is a vault a 0.2 brain set up, whose config was lost. It turns red if the layout exemption is dropped.
- `a_folder_whose_notes_the_walk_skips_is_taken`: the vault holding .obsidian/workspace.md, _templates/t.md and _archive/old.md, no other note; `init --vault` succeeds, and the three files' bytes are unchanged. It turns red if the check counts `.md` files instead of the walk's notes.

In `crates/brain/tests/it/setup.rs`, using its `refused`, `config` and `vault_of` helpers:

```rust
#[test]
fn setup_refuses_notes_brain_did_not_make() {
    // A first setup naming a folder of notes.
    let h = Home::new();
    h.put("a.md", "a\n");  // or fs::write under h.vault, as the file does
    let before = files(h.vault.path());
    refused(&h, &["--vault", h.vault.path().to_str().unwrap()], LATER);
    assert!(!set_up(&h));
    assert_eq!(files(h.vault.path()), before);

    // A brain set up over one folder, pointed at another that holds notes.
    let h = Home::new();
    h.init();
    let other = h.user.path().join("notes");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("b.md"), "b\n").unwrap();
    refused(&h, &["--vault", other.to_str().unwrap()], LATER);
    assert_eq!(vault_of(&h), real(h.vault.path()));
    assert_eq!(fs::read_dir(&other).unwrap().count(), 1);
    // ... and setup with no --vault over the folder already set up, now holding a note, runs.
}
```

`refused` asserts exit 1 and that stderr holds the words; add the one-line and `--vault` asserts beside it. `files` and `LATER` are needed in both files: define them once in `crates/brain/tests/it/main.rs` beside `Home`, which `setup.rs` already reaches as `super::Home`. Red on the old code: setup succeeds.

- [ ] **Step 2: Run them to verify they fail**

Run: `scripts/test.sh -p brain refuses_notes_brain_did_not_make`
Expected: FAIL, both: init and setup exit 0.

- [ ] **Step 3: Implement the refusal in `make_vault(root, named, configured)`**

After the existing `what` refusals and before `create_dir_private`, refuse when all of these hold: `root` is a directory, `configured` is not the same folder by `resolved` (the function already in `setup.rs`), `!Layout::default().brains_own(root)`, and `Vault::open(root)?.walk()` yields an `Entry::Note` (stop at the first). The message is one sentence:

```rust
bail!(
    "{} holds notes brain did not make; pointing brain at notes you already keep comes in a \
     later release, so name a new or empty folder with --vault",
    root.display()
);
```

Update the doc comment above `make_vault` to say this: brain writes an id into every note in its vault, so until it keeps its own record, a folder holding notes it did not make is refused, unless it is the one set up already.

- [ ] **Step 4: Pass `configured` from both callers**

`setup::run`: `make_vault(&root, true, before.as_ref().map(|c| c.vault.as_path()))`. `cli::init`: read `Config::find(dirs)?` before `make_vault`, pass its vault the same way, and keep the `Config::update` after as it is.

- [ ] **Step 5: Run the new tests to verify they pass**

Run: `scripts/test.sh -p brain refuses_notes_brain_did_not_make taken`
Expected: PASS, all six.

- [ ] **Step 6: Run the whole suite and fix what the rule breaks**

Run: `scripts/test.sh --workspace`
Expected: PASS. A test that puts notes in a fresh folder and then runs `init` or `setup` fails now. The scan of `origin/main` found only the two replaced in Step 1, but more may exist through helpers. Fix each by putting its notes after the init, never by loosening the rule, and list each one in the commit body.

- [ ] **Step 7: Docs and version**

- `README.md:30`: "`brain init --me <your name>` in a folder of notes you already have works too." becomes "`brain init --me <your name> --vault <folder>` over a new or empty folder works too; pointing brain at notes you already keep comes in a later release."
- `README.md:88`: "set up over a folder of notes" becomes "set up a notes folder".
- `Cargo.toml` workspace version `0.2.16` becomes `0.2.17`; `cargo check` updates `Cargo.lock`.

Run: `cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --check`
Expected: no output, exit 0.

- [ ] **Step 8: Commit**

```bash
git add crates/brain/src/setup.rs crates/brain/src/cli.rs crates/brain/tests/it/main.rs crates/brain/tests/it/setup.rs README.md Cargo.toml Cargo.lock
git commit -m "fix: init and setup refuse a folder of notes brain did not make (0.2.17)"
```

The body says why: until 0.6.0 brain writes an id into every note in its vault, and names each existing test it changed.
