# Tests guard: report, first round

Part A is done and pushed. Part B is under way and follows in this file.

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
- `cargo nextest run --workspace --locked`, as a user who is not root: 3910 run, 3881 passed, 29 failed, 15 skipped. All 29 need the embedding model, which the network here refuses (huggingface.co). They are the same number in the same groups as the round before reported on `7a632f4b`; I had not run them on `7a632f4b` myself when this was pushed.

Failing, all for want of the model:

- `brain-index::it`: `telemetry::the_embedder_asks_for_no_telemetry_as_it_loads`
- `brain::it gaps::`: `a_gap_names_the_closest_notes`, `a_one_word_search_with_the_runtime_lists_the_note_holding_it`, `search_with_the_runtime_lists_only_what_answers`, `with_the_runtime_a_gap_is_filled_only_by_an_answer`
- `brain::it mcp::`: `a_one_word_search_answers_from_a_past_session`, `a_reranked_gap_lists_the_closest_notes`, `a_save_never_takes_back_a_shared_search_gap`, `a_save_sent_while_another_judges_still_takes_its_gap_back`, `a_search_before_a_save_leaves_no_gap_the_save_answers`, `a_session_fence_names_its_id_project_date_and_title_and_cuts_at_4000`, `a_session_hit_never_fills_a_gap`, `a_store_that_cannot_be_read_is_said_and_notes_still_answer`, `a_transcript_never_reaches_search_company`, `an_agent_hit_says_so`, `an_older_note_names_the_newer_to_the_ai_and_the_terminal`, `hostile_transcript_text_reaches_the_ai_fenced_and_clean`, `long_notes_still_leave_room_for_sessions`, `newer_schema_outside_managed_install_reports_actionable_reload_message`, `no_reranker_means_no_session_hits`, `no_tool_can_flood_a_session`, `search_answers_from_a_past_session`, `search_with_the_runtime_offers_only_what_answers`, `switched_off_returns_no_session_text`
- `brain::it sessions::`: `a_delete_purges_the_calls_that_named_it`, `a_purge_that_failed_is_done_by_what_runs_next`, `a_refused_delete_still_does_the_purge_that_is_owed`, `a_session_searching_is_shown_others_and_never_itself`, `the_daemon_says_a_purge_it_cannot_do_once`

The reranker the build compiles in was cut out of this repository's own v0.13.2 Linux release; both files match the SHA-256s in `crates/brain-index/build.rs`.

Not run for part A: anything on macOS or Windows, the `team-sync` feature, the script tests, the doc tests, the desktop screen tests, and the stand-in run of the macOS tests, whose code the merge does not touch.
