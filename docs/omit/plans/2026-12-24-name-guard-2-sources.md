# Name guard 2: sources and `brain names check` Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Lost scratch (2026-12-24):** The review reports of this plan and its task ledger were restored after the scratch folder was deleted by mistake. Ledger lines added after the first pass of the final review are gone: the commits and the pull request are the record.

**Goal:** `names.toml` with `files` and `git` sources, `brain names check` for one text, and rooms checking the same sources.

**Architecture:** `brain-names` gains a source loader that puts every file of every source into one matcher, and `brain` gains a `names` command dispatched before the CLI parser, as `people` is. The room guard calls the same loader at the word edge. Two matching gaps left from the first pull request are closed in the matcher.

**Tech Stack:** Rust 2024, `toml`, `serde`, the `git` program.

**Reuse:** `crates/brain-names` (`Names`, `Edge`, `expand`), `crates/brain-index/src/people/name.rs` (its stroke letter table moves down), `brain_platform::process::tool` (spawning `git`), `brain_platform::dirs::Dirs` (the config folder), the shape of `crates/brain/src/people.rs` (early dispatch, exit codes), `crates/brain/tests/it/room_guard.rs` (home, guard file and post helpers).

**Spec:** `docs/omit/specs/2026-12-23-name-guard-design.md`

## Container check

The spec's `## Container check` stands: one matcher in brain.

## Global Constraints

- Every name in code, tests, fixtures, commit messages and PR text is made up. Guard: none is possible in CI (spec, "Keeping real names out of this repo"); the author runs the machine's own check over the branch before each push.
- A post 0.13.0 refused is still refused. Guard: test: `a_names_list_refuses_what_the_last_release_refused`, existing.
- Nothing on stdout, stderr or in `brain status` holds an entry, an expanded folder or a matching path. Guard: test: `no_output_names_an_entry_or_a_folder`, Task 4; the room guard assertions, Task 5.
- "Every failure to check exits 3 and none exits 1." Guard: test: `every_source_that_cannot_be_used_exits_3`, Task 4.
- The pull request changes under 800 lines of code against `feat/name-guard-matcher`, tests and docs not counted; no waiver.
  Guard: the last step counts them with `git diff --numstat feat/name-guard-matcher...HEAD`.

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-names` sits on `brain-platform` alone, and `brain-index` may use it.
- patterns: `brain_platform::process::tool` to spawn; `brain_platform::fs` for listing; no platform `cfg` outside `brain-platform`.
- invariants: fail closed (a source that cannot be used is an error, never skipped). Prevents a silent pass. Binds: T3, T4, T5.
- registry: `CODING_STANDARDS.md`, a config change is safe under the last release: `names_lists` may be left out only beside `names.toml`; 0.13.x refuses every post without it. Binds: T5.
- docs: `ARCHITECTURE.md`, `docs/rooms.md`, the spec.

## Review Focus

- A folder under `*` that is a link, in a `files` source and in a `git` source: exit 3 (T3).
- A hook's `GIT_DIR` pointing at another repo: the `git` source still reads its own (T3).
- A list added to one folder but not to a new one: exit 3, not a pass on the old names (T3).
- Empty input with working sources: `clean`, exit 0; empty input with broken sources: exit 3 (T4).
- A `names.toml` broken after the daemon started: guarded rooms refuse, open rooms post (T5).

## Second executor

none

## Not Built

- `records` sources and `except`: the next pull request. Until then either key is an unknown key, so exit 3.
- `--paths`, `--batch`, `--allow`: the next pull request. Until then each is exit 2.
- `brain names status` and `accept`: with the memory, the fourth pull request.

## Live check

- [after merge: the maintainer] `brain names check` with a `git` source from a real git hook.
- [after merge: the maintainer] A guarded post through the running daemon with a `git` source.

## Handoffs

none

## Library contract

| question | answer | where |
|---|---|---|
| Which variables does `git` take its repo from | `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_INDEX_FILE`, `GIT_NAMESPACE`; each is cleared | git manual, ENVIRONMENT; probed by the tests of T4 |
| Does `ls-tree` limit to the current folder | yes, unless `--full-tree` | git manual, git-ls-tree |
| What does a link's blob hold | the target path, as if it were content | git manual, gitdatamodel; T3 test |
| How does `rev-parse --verify` fail | exit 128 for a missing rev and for no repo alike | probed with git 2.54 by the cold read |
| Does a partial clone fetch a missing blob | not with `GIT_NO_LAZY_FETCH=1`; the read fails, so exit 3. Older git may ignore it: not checked | git manual, ENVIRONMENT |

git is an installed program here, so a row cites its manual or a probe, not a source line.

---

### Task 1: One table of letters

**Files:**
- Modify: `crates/brain-names/src/fold.rs`, `crates/brain-names/src/lib.rs`, `crates/brain-index/src/people/name.rs` (its doc comment's letter list too), `crates/brain-index/Cargo.toml`, `Cargo.lock`
- Modify: the spec, "One folding rule"

**Interfaces:**
- Produces: `pub fn plain_letter(c: char) -> Option<&'static str>` in `brain_names`: `ø`→`o`, `ł`→`l`, `đ` `ð`→`d`, `æ`→`ae`, `œ`→`oe`, `þ`→`th`, `ħ`→`h`, `ŧ`→`t`, `ı`→`i`, `ß`→`ss`; takes a lower case letter.

- [ ] **Step 1: Write the failing test** in `fold.rs`

```rust
#[test]
fn letters_with_no_accent_to_drop_are_read_as_plain_letters() {
    assert_variant("S\u{f8}ren".as_bytes(), "soren");
    assert_variant("\u{141}orb".as_bytes(), "lorb");
    assert_variant("Stra\u{df}e".as_bytes(), "strasse");
    assert_variant("STRA\u{1e9e}E".as_bytes(), "strasse");
    assert_variant("\u{c6}\u{152}\u{de}\u{110}\u{d0}\u{126}\u{166}\u{131}".as_bytes(), "aeoethddhti");
}
```

- [ ] **Step 2:** `cargo test -p brain-names letters_with_no_accent` fails.
- [ ] **Step 3:** Apply `plain_letter` in `fold` after lower casing; `fold_chars` in `name.rs` calls it in place of its own arms (`ς` stays there).
- [ ] **Step 4:** `cargo test -p brain-names -p brain-index -p brain-hours` passes (`brain-hours/src/fold.rs` also calls `fold_chars`).
- [ ] **Step 5:** Add to the spec bullet on forms: "Stroke letters, ligatures and sharp s (ø ł đ ð æ œ þ ħ ŧ ı ß) are read as plain letters, by the one table the people names use." Commit `fix(names): read stroke letters and sharp s as plain letters`.

### Task 2: A name wrapped inside quoted lines

**Files:**
- Modify: `crates/brain-names/src/find.rs`
- Modify: the spec, "One folding rule"

**Interfaces:**
- No signature changes. `Gap` gains a state for "at the start of a line": in it white space, `>`, `#`, `*` and `|` keep it, any other joining sign leads to `Wrapped`, anything else ends the gap. In `Wrapped`, a line break leads back to the start of a line.

- [ ] **Step 1: Write the failing test** in `find.rs`

```rust
#[test]
fn a_name_wrapped_in_quoted_lines_is_matched() {
    assert_in(
        "Zorblat Widgets",
        Edge::Word,
        &[
            "> the Zorblat\n> Widgets job",
            "# Zorblat\n# Widgets",
            "* Zorblat\r\n* Widgets",
            "| Zorblat\n| Widgets",
            ">> Zorblat\n>> Widgets",
            "> Zorblat\n> - Widgets",
        ],
        &[
            "\"Zorblat\",\n\"Widgets\"",
            "Zorblat |\nWidgets",
            "Zorblat\n-> Widgets",
        ],
    );
}
```

- [ ] **Step 2:** `cargo test -p brain-names a_name_wrapped_in_quoted` fails.
- [ ] **Step 3:** Implement in `Gap::over`.
- [ ] **Step 4:** `cargo test -p brain-names` passes.
- [ ] **Step 5:** In the spec, after "the signs the room guard joins across today" add ", and the `>`, `#`, `*` and `|` that start a quoted line". Commit `fix(names): match a name wrapped inside quoted lines`.

### Task 3: The sources

**Files:**
- Create: `crates/brain-names/src/sources.rs`, `crates/brain-names/src/git.rs`
- Modify: `crates/brain-names/src/list.rs`, `crates/brain-names/src/paths.rs`, `crates/brain-names/src/lib.rs`, `crates/brain-names/Cargo.toml` (`serde`, `toml`), `Cargo.lock`
- Create: `crates/brain-names/tests/it/sources.rs`

**Interfaces:**
- Consumes: `Names::from_list`, `expand`.
- Produces, exported from `brain_names`:
  - `pub const SOURCES_FILE: &str = "names.toml";`
  - `pub struct Wanted<'a> { pub config: Option<&'a Path>, pub lists: &'a [PathBuf], pub rev: Option<&'a str> }`; `config` is brain's config folder, `None` for `--only-lists`.
  - `pub struct Source { pub shown: String, pub names: Result<Names, String> }`: one configured source or `--list` path. `shown` is as written (`files = "…"`, `git = "…"`, `--list …`); `names` holds every entry of every file of it, or why it cannot be used, fixed text.
  - `pub fn load(wanted: &Wanted) -> anyhow::Result<Vec<Source>>`. The outer error is what belongs to no one source: `names.toml` itself, no source at all, a `--ref` no repo has, and `pub struct NoGitSource`, raised after `names.toml` parses when `rev` is given with no `git` source.
  - `pub(crate) fn Names::empty()` and `add_list(&mut self, text: &str) -> Result<(), Unusable>`; `from_list` is the two together. `NoEntry` is per list, also when its entries were already held.
  - No error starts `refused: `; the callers add it. `expand` errors already do, so `sources.rs` replaces them with its own text.

Rules (spec "Sources" and "When a list is wrong"), each an error:
- `config` given and `names.toml` missing, unreadable, not TOML, with an unknown key, with no source, or with a source that is neither `files` alone nor `git`, `ref` and `files`. A parse error gives the line number only, never the parser's words, by the helper moved out of `room_guard.rs:61-80`.
- A pattern (`files`, `--list`): a `*` that is not a whole part, two of them, or one that is last. A `files` source or `--list` path that is not absolute; a `git` source's `files` that is not relative; a `git` path that is not absolute.
- No file, a file that cannot be read or is not UTF-8, a file with no entry, a `*` that matches no folder, a folder under `*` without the file, a link at or under the `*` part.
- In a `git` source, a matched entry of any mode but `100644` and `100755`, with or without a `*`: a link's blob holds its target, which would read as a name and pass every real one. The same for `120000` or `160000` at any component of a matched path from the `*` part on.
- A plain file under `*` is passed over, not an error.
- `ref` or `--ref` starting `-`, or not resolving by `git rev-parse --verify --end-of-options <ref>^{commit}`.
- `--ref` with no `git` source, or in no `git` source's repo. A repo that lacks the rev is passed over when another has it.

The configured `ref` is resolved first, then `--ref`, whose files are added to the configured ref's: `rev-parse` exits 128 for a missing rev and a broken repo alike. `git` stderr is captured and never repeated.

Git reading: `git -C <repo> ls-tree -r -t -z --full-tree <commit>` once per source and commit, then `git cat-file blob <oid>` for each matched file. Mode `120000` or `160000` at or under the `*` part is an error. Every git call removes the six variables of the Library contract and sets `GIT_NO_LAZY_FETCH=1`. It does not fetch.

- [ ] **Step 1: Write the failing tests** in `crates/brain-names/tests/it/sources.rs`, each with a temp config folder and, for git, a repo made with `git init`, `git add`, `git -c user.name=t -c user.email=t@example.com commit`:
  - `every_file_of_every_source_is_one_set_of_names`: two client folders under a `files` source, a third name in a `git` source and a fourth in `lists`; `load(..).find(text, Edge::Inside)` gives each name's line.
  - `a_git_source_knows_what_the_working_tree_lost`: commit a list, delete the file from the tree; still matched. Commit nothing new.
  - `rev_adds_a_branch_and_must_be_somewhere`: a name added on a branch is matched only with `rev: Some(branch)`; `rev: Some("nope")` errors; `rev` with no git source errors.
  - `a_source_that_cannot_be_used_is_an_error`: one case per rule bullet and per condition in it, each asserting `shown` or the error holds the source as written and neither a fixture name nor a folder name under `*`. Among them: a `git` source folder under `*` with no list, a submodule under `*`, a good list followed by a comment only list, a `git` path that is no repo, a `ref` that does not resolve, and `except` and `records`.
  - `what_is_no_error`: a plain file under `*`, two identical lists.
  - `the_configured_ref_is_read_not_head`: `ref = "main"` with another branch checked out holding a different name; only `main`'s is matched, and `rev` adds the other without dropping `main`'s. With two repos and a rev in one of them, both are still read.
  - `a_linked_list_in_a_git_source_is_refused`: `files = "names.txt"` committed as mode `120000` with `git update-index --add --cacheinfo`, so it runs on every platform.
  - `a_link_under_the_star_is_refused`: a `files` source, with `link_dir` as `crates/brain-note/tests/it/vault.rs:69` has it (a junction on Windows).
- [ ] **Step 2:** `cargo test -p brain-names --test it` fails.
- [ ] **Step 3:** Implement. `paths.rs` `expand` gains the `*` checks and the link check, so `names_lists` keeps its own path behaviour: the new checks live in a second function, `pub(crate) fn expand_source(pattern: &Path) -> anyhow::Result<Vec<PathBuf>>`, which calls `expand`.
- [ ] **Step 4:** `cargo test -p brain-names` passes.
- [ ] **Step 5:** Commit `feat(names): names.toml with files and git sources`.

### Task 4: `brain names check`

**Files:**
- Create: `crates/brain/src/names.rs`
- Modify: `crates/brain/src/main.rs` (dispatch `names` beside `people`)
- Create: `crates/brain/tests/it/names.rs`
- Modify: `crates/brain/tests/it/main.rs`

**Interfaces:**
- Consumes: `brain_names::{load, Wanted, Edge}`, `Dirs::resolve().config`.
- Produces: `pub fn main(args: Vec<OsString>) -> ExitCode`.

`brain names check [--word] [--list <path>]... [--ref <rev>] [--only-lists]`, text on stdin.

| exit | when | stdout |
|---|---|---|
| 0 | no name | `clean` |
| 1 | named | line numbers, one a line |
| 2 | unknown word or option, `--list` or `--ref` without a value, `--ref` twice, `--only-lists` with no `--list` | nothing, why on stderr |
| 3 | anything else that stops the check, a panic and a failed write included | nothing, why on stderr |

A `NoGitSource` error, downcast from `load`'s, is exit 2. Any `Source` whose `names` is an error is exit 3, naming `shown`. The lines are the union of `find` over every source. Usage text is fixed and repeats no argument, which an unquoted `*` would expand into folder names. A silent panic hook is set before anything else, so a panic message never prints, and `catch_unwind` maps it to 3. `--only-lists` resolves no folder.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/names.rs`:
  - `a_listed_name_exits_1_with_its_lines`: stdin `ok\nthe Zorblat-Widgets job\nok\nZorblatWidgets` gives exit 1, stdout `2\n4\n`; `ok` gives exit 0, `clean\n`; empty stdin gives `clean`.
  - `word_matches_whole_words_only`: `megazorblat widgetsco` is exit 1 without `--word`, 0 with it.
  - `only_lists_needs_no_config`: no `names.toml`, `--only-lists --list <file>` exits 1 and 0; without `--only-lists` exit 3.
  - `every_source_that_cannot_be_used_exits_3`: missing `names.toml`, broken one, `records = true` source, missing list; each exit 3, empty stdout.
  - `a_failed_write_exits_3`: drop the child's stdout before closing its stdin; exit 3.
  - `empty_input_with_broken_sources_exits_3`.
  - `only_lists_reads_no_config_and_needs_no_home`: a broken `names.toml` present, then `BRAIN_HOME=relative`; `--only-lists --list <file>` still answers.
  - `a_panic_exits_3`: a unit test in `names.rs` that the guarded call turns a panicking closure into 3.
  - `usage_is_exit_2`: no verb, `chek`, `--allow x`, `--paths`, `--batch`, `--only-lists` alone, `--list` with no value.
  - `rev_with_no_git_source_is_usage`.
  - `no_output_names_an_entry_or_a_folder`: over the cases above with a `files` `*` source, and also a `git` path that is no repo, a bad `ref` and a usage mistake holding an expanded folder path: stdout and stderr hold neither `zorblat` in any case nor the folder name under `*`.
  - `a_hooks_git_variables_are_not_followed`: each of the six variables set on the child to an empty repo's in turn; the `git` source's name still exits 1.
- [ ] **Step 2:** `cargo test -p brain --test it names::` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command passes.
- [ ] **Step 5:** Commit `feat(names): brain names check`.

### Task 5: Rooms check the same sources

**Files:**
- Modify: `crates/brain/src/room_guard.rs`, `crates/brain-names/src/legacy.rs` (only if `Said` must expose a word check), `crates/brain/tests/it/room_guard.rs`, `docs/rooms.md`, `ARCHITECTURE.md`

**Interfaces:**
- Consumes: `brain_names::{load, Wanted, SOURCES_FILE, Said}`.
- Produces: `impl Said { pub fn holds(&self, names: &Names) -> bool }`, whole words over the folded parts.

`Rules::names_lists` takes `#[serde(default)]`. `Guard::load` keeps the config folder. With no `names.toml`, everything is as before, an empty `names_lists` broken. With one, `names_lists` may be left out, and a guarded post is refused when a list or `names.toml` names a client, or either cannot be used. Sources are read only for a guarded post or `status`, with `lists: &[]`: `names_lists` stays on the `Listed` path alone. A refusal reads `refused: names a client in ` and the source's `shown`, or `refused: ` with `shown` and why. `status` adds one line for each source that cannot be used, or one when `names.toml` cannot. A dangling `names.toml` link counts as there.

- [ ] **Step 1: Write the failing tests** in `tests/it/room_guard.rs`:
  - `rooms_check_names_toml_beside_names_lists`: a name only in a `names.toml` source is refused, one only in `names_lists` too, `squads` takes both.
  - `a_post_0_13_0_refused_is_still_refused_through_the_command`: `brain room post` with a `names_lists` holding `#Zorb` and `A+`, beside a `names.toml`.
  - `a_name_inside_a_longer_word_posts_past_names_toml`.
  - `names_lists_may_be_left_out_beside_names_toml`: `guarded` alone posts a clean text and refuses a name; with `names.toml` removed it refuses every post.
  - `a_broken_names_toml_holds_guarded_rooms_only`: bad TOML: `bot-inbox` refused, `squads` posts, `brain status` says why, and neither output holds a name or folder.
- [ ] **Step 2:** `cargo test -p brain --test it room_guard::` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command passes.
- [ ] **Step 5: Recorded run against 0.13.2** (spec test 10): in a temp `BRAIN_HOME`, `brain init --vault <temp>` with usage off first, then with a made-up list, run the installed `brain room post` with a `rooms-guard.toml` beside a `names.toml`, once with `names_lists` and once without. Expect: with it, only listed names refuse and the `names.toml` source is not seen; without it, every post refuses. Put both outputs in the pull request body, with no home path.
- [ ] **Step 6:** In `docs/rooms.md` describe `names.toml`, `brain names check` and its exit codes as not yet released, say that `names_lists` stays while any 0.13 process runs, and in `ARCHITECTURE.md` extend the `brain-names` bullet. Commit `feat(names): rooms check names.toml`.

- [ ] **Last:** `scripts/test.sh` passes; code lines changed against the base are under 800.
