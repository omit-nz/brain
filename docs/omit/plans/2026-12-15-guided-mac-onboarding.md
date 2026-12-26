# Guided Mac onboarding Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A person can install `brain.pkg` on a Mac, import more than one source repository into one vault without their notes colliding, and find `brain` on their PATH in a new Terminal.

**Architecture:** Two small PRs. PR 1 adds `--into <folder>` to `brain import learning-loop`: a source keeps its own path (`src_rel`) and gets a destination path (`dst_rel = into/src_rel`), so the ledger key, the copy and the plan use the destination while visibility, the share rules and the source lookup use the source path. PR 2 appends a resilient PATH line to the pkg postinstall script and tests it from `scripts/`.

**Tech Stack:** Rust 2024 (`brain`, `brain-note`), POSIX sh, GitHub Actions.

**Spec:** guided Mac onboarding spec, rev 4 (15 Dec 2026); its section numbers are used below.

## Global Constraints

Each constraint is guarded by the named test and task.

- Two repositories with overlapping paths import into one vault without a conflict when each has its own `--into`. Guard: test: `two_repos_with_one_path_import_under_their_own_into` (T1).
- Imported notes keep their visibility, share and blocklist rules, and inbox ownership as the source path decides them, never the destination path. Guard: test: `into_keeps_share_blocklist_and_inbox_rules_of_the_source` (T1).
- A copy under `--into` is found again from its source: an edit to the source marks the copy behind. Guard: test: `a_copy_under_into_is_behind_when_its_source_changes` (T1), and the ledger test: `an_old_ledger_entry_without_src_rel_still_finds_its_source` (T1).
- `--into` is refused for an empty, absolute or `..` path, and for any component that is empty, starts with `.` or `_`, or equals (without case) the inbox, private, archive or memory folder name, `inbox` or `rooms`. Guard: test: `into_refuses_reserved_and_hidden_names` (T1).
- `--dry-run` plans the destination keys `apply` writes. Guard: test: `a_dry_run_under_into_plans_what_apply_writes` (T1).
- `--memory` is untouched by `--into`. Guard: test: `into_leaves_memory_where_it_was` (T1).
- The pkg postinstall never fails the install, adds `~/.local/bin` to PATH once, and links `brain`. Guard: `scripts/postinstall.test.sh` five cases (T2), run by the `scripts` job.
- No test or fixture lives in `pkg/scripts/`, which `scripts/build-pkg.sh` packs whole. Guard: the existing rule at `crates/brain-repo-rules/tests/rules.rs` over `pkg/scripts/`, unchanged (T2).
- The brain repo is public: no client names, prices or area names in code, fixtures, docs or PR text. Guard: the `repo` job's public-words check, unchanged (T1, T2).

Codebase care:
- Layering: `ARCHITECTURE.md`; rules a test cannot hold: `CODING_STANDARDS.md`. Src tests write no files outside `brain-platform`; integration tests use the `Home` harness in `crates/brain/tests/it`.
- Pattern: `--share` is normalized by `import::share_folders` (`crates/brain/src/import/mod.rs`); `--into` gets a sibling `import::into_folder` in the same style.
- Invariant: ledger keys are `vault/<path in the vault>`, prevents: a re-import under the same `--into` reading as new, binds: T1. `copy_at`, `settle`, `Ledger::reads` and `Ledger::behind` read that key and stay unchanged.
- Invariant: `LedgerEntry.src_rel` is optional with `serde(default)`, prevents: a ledger from 0.10.0 failing to load, binds: T1.
- Docs that move: `docs/install.md`, `docs/release.md`, `scripts/build-pkg.sh` header and `pkg/scripts/postinstall` header (T2); `README.md` command list if it names `import learning-loop` flags (T1; the README test reads it).

## Review Focus

- Re-importing a repo under a different `--into` (or once without): a second copy, ids repaired by reindex; the person must reuse the same `--into`. Pinned by `a_changed_into_imports_a_second_copy_and_leaves_the_first` (T1).
- A source note under `<repo>/0-inbox/` imported with `--into`: no `owner` line, still private. Pinned by `into_keeps_share_blocklist_and_inbox_rules_of_the_source` (T1).
- A nested bad component (`areas/private`, `areas/.hidden`). Pinned in `into_refuses_reserved_and_hidden_names` (T1).
- A `~/.zprofile` with no trailing newline, or with an alias that merely mentions `.local/bin`. Pinned by postinstall cases 2 and 4 (T2).
- A read-only `~/.zprofile`: install still exits 0 and links `brain`. Pinned by postinstall case 5 (T2).

## Second executor

none

## Not Built

- Windows auto-start: waits for its own spec (non-goal of this plan).
- Multi-vault isolation, `setup` auto-connect, `status --check`, learning-loop config auto-detection: out of scope in spec section 1.

## Live check

- [after merge: brain hours] A signed `brain.pkg` installed on a clean account puts `brain` on PATH in a new Terminal. Owner: the maintainer, in the 0.11.0 release steps.

## Handoffs

none

## Library contract

none

---

### Task 1: `brain import learning-loop --into` (PR 1)

**Files:**
- Modify: `crates/brain/src/import/mod.rs` (`Source`, `LedgerEntry`, `Ledger::moved_on`, `sources`, `classify`, `plan`, `apply`, `write_one`, new `into_folder`)
- Modify: `crates/brain/src/import/vault.rs` (`sources`, `to_note`)
- Modify: `crates/brain/src/import/memory.rs` (`Source` literal), `crates/brain/src/import/archived.rs` (`Record::entry`), `crates/brain/src/import/follow.rs` (test literal)
- Modify: `crates/brain/src/cli.rs` (`LearningLoop`, `import_learning_loop`)
- Test: `crates/brain/tests/it/import.rs`; unit tests in `crates/brain/src/import/mod.rs` for `into_folder` and the ledger

**Interfaces:**
- Produces: `pub fn into_folder(layout: &Layout, into: &Path) -> anyhow::Result<PathBuf>`; `Source.src_rel: PathBuf`; `LedgerEntry.src_rel: Option<PathBuf>`; `plan(.., into: &Path)` and `apply(.., into: &Path)` where an empty `into` means none.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/import.rs`, using `Import::new()` and a second source tree built from the `ll-vault` fixture: `two_repos_with_one_path_import_under_their_own_into` (both import with `--into area-a` and `--into area-b`, both copies exist, the second import reports no conflict, a re-import of each reports 0 new and 0 updated), `into_keeps_share_blocklist_and_inbox_rules_of_the_source` (`--share 3-permanent --ll-config <fixture> --into area-a`: `area-a/3-permanent/kept-idea.md` is shared, `lease-agreement.md` is private, `area-a/0-inbox/captured.md` has no `owner:` line and is private), `a_dry_run_under_into_plans_what_apply_writes` (the dry-run output lists the same counts and no file appears), `into_leaves_memory_where_it_was` (`--memory` copies land under `working-memory/`, not under the into folder), `a_changed_into_imports_a_second_copy_and_leaves_the_first`, `a_copy_under_into_is_behind_when_its_source_changes` (edit the source, then `brain status` reports the copy behind; read how `status` prints it at `crates/brain/src/cli.rs` near `ledger.behind`). Add the unit tests `into_refuses_reserved_and_hidden_names` (every case from the spec's list: `inbox`, `private`, `_archive`-style names from the layout, `working-memory`, `inbox`, `rooms`, case variants `Private`, `INBOX`, `Rooms`, `Working-Memory`, `.hidden`, `_tmp`, empty, absolute, `..`, and nested `areas/private`, `areas/inbox`, `areas/.hidden`, `areas/_tmp`; `areas/general` and `./area-a` are accepted and the second normalizes to `area-a`) and `an_old_ledger_entry_without_src_rel_still_finds_its_source` (old JSON without the field loads and `moved_on` resolves through `from.join(path)`).
- [ ] **Step 2: Run them and confirm each fails at the line the fix changes.** `scripts/test.sh -p brain -E 'test(into)'`. Expected: the CLI tests fail on `unexpected argument '--into'`; the unit tests fail to compile on `into_folder`. Read the panic line of each.
- [ ] **Step 3: Implement.** `into_folder`: drop `Component::CurDir`, accept `Component::Normal` only, then reject an empty result and any component that starts with `.` or `_`, or that equals (`eq_ignore_ascii_case`) a layout folder name (`inbox`, `private`, `archive`, `memory`, each as the whole configured path's components), `brain_note::INBOX` or `"rooms"` (the constant in `crates/brain/src/room.rs`). `Source` gains `src_rel`; `vault::sources` sets `src_rel = rel`, `dst_rel = into.join(&rel)`, `key = vault/<rel_key(dst_rel)>`, and builds `skipped` keys from `dst_rel`; `memory::sources` sets `src_rel = dst_rel`. `vault::to_note` passes `&s.src_rel` to `w.visibility` and `w.layout.place`. `write_one` records `src_rel: Some(s.src_rel.clone())` for vault sources and `None` for memory; `Ledger::moved_on` joins `entry.from` with `entry.src_rel.as_deref().unwrap_or(Path::new(path))`. `LearningLoop` gets `#[arg(long)] into: Option<PathBuf>`; `import_learning_loop` computes `into` once (`unwrap_or_default` when absent) and passes it to `plan` and `apply`. No branch on "into set": an empty path joins to nothing.
- [ ] **Step 4: Run the tests to confirm they pass**, then the whole import suite: `scripts/test.sh -p brain -E 'test(import) or test(follow)'`.
- [ ] **Step 5: Mutate the fix out** (`vault::to_note` back to `&s.dst_rel`; `moved_on` back to `path`) and confirm `into_keeps_share_blocklist_and_inbox_rules_of_the_source` and `a_copy_under_into_is_behind_when_its_source_changes` go red; restore.
- [ ] **Step 6: Docs.** Add `--into` to the import line in `docs/install.md` (and the README if it lists the flags; run `scripts/test.sh -p brain -E 'test(readme)'`).
- [ ] **Step 7: Commit** `feat(import): learning-loop import takes --into so two repos share one vault`; run `scripts/semver.sh pr` and the repo rules before pushing.

### Task 2: postinstall PATH wiring (PR 2)

**Files:**
- Modify: `pkg/scripts/postinstall` (append the spec's block after `ln -sfn`; header comment)
- Create: `scripts/postinstall.test.sh`
- Modify: `.github/workflows/ci.yml` (`scripts` job runs it; `pkg` job greps `added by brain.pkg` in `$HOME/.zprofile` right after the `installer` step)
- Modify: `scripts/build-pkg.sh:4`, `docs/release.md` (the line saying postinstall only links), `docs/install.md` (new Terminal, the one-page five-step sequence, no stale "later release" import wording)

**Interfaces:**
- Produces: `sh scripts/postinstall.test.sh` exits 0 when all five cases pass.

- [ ] **Step 1: Write `scripts/postinstall.test.sh` first** with five cases, each in a fresh `HOME` under `mktemp -d`: fresh home (the line is appended once and `~/.local/bin/brain` links), no trailing newline (the line starts on its own line), second run (one line only), an alias mentioning `.local/bin` (the PATH line is still added), unwritable `~/.zprofile` (`chmod 444`; exit 0, a note on stderr, the link made). Skip case 5 when running as root.
- [ ] **Step 2: Run it against the old script** and confirm cases 1 to 4 fail on the missing line: `sh scripts/postinstall.test.sh`.
- [ ] **Step 3: Append the spec's block** to `pkg/scripts/postinstall`; run `shellcheck -s sh pkg/scripts/postinstall scripts/postinstall.test.sh`.
- [ ] **Step 4: Run the test script**, expect all five to pass; then break the grep for `# added by brain.pkg` and confirm the idempotence case fails; restore.
- [ ] **Step 5: CI and docs** as listed under Files; the four doc spots now say postinstall links and wires PATH.
- [ ] **Step 6: Commit** `feat(pkg): the installer puts ~/.local/bin on the PATH`; run `scripts/semver.sh pr` and the repo rules.
