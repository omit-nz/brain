# A write by hand into the vault or a memory folder is refused

Branch `cloud/hand-write`, from main at `3fa88b49`. The code is at `ecb56b95`; this report is the commit after it.

**State:** every test that can run without the models passes on Linux. 85 tests need a model that could not be fetched, so they did not run properly, and neither did anything on macOS or Windows. No CI run has seen this branch (see "Not run").

## What it does

`brain hook pre-write` runs before Claude Code's `Write` and `Edit`, from the plugin's `PreToolUse` hook (matcher `Write|Edit`). It refuses:

1. A new file in the vault or in a Claude Code memory folder.
2. Any change to a memory index: `MEMORY.md`, or a file whose name starts with `_`, in a memory folder.

A change to any other file that exists passes, so a correction is not blocked. What the vault's own walk leaves out is open, except brain's own `.brain` and `.brain-floor.toml`. It reads the path of those two tools and nothing else: no shell line, no new setting, nothing recorded. It always exits 0, and a call it cannot read passes.

Size: `pre_write.rs` is 387 lines, about 200 of them code and the rest its tests, and `tests/it/pre_write.rs` is 332. The old branch had 694 lines of source and 1,420 of tests. The whole diff before this report is 15 files, 779 lines added.

## Tests

| Run | Result |
|---|---|
| `scripts/test.sh`'s command over the workspace, `--no-fail-fast` | 4,717 run, 4,611 passed, 106 failed, 15 skipped |
| The same 106 on plain main | all 106 fail there too |
| Those 106 as a user that is not root | 21 pass; the other 85 need a model |
| `-p brain --features team-sync` | 2,365 run, 2,319 passed, 46 failed, all 46 among the 106 |
| The 26 `pre_write` tests (10 unit, 16 through the binary) | all pass |
| fmt, clippy with `-D warnings`, the dash check, doc tests, `hooks`, `changed` and `ci-queue` script tests | pass |

- The build compiles the reranker in, and its host is refused here. The build's own variables (`LL_RERANKER_MODEL_PATH`, `LL_RERANKER_TOKENIZER_PATH`) named placeholder files with no model in them, outside the repository. ONNX Runtime was the real one, from `scripts/fetch-ort.sh`.
- Each check in the guard was taken out alone and the `pre_write` tests run: 32 changes. 25 turned a test red. Two showed checks that decided nothing, which were removed. Five showed a missing case, which was added, and each of the five is now red without its check.
- A `Write` of 6 MB is answered in about 30 ms with the process start, in a debug build. The old branch took 125 ms.

## Old findings it covers

From the comments on PR 364, by the date (UTC) of the comment and its label there. Tests marked "it" are in `tests/it/pre_write.rs`, the others in `pre_write.rs`.

| Finding | Test |
|---|---|
| 12-20 04:48 M1: a new file in a memory folder that is a link | it `a_memory_folder_is_kept_under_its_name_and_where_it_leads` |
| 12-20 04:48 M4 (second half), 12-22 11:02 I3 (`LONGEST`): a path of very many parts | `a_path_too_long_to_open_is_taken_by_its_words` |
| 12-20 06:07 M4: an empty vault names nothing | `a_folder_with_no_name_keeps_nothing` |
| 12-20 23:22: only Claude Code's own memory folders, never a code folder | `a_memory_folder_is_only_one_of_claude_codes_own_places`, it `the_followed_projects_folder_is_kept_and_a_code_folder_is_not` |
| 12-20 23:22: an index is refused, another existing file passes | `a_file_that_exists_can_be_changed_and_a_memory_index_cannot`, it `a_change_to_a_file_passes_and_one_to_a_memory_index_does_not` |
| 12-22 11:02 M3 (second half), 12-23 09:25 minor 3: a memory folder inside the vault is a memory folder | `a_memory_folder_in_the_vault_is_a_memory_folder` |
| 12-22 11:02 M5: the refusal names only commands that exist | `the_refusal_names_only_what_exists` |
| 12-22 11:02 M7: one `MEMORY.md` constant | shared with the trim |
| 12-22 11:02 M8: nothing is recorded | it `the_hook_records_nothing` |
| 12-22 12:22, 12-23 09:25 important 2: what the walk skips is open | `what_the_walk_of_the_vault_leaves_out_is_open` |
| 12-22 12:34 M1: `.brain` and floor files | `a_dot_file_brain_keeps_in_the_vault_is_refused_where_brain_reads_it` |
| 12-22 12:34 M2: a link to a file not there yet, and `..` after a link | it `a_link_to_a_file_that_is_not_there_is_that_file`, it `two_dots_after_a_link_are_judged_both_ways` |
| 12-22 12:54 I1: a link to itself ends | it `a_link_to_itself_ends` |
| 12-22 20:05 G1, 23:02 I1: brain's own names in any case | `a_name_brain_keeps_is_that_name_in_any_case` |
| 12-22 20:05 G3: a link to a memory index | it `a_link_to_a_file_that_is_not_there_is_that_file`, it `a_memory_folder_is_kept_under_its_name_and_where_it_leads` |
| 12-22 20:05 G6: `CLAUDE_CONFIG_DIR` | it `the_config_folder_claude_code_runs_on_is_kept` |
| 12-22 20:05 G10 (first half): a link out of the vault passes | it `a_linked_folder_is_judged_where_it_leads` |
| 12-22 20:05 G12: a relative path is from the call's folder | it `a_path_with_no_root_is_from_the_folder_of_the_call_and_a_tilde_is_home` |
| 12-22 20:05 G15: the connect test holds the hook | `connect_installs_the_plugin_beside_the_mcp_server`, and `the_plugin_is_a_thin_door` |
| 12-22 23:02 N2: a call with no path | it `a_call_of_another_tool_or_of_another_shape_passes` |
| 12-22 23:02 N5: a large payload | not a test; timed above |
| 12-23 01:59 G9: the length is asked at each link | it `a_link_to_a_path_too_long_to_open_is_not_looked_for` (Linux only) |
| 12-23 01:59 G10: `~` in a `file_path`, a stated limit before | it `a_path_with_no_root_is_from_the_folder_of_the_call_and_a_tilde_is_home` |
| 12-23 09:25 minor 4: an `Edit` that would create a file, open until now | it `a_new_file_in_the_vault_or_a_memory_folder_is_refused` |
| 12-22 12:34 M3, 12:54 M1, 12-23 01:59 G11: the docs and the module text | `docs/memory.md`, `docs/connections.md`, `docs/traces.md`, `ARCHITECTURE.md` |

`..` stopping at a root or a drive, `C:/`, and a colon in a name (12-22 20:05 G5, 23:02 I4, 12-23 01:59 G3) came from handling paths as text. The guard uses the standard library's paths instead. The root is tested; the Windows forms are not.

## Old findings that fall away

**No shell line is read**, so nothing is left of:

- 12-20 04:48: I1, I2, I3, M3, M4 (the nested `find`), M5, M6
- 12-20 06:07: I1, I3, M1, M3
- 12-22 11:02: I1, I2, I3 (all but `LONGEST`), M1, M2, M4, M6
- 12-22 11:20 and 11:40: every item
- 12-22 20:05: G7, G8, G9, G11, G14
- 12-22 20:21: M1, M3, M4
- 12-22 20:34: every item
- 12-22 23:02: I2, I3, I6 (the `mv` target), N1, N3, N4
- 12-22 23:16: both items
- 12-23 01:59: G2, G4, G6, G7, D1
- 12-23 09:25: important 1, minors 1, 2 and 7

**There is no `[hand_writes]` setting**, so nothing is left of:

- 12-20 04:48 M2; 12-20 06:07 I2 and M2
- 12-22 11:02 M3 (the text for a named folder)
- 12-22 20:05 G4 and G13; 20:21 I1, I2 and M2
- 12-23 09:25 minors 5 and 6

**A path is always a file**, so the limit that `_list.txt` beside the notes was taken for a folder and left open (12-22 12:22) is gone: it is refused as any new file is.

12-22 20:05 G2, and 12-23 01:59 G1, G5 and G8, were left unchanged there, and those comments do not say what they were, so they are not placed here.

## Where it differs from the old tests

- `link/../x.md` was judged new or not by where the link leads. It is now refused when either reading is a new file in a kept folder.
- `MultiEdit` is not covered. The matcher is the one the check after a write already has.

## Limits that stay

- A write from a shell, a script, `NotebookEdit`, an MCP server's file tools or another AI tool is not seen.
- An existing `.brain` or `.brain-floor.toml` can be changed, as before (12-22 23:02 B1).
- A write in `_archive` passes, as before.
- `link/../a.md` in the vault is refused by its words even where the link leads out (12-22 20:05 G10, 23:02 I5).
- On a disk that ignores case, a kept folder that does not exist yet, spelled another way, is not known.
- With the plugin on, an AI cannot save a new memory or index line by hand, and brain has no command for it yet. This holds before brain is set up too, as on the old branch, if the plugin is installed by then.

## Not run

- **macOS and Windows:** nothing. Case and drive forms, and links made with `mklink`, are unproven there.
- **Anything that needs a model:** the 85 tests above, among them search, the reranker and the `mcp` searches. They fail the same way on main here.
- **CI:** `ci.yml` has no manual trigger and runs only for a pull request, the merge queue or a push to main, so this branch could not be sent to it. It needs a pull request, or a manual trigger added to `ci.yml`.
- **A live Claude Code session** with the hook installed.
