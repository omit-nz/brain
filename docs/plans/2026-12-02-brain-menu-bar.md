# brain menu bar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move desk's screen context and calls into brain: an encrypted screen store, capture in the daemon, a `brain.app` menu bar item, and a switch from desk, with screen text never reaching an AI.

**Architecture:** `brain_platform::screen` holds everything the macOS probe needs and that is not the store: the `Probe` trait, the walk and catalogue code, permissions and the macOS probe. A new `brain-screen` crate holds the store, the stateful `Capturer`, scrubbing, the gate policy, desk detection, the switch and the fake probe. The store is SQLCipher, opened only through `db::open_keyed`. `brain screen` and `brain clients` commands do all writes; a Swift `brain.app` runs those commands and reads `brain screen state --json`. A repo rule, a PreToolUse guard and a canary test hold screen text away from every door.

**Tech Stack:** Rust 2024 workspace (rusqlite `bundled-sqlcipher-vendored-openssl`, clap, jiff, nextest), Swift packages, launchd, macOS Keychain and Security.framework.

**Spec:** `docs/specs/2026-12-02-brain-menu-bar.md`. Reviews: `docs/reviews/2026-12-02-brain-menu-bar-spec-review-1.md`, `docs/reviews/2026-12-02-brain-menu-bar-plan-review-1.md` (folded in this version).

**Repo:** this checkout. desk's code to port is read from `~/dev/omit-monorepo` at `f9ec3043e` (`crates/desk-screen`, `crates/desk-exclude`, `crates/desk-crm/src/cache.rs`, `apps/desk/src-tauri/src/screen_task.rs`), read-only. Desk's live `screen.db` is never opened before slice 4's go; fixtures are synthesised by tests.

Seven slices, seven PRs. Each slice branches from the previous slice's branch (or from `origin/main` once that is merged) and says so in its PR: 1a from the spec branch, 1b from 1a, 2 from 1a, 3 from 1b, 4 from 3, 5 from 3, 6 from 5. Slice 1a carries the spec and this plan. Task ids are `S<slice>.T<n>`. Every Files block also implies its crate's `Cargo.toml`, `lib.rs` or `it/main.rs` mod line and `Cargo.lock` where touched.

## Global Constraints

- Screen text never reaches an AI: Done 3 of the spec (the never list is the person's own exclusions in `never.json` in the screen folder, guarded by the screen folder rule, and no command prints it), a literal reference to the store in a tool call is refused, no MCP tool, hook, CLI output or usage count carries screen text, title, URL or app name. Guard: test: `screen_text_never_leaves` (S1a.T7; extended in S2.T1; it fails on an unclassified command).
- No door opens: no config key, flag or command opens a door to screen text (spec, "How screen stays away from AI" point 2). Guard: test: `screen_store_has_one_door` (S1a.T7) and `screen_text_never_leaves`.
- The store is encrypted under a key made once in the login Keychain: "If call 3 is yes, the store is encrypted with SQLCipher under a key brain makes once and keeps in the login Keychain, readable without a prompt only by programs signed by omit's team." Properties:
  - Encrypted file: Guard: test: `screen_file_holds_no_plain_bytes` (S1a.T1, again S1a.T7 with the canary).
  - Made once: Guard: test: `key_creation_is_idempotent` (S1b.T1; runs `screen_key::load` twice and from two threads, same bytes).
  - Folder `0700`, files `0600`: Guard: test: `screen_folder_and_files_are_private` (S1a.T3).
  - Readable only by team-signed programs: no CI guard (needs a signed binary and a real Keychain); it is the S1b.T1 spike, recorded, and live check step 7.
- Openers: `db::open` and `db::open_keyed` and `db::open_readonly` are the only places `rusqlite` opens a connection. Guard: test: `one_connection_opener` (existing, S1a.T1 widens it to name the three and plants `open_with_flags` outside `db.rs`).
- File removal, copy and chmod live in `brain_platform::fs` (`remove_tree`, `copy_private`, `set_private_tree`, `exclude_from_backup`). Guard: test: `file_writes_live_in_the_platform_crate` (existing, stays green); S1a.T3 changes the `fs.rs` header and ARCHITECTURE.md wording ("Nothing here deletes") to match.
- One capturer: Done 4, brain captures nothing while desk's app runs with screen context on, checked before every sample. Guard: test: `two_capturers_never` (S1b.T3, the loop's gate in `brain-screen`), with `desk_capturing_fails_closed` for the detection.
- No indicator, no capture: Done 6, capture only while brain's menu bar item is running. Guard: test: `no_menu_no_sample` (S1b.T3) and `a_spoofed_menu_is_not_a_menu` (S1b.T3, macOS).
- Pause and delete hold at once. Guard: test: `write_after_pause_is_refused` and `write_after_forget_is_refused` (S1a.T5).
- Debug-only switches: every `BRAIN_TEST_*` environment read goes through `brain_platform::debug_env(name)`, which returns `None` unless `cfg!(debug_assertions)`. Guard: test: `test_env_only_through_debug_env` (S1a.T1, a repo scan that `env::var` and `var_os` with a `BRAIN_TEST_` literal appear only in that function, planted cases).
- Crates depend only downwards and platform code lives in `brain-platform`. Guard: existing `layers_point_down` and the platform scans (S1a.T2 adds `brain-screen` to `LAYERS` after `brain-index`; the existing test goes red until it is there).
- No em or en dashes, no emojis in any tracked text. Guard: test: `no_dashes_in_tracked_text` (S1a.T1, a repo-wide scan of tracked text files for U+2013, U+2014 and emoji ranges, planted cases; ported desk fixtures use `\u{2013}` escapes, not the character).
- No Claude attribution in commits or PRs, no personal contact details in code or fixtures. Guard: the user's commit hook; fixtures use `example.test` names (checked by review).
- Desk's live `screen.db`, `crm.sqlite` and `~/omit-brain` are untouched before slice 4's go. Guard: every test builds its desk folder in a `tempfile` dir; S4.T1 `real_folder_is_copied_not_opened`. A stop in S4.T3 holds the live run.
- Spec calls 1 to 6 are decided and not reopened.

**Codebase care**

- Layering doc: `ARCHITECTURE.md`, `CODING_STANDARDS.md`; `LAYERS` in `crates/brain-repo-rules/tests/source.rs:9`.
- Patterns: the opener `crates/brain-index/src/db.rs` (`open`); private files via `brain_platform::fs`; time via `brain_platform::clock::Clock` and `jiff` zoned arithmetic; hooks via `hook::within` (`crates/brain/src/hook.rs`); launchd stub in `crates/brain/tests/it/service.rs`.
- Invariants: every screen write checks switch, pause and its open segment inside its own transaction (Prevents: a write after a pause or delete commits. Binds: S1a.T5, S1b.T3). No function returns text, title, URL or app name from the store outside `brain-screen`; the store's text-reading methods are not ported (Prevents: a door. Binds: S1a.T3 to T6, S4). The gate policy is one function in `brain-screen`, the daemon thread only calls it (Prevents: a gate the tests cannot reach. Binds: S1b.T3, S1b.T4). The names `screen`, `nz.omit.desk/screen`, and the held folder are spelled in `brain_platform::screen::folders` once and the guard imports them (R1: one fact).
- Registry: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": the screen store, the second launch agent and the sixth hook event are names an old daemon never reads or ignores (recorded in S1a.T1, S2.T1, S3.T3).
- Docs that move: `README.md`, `ARCHITECTURE.md` (crate list, hook list, `fs.rs` wording), `docs/release.md` (S6), `docs/usage.md`, `NOTICE` (S1a.T1: SQLCipher and OpenSSL, and a line that desk's ported code is Apache-2.0 from the same author).

## Review Focus

1. Pause or delete lands mid-sample: nothing written afterwards (S1a.T5 `write_after_pause_is_refused`).
2. Desk's setting is locked, missing, newer schema, zero bytes or unreadable while desk runs: counts as capturing (S1b.T3 `desk_capturing_fails_closed`, one input per case).
3. A tool call naming the store as `~/Library/Application Support/nz.omit.brain/data/screen`, `$HOME/...`, upper case, a relative `cd data && cat screen/screen.db`: the three first are refused, the relative form and a run-time-built path pass as the documented gap (S2.T1, one test per form).
4. Wrong key, no key, a lost Keychain item: `hours` errors and never prints zero (S1a.T6 `hours_with_wrong_key_errors_not_zero`, `hours_with_no_key_errors_not_zero`, `hours_error_is_not_zero`), and `off --delete` still deletes (S1a.T6 `off_delete_works_without_the_key`).
5. A prune or delete that cannot reach the file yet: `brain status` says so (S1a.T5 `purge_pending_is_said`, S1a.T6 `purge_pending_in_status`), and the status call does not touch the Keychain when no `screen/` folder exists (`status_without_screen_folder_reads_no_key`).
6. A person turns on while desk is capturing, then desk quits: capture starts once, the call 1 question is offered once (S4.T2 `waiting_for_desk_exits`).

## Second executor

none. Tests and clippy run locally on the MacBook; CI runs macOS, Linux and Windows.

## Not Built

- Screen search, `search_my_screen`, episodes, FTS of screen text and the store's text readers (`search`, `segment_text`, `timeline`) (spec non-goals, calls 2 and 5; a later migration adds them with a door and the no-AI filter).
- A person-only door for `on`, `again`, `clients mark`, `clients remove` (spec "What waits"). The change log and the menu line stand in.
- Firefox and Vivaldi capture; per-person consent wording for other countries.
- A `brain screen never list` command, and a second list kept by the menu: refused by the chief (2 December). The never list is one file the menu reads directly.

## Live check

- The launchd-run bare `brain` keeps Accessibility and Screen Recording across `brain update`, who the permission prompt is attributed to, and a silent Keychain read while `security find-generic-password -w` from a terminal is refused: S1b.T1, the first task of 1b, signed with the release identity and flags. Needs Robin at the Mac for the prompts: stop and tell the chief.
- The seven steps of the spec's live check (spec "Live check on Robin's Mac"), counts only, through the real install path: S4 (steps 1 to 5 and 7) and S5 (step 6), after Robin's go.
- The daemon with the real `brain.app` running: the production `menu::running` path and a spoofed ad hoc app refused. S3.T4, before the slice 3 PR is reported.
- `brain.app` draws the four icon states and the menu in the spec's order: S3.T2, with a screenshot of each.

## Handoffs

- The chief: one line at plan reviewed, each PR ready, and every stop.
- The chief, S1a.T1: if CI time on any job grows by more than a third, stop and ask Robin (spec, build paragraph).
- The chief, S1b.T1: if the spike fails, capture moves to a helper; stop.
- The chief, S4.T3 and S6.T1: stops on Robin's go.
- A continuation prompt in `~/omit-brain/_ops/4-projects/brain/continuation-prompts/` if context passes 60 percent (written there by the lane; never committed in `~/omit-brain`).

## Library contract

| question | answer | source |
|---|---|---|
| Does vendored SQLCipher build on Windows and Linux with no `OPENSSL_DIR`? | the Windows panic is only without `vendored-openssl`; proved by the S1a.T1 draft PR's matrix | libsqlite3-sys 0.39.1 build.rs:214-217 |
| Does FTS5 stay on under SQLCipher? | yes | libsqlite3-sys 0.39.1 build.rs:177 |
| Does `PRAGMA key` have to precede every other statement? | yes; proved by `keyed_open_order` | SQLCipher, test |
| Does `rusqlite` expose the feature? | yes | rusqlite 0.41.1 Cargo.toml:94-96 |
| Who sets the Keychain item's trusted application list and partition list, and does a team-signed caller read it silently? | decided by the S1b.T1 spike, which records the exact API used and the result; read from the chosen crate's source then | recorded in `docs/reviews/2026-12-02-menu-bar-spike.md` |
| Does `NSWorkspace.runningApplications` stay fresh in the daemon, which has no main run loop? | decided by S1b.T3's macOS test and S3.T4 live run; if stale, the check enumerates by `proc_listpids` | spike and test |

---

# Slice 1a: the store and its commands

Branch `menu-bar-1a-store`. Library-level tests run on every platform; binary-level tests on `brain screen` run on macOS only (`#[cfg(target_os = "macos")]`), because the command refuses elsewhere (spec). Done 3's proof therefore runs fully on macOS CI and at library level on the others.

### Task S1a.T1: SQLCipher, the three openers, and the repo rules they need

**Files:**
- Modify: `Cargo.toml`, `Cargo.lock`, `crates/brain-index/src/db.rs`, `crates/brain-index/tests/it/main.rs` (new module `keyed`), `crates/brain-platform/src/lib.rs` (`debug_env`), `crates/brain-repo-rules/tests/source.rs`, `NOTICE`, `.github/workflows/ci.yml` (no change unless timing needs it)
- Create: `crates/brain-index/tests/it/keyed.rs`

**Interfaces:**
- Produces: `db::open_keyed(path: &Path, migrations: &[&str], key: &[u8; 32]) -> anyhow::Result<Connection>`; `db::open_readonly(path: &Path) -> anyhow::Result<Connection>` (flag `SQLITE_OPEN_READ_ONLY`, never creates the file, folder or a `-shm`: it opens with `immutable=1` through a URI when the `-wal` is absent, else errors); `brain_platform::debug_env(name: &str) -> Option<String>`. `open` and `open_keyed` share `open_with(path, migrations, Option<&[u8;32]>)`, which runs `PRAGMA key` before `use_wal`.

- [ ] **Step 1:** Switch rusqlite to `bundled-sqlcipher-vendored-openssl`. Record in the PR the `build.rs` lines read (Windows guard, FTS5).
- [ ] **Step 2:** Failing tests (`keyed.rs`): `keyed_open_order`, `wrong_key_is_refused`, `plain_open_of_keyed_file_fails`, `screen_file_holds_no_plain_bytes` (insert a canary, checkpoint, read the file: canary absent; a plain `open` file with the same insert contains it, so the test can go red), `readonly_open_creates_nothing` (a missing path errors and creates neither file nor folder; an existing file's bytes and mtime are unchanged after open and query), `debug_env_is_none_in_release` is cfg-gated by `cfg!(debug_assertions)`.
- [ ] **Step 3:** Failing repo-rule tests in `source.rs`: widen `one_connection_opener` to the three named functions and plant `open_with_flags` in a fixture source under crates/brain as red; add `test_env_only_through_debug_env` and `no_dashes_in_tracked_text` with planted cases (em dash, en dash, an emoji).
- [ ] **Step 4:** Implement the three openers and `debug_env`. Add SQLCipher and OpenSSL to `NOTICE`. Run `cargo nextest run --workspace --locked` and clippy `-D warnings`; green, including FTS5 index tests.
- [ ] **Step 5:** Push, open a draft PR, read the three jobs' times against main's last run, write both in the PR. More than a third: stop and tell the chief. Record in the PR what an old daemon does with a `screen/` folder (it never reads it).
- [ ] **Step 6:** Subagent review (sonnet) of this task's diff; fold. Commit `feat: open a database under a key, read one read-only, and build SQLite with SQLCipher everywhere`.

### Task S1a.T2: the probe types, walk and catalogue in `brain-platform`; an empty `brain-screen`

**Files:**
- Create: `crates/brain-platform/src/screen/mod.rs`, `screen/probe.rs`, `screen/walk.rs`, `screen/catalogue.rs`, `screen/folders.rs`, `crates/brain-screen/Cargo.toml`, `crates/brain-screen/src/lib.rs`
- Modify: `crates/brain-platform/src/lib.rs`, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `ARCHITECTURE.md`, `docs/specs/2026-12-02-brain-menu-bar.md` (the "they hold no logic" sentence says what moves)
- Test: in-module `#[cfg(test)]` tests ported from desk's `tests/walk.rs` and the catalogue unit tests

**Interfaces:**
- Produces in `brain_platform::screen`: desk's `Probe` trait exactly as it is (`probe.rs:1-40`) with `WalkBudget`, `WindowText`, `AxNode`, `Search`, `find`, `walk`, `url_on_domain`, `SKIPPED` (from `walk.rs`) and `AppType`, `ChatKind`, `default_for`, `AUTOMATED_BROWSERS` (from `catalogue.rs`); these hold logic and that is allowed in the platform crate. `folders.rs`: `pub const SCREEN_DIR: &str = "screen"`, `DESK_BUNDLE_ID: &str = "nz.omit.desk"`, `MENU_BUNDLE_ID: &str = "nz.omit.brain.menu"`, and `desk_screen_tail() -> &str = "nz.omit.desk/screen"`.
- `brain-screen` depends on `brain-platform`, `brain-index`, `anyhow`, `jiff`, `rusqlite`, `serde`, `sha2`, `uuid`. It goes in `LAYERS` after `brain-index`.

- [ ] **Step 1:** `layers_point_down` goes red when `brain-screen` exists but is not in `LAYERS`: add the crate first and see it fail, then add it to `LAYERS`.
- [ ] **Step 2:** Port the walk and catalogue tests, in-module, to their new home; run: fail; port the sources; green on all three platforms (pure Rust).
- [ ] **Step 3:** Commit `feat: the screen probe trait, walk and catalogue in brain-platform, and an empty brain-screen crate`.

### Task S1a.T3: the store, ported without its text readers

**Files:**
- Create: `crates/brain-screen/src/{store,schema}.rs`, `crates/brain-screen/migrations/0001_screen.sql`, `crates/brain-platform/src/fs.rs` additions (`remove_tree`, `copy_private`, `set_private_tree`, `exclude_from_backup`)
- Modify: `crates/brain-platform/src/fs.rs` header, `ARCHITECTURE.md`

**Interfaces:**
- Consumes: `db::open_keyed`, `Dirs`.
- Produces: `Key([u8;32])` (no `Debug` output of the bytes); `Store::open(screen_dir: &Path, key: &Key) -> anyhow::Result<Store>`: makes the folder `0700`, files `0600`, applies `exclude_from_backup`, sets `secure_delete=ON` and `synchronous=FULL` around deletes as desk's `file.rs:14-17` and `store.rs:571-581` do. The migration holds desk's tables (`segments`, `texts`, `screen_settings`; the app and site never lists are not in the store, see S1a.T5) and also `never_profiles`, `diary_opt_ins` (from `desk-exclude/src/schema.rs:5-22`), `clients(company_id, name, active, no_ai)`, `client_domains(company_id, domain)`, `client_contacts(company_id, name, email)` and `changes(kind, at)`. Tests live in `#[cfg(test)]` modules inside `src/` and read the file through the crate's own raw connection. `search`, `segment_text`, `timeline` and the FTS table are not ported.

- [ ] **Step 1:** Port desk's `tests/store.rs` and `tests/schema.rs` cases that do not use the dropped readers, into in-crate test modules; add `screen_folder_and_files_are_private` and `store_open_makes_no_other_file`. Run: fail.
- [ ] **Step 2:** Port `store.rs` and `schema.rs`; add the fs helpers with tests (`remove_tree_removes_every_file`, `set_private_tree_sets_modes`, `copy_private_keeps_content_and_makes_it_private`); change the `fs.rs` header and ARCHITECTURE.md wording. Green; clippy has no dead code.
- [ ] **Step 3:** Commit `feat: the screen store, without its text readers, and the file helpers it needs`.

### Task S1a.T4: the Capturer, scrubbing and the fake probe

**Files:**
- Create: `crates/brain-screen/src/{capture,clean,fake}.rs`, scrub fixtures under `crates/brain-screen/src/fixtures/scrub/`

**Interfaces:**
- Produces: `Capturer::new(store: &Store, attribute: Attributor) -> Capturer` holding the open segment and the text hash across ticks; `Capturer::tick(&mut self, probe: &mut dyn Probe, now: Timestamp) -> Tick` where `Tick::{Wrote, Same, Skipped(Reason), Refused}` and `Reason` carries no text; `Attributor::from_store(&Store)` credits a segment to a client by domain from `client_domains`; `FakeProbe` with per-method queues as desk's `probe.rs:41-57`. desk's `run`, `Wake`, `CancellationToken` are not ported: the daemon owns the thread (S1b.T4). Desk's panic catch in `tick` stays.

- [ ] **Step 1:** Port desk's `tests/capture.rs`, `gate.rs` and `clean.rs` cases, except the roughly twenty that drive `Wake`, `run` or the token, which are dropped, and list the dropped test names in the commit body. Add `credits_a_segment_to_its_client_by_domain`, `tick_after_panic_logs_once_and_continues`. En dashes in desk's fixtures are written as `\u{2013}`. Run: fail.
- [ ] **Step 2:** Port the sources; green; commit `feat: the screen Capturer, gates and scrubbing, ported from desk`.

### Task S1a.T5: switch, pause, forget, never lists, expiry, deleted bytes

**Files:**
- Create: `crates/brain-screen/src/control.rs`

**Interfaces:**
- Produces on `Store`: `turn_on(now)`, `turn_off(delete: bool)`, `pause(until: Pause, now)` with `Pause::{Minutes(u32), Tomorrow}`, `resume()`, `forget(span: Span, now)` with `Span::{Last15m, LastHour, Today}`, `never_app/again_app/never_site/again_site(&str)` (they write `never.json` in the screen folder, plain text, atomic, mode `0600`, inside the guarded screen folder; the Capturer reads it every tick and the menu app reads the same file directly; it is the person's list of bundle ids and domains they excluded, never captured content), `prune(now)`, `state(now) -> State { switch: On|Off, paused_until: Option<Timestamp>, purge_pending: bool, waiting_for_desk: bool, never_apps: usize, never_sites: usize }` (counts only). A day runs 04:00 to 04:00 local through `jiff` zoned arithmetic with the zone read through `Clock`. `write_segment` re-reads switch, pause and the open segment inside its own transaction.

- [ ] **Step 1:** Failing tests: `write_after_pause_is_refused`, `write_after_forget_is_refused`, `tomorrow_is_next_0400_local` (inputs 03:59, 04:00, and the day before and after a DST change in a fixed test zone), `today_starts_at_0400`, `prune_removes_older_than_90_days_every_hour` (89 and 91 day rows; a second prune inside the hour is a no-op), `purge_pending_is_said`, `off_delete_removes_every_screen_file`, `forgotten_span_leaves_no_rows_and_secure_delete_is_on` (reads `PRAGMA secure_delete` and the freelist: the bytes are overwritten, not only unlinked; the plain file check is S1a.T1's), `never_lists_round_trip`, `never_file_is_inside_the_guarded_screen_folder`, `capturer_honours_a_never_edit_at_the_next_tick`.
- [ ] **Step 2:** Run: fail; implement; green; commit.

### Task S1a.T6: clients, hours, change log, key source, commands

**Files:**
- Create: `crates/brain-screen/src/clients.rs`, `crates/brain-platform/src/screen/key.rs`, `crates/brain/src/screen_cmd.rs`, `crates/brain/tests/it/screen.rs`
- Modify: `crates/brain/Cargo.toml`, `crates/brain/src/cli.rs` (`Screen`, `Clients` subcommands; `Status` gets the purge line), `crates/brain/src/lib.rs` (`mod screen_cmd`), `crates/brain/tests/it/main.rs`

**Interfaces:**
- Produces on `Store`: `client_add(name, domains, contacts, active, no_ai)`, `client_mark(name, no_ai)`, `client_remove(name)`, `clients()`, `hours(span, now) -> anyhow::Result<Vec<ClientMinutes>>` (an unreadable store or list is `Err`), `loosened_since(at) -> Option<Loosening>`; `turn_on`, `again_*`, `client_mark(.., false)` and `client_remove` write a `changes` row.
- Produces: `brain_platform::screen::key::load() -> anyhow::Result<Key bytes>`: release builds return an error naming slice 1b until S1b.T1; debug builds read `debug_env("BRAIN_TEST_SCREEN_KEY")` (64 hex). `brain screen state --json` (fields above plus `loosened: {kind, at}`) and `hours [--week] [--json]` print client names and minutes only.
- CLI: `brain screen on|off [--delete]|pause [--minutes N|--tomorrow]|resume|forget 15m|hour|today|never app|site X|again app|site X|state [--json]|hours [--week] [--json]`, `brain clients [add|mark|remove]`. On Linux and Windows both say they are macOS only. `off --delete` and `state` never need the key; `status` reads no key unless a `screen/` folder exists.

- [ ] **Step 1:** Failing tests: library, every platform: `hours_error_is_not_zero` (corrupt list), `hours_with_wrong_key_errors_not_zero`, `hours_with_no_key_errors_not_zero`, `loosening_is_logged` (all four), `state_json_has_no_text`. Binary, macOS only: `hours_prints_names_and_minutes_only` (canary text seeded), `off_delete_works_without_the_key`, `state_works_without_the_key`, `status_without_screen_folder_reads_no_key`, `purge_pending_in_status`. Other platforms: `screen_is_macos_only_elsewhere`.
- [ ] **Step 2:** Run: fail; implement; each command writes the store in one transaction, never takes `writer.lock`; green; commit `feat: brain screen and brain clients`.

### Task S1a.T7: the one-door rule and the canary proof

**Files:**
- Create: `crates/brain/tests/it/screen_leak.rs`
- Modify: `crates/brain-repo-rules/tests/source.rs`, `crates/brain/tests/it/main.rs`, `README.md`, `ARCHITECTURE.md`

**Interfaces:**
- Produces repo rule `screen_store_has_one_door`: a text scan failing when `Store::open` (as `brain_screen::Store`, an alias, or `store::Store::open`) or the file name `screen.db` appears in a source outside `crates/brain-screen`, `crates/brain/src/screen_cmd.rs` and, from S1b, `crates/brain/src/screen_capture.rs`; planted red cases: in `mcp.rs`, in `hook.rs`, in a doc comment, behind `use brain_screen::Store as S`.
- Produces `screen_text_never_leaves` (macOS-only binary part; its library part in `brain-screen` runs everywhere): seeds the store through `FakeProbe` with a canary in a title, URL, app name and text, with `BRAIN_TEST_SCREEN_KEY` set. Command list: the built binary's `brain --help` parsed recursively; each command has an argv in a table in the test file or a named reason to skip (`update`, `start`, `stop`, `connect`, `daemon`, `release-verify`, `install-dir`, and any other found at execution that touches the network, launchd or the microphone); a command in neither fails the test. MCP tools: `tools/list` over stdio as `tests/it/mcp.rs` does, each tool called with minimal arguments. Hook points: all five reflex points and `post-write` with an empty payload. A usage report. The canary must be in no output.

- [ ] **Step 1:** Write both; run: the rule's planted cases and the leak test's unclassified-command check each go red first (add a fake command in a fixture).
- [ ] **Step 2:** Implement; run the workspace and clippy; update docs. Commit.
- [ ] **Step 3:** Push, CI green on three OSes, final opus adversarial review (`omit:adversarial-reviewer`, model opus) over the slice diff, verify findings, fix, tell the chief.

---

# Slice 1b: capture on a Mac

Branch `menu-bar-1b-capture` from 1a. T1 runs before anything else.

### Task S1b.T1: the launchd, Keychain and permission spike, and the real key

**Files:**
- Create: `docs/reviews/2026-12-02-menu-bar-spike.md`, `scripts/spike-screen-key.sh`
- Modify: `crates/brain-platform/src/screen/key.rs` (macOS body), `crates/brain-platform/Cargo.toml` (the Security API crate chosen by the spike, named in the commit)

**Interfaces:**
- Produces: macOS `key::load()` that creates the 32 byte key once and otherwise reads it; a duplicate-add falls back to a read. The spike records which API sets the item's trusted-application list and partition list (team id only, no `apple:`).

- [ ] **Step 1:** With a scratch service name and `BRAIN_HOME`, sign a test binary with the release identity and flags (`scripts/sign-macos.sh:94`: the `nz.omit.brain` identifier, `--options runtime`), not the ad hoc fallback of `install-meet.sh`. Create and read the item; run `security find-generic-password -w -s <scratch>` from a terminal; record refused or prompted.
- [ ] **Step 2:** Run it as a launchd agent with a scratch label. Accessibility and Screen Recording prompts need Robin at the screen: STOP and tell the chief the exact steps; after, repeat across a rebuilt same-identity binary (a `brain update`) and record whether grants survive and which process the prompt named.
- [ ] **Step 3:** Any of the three failing means capture moves to a helper: stop and report.
- [ ] **Step 4:** Failing tests then green: `key_creation_is_idempotent` (twice, and two threads), macOS only, under a scratch service. Delete the scratch item, label and plist. Commit.

### Task S1b.T2: the macOS probe and the permission ask

**Files:**
- Create: `crates/brain-platform/src/screen/mac/{mod,ax,ocr,browser,system}.rs`, `screen/permissions.rs`, `screen/exclude_backup.rs` if not in S1a.T3

**Interfaces:**
- Produces: `MacProbe: Probe`; `permissions::{first_missing() -> Option<Permission>, request(Permission)}` behind a `Permissions` trait with a fake; ported macOS tests under `cfg(target_os = "macos")`.

- [ ] **Step 1:** Port desk's `mac/*` and `permissions.rs` tests first; run on this Mac: fail; port sources, objc2 dependencies under the macOS target only; green here, and the Linux and Windows CI jobs prove the rest builds.
- [ ] **Step 2:** Commit.

### Task S1b.T3: desk detection, the menu check and the gate policy

**Files:**
- Create: `crates/brain-screen/src/{desk,gate}.rs`, `crates/brain-platform/src/screen/menu.rs`
- Modify: `crates/brain-platform/src/process.rs` (`bundle_running`)

**Interfaces:**
- Produces: `process::bundle_running(id: &str) -> Vec<u32>` (macOS NSWorkspace, falling back to `proc_listpids` if stale; elsewhere empty); `menu::running(requirement: &str) -> bool` which takes the pids of `nz.omit.brain.menu` and checks each by pid with `SecCodeCopyGuestWithAttributes` and `SecCodeCheckValidity` against the team requirement `brain update` uses (`docs/release.md:29`); `DeskWatch { .. }` with `fn capturing(&mut self, settings: &Path, now) -> Capturing` (`No|Yes|Unknown`, the setting read at most once a minute, held in the struct); `gate::may_sample(env: &dyn GateEnv, store: &Store, now) -> Gate::{Go, Wait(Reason)}` where `GateEnv` has `menu_running()` and `desk_capturing()`. Unknown counts as Yes. The gate's order: switch, pause, menu, desk.

- [ ] **Step 1:** Failing tests: `desk_not_running_is_not_capturing`, `desk_running_enabled_is_capturing`, `desk_capturing_fails_closed` (busy `-shm`, missing file, newer schema, zero bytes, unreadable: each Yes), `setting_is_read_once_a_minute`, `two_capturers_never`, `no_menu_no_sample`, `menu_quits_capture_stops_reopen_resumes`, `a_file_lock_is_not_a_menu`. macOS only: `a_spoofed_menu_is_not_a_menu` (an ad hoc signed app with the menu's bundle id is refused; the fixture app is built by the test with `codesign -s -`).
- [ ] **Step 2:** Implement. The settings read goes through `db::open_readonly` on a fixture file; desk's `enabled` row per `desk-screen/src/store.rs:147-151`. Green; commit.

### Task S1b.T4: the daemon thread, permission ask and a real run

**Files:**
- Create: `crates/brain/src/screen_capture.rs` (the third allowed file in `screen_store_has_one_door`)
- Modify: `crates/brain/src/daemon.rs`, `crates/brain/src/screen_cmd.rs` (state reports desk and menu), `crates/brain/src/lib.rs`, `crates/brain-repo-rules/tests/source.rs`, `ARCHITECTURE.md`

**Interfaces:**
- Produces: a thread started by the daemon: every 10 seconds calls `gate::may_sample` and then `Capturer::tick`; prunes now and hourly whatever the menu does; when the switch is on and `Permissions::first_missing()` is `Some`, requests it once per daemon start (R9: the exit is the person granting it, shown by `state`); never holds `writer.lock`. A new test module `screen_daemon` in the `it` crate drives the built daemon with `BRAIN_TEST_MENU_PID` (via `debug_env`) and a fake probe flag compiled only in debug.

- [ ] **Step 1:** Failing tests: `daemon_requests_the_first_missing_permission_once`, `prune_runs_without_menu`, `daemon_never_takes_the_writer_lock_for_screen`.
- [ ] **Step 2:** Implement; run the workspace; then a real run on this Mac on a scratch `BRAIN_HOME` with the debug menu switch: the segment count rises (needs the T1 grants).
- [ ] **Step 3:** Subagent review (sonnet) of T1 to T4 (encryption and Keychain are the risky parts); CI; final opus review; tell the chief.

---

# Slice 2: the read guard

Branch `menu-bar-2-guard` from 1a (it extends `screen_leak.rs`).

### Task S2.T1: `brain hook pre-tool`

**Files:**
- Create: `crates/brain/src/pre_tool.rs`, `crates/brain/tests/it/pre_tool.rs`
- Modify: `crates/brain/src/hook.rs`, `plugin/hooks.json`, `crates/brain-repo-rules/tests/rules.rs` (`thick_door`: a sixth event, `PreToolUse`; its self-test count), `crates/brain/tests/it/connect.rs` (a sixth event row), `crates/brain/tests/it/screen_leak.rs`, `crates/brain/tests/it/main.rs`, `ARCHITECTURE.md`

**Interfaces:**
- Produces: `pre_tool::decide(payload: &str, home: &Path) -> Option<String>`: a deny decision (`permissionDecision: "deny"`, one fixed reason, no payload text) when any of `tool_input`'s `file_path`, `path`, `command`, `pattern`, `notebook_path` contains one of the tails below, compared case-insensitively with `~` and `$HOME` and `${HOME}` and the literal home expanded: `nz.omit.brain/data/screen` (brain's data folder tail from `Dirs`), `nz.omit.desk/screen`, and the held meetings tail (`meetings::held` made relative to data). The fixed names come from `brain_platform::screen::folders`. No file or database is read. `hook::main` takes `pre-tool` beside `post-write`. `plugin/hooks.json` gets a `PreToolUse` event with matcher `Bash|Read|Grep|Glob|Edit|Write|NotebookEdit`.

- [ ] **Step 1:** Failing tests: `read_of_the_store_is_denied`, `bash_cat_is_denied`, `bash_sqlite3_is_denied`, `grep_is_denied`, `held_meetings_are_denied`, `desk_folder_is_denied`, `tilde_form_is_denied`, `home_variable_form_is_denied`, `upper_case_form_is_denied`, `other_paths_pass` (the vault, `~/.claude`), `relative_and_runtime_built_paths_pass` (documents the gap; the test says so), `deny_exits_zero`, `big_input_is_a_linear_scan` (a 4 MB command string decided by a single pass: the test asserts the result and a generous 2 second bound; the 250 ms budget itself is a live-check line, not a CI assertion), `hooks_json_has_pre_tool_and_thick_door_accepts_six`.
- [ ] **Step 2:** Run: fail; implement; extend `screen_text_never_leaves` to run the guard on `Read`, `Bash cat`, `Bash sqlite3`, `Grep` naming the store.
- [ ] **Step 3:** Record in the PR what the last released daemon and plugin do with the new event (ignored). Subagent review (sonnet); CI; final opus review; tell the chief.

---

# Slice 3: the menu for screen

Branch `menu-bar-3-menu` from 1b.

### Task S3.T1: package, state model, runner, CI job

**Files:**
- Create: `plugins/menu/Package.swift`, `plugins/menu/Sources/MenuCore/State.swift`, `Runner.swift`, `MenuModel.swift`, `plugins/menu/Tests/MenuCoreTests/*`
- Modify: `.github/workflows/ci.yml` (a `menu` job beside `meet`, building and testing `plugins/menu` on `macos-15`, plus `scripts/install-menu.test.sh`)

**Interfaces:**
- Produces: `State` decoded from `brain screen state --json`; `Runner` protocol with a fake; `MenuModel.items(state, hours, neverDisplay) -> [Item]` for recording, paused (until 15:40 or tomorrow), off, desk-is-recording-too, waiting-for-desk, the loosening line, the client-hours submenu (from `hours --week --json`) and the Not recorded list (from `never.json`).

- [ ] **Step 1:** Failing Swift tests: each state's item list word for word from the spec's menu section; client hours "Acme  3 h 20 min"; the loosening line "Turned on by a command at 14:02". `swift test` fails.
- [ ] **Step 2:** Implement; green; the new CI job runs them; commit.

### Task S3.T2: the app, its bundle, and the front app and site

**Files:**
- Create: `plugins/menu/Sources/brain-menu/{main,StatusItem,Frontmost}.swift`, `plugins/menu/Info.plist`, `scripts/install-menu.sh`, `scripts/install-menu.test.sh`

**Interfaces:**
- Bundle `brain.app`, id `nz.omit.brain.menu`, `LSUIElement`; `install-menu.sh` assembles the bundle (executable, Info.plist), signs the bundle with the same identity and flags as `sign-macos.sh`, and installs it at a fixed path under the person's home; its test stubs the Apple tools as `sign-macos.test.sh` does. The menu reads state only from `brain screen state --json`. "Don't record <frontmost app>" names the app from `NSWorkspace`. "Don't record <site>" is offered only when the app has its own Accessibility grant and a browser is in front; it reads the URL's domain through AX itself and asks for the grant the first time the item is used. "Not recorded" is read by the menu directly from `never.json` in the screen folder (the path is a field of `brain screen state --json`), and clicking an entry runs `brain screen again ...`. No `brain` command prints the list. Turn on asks the spec's one question; Turn off asks keep or delete.

- [ ] **Step 1:** Failing tests: the action table (each action maps to exactly one `brain` argv; Quit runs none), `install_menu_signs_the_bundle_with_the_release_flags`, `install_menu_does_not_install_the_agent_without_the_bundle`.
- [ ] **Step 2:** Implement; build; take a screenshot of each of the four icon states (the call state exists now, shown in S5) and the menu; check the order. Commit.

### Task S3.T3: the second launch agent

**Files:**
- Modify: `crates/brain-platform/src/service.rs`, `crates/brain/src/cli.rs` (`start`, `stop`, the update restart at its call sites), `crates/brain/tests/it/service.rs`

**Interfaces:**
- Produces: `Agent { label: &str, args: Vec<..> }`; `MENU_LABEL = "nz.omit.brain.menu"`; `Launchctl::start(home, agent, plist)`, `stop(agent)`; `restart_if_loaded(agent)`. `brain start` installs the menu agent only when the app exists at its path; `brain stop` stops the daemon agent and the menu agent when loaded and succeeds when the latter is absent; `brain update` restarts both when loaded.

- [ ] **Step 1:** Failing tests with the stub launchctl: `start_installs_both_agents_when_the_app_exists`, `start_skips_the_menu_agent_without_the_app`, `stop_removes_both`, `stop_without_a_menu_agent_succeeds`, `update_restarts_the_menu_when_loaded`, `start_still_replaces_a_loaded_daemon_agent`.
- [ ] **Step 2:** Implement; green; record what the last released daemon does with a second agent (nothing). Commit.

### Task S3.T4: the production menu check, live

- [ ] **Step 1:** Install the built `brain.app` with `scripts/install-menu.sh` into a scratch home; run the daemon against a scratch `BRAIN_HOME`; confirm `menu::running` is true with the app, false after quit, false with an ad hoc spoof of the bundle id; ledger `Live check: ...: what was seen`.
- [ ] **Step 2:** Subagent review (sonnet) of S3.T3; CI; final opus review; tell the chief. Robin can use the menu after this with the install script.

---

# Slice 4: the switch from desk

Branch `menu-bar-4-switch` from 3. Built and tested on synthetic files. The live run is Robin's go.

### Task S4.T1: dry run on a copy, counts only

**Files:**
- Create: `crates/brain-screen/src/switch.rs`; extend `crates/brain/src/screen_cmd.rs` (`brain screen switch --dry-run <folder>`)

**Interfaces:**
- Produces: `switch::plan(desk_dir: &Path) -> anyhow::Result<Plan>` of counts (segments, settings, never apps, never sites, never profiles, chat opt-ins, clients, contacts); the real folder is copied with `fs::copy_private` into a scratch folder first and a size check, and only the copy is opened (`db::open_readonly`).

- [ ] **Step 1:** Failing tests on a synthesised desk folder built by the test with desk's schema: `plan_counts_match`, `dry_run_prints_counts_only` (canary titles), `real_folder_is_copied_not_opened` (original bytes, mtime and file list unchanged, no `-shm` made).
- [ ] **Step 2:** Implement; commit.

### Task S4.T2: move, keep, delete, clients, and waiting for desk

**Files:**
- Modify: `crates/brain-screen/src/{switch,control}.rs`, `crates/brain/src/screen_cmd.rs`

**Interfaces:**
- Produces: `switch::move_history(desk, store)` in one transaction, row counts compared, times kept, plus `diary_opt_ins`, `never_profiles` into the store and the app and site never lists into `never.json` in the screen folder; `keep(desk)` (`fs::set_private_tree`); `delete(desk)` (`fs::remove_tree` of the `screen` folder only); `copy_clients(crm: &Path, store)` reading desk's `crm.sqlite` `entries` row keyed `MATCH_INDEX`, requiring `user_version` equal to the format version and `dirty` false, active meaning `engagement == "active"`, keeping company ids, domains, names and contacts' names and emails (`desk-crm/src/cache.rs:27-55`, `desk-activity/src/client_mail.rs:66-72`). `turn_on` while desk captures stores `wants_on` and `waiting_for_desk`; when desk is No the daemon starts, clears the flag, and `state` offers the call 1 question once.

- [ ] **Step 1:** Failing tests: `move_keeps_times_and_counts`, `move_is_one_transaction` (failure midway leaves the store as before), `move_refused_while_desk_captures`, `keep_sets_modes`, `delete_removes_only_the_screen_folder`, `moved_rows_expire_on_schedule`, `copy_clients_keeps_ids_contacts_and_no_ai_marks`, `copy_clients_errors_on` (one case each: version mismatch, no row, dirty, bad JSON, missing file; never an empty list), `waiting_for_desk_exits`.
- [ ] **Step 2:** Implement; green; commit.

### Task S4.T3: the menu flow, then the stop

**Files:**
- Modify: the menu model (`MenuModel.swift` from S3.T1) and its tests

- [ ] **Step 1:** Failing Swift tests: Turn on while desk captures shows "desk is recording your screen. Turn it off in desk's menu, keeping its history, and brain takes over." and does not start; the call 1 choice is offered once when desk stops; "Delete desk's copy (<size from state>)" appears only after a move; the "desk is recording too. Turn it off in desk." line.
- [ ] **Step 2:** Implement; CI; subagent review (sonnet) of S4.T1 to T3; final opus review.
- [ ] **Step 3:** STOP. Tell the chief the slice is ready and that the dry run on a copy of Robin's real desk file, the switch, and the live check (steps 1 to 5 and 7) wait for his go. After the go: dry run on a copy (counts to the chief), then the switch, then the live steps through the real install path, each step asserting it was reached.

---

# Slice 5: calls from the menu

Branch `menu-bar-5-calls` from 3.

### Task S5.T1: `--from-menu` and `--client`

**Files:**
- Modify: `crates/brain/src/meetings.rs`, `crates/brain/src/cli.rs`, `crates/brain/tests/it/meetings.rs`

**Interfaces:**
- Produces: `brain meet --from-menu --client yes|no [..]`; `--client` only with `--from-menu`, value validated; stripped as `--no-ai` is (`meetings.rs:46`); `--from-menu` passed through to `brain-meet`; `notes_dir` still decides the destination, and a leading `--from-menu` does not hide `check` (`NOT_RECORDING` test at `meetings.rs:27,48-49` looks past it).

- [ ] **Step 1:** Failing tests: `client_yes_holds_the_call`, `client_no_goes_to_the_vault_when_ai_is_on`, `client_without_from_menu_is_refused`, `from_menu_without_client_is_refused_for_a_recording`, `client_value_is_validated`, `from_menu_check_does_not_record`, `from_menu_is_passed_to_brain_meet`, `terminal_meet_unchanged`.
- [ ] **Step 2:** Implement; commit.

### Task S5.T2: the line protocol Terminal

**Files:**
- Create: `plugins/meet/Sources/MeetCore/LineTerminal.swift`, `plugins/meet/Tests/MeetCoreTests/LineTerminalTests.swift`, `docs/meet-line-protocol.md`
- Modify: `plugins/meet/Sources/brain-meet/main.swift`

**Interfaces:**
- Consumes: the `Terminal` protocol (`Record.swift:8-17`). Produces `LineTerminal`: JSON lines out for `say`, `ask`, `status`; answers and keys lines in; `stop`, `discard`; stdin closing is `keep`. The JSON is written in the doc and pinned by a test.

- [ ] **Step 1:** Failing tests: `consent_is_asked_before_capture`, `closed_pipe_keeps_audio`, `stop_and_discard_keys`, `status_lines_carry_silent_sides`, `protocol_doc_matches_the_encoder`.
- [ ] **Step 2:** Implement; `swift test` (the existing `meet` CI job); commit.

### Task S5.T3: the panel and call states

**Files:**
- Create: `plugins/menu/Sources/brain-menu/CallPanel.swift`, `plugins/menu/Sources/MenuCore/CallModel.swift`, tests

- [ ] **Step 1:** Failing tests: `record_disabled_until_client_answered`, `cancel_starts_nothing`, `stop_and_delete_asks_first` ("Delete this recording? Nothing is kept."), `unwritten_recording_offers_write_up_and_delete`, `call_state_overrides_the_icon`, `check_runs_through_the_protocol`.
- [ ] **Step 1b:** Failing tests: `menu_recording_asks_for_microphone_and_system_audio_itself` (the app requests both permissions before the first recording and, when either is missing, refuses to start naming it, so a call never depends on which terminal launched it), `a_side_silent_from_the_start_warns_in_the_menu` (the protocol's `status` carries the silent side and the menu shows it until it is heard; the CLI log warning shipped separately as PR 48).
- [ ] **Step 2:** Implement from the spec's panel text word for word; CI; subagent review (sonnet) of S5.T2 (consent); final opus review; tell the chief. Live step 6 (a 30 second call) waits for Robin's go.

---

# Slice 6: release

Branch `menu-bar-6-release` from 5. Everything builds and tests; stop before any signing secret or tag is used.

### Task S6.T1: sign, notarise, pack, update-check

**Files:**
- Modify: `.github/workflows/release.yml`, `scripts/sign-macos.sh`, `scripts/sign-macos.test.sh`, `scripts/build-pkg.sh`, `crates/brain/src/update.rs`, `docs/release.md`, `pkg/`, `crates/brain/tests/it/update.rs`, `.github/workflows/ci.yml` (the `pkg` job asserts the installed app and agent)

**Interfaces:**
- Produces: `brain.app` and `brain-meet` signed and notarised in `macos-sign`, in the macOS archive and `brain.pkg` (home only); `brain update` checks both signatures as it checks `brain`'s.

- [ ] **Step 1:** Failing tests: `sign-macos.test.sh` for the two new artifacts; `update_refuses_an_unsigned_menu_app` and `update_accepts_a_team_signed_one`; the `pkg` job assertion.
- [ ] **Step 2:** Implement; CI green; subagent review; final opus review.
- [ ] **Step 3:** STOP before any release tag or secret use; tell the chief.

## Self-review notes

- Spec coverage: every spec section has a task: menu (S3), capture (S1a, S1b), clients (S1a.T6, S4.T2), no-AI (S1a.T7, S2), calls (S5), switch (S4), packaging (S3.T2, S6), live check (S1b.T1, S3.T4, S4, S5), calls 1 to 6 (committed `a291503`).
- Own store: the screen store is a separate file, crate and migration set; the one shared line is the rusqlite feature in `Cargo.toml`, rebased by whichever PR lands second. No slice needs own store first.
- Spec corrections owed from the plan review: spec:150 ("they hold no logic") and the hook "third entry" wording (S1a.T2 and S2.T1 fix the sentences), and B2's list command pending Robin.
