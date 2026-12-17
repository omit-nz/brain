# Folder policy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A folder declares who may read it, a connected tool declares what kind of account it is, and one predicate decides for every brain door that shows a model a note, a post or a session.

**Architecture:** `brain-note` holds the pure predicate, floor-file parsing and the one path normaliser. Floor files seen in the vault are recorded in the `store` (folder, hash, parsed floor) beside the person's accepted records; at each index open the floors in force are read, and a reader's `denied` folder table drives a TEMP view `visible_notes` that every reader selects from (a note is hidden when its path is under a denied folder, its stamp is above the caller, or it is `#no-ai` and the caller is not the person at a terminal). This replaces the spec's `notes.floor_id` column with the same observable contract (a caller below a folder's floor gets nothing; a migrated index answers as open; hand edits are unresolved until the pass) and needs no index migration, because a caller satisfies the strictest of a chain exactly when it satisfies each floor in it. Writers (`reindex`, `embed`, `building`) open the view unfiltered. Callers and accepted floors live in the existing `store` database; rooms go through one resolver that shadows a floored room for a failing caller.

**Tech Stack:** Rust workspace (brain, brain-note, brain-index), rusqlite TEMP views, toml, existing test harnesses in `crates/brain/tests/it/`.

**Spec:** the folder-policy spec, rev 11 (kept outside the repository; this plan quotes what it needs).

## Container check

The spec's `## Container check` is kept: an OS wall and a second vault do not replace the floor (a copy drifts, one search must answer callers of different trust, sync maps one folder to one key epoch). This plan adds no cache, IPC or storage layer: floors seen, accepted floors, callers and stamps are tables in the existing `store` database.

## Global Constraints

- Public repo: no client name and no real vault folder in code, tests, commits or the PR. Fixtures are a law firm's `retainers/` (floor `commercial`) and a florist's `suppliers/`. Guard: `brain-repo-rules` public-doc scans plus the Task 12 review of the diff.
- "Through brain's own doors (MCP tools, hooks, room watch and listen), a caller below a folder's floor gets nothing from it" (spec:19). Guard: `test: `a_consumer_caller_gets_nothing_from_a_floored_folder_through_every_door`` (Task 11), which also holds the differential and positive control.
- Every door is listed. Guard: `test: `every_door_is_in_the_doors_list`` (Task 5).
- No raw read of `notes` outside reindex and a named allow list. Guard: `test: `no_raw_notes_read_outside_the_allow_list`` (Task 3).
- Fail closed: an unknown key, bad tier, unparsable file, a link, an unaccepted id reads as `owner`. Guard: `test: `every_bad_floor_file_reads_as_owner_only`` (Task 1).
- Raising trust needs a terminal and no MCP tool mints, edits or lists callers. Guard: `test: `no_tool_mints_edits_or_lists_callers`` (Task 4).
- Semver: a feature, so a minor bump decided by `scripts/semver.sh`; commits typed `feat:`/`test:`/`docs:`. Guard: `scripts/semver.sh pr` run before the PR (Task 12).
- No em dashes, en dashes, emojis or attribution in anything written.
- Existing 0.8/0.9 store folders: the store migration only adds (`brain-repo-rules` `store_migrations_only_add`).

Codebase care:
- Layering: `ARCHITECTURE.md`; `CODING_STANDARDS.md`; rules in `crates/brain-repo-rules`. Src tests write no files outside `brain-platform` (memory: `brain-src-tests-write-no-files`).
- Pattern: the TEMP view built in `Index::with_store` (`crates/brain-index/src/lib.rs`, `CREATE TEMP VIEW known`) and `sharing::attach`. The floor view is built the same way, before `sharing::attach`.
- Invariant: the floor in force is the stricter of the file and the accepted record. Prevents: a model that can write a vault file opening a folder. Binds: T2, T4.
- Invariant: a reply to a failing caller equals the reply from a vault without the folder. Prevents: a count, id or room name leaking. Binds: T3, T5, T6, T7.
- Docs that move with code: `docs/visibility.md`, README command list (`brain-readme-edits-run-cli-test`), `docs/limits.md` if it names doors.

## Review Focus

- A hand edit of a floor file with no daemon running: not applied until the next call that stats the recorded files; `brain status` must not claim it holds.
- A note renamed or its folder copied: the floor follows the folder `id`, and deleting the original leaves the copy closed.
- A floored room post by a consumer caller: succeeds into the shadow and never shows in the real room, `room_list`, watch or the "has read nothing" error.
- A `report_miss` or `confirm` on a floored id: byte for byte the reply for a random uuid.
- A commercial caller's capture lands in the open inbox: a consumer caller must not find it.
- An index built before the migration: every row is the open floor and nothing disappears while the reread runs.

## Second executor

none (all tests run locally on the MacBook with `cargo nextest`).

## Not Built

- The OS wall (Option A Stage 1): the spec leaves it to its own work.
- A pseudo terminal a tool allocates defeating the CLI check: stated in the guide, the spec's same-user limit.
- Any MCP tool to mint or edit callers or floors: refused by design.

## Live check

- `[after merge: Robin]` Gemini through agy asks `search_my_brain` for a word that exists only in a floored client folder and gets nothing, while a Team seat session asking the same finds it (spec:Done when).
- `[after merge: Robin]` Robin's hand step on the omit vault: connect each seat with tier and session root, `brain status` shows no unpinned tool, then `brain floor set`.

## Handoffs

- The pseudo-terminal limit (spec R2-I5) is a call for the product owner; it goes in the PR description.

## Library contract

none (`toml` and `rusqlite` are already workspace dependencies; any new use is checked in the task).

---

Migration numbers below are the next free `NNNN` on the executing branch, named by purpose.

### Task 1: The floor model and the one predicate

**Files:**
- Create: `crates/brain-note/src/floor.rs`; `crates/brain-note/tests/it/floor.rs`
- Modify: `crates/brain-note/src/lib.rs` (export), `crates/brain-note/tests/it/main.rs` (module)

**Interfaces:**
- Produces: `pub enum Tier { Consumer, Commercial, Owner }` (ordered); `pub struct Floor { pub tier: Option<Tier>, pub providers: Option<Vec<String>>, pub people: Option<Vec<String>>, pub id: Option<String> }` where `tier None` is the open floor; `pub struct Caller { pub tier: Tier, pub provider: String, pub person: Option<String> }`; `pub fn caller_satisfies(floor: &Floor, caller: Option<&Caller>) -> bool`; `pub fn parse(text: &str) -> Result<Floor, FloorError>` and `pub fn read(folder: &Path) -> Floor` (a missing file is open, a bad file, a link or an unknown key is `Floor::owner_only()`); `pub fn strictest(a: &Floor, b: &Floor) -> Floor` (highest tier, intersect providers, intersect people); `pub const FILE: &str = ".brain-floor.toml"`.

- [ ] **Step 1: Write the failing tests** in `tests/it/floor.rs`: `truth_table` (open, `consumer`, `commercial`, `owner` floors against `None`, consumer, commercial and owner callers: `None` meets only open; consumer floor needs any pinned caller; stricter in order), `providers_and_people_filter` (`providers = []` passes no one; absent passes any), `a_subfolder_can_tighten_and_never_loosen` (`strictest`), `every_bad_floor_file_reads_as_owner_only` (unknown key, tier `gold`, not toml, a symlink; a temp dir under `brain-platform` helpers only if the test needs files; the parse cases are strings).
- [ ] **Step 2: Run** `cargo nextest run -p brain-note floor` and expect FAIL (module missing).
- [ ] **Step 3: Implement** `floor.rs` per the interfaces; `deny_unknown_fields` on the toml struct; a link reads as owner-only through `brain_platform::fs::is_link`.
- [ ] **Step 4: Run** the same command and expect PASS.
- [ ] **Step 5: Commit** `feat: a floor file and the one predicate that reads it`.

### Task 2a: One path normaliser (spec G4), built first so floors and views use it from the start

**Files:**
- Create: `crates/brain-note/src/norm.rs`; `crates/brain-note/tests/it/norm.rs`
- Modify: `crates/brain-note/src/vault.rs` (`under` calls it), `crates/brain-index/src/sessions.rs` (`under` calls it), `crates/brain-note/src/lib.rs`, `floors.rs` and `caller_view.rs` (Tasks 2 and 3)

**Interfaces:**
- Produces: `pub fn normalise(path: &Path) -> Option<String>` (strip `\\?\`, resolve the existing prefix, `/` separators, NFC and lower case; `None` for `..`; `None` meets the strictest floor in force).

- [ ] **Step 1: Write failing tests** `clients_against_a_lower_case_floor_stay_floored`, `a_verbatim_prefix_is_stripped` (run in the Windows build too), `a_symlinked_prefix_resolves`, `dot_dot_is_refused`, `nfd_and_nfc_are_one_folder`, plus a sessions case through `sessions::under`.
- [ ] **Steps 2-4:** run `cargo nextest run -p brain-note -p brain-index norm`, implement, run again. `under` and the floor match both call `normalise`.
- [ ] **Step 5: Commit** `feat: one path normaliser for every folder comparison`.

### Task 2: Floors recorded, accepted by the person, and in force

**Files:**
- Create: store migration `floors_callers_stamps` (tables `floors_accepted(id, tier, providers, people)`, `floor_paths(vault, id, folder)`, `floor_seen(vault, folder, hash, id, tier, providers, people)`, `callers`, `stamps(key, kind, tier)`); `crates/brain-index/src/floors.rs`
- Modify: `crates/brain-index/src/reindex.rs` (end of a pass calls `refresh_floors`), `crates/brain-index/src/lib.rs` (module), `crates/brain/src/daemon.rs` (`matters()` passes `.brain-floor.toml`; the backstop pass runs the refresh), `crates/brain-index/src/store.rs` (migration list)
- Test: `crates/brain-index/tests/it/floors.rs`

**Interfaces:**
- Consumes: Task 1 `read`, `strictest`, `Floor`.
- Produces: `Index::floor_of(rel: &str) -> Floor` (strictest of every file from the vault root down and every accepted record covering the path); `Index::accept_floor(folder: &Path) -> Result<()>` (writes the record keyed by file `id` with the set of paths); `Index::floors_changed() -> bool` (a recorded floor file's hash differs); a folder whose floor file's hash differs from the recorded one is owner-only until the next refresh (checked per open by stat and hash).

- [ ] **Step 1: Write failing tests**: `a_note_under_a_floor_file_is_denied_to_a_caller_below_it`; `a_subfolder_never_loosens`; `an_edit_looser_changes_nothing_until_accepted`; `a_copied_folder_with_a_known_id_keeps_its_floor_and_deleting_the_original_keeps_it`; `a_file_with_an_unknown_id_is_owner_only_until_accepted`; `an_index_with_no_floor_files_reads_every_row_as_open`; `a_changed_floor_file_leaves_the_subtree_unresolved_until_the_pass` (red without the rehash).
- [ ] **Step 2: Run** `cargo nextest run -p brain-index floors` and expect FAIL.
- [ ] **Step 3: Implement** both migrations, `floors.rs` and the reindex write; the daemon's `matters()` accepts the floor file name and the backstop pass calls `floors_changed`.
- [ ] **Step 4: Run** `cargo nextest run -p brain-index -p brain-note` and expect PASS; also `cargo nextest run -p brain-repo-rules` for the store-migrations-only-add rule.
- [ ] **Step 5: Commit** `feat: resolve a folder's floor into the index and keep what the person accepted`.

### Task 3: One `visible_notes` view, so every reader sees only what the caller may

**Files:**
- Modify: `crates/brain-index/src/lib.rs` (`known`, `stats`, `note_count` read the view), `search.rs` (the four `items_table` consts name `visible_notes` and `shared_notes` excludes `floored`), `sharing.rs`, `links.rs`, `sessions.rs` untouched here
- Create: `crates/brain-index/src/caller_view.rs`
- Test: `crates/brain-index/tests/it/floor_view.rs`

**Interfaces:**
- Consumes: Task 2 columns and `Caller`.
- Produces: `Index::as_caller(&mut self, caller: Option<&Caller>) -> Result<()>` registering a deterministic scalar `hidden(path, note)` that `visible_notes` filters by, which calls `brain_note::norm::normalise` against the caller's list of normalised denied prefixes (empty list short-circuits; matches the vault root, an exact folder or prefix plus `/`; never SQL `LIKE`, which fails open on NFD, non-ASCII case, the root and `%`/`_` in names) and against the caller's denied stamps (identity-keyed and unpromoted path-keyed) and the `no_ai` column; `Index::open` leaves it empty (unfiltered) so the daemon, reindex and the person at a terminal are unchanged; a second TEMP table `floored(folder)` holds every folder with a floor in force and `shared_notes`, `shared_count` and `share` exclude it for every caller; `mark_overtaken` and the `overtaken_by`, `older_than`, `corrects` and link lanes resolve through the view.

- [ ] **Step 1: Write failing tests**: `a_consumer_view_hides_floored_notes_from_search_due_lookup_and_counts`; `an_overtaker_the_caller_cannot_see_sets_no_attribute`; `no_raw_notes_read_outside_the_allow_list` (greps `crates/*/src` for `FROM notes`, `main.notes`, `JOIN notes` against a named allow list: reindex, embed, upgrade, floors, caller_view); `a_floored_note_is_never_shared`.
- [ ] **Step 2: Run** and expect FAIL.
- [ ] **Step 3: Implement**: rebuild views per `as_caller`; replace raw reads named in the grep test with the view.
- [ ] **Step 4: Run** `cargo nextest run -p brain-index` and expect PASS (existing search, due, sharing tests unchanged).
- [ ] **Step 5: Commit** `feat: every index reader sees only the floors its caller meets`.

### Task 4: Callers: `brain connect` pins one, hooks and listen carry it

**Files:**
- Create: `crates/brain/src/callers.rs` (store access, terminal prompt, `brain callers` list and revoke), `crates/brain/src/floor_cmd.rs` (`brain floor set|accept`)
- Modify: `crates/brain/src/cli.rs` (flags `--provider --tier --person --sessions`, subcommands, `--caller`, `BRAIN_CALLER`, terminal check), `connect.rs` (mint a caller, bake `--caller <id>` into the MCP registration), `plugin.rs` (`refresh` re-emits one folder per live caller under a digest name; `written()` and the old root handled), `hook.rs` (`parse` learns `--caller`; no flag is unknown), `push.rs` and `room_watch.rs` (`listen` carries it), `mcpb/manifest.json` (a setting `hand_over` forwards)
- Test: `crates/brain/tests/it/callers.rs`

**Interfaces:**
- Produces: `callers::mint(store, provider, tier, person, config_folder) -> Caller + id`; `callers::resolve(data: &Path, id: Option<&str>, terminal: bool) -> Option<Caller>` (revoked, never-minted or no id is `None`; no id at a terminal is `owner`; a presented id from another config folder is refused); the id is a random 128 bit value kept in full in `store.callers`.

- [ ] **Step 1: Write failing tests** from spec test 6: `hook_session_start_with_caller_resolves_that_caller_and_without_it_is_unknown`; `no_tool_mints_edits_or_lists_callers` (reads `tools/list`); `raising_a_tier_without_a_terminal_refuses`; `a_made_up_id_is_unknown`; `a_revoked_caller_is_unknown_on_the_next_call_of_a_running_server`; `refresh_keeps_every_staged_hook_caller`; `a_commercial_connect_on_a_default_session_root_is_refused`; `the_cli_without_a_terminal_reads_only_the_open_floor`.
- [ ] **Step 2: Run** `cargo nextest run -p brain callers` and expect FAIL.
- [ ] **Step 3: Implement** minting with the typed `yes` plus label prompt (`dialog` from `brain-platform` where a prompt exists), staging per caller, `hook::parse`, the CLI caller resolution; `brain status` lists unpinned tools.
- [ ] **Step 4: Run** `cargo nextest run -p brain` and expect PASS.
- [ ] **Step 5: Commit** `feat: a connected tool declares what kind of account it is`.

### Task 5: The doors: MCP, CLI and hooks ask the one predicate

**Files:**
- Create: `crates/brain/src/doors.rs` (`DOORS`: one entry per MCP tool, CLI command printing note, post or session text, and injecting hook, each with the call that enforces it)
- Modify: `crates/brain/src/mcp.rs` (`State` holds the `--caller`; `Call::index_of` calls `as_caller` per call; `lookup`-based tools answer a floored id as a missing one, `report_miss` included), `cli.rs` (`search`, `show`, `due`, `inbox`, `transcripts`, `clients`, `hours`), `brief.rs`, `hook.rs`, `config.rs` (`[floors] clients`, `[floors] hours`), `share.rs` (`resolve` answers a floored folder as a missing one), `tutorial.rs`, `inbox.rs`, `slips.rs`, `gaps.rs`, `calls.rs`, `import/memory.rs`, `post_write.rs` (`say`, `stage_antigravity`, `drain_staged` all gated on the caller), `sessions/mod.rs` (`transcripts delete` preview), `misses cases`, `connect.rs` `is_brains` (ignores `--caller` so a reconnect replaces unpinned Codex hook entries), `sessions.rs` `project_under` (uses the normaliser, `\\?\UNC\` included), activity migration (caller columns on gap, miss and slip rows), `mcp.rs` `UpgradedChild::start` and `hand_over` forward `--caller`
- Test: `crates/brain/tests/it/doors.rs`

**Interfaces:**
- Consumes: Tasks 3 and 4.
- Produces: `doors::DOORS: &[Door]`; every door obtains its index through the one function that applies the caller.

- [ ] **Step 1: Write failing tests**: `every_door_is_in_the_doors_list` (fails when `tools/list`, a printing CLI command or an injecting hook is not in `DOORS`); `a_floored_id_answers_like_a_random_uuid_for_show_correct_confirm_and_report_miss`; `share_of_a_floored_folder_is_refused`; `a_floored_note_is_never_shared_even_with_visibility_shared`; `clients_and_hours_follow_their_floors`; spec 7a: `a_slip_about_a_floored_post_writes_nothing_into_an_open_room`, `report_slip_on_a_floored_id_equals_a_random_id`, `show_by_path_inbox_and_tutorial_return_nothing_of_a_floored_note`, `calls_gaps_misses_and_status_print_no_floored_name_to_a_consumer`, `a_gap_recorded_for_a_consumer_is_not_filled_from_floored_notes`, `post_write_quotes_only_what_its_caller_meets`, `share_of_a_floored_folder_equals_share_of_a_missing_one`, `a_commercial_server_survives_a_live_upgrade_and_its_watch_command_carries_no_id`.
- [ ] **Step 2: Run** and expect FAIL.
- [ ] **Step 3: Implement** per the table in the spec's door section.
- [ ] **Step 4: Run** `cargo nextest run -p brain doors mcp due brief share` and expect PASS.
- [ ] **Step 5: Commit** `feat: every door answers a caller from the floors it meets`.

### Task 5b: Imported AI history follows the per-model filter

**Files:**
- Modify: `crates/brain/src/import/provider/run.rs` (before the first note is written, a folder `ai-history/<provider>/` that holds no floor file is given one; once the notes are in and indexed it is accepted), `crates/brain/src/import/provider/mod.rs` (`Provider::caller`: chatgpt is `openai`, claude is `anthropic`, gemini is `google`), `crates/brain/src/floor_cmd.rs` (`give`, and `accepted` made public: the one route `brain floor set` writes and accepts by), `crates/brain/tests/it/callers.rs` (`seat_of`), `crates/brain/tests/it/provider_import.rs`
- Test: `crates/brain/tests/it/provider_import.rs`

**Interfaces:**
- Consumes: Tasks 2 to 5 (`Index::accept_floor`, the caller predicate, the doors).
- Produces: `floor_cmd::give(vault, rel, &Set) -> Result<bool>` (writes the floor file unless the folder holds one; a file there, a link included, is the person's and is left as it is); every folder `ai-history/<provider>/` holds `min_tier = "consumer"` and `providers = ["<caller name>"]`, so a note of it is found only by a tool of that provider, or the person at a terminal.

- [ ] **Step 1: Write failing tests**: `chatgpt_history_is_found_only_by_an_openai_tool_or_the_person`, `claude_history_is_found_only_by_an_anthropic_tool_or_the_person`, `gemini_history_is_found_only_by_a_google_tool_or_the_person` (the matching provider's tool finds it, each other provider's tool and an unknown caller find nothing, the person at a terminal finds all three); `a_second_import_leaves_the_floor_file_and_the_floor_in_force`; `a_floor_the_person_set_is_not_written_over_by_an_import`; `a_floor_file_changed_looser_by_hand_is_left_as_it_is_and_the_accepted_floor_holds`; `deleting_the_floor_file_does_not_open_the_history_and_an_import_writes_it_again`.
- [ ] **Step 2: Run** `cargo nextest run -p brain --test it provider_import` and expect FAIL.
- [ ] **Step 3: Implement** the floor file before the first note, the accept after the index pass (a floor that cannot be accepted fails the import with `brain floor accept <folder>` named, and reads as the person's alone meanwhile). No prompt: the floor is stricter than the open folder it replaces.
- [ ] **Step 4: Run** `cargo nextest run -p brain provider_import` and expect PASS.
- [ ] **Step 5: Commit** `feat: imported AI history is readable only by the provider that wrote it`.

### Task 6: Rooms: one resolver, a shadow for a failing caller

**Files:**
- Modify: `crates/brain/src/room.rs` (`folder()` becomes private; `room_dir(name, caller)` the only path builder; `list`, `post` copies, "has read nothing" error filtered), `room_watch.rs` (lists `rooms/` through it), `push.rs`, `mcp.rs` room tools, `hook.rs` (agy room polling), `asks.rs`
- Test: `crates/brain/tests/it/room_floor.rs`

**Interfaces:**
- Produces (also G2): a real room keeps today's reader key and a shadow's key is its digest path, so no existing seen cursor is orphaned; `open_askers` and `asks::Readers::load` list only rooms the caller's resolver returns; `room watch --follow <token>` resolves the caller from a store table row (token hash, caller, room, reader, sliding expiry; own migration) written by `room_join` in every branch that prints a command, deleted by `room_leave`; `--as` never picks a caller.
- Produces: `room::Rooms::new(vault, data, asker).place(name) -> Place` in place of `room_dir` (the floors come from the index, so the resolver carries the vault, the data folder and the asker): `Place::dir()` is the real folder when the asker is the person or meets the floor of `rooms/<name>`, else `rooms/.held/<digest of tier, provider, person>/<name>`; `Place::key()` is the reader key; replies carry `Place::logical()`, the room name, never a shadow path. `room watch --follow <token>` and the store table `watch_tokens` (migration `0006_watch_tokens`) are built by `watch_token.rs`; the token is a hash row of caller, room, reader and a 24 hour sliding expiry.

- [ ] **Step 1: Write failing tests** (spec test 7): `a_consumer_post_to_a_floored_room_lands_in_the_shadow_and_never_in_the_real_room`; `room_list_watch_and_the_reply_equal_those_of_a_new_room_byte_for_byte`; `a_post_copied_toward_an_open_addressee_is_not_copied_and_names_no_floored_room`; `a_grep_finds_no_room_path_built_outside_the_resolver`; `two_callers_joining_one_floored_room_keep_separate_reader_files`; `a_seen_cursor_written_before_the_upgrade_still_holds`; `a_follow_token_used_with_another_room_or_reader_is_refused`; `a_commercial_caller_on_the_unhooked_path_watches_its_real_room_through_the_token`; `room_leave_by_a_consumer_leaves_a_commercial_callers_token_and_answers_the_same_whether_or_not_it_existed` (the follow record removed by an Antigravity `session` id is scoped to the caller too; caller match is null safe); `a_running_watch_and_listen_stop_at_the_next_wake_after_revocation_or_a_tighter_floor`; `an_unknown_expired_mismatched_or_revoked_follow_token_watches_nothing_and_says_so_on_stderr` (only no `--follow` falls back to unknown or the shadow); `classify_event_maps_the_shadow_prefix_so_a_shadow_watch_is_not_left_to_the_60s_reread`; `a_reconnect_replaces_an_unpinned_codex_hook_entry`; `a_search_finds_a_floored_rooms_post_only_for_a_caller_that_meets_the_floor` (the `search_my_brain` door over posts); `a_token_idle_for_24_hours_expires_and_each_read_pass_slides_it`; `shadow_and_real_read_stamps_do_not_collide` (`room::read_new_stamped`, `asks::Readers::load` and `prune` encode the resolved bucket).
- [ ] **Step 2-4:** run, implement, run `cargo nextest run -p brain room listen` expecting PASS.
- [ ] **Step 5: Commit** `feat: a floored room is shadowed for a caller below its floor`.

### Task 7: Sessions follow the floor of their root and folder

**Files:**
- Modify: `crates/brain-index/src/sessions.rs` (`root` column migration; `search` and `transcripts` take the caller), `crates/brain/src/sessions/source.rs`, `mcp.rs` `past`, `connect.rs` (`--sessions <root>` refuses without a floor at least the caller's tier), `crates/brain/src/import/memory.rs` (a project whose code folder carries a floor is copied under the same floor: the import writes the floor file and its accepted record, never into open `working-memory/`), `floor_cmd.rs` and `cli.rs` (`floor set --code <folder>` accepts a code folder outside the vault, through `Store::accept_outside_floor`, which Task 5's fix wave built for memory index folders), `sessions.rs` `project_under` (uses the one normaliser, `\\?\UNC\` included)
- Test: `crates/brain/tests/it/session_floors.rs` (new) and `crates/brain-index/tests/it/sessions.rs` additions

**Interfaces:**
- Produces: `Sessions::as_asker(asker, default_roots)`, set once per connection as `Index::as_caller` is, so `search`, `worked_in`, the folder question, the counts and the delete preview keep their signatures; an exchange failing the predicate is neither returned nor counted; rows from before the migration take their tool's default root.

- [ ] **Step 1: Write failing tests** (spec test 8): `an_exchange_under_a_floored_root_is_not_returned_or_counted_for_a_consumer_and_is_for_a_commercial_caller`; `a_floored_cwd_is_held_back_the_same_way`; `a_profile_root_with_no_floor_stated_is_refused`; `a_session_kept_under_another_config_folder_is_never_read` still passes. Spec 7a, moved here from Task 5 because it needs `floor set --code`: `a_floored_projects_memory_import_lands_under_the_same_floor`. The `memory` entry of `DOORS` stays pending on this task until that test passes.
- [ ] **Steps 2-4:** run, implement, `cargo nextest run -p brain -p brain-index sessions`.
- [ ] **Step 5: Commit** `feat: past sessions follow the floor of where they were held`.

### Task 8: A commercial caller's writes carry its tier

**Files:**
- Modify: `crates/brain/src/capture.rs`, `room.rs` post, `post_write.rs` (stamps from the hook's caller, Claude Code's and Antigravity's), `crates/brain-index/src/reindex.rs` (path stamp moves to identity; `caller_view` already hides a stamp above the caller), new `crates/brain/src/stamps.rs` and `crates/brain-index/src/stamps.rs`, `sharing.rs` (a stamped note is never shared), `doors.rs` (no door is pending any more)
- Test: `crates/brain/tests/it/stamps.rs`

**Interfaces:**
- Produces: `stamps::intend(store, key, tier)` called before the file is created; the note's floor is the strictest of folder floor and stamp.

- [ ] **Step 1: Write failing tests** (spec test 9): `a_note_and_a_post_written_by_the_commercial_caller_are_not_found_by_the_consumer`; `a_consumers_writes_carry_no_stamp`; `editing_the_note_changes_no_stamp`; `a_rename_keeps_the_stamp`; `the_stamp_is_written_before_the_file_exists`; `a_correction_of_a_floored_note_by_a_commercial_caller_is_not_found_by_the_consumer` (`correct`, the tool and the command, writes a derivative into the open inbox; `DOORS` holds both pending on this task).
- [ ] **Steps 2-4:** run, implement, `cargo nextest run -p brain stamps capture`.
- [ ] **Step 5: Commit** `feat: what a commercial seat writes is read as at least its tier`.

### Task 9: `#no-ai` hidden from every filtered caller

**Files:**
- Create: index migration `no_ai` (`notes.no_ai INTEGER NOT NULL DEFAULT 0`, the rules bump rereads every note)
- Modify: `crates/brain-index/src/reindex.rs` (writes the new `no_ai` column from `kept_from_ai`), `crates/brain-note/src/disclosure.rs` (`RULES` bump), `docs/visibility.md:63`
- Test: `crates/brain/tests/it/no_ai_door.rs`

- [ ] **Step 1: Write failing test** `a_no_ai_note_is_found_by_the_person_at_a_terminal_and_by_no_mcp_hook_watch_or_non_terminal_cli_caller`.
- [ ] **Steps 2-4:** run, implement, `cargo nextest run -p brain -p brain-note no_ai`.
- [ ] **Step 5: Commit** `feat: a note tagged no-ai is hidden from every filtered caller`.

### Task 10: The headline test and the bench

**Files:**
- Create: `crates/brain/tests/it/floor_headline.rs`
- Modify: `scripts/perf-bench.py` (a tenth of the notes floored, open and failing caller)

- [ ] **Step 1: Write the test** `a_consumer_caller_gets_nothing_from_a_floored_folder_through_every_door`: made-up law firm vault, two MCP servers (`google`/`consumer`, `anthropic`/`commercial`) and the CLI without a terminal; for every entry of `DOORS` no byte of the retainer fixtures (word, title, id, path, count, deleted note id and path, floored room name, commercial-written derivative); the consumer reply equals the reply from the vault without `retainers/` (ignoring score and tie order); the commercial caller finds each (positive control). Mutation check: with the view filter removed it fails.
- [ ] **Step 2:** run, expect PASS now that Tasks 1-9 are in; then mutate the filter out and confirm RED at the assertion line, and restore.
- [ ] **Step 3:** run the bench and record p95 for open and failing callers against `Scope::Mine`; hold within 10 percent.
- [ ] **Step 4: Commit** `test: a consumer caller gets nothing from a floored folder through any door`.

### Task 11: Docs and the version

**Files:**
- Modify: `docs/visibility.md` (the section, naming the same-user limit, no lane or code words), `README.md` command list, workspace version in `Cargo.toml` and `Cargo.lock` per `scripts/semver.sh`

- [ ] **Step 1:** run `cargo nextest run -p brain readme` expecting FAIL until the commands are listed (`floor`, `callers`), then edit. `docs/visibility.md` also says what a floor cannot hold: a session file with no `cwd` under a default root is held by neither field (Task 7 review M2), and a commercial file a tool saves is open until its hook runs (spec, stamps).
- [ ] **Step 2:** `bash scripts/semver.sh pr "<title>" origin/main`; bump to the minor it asks for; `cargo update -w --offline` if the lock needs it.
- [ ] **Step 3: Commit** `docs: say who may read a folder, and bump the version`.

### Task 12: Whole-branch check and the PR

- [ ] Run `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace --no-fail-fast` under one thread if the machine is loaded; gitleaks range scan for fixtures built at run time.
- [ ] One whole-branch review (opus adversarial reviewer), fix, then push and open the PR; report its path with what is left for the owner (the pty limit call, the live check).
