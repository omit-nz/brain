# Tests guard: report, first round

Both parts are done and pushed as fast forwards, with no pull request opened. Neither has run on a Mac or on Windows.

main moved to `8626225d14d32d25ab87552b31f00b6eadc2a5fe` after I had merged `49ed50ff`. Both branches still merge with it without a conflict, which I tried with `git merge-tree`; I did not merge it or test that result. The diffs against main below are against `49ed50ff`, the main that is merged.

## Part A: main into `fix/one-daemon-one-home`

- Head: `636211332f5d61c88c1398728132b38b16f34bc6`, one merge commit with the parents `7a632f4b88157ba932e9d3befeeb8db6898da069` and `49ed50ff2a601734cf178188cf83fae903051712`, pushed as a fast forward.
- `git diff --shortstat origin/main`: `10 files changed, 419 insertions(+), 10 deletions(-)`, the same as before the merge.

What became of it:

1. **The conflict in `ARCHITECTURE.md`.** main's new paragraph about pull requests and the branch's sentence about the account's own home folder are both there, once. Together they made the file 9013 bytes, and its rule allows 9000. So the end of the branch's own sentence is shorter: "in the user database, which a debug build takes from `BRAIN_TEST_ACCOUNT_HOME`" is now "in the user database (a debug build: `BRAIN_TEST_ACCOUNT_HOME`)". The file is 8998 bytes. Nothing of main's was cut.
2. **Merged without a conflict and wrong together: nothing found.** `ARCHITECTURE.md` is the only file both sides changed. main's other changes are the short team sync run on macOS and Windows with its rule, two optimised pattern crates, and two speed reports. The branch adds no code behind `team-sync`, so its macOS tests stay in the run of the shipped build, which a ready pull request still runs whole on a Mac.

Checks, on the merge commit:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass.
- macOS target: `cargo clippy --all-targets -- -D warnings` for `aarch64-apple-darwin` on `brain` and `brain-platform`, tests included: passes. A stand-in made empty C objects, and nothing was linked.
- Repository rules: pass.
- `cargo nextest run --workspace --locked`, as a user who is not root: 3910 run, 3881 passed, 29 failed, 15 skipped. All 29 need the embedding model, which the network here refuses (huggingface.co). I ran the same 29 on `7a632f4b` too: all 29 fail there.

Failing, all for want of the model:

- `brain-index::it`: `telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`
- `brain::it gaps::`: `a_gap_names_the_closest_notes`, `a_one_word_search_with_the_runtime_lists_the_note_holding_it`, `search_with_the_runtime_lists_only_what_answers`, `with_the_runtime_a_gap_is_filled_only_by_an_answer`
- `brain::it mcp::`: `a_one_word_search_answers_from_a_past_session`, `a_reranked_gap_lists_the_closest_notes`, `a_save_never_takes_back_a_shared_search_gap`, `a_save_sent_while_another_judges_still_takes_its_gap_back`, `a_search_before_a_save_leaves_no_gap_the_save_answers`, `a_session_fence_names_its_id_project_date_and_title_and_cuts_at_4000`, `a_session_hit_never_fills_a_gap`, `a_store_that_cannot_be_read_is_said_and_notes_still_answer`, `a_transcript_never_reaches_search_company`, `an_agent_hit_says_so`, `an_older_note_names_the_newer_to_the_ai_and_the_terminal`, `hostile_transcript_text_reaches_the_ai_fenced_and_clean`, `long_notes_still_leave_room_for_sessions`, `newer_schema_outside_managed_install_reports_actionable_reload_message`, `no_reranker_means_no_session_hits`, `no_tool_can_flood_a_session`, `search_answers_from_a_past_session`, `search_with_the_runtime_offers_only_what_answers`, `switched_off_returns_no_session_text`
- `brain::it sessions::`: `a_delete_purges_the_calls_that_named_it`, `a_purge_that_failed_is_done_by_what_runs_next`, `a_refused_delete_still_does_the_purge_that_is_owed`, `a_session_searching_is_shown_others_and_never_itself`, `the_daemon_says_a_purge_it_cannot_do_once`

The reranker the build compiles in was cut out of this repository's own v0.13.2 Linux release; both files match the SHA-256s in `crates/brain-index/build.rs`.

Not run for part A: anything on macOS or Windows, the `team-sync` feature, the script tests, the doc tests, the desktop screen tests, and the stand-in run of the macOS tests, whose code the merge does not touch.

## Part B: `guard-tests-throwaway-home`

- Head: `a1244857011657b3ce98cd1d39a351b3ac2849d0`, two commits on `7c5b6f4178c0a1e81a7276ffbd50570ad291d16e`: the merge of part A (`89efb32f`) and the change.
- `git diff --shortstat` against main (`49ed50ff`): `35 files changed, 1205 insertions(+), 170 deletions(-)`
- Against part A's head: `28 files changed, 793 insertions(+), 167 deletions(-)`
- The change alone: `16 files changed, 392 insertions(+), 676 deletions(-)`, so **284 lines fewer**.

### The points

1. **Merged**, with no conflict. One thing was wrong together: part A's `BRAIN_TEST_ACCOUNT_HOME` is set in `confined` and not in `throwaway.py`, which the rule that both name the same variables refused. That rule is gone (point 7), and the script needs no such variable: a throwaway brain it starts is refused `brain start`, which is right.
2. **Turned round, and it held.** `BRAIN_TEST_REAL` is now `BRAIN_TEST_TEMP` and names the temporary folder.
   - brain and the script refuse unless `HOME` (and `USERPROFILE`), the data folder, the config folder, and `CODEX_HOME` and `CLAUDE_CONFIG_DIR` when set, are each strictly inside it. Rust compares canonical paths. Python asks the disk whether two folders are the same one.
   - What is not there yet can only be taken by name. So brain refuses a `..` in that part, and a link that leads nowhere.
   - The temporary folder itself is refused when it is the root of a disk, or is or holds the account's own home folder. brain asks the user database for that folder (the system's profile folder on Windows), so a made-up `HOME` does not hide it. The harness also refuses a temporary folder that is the `HOME` it runs with.
   - Kept: under nextest with no harness is refused, an empty name counts as none, a release build never asks, a developer's own cargo run is not refused, and the script refuses an unset or empty variable.
   - Gone: both lists of real folders, their XDG and client cases, `Dirs::of_the_account`, the two rules that compared the lists, and `assert_isolated_dir` in `perf-bench.py`.
   - `confined` and the script still take the XDG variables away from the brain they start. That is the harness, not the guard: a test that removes `BRAIN_HOME` would otherwise be refused on a computer that sets them.
   - **No test keeps a store outside the temporary folder**, so no exception was needed. Models that a test loads in its own process stay in `target/`, as before. That is no brain's store and the guard does not look at it.
   - `nix`, which part A took on macOS, is now a dependency of `brain-platform` on every Unix. The lockfile does not change.
3. **Done, and it follows from 2.** Tests in both guards for `CODEX_HOME` and `CLAUDE_CONFIG_DIR` at the home folder itself. For a disk that ignores case the script's test stands one in, by answering `stat` and `lstat` in small letters, because CI runs that test on Linux alone.
4. **Done.** The docstring says that only a debug build reads `BRAIN_OPEN`, `BRAIN_TEST_DIALOG` and `BRAIN_OSASCRIPT`, so a released brain can open a window or an app, and that any build reads `BRAIN_LAUNCHCTL` and `BRAIN_AGY`.
5. **It refuses that folder, so it now uses the shared check.** `slips-replay.py` reads a `--rooms` and `--data` only inside the temporary folder, and says to copy them there. The hole for `XDG_DATA_HOME` closes with it. The original rooms folder, which the old check never looked at, is now refused too.
6. **None did, so there is one.** `a_folder_that_holds_the_accounts_home_is_no_temporary_folder` ends with a brain in the account's own home folder, which is refused. It runs `--version`, so with the guard gone it still changes nothing.
7. **Repository rules.**
   - Dropped: `both_guards_protect_the_same_client_folders` and `both_guards_name_the_store_brain_keeps`, since there are no lists left to compare.
   - Dropped: `confined_and_throwaway_py_name_the_same_variables`. It needed an exception for part A's variable, and read both files by their exact layout. What mattered in it is now in `confined_isolates_external_binaries`, renamed `both_harnesses_isolate_external_binaries`: the stand-in programs, the two client variables and the guard's own variable must be named in both. A new stand-in must be added to that rule's list by hand.
   - Kept, much shorter: no script but `throwaway.py` sets `BRAIN_HOME`. A new live check that makes its own home is a likely mistake, and nothing else catches it for a released brain. It no longer looks for a script that sets `HOME` alone.

### Tests that failed before

Against the guard of `89efb32f`, in a throwaway copy with only a shim for the renamed function, 6 of the 8 tests in `throwaway::` fail:

- `a_test_brain_outside_the_temporary_folder_is_refused`
- `a_store_the_xdg_folders_put_outside_is_refused`
- `a_test_hook_outside_the_temporary_folder_is_refused`
- `a_folder_that_holds_the_accounts_home_is_no_temporary_folder`
- `a_path_that_leads_out_of_the_temporary_folder_is_refused`
- `a_confined_brain_is_told_the_temporary_folder`

The other two hold what is kept: `a_brain_a_test_starts_without_the_harness_is_refused` and `a_throwaway_run_passes`.

Because the variable changed its meaning, I also broke the new guard one part at a time. Each break fails one named test: no check of the account's home, `..` let through, a dangling link let through, not strictly inside, no client variables, no config folder.

- `throwaway.test.py` on the old script: 11 cases fail, among them `CODEX_HOME` and `CLAUDE_CONFIG_DIR` at the home folder itself, and then it stops for want of the new function. The cases for a disk that ignores case fail when the script compares names instead of asking the disk.
- `slips-replay.test.py` on the old script: the three new cases fail (`--data` in a set `XDG_DATA_HOME`, `--data` through a link, `--rooms`).
- The `perf-bench.py` test and the reworked repository rules were not run against the old code.

### Checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`: pass, also as the pre-commit hook. Clippy for `brain-usage` on wasm passes.
- macOS target: clippy with `-D warnings` on `brain` and `brain-platform`, tests included, passes. C objects were stand-ins and nothing was linked.
- Windows target: the same, for `x86_64-pc-windows-gnu` with a real C compiler, passes. CI builds `x86_64-pc-windows-msvc`, which I did not try.
- Repository rules: pass.
- `cargo nextest run --workspace --locked`, as a user who is not root: 3920 run, 3891 passed, 29 failed, 15 skipped. **The 29 are the same 29 as in part A**, by name, all for want of the embedding model. They fail on `7a632f4b` too. I did not run the suite on `7c5b6f41`.
- With `team-sync`: the tests it adds and the guard's own, 13 run, 13 passed. The doc test run passes; it holds no tests.
- Every script test of CI's `scripts` job, shellcheck among them, and `slips-replay.test.py` with the built brain: pass. `throwaway.test.py` failed the first time as a user who is not root: a case of mine expected `/` to be writable. I moved it to where it does not matter, and it passes.
- By hand: `room-wake.py` in watch mode with two posts runs through on the debug brain, and `throwaway.py` refuses the released 0.13.2 a store in the home folder.
- Stand-in run of the macOS tests: in a throwaway copy, never committed, the macOS conditions in `brain-platform`'s `service.rs` and in `service.rs` and `mcp.rs` of brain's tests were switched to Unix. All of `service::`, `setup::`, `setup_window::` and `throwaway::`, and every test in `brain::it` with "yes" or "updating" in its name: 193 run, 193 passed.

Not run: anything on macOS or Windows, `install.test.ps1` and the new CI step before it, the full suite with `team-sync`, the desktop screen tests, `push-wake.py` itself (it needs a Claude Code token), `perf-bench.py` against a real brain, and `sign-macos.test.sh`.

### PR text

Title: `test: start every throwaway brain inside the temporary folder or not at all`

#### What changed and why

A test or a live check script could start brain in the real home, store or client config of whoever ran it, when one variable was missing or wrong. Now such a brain refuses to start.

The harness names one folder, the system's temporary folder. brain refuses unless its home folder, data, config, and Codex's and Claude Code's folders when they are named, are all strictly inside it, with links followed. The temporary folder is refused when it is the root of a disk, or is or holds the account's own home folder. A brain a test starts past the harness is refused too.

- `confined` in `crates/brain/tests/it/main.rs` does this for the tests, and `brain_platform::throwaway` checks it, in a debug build only.
- `scripts/throwaway.py` does the same for the live checks, before brain starts, because they may start a released brain. `eval-search.py`, `perf-bench.py`, `push-wake.py`, `room-wake.py`, `slips-replay.py` and `upgrade-check.sh` go through it.
- `push-wake.py` runs its Claude Code sessions in a home folder of their own, so it needs `CLAUDE_CODE_OAUTH_TOKEN` and refuses to start without it.
- `slips-replay.py` reads only copies in the temporary folder.
- `install.test.ps1` refuses to run outside CI, because it edits the user's PATH.
- Models that a test loads in its own process go to `target/`, not to the home folder.
- `nix`, already in the lockfile, is now a dependency of `brain-platform` on every Unix, to ask the user database for the account's home folder.

This builds on `fix/one-daemon-one-home`, which must merge first. There, only a brain in the account's own home folder may change the daemon, and this guard never lets a test run in that folder.

#### What a person sees

Nothing. A release never asks any of this, and a developer's own `cargo run` is not refused.

Somebody who works on brain sees a refusal that names the variable to set. They now copy the rooms and data folders into the temporary folder for `slips-replay.py`, and set a token for `push-wake.py`.

#### What has run

On Linux: format, clippy, the repository rules, every script test and the whole workspace, where 29 tests fail for want of the embedding model, which could not be fetched there. The same 29 fail without this change. The code and its tests lint for macOS and Windows. The macOS tests of the daemon and of setup passed on Linux, in a throwaway copy with the macOS conditions switched.

#### What is open

- Nothing has run on a Mac or on Windows, and CI has not run on this branch.
- If somebody's `HOME` is not their account's own and lies inside the temporary folder, the guard takes it for a throwaway one.
- `perf-bench.py` used to take `/tmp` as well as the system's temporary folder. On a Mac those differ, and `/tmp` is now refused there.
- A released brain started by a live check can still open a window or an app: only a debug build reads the variables that stop it.
- `push-wake.py` has not been run with real sessions since it changed.

#### Vision

Serves principle 5, local first: no test or live check writes to the store or the client config of the person who runs it. Also principle 2, never in the way: a test cannot take or stop their daemon. It bends none, and a person has nothing new to do themselves.

#### Personal details

None in the title, the body, the commits or the files.
