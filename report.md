# Work graph task 5, part 1: registration and post ids

Code branch: `work-graph-t5-reg`, from `origin/work-graph-1a` at `7c7ec83`. Built: the two parts named, not `work_cmd.rs`, nothing in `crates/brain-work`.

- `02bcf5c` `feat(work): a writer makes the work tables in brain.db`: `BRAIN_WORK_MIGRATIONS` in `writer_index` (`daemon.rs`) and in the usage tests' `make` (`usage.rs`), the `brain-work` dependency, `Cargo.lock`, the vault test.
- `1144c63` `feat(room): room read and room new print each post's id`: `post_lines` in `cli.rs`, the room tests, `docs/commands.md`. A post with an id shows `[id <id>]` before its kind and title. One with none shows nothing, or its path when a mark names it, as before.

## Tests

Linux container, as an ordinary user (uid 1000) in a copy of the checkout, ONNX Runtime from `scripts/fetch-ort.sh`.

- Red, before the code: `a_writer_start_has_every_namespace`, `room_read_and_new_print_each_post_id`, `room_read_without_supersedes_is_unchanged`, `replaced_plan_is_shown_overtaken_in_room_read`: 4 run, 0 passed, 4 failed, each on the missing `"work"` or the missing id.
- Green, part 1: the vault test, 1 run, 1 passed.
- `cargo nextest run -p brain`, first run with both parts: 1858 run, 1826 passed, 32 failed. 5 of them were older room tests that spell out a post's line (below); 27 need the models.
- After those 5 were changed, the room, watch, scheduled, slips and listen tests: 368 run, 368 passed.
- `cargo nextest run --workspace --locked --no-fail-fast` at `1144c63`: 3578 run, 3498 passed, 80 failed, 14 skipped. **Not a clean run.** The network refuses `huggingface.co`, so the build used filler files through `LL_RERANKER_MODEL_PATH` and `LL_RERANKER_TOKENIZER_PATH`, and the embedding model could not be fetched. The 80 are 52 in `brain-index`, 1 in `brain-serve` and 27 in `brain`. 77 of them say the model or its tokenizer could not load. The other 3 are `daemon::a_recheck_scores_only_what_the_last_one_did_not` and `daemon::failed_rechecks_forget_what_they_no_longer_ask_for` (0 pairs scored) and `rerank::tests::the_fingerprint_names_the_bytes_compiled_in` (the filler's bytes). The base commit was not run the same way, so that all 80 are the models' is read from their messages, not shown by a run.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --all --check` and the dash check: pass (the commit hook, both commits). Clippy with `--features team-sync` was not run.
- `scripts/slips-replay.test.py target/debug/brain`: pass.

## What the plan got wrong or leaves open

1. **Order against task 4.** The plan has task 4 tighten the owner, target and date CHECK in `0001_work.sql` on the ground that no build applies the file until task 5 registers it. This branch registers it, and `work-graph-1a` still has the looser CHECK. The edit is on `work-graph-t4b`. A `brain.db` made by a build of this branch alone keeps the looser table, since the step is recorded as applied. So task 4 must merge before this or with it, and a data folder a build of this branch has opened should not be kept.
2. **More room tests change than it names.** It names the new test and task 1's golden bytes. Also changed, each to expect the real id: `read_shows_the_last_posts_newest_last_and_marks_none_seen`, `new_shows_each_post_once_per_reader`, `an_unknown_kind_is_refused_at_post_and_read_as_an_ask`, `read_shows_the_session_beside_the_author_and_unstamped_where_there_is_none`, `room_post_stdin_reads_the_text`. `the_post_a_mark_names_shows_that_id` asserted that no other post shows an id, the opposite of this task, so `room_read_and_new_print_each_post_id` replaces it.
3. **The golden bytes are in `room.rs`**, not in files of their own.
4. **`docs/rooms.md` is not in task 5's list and is now wrong.** It says the two commands show the id only on the new post "and show neither on any other post". Not edited. It should read: "The two commands show each post's id, as `[id <id>]` before its title; a post written by hand with no id shows its path, as `[path <path>]`, when a mark names it."
5. **`ARCHITECTURE.md` is not in task 5's list and is now wrong.** The `brain-work` line ends "Nothing writes or calls it yet, and no daemon makes its tables." The daemon now makes them. Not edited.
6. Line numbers have moved: `writer_index` is at `daemon.rs:348` and `post_lines` at `cli.rs:1635`.

`work-graph-t4b` edits the same `docs/commands.md` line and a neighbouring test in `room.rs`; the `commands.md` line will conflict and needs both changes.
