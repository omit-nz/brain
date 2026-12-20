# PR 372 fix round 4

Branch feat/people-wiring, started at 516d352d79. Final head pushed: ea5b5009ee60dd0f01df55a5d4773c9f90aad986.

## Item 1: Windows red (consent.rs unreadable request test)

- b4d6413e put `#[cfg(unix)]` on `a_repeat_while_the_request_cannot_be_read_is_written`, as asked.
- The gate then failed `brain-repo-rules::source platform_code_lives_in_one_crate`: "crates/brain-index/src/people/consent.rs: cfg(unix) outside brain-platform". The repo allows platform cfgs only in brain-platform, so the cfg would have turned all three test jobs red.
- ea5b5009 replaces the cfg with the runtime check this repo already uses outside brain-platform (`std::env::consts::FAMILY == "windows"`, as in crates/brain/src/connect.rs and crates/brain/tests/it/connect.rs). The test returns early on Windows, with the one-line comment "A file where a directory should be reads as NotFound on Windows." On Unix it runs in full, and the `assert_ne!(err.kind(), NotFound)` is unchanged. Production code is unchanged.
- Difference from the request: the test is skipped by a runtime check, not by `#[cfg(unix)]`. On Windows it reports as passed, not as filtered out.

## Item 2: Linux and macOS red (every_shipped_source_file_is_listed_once)

- 2b8d8f23 merges origin/main (37430d1a) into the branch. It merged with no conflicts.
- c8980bd5 lists crates/brain-platform/src/screen/linux/{mod,session,logind,atspi}.rs once each in `SOURCES`, next to the other screen files, as `Not(BRAIN_INTERNAL)`, like screen/mod.rs, catalogue.rs and probe.rs.
- The gap: main has no `SOURCES` table and lists no screen files anywhere (screen_read.rs only scans the screen folders for reads of text or pixels). Only this branch has the table and `every_shipped_source_file_is_listed_once`, so main's four new Linux files went unlisted. No file was listed twice.
- Before c8980bd5 the test failed with those four files "not listed once". After it, the test passes. It also passes in the full nextest run below.
- The branch's own additions are all still there: the people wiring classifications, the lift rules, `calls_lift` and the planted sources.

## Items 3 and 4: calls_lift braced imports (b06627727d94db44bf71c306fa6c9f0987f8683b)

- Tests first. Two new planted sources in `only_the_daemon_lifts_a_no`:
  - m.rs `use brain_index::people::{consent::{a, b}, lift};`, expected refused.
  - n.rs `use brain_index::people::{consent::*};`, expected to pass.
- On the old code the test failed: m.rs was missed and n.rs was flagged.
- Fix: a new `braced` helper reads the group up to its matching brace and splits its top-level items. Only a top-level `*` or `self as` counts as a star or rename of people. A `lift` name anywhere in the group is still refused.
- `people::*` (h.rs) and `people::{*}` (k.rs) are still refused.
- Left as is, by design: an unreadable request path writes a row on every repeat.

## Gate (at ea5b5009, run as root in the container)

- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- The pre-commit hook (dash check, fmt, clippy) ran before every commit. No hook was bypassed.
- `cargo nextest run -p brain -p brain-index -p brain-platform -p brain-repo-rules --locked --no-fail-fast`, with ORT_DYLIB_PATH from scripts/fetch-ort.sh: 2869 run, 2851 passed, 18 failed, 12 skipped.
  - brain: 1784 passed, 14 failed
  - brain-index: 854 passed, 4 failed
  - brain-platform: 103 passed, 0 failed
  - brain-repo-rules: 110 passed, 0 failed
- All 18 failures are permission tests that fail when run as root. The same 18 were run on origin/main 37430d1a in a worktree and fail the same way (18 run, 0 passed). The two lists are identical:
  - brain-index::it edges::a_note_that_fails_to_read_keeps_its_row
  - brain-index::it floor_view::drift_names_a_place_brain_cannot_read_as_unreadable
  - brain-index::it store::withheld_note_scrubs_confirmed_words_from_copies_v_backups_unreadable_and_legacy_archive
  - brain-index::it vaults::a_permission_denied_recorded_folder_asks_rather_than_rebinds
  - brain::it confirm::a_refused_confirm_says_so_and_still_follows
  - brain::it follow::clearing::an_archived_copy_under_an_unreadable_folder_is_named
  - brain::it follow::clearing::what_it_cannot_look_at_holds_nothing
  - brain::it follow::restore::a_copy_path_that_cannot_be_read_is_said_and_left
  - brain::it follow::restore::an_archived_file_that_cannot_be_read_is_said_and_left
  - brain::it import::clear::a_note_that_cannot_be_written_is_named_and_stays_brains
  - brain::it import::clear::a_note_that_could_not_be_written_is_told_from_one_that_moved
  - brain::it import::clear::a_vault_that_cannot_be_read_is_an_error
  - brain::it room::one_unreadable_room_is_named_and_the_rest_listed
  - brain::it room::posts_stay_new_when_the_seen_set_cannot_be_written
  - brain::it share::a_request_that_cannot_be_released_after_its_window_opened_is_said_twice
  - brain::it slips::a_case_waits_for_its_asks_file
  - brain::it slips::a_case_waits_for_its_asks_room
  - brain::it slips::slips_that_fail_to_post_use_up_no_cap

## Not fixed or not checked

- Everything asked was done. The one change from the request is item 1's runtime skip instead of `#[cfg(unix)]`, for the reason above.
- The Windows run was not checked here. The runtime check is the pattern this repo already uses, and clippy is clean.
