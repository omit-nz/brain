# Task 4, last items: report

Branch `work-graph-t4b`, from `work-graph-t4` at ce21610256. Head a744b0d1.

## The five items

1. `set_follow_up_post` refuses a second call: already in ce21610256 (`AND follow_up_post = ''`), held by `verbs::a_second_follow_up_post_is_refused`. Nothing added.
2. The owner, target and date CHECK covers `done`: already in ce21610256, held by `verbs::done_without_an_owner_is_refused_by_the_database`. Nothing added.
3. `WriteError::Failed` prints "outer: inner": the code already did, no test held it. Added `records::a_failed_write_says_what_was_tried_and_why_it_failed` (84c127b3). It passed on the code as it stood; it was shown red by printing the error plainly for one run (`left: "outer"`, `right: "outer: inner"`), then restored.
4. Release note: `docs/release.md`, new section "Notes for the next release" (bf26c1fd, corrected in a744b0d1: the first wording wrongly said `brain update` never restarts the daemon; bf26c1fd's commit message still says so). The repo has no changelog. A release's notes are made from pull request bodies by `scripts/release-notes.sh`, and `docs/release.md` keeps the paragraph to paste. So the note is published only if somebody pastes it into the pull request that sets the version.
5. The `--replaces` rule (76a25d94): a post marks another as replaced only when both have the same author. No migration, and no public verb signature changed.

## Item 5: what was decided and what is left

- Task 1's code cannot tell an agent's post from a person's, so the same author is required for every post, a person's included. A post carries `session` only when Claude Code set its session id. A post from another tool through `room_post` has none and by default is signed with the person's own name, which is what a post typed by the person looks like.
- "Same author" is `asks::name`, the comparison brain already uses for names: case, a leading "the", a trailing "lane", a session id and `(scheduled)` are left aside. A held post therefore still replaces its author's own post.
- An author name is chosen by the caller, so an agent that signs with another agent's name still passes. The rule stops a mistake, not a forgery.
- `room post --replaces` still accepts another author's post. It writes `supersedes` and marks nothing. The rule is applied on reading only, as asked, so the poster is not told.
- `room::overtaken` applies it for `room read`, `room new`, `room_read`, `room_new`, `room_join`, watches and hooks. Another author's later post cannot hide the author's own replacement there.
- Search with rooms (`--rooms`, `include_rooms`) works its marks out in the index, which holds no author. `room::unmark_other_authors` reads the two posts of each mark found and takes the mark off when the authors differ or a post cannot be read. Two limits remain: the other author's post is still listed above the old one, and when both the author and somebody later replaced a post, the old post shows no mark at all. Closing them needs the author in the index, which is a migration.
- Four existing tests changed fixtures. `replaces_takes_only_an_id_the_mark_will_match`, `a_watch_marks_a_post_only_beside_the_one_that_replaced_it`, `held_post_keeps_replaces_and_old_held_file_still_parses` and `a_held_post_overtakes_a_replacement_posted_while_it_waited` replaced a post by another author; they now use one author. What they assert is unchanged.
- `docs/rooms.md`, `docs/commands.md` and the help of both `replaces` arguments say it.

## Tests

Red before the change (`cargo nextest run -p brain`, the replace, supersede and overtake tests): 59 run, 57 passed, 2 failed, the two new ones: `room::only_a_post_by_the_same_author_marks_the_one_it_replaces` and `room::search_with_rooms_does_not_mark_another_authors_post` (its `search_my_brain` half was added after that red run, so that half was never seen red). After: 59 run, 59 passed.

Whole workspace, as an ordinary user, at 76a25d94 (bf26c1fd and a744b0d1 change only `docs/release.md`), built once and run from a nextest archive:

    3642 tests run: 3557 passed, 85 failed, 14 skipped

This is not a green run. The same 85 tests were run at ce21610256 in the same setup and all 85 fail there too, so none is new.

- 80 are in `brain` (27), `brain-index` (52) and `brain-serve` (1). This machine cannot reach huggingface.co, so the build used placeholder files for the reranker model and its tokenizer, and the embedding model could not be downloaded. The failures read were a failed model download, an unreadable model or tokenizer, or search and recheck results with no reranker. They were not all read one by one. They need a run where the models can be fetched, such as CI.
- 5 are in `brain-platform` (file ids). They write under the build folder, which the ordinary user could not write to. With that folder opened, the same 5 were run again: 5 passed.

`cargo clippy --workspace --all-targets --locked -- -D warnings`: clean. `cargo fmt --all --check`: clean.

Not run: the search regression gate (private cases, Mac only) and the `team-sync` feature build.

## What the plan got wrong

- It says an update restarts the daemon. That holds for a daemon that updates itself and for one started at login on a Mac, which `brain update` restarts. A daemon run any other way, such as `brain daemon` in a terminal, stays on the old version after `brain update` and posts a held `--replaces` post without `supersedes`. The release note says so.
- Task 1 lets any post replace any other in its room and names no author. A mark made by another author was possible until this change.
- Task 1 has one implementation of "overtaken" serve rooms and search. The author rule cannot live there without the author in the index, so search needs the second step above.
