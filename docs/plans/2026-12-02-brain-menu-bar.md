# brain menu bar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move desk's screen context and calls into brain: an encrypted screen store, capture in the daemon, a `brain.app` menu bar item, and a switch from desk, with screen text never reaching an AI.

**Architecture:** A new `brain-screen` crate (store, capture loop, gates, scrubbing, fake probe) over a `brain_platform::screen` module (Probe trait, plain reading types, macOS probe, Keychain key, process checks). The store is SQLCipher opened only through `db::open_keyed`. `brain screen` and `brain clients` commands do all writes; a Swift `brain.app` only runs those commands and reads `brain screen state`. A repo rule, a PreToolUse guard and a canary test hold screen text away from every door.

**Tech Stack:** Rust 2024 workspace (rusqlite with `bundled-sqlcipher-vendored-openssl`, clap, nextest), Swift package for `brain.app`, launchd, macOS Keychain.

**Spec:** `docs/specs/2026-12-02-brain-menu-bar.md`. Review: `docs/reviews/2026-12-02-brain-menu-bar-spec-review-1.md`.

**Repo:** this checkout. desk's code to port is read from `~/dev/omit-monorepo` at `f9ec3043e` (`crates/desk-screen`, `crates/desk-exclude`, `apps/desk/src-tauri/src/screen_task.rs`), read-only, never desk's live `screen.db`.

Seven slices, seven PRs, in order. Each slice branches from `origin/main` after the previous one is merged, or from the previous slice's branch when it is not yet merged (say so in the PR). Slice 1a's branch carries the spec and this plan. Tasks are numbered per slice.

## Global Constraints

- Screen text never reaches an AI: Done 3: no screen text, title, URL or app name reaches a model, and a literal reference to the store in a tool call is refused (spec Done means, row 3). Guard: test: `screen_text_never_leaves` (S1a.T7, extended by S2.T1 and every later slice that adds a command or tool; it fails on an unclassified command).
- No screen switch: No config key, flag or command opens a door to screen text (spec, "How screen stays away from AI", point 2). Guard: test: `screen_store_has_one_door` (repo rule, S1a.T7) and `screen_text_never_leaves`.
- The store is encrypted: "If call 3 is yes, the store is encrypted with SQLCipher under a key brain makes once and keeps in the login Keychain, readable without a prompt only by programs signed by omit's team." (spec:155)
  - Encrypted file: Guard: test: `screen_file_holds_no_plain_bytes` (S1a.T1, S1a.T7 with the canary).
  - Key readable only by team-signed programs: no mechanical guard in CI (needs a signed binary and a Keychain); it is the S1b spike and the live check.
- One opener: `db::open` stays the one place a connection opens. Guard: test: `one_connection_opener` (existing; S1a.T1 keeps it green).
- One capturer: Done 4: brain captures nothing while desk's app runs with screen context on, checked before every sample (spec Done means, row 4). Guard: test: `desk_capturing_fails_closed` (S1b.T3).
- No indicator, no capture: Done 6: screen capture runs only while brain's menu bar item is there to show it (spec Done means, row 6). Guard: test: `no_menu_no_sample` (S1b.T4).
- Pause and delete hold at once. Guard: test: `write_after_pause_is_refused` and `write_after_forget_is_refused` (S1a.T5).
- Crates depend only downwards; platform code lives in `brain-platform`. Guard: the existing `LAYERS` and platform scans in `crates/brain-repo-rules/tests/source.rs` (S1a.T2 adds `brain-screen` to `LAYERS` between `brain-index` and `brain-reflex`).
- No em or en dashes, no emojis in code, UI strings, docs or commits; no Claude attribution; no personal contact details in code or fixtures. Guard: test: `no_dashes_in_new_text` (S1a.T7, a repo rule over the files this plan adds).
- Never touch desk's live `screen.db` or `~/omit-brain` before slice 4, and slice 4 runs on Robin's go. Tests use scratch folders under `tempfile` and `BRAIN_HOME`.
- Spec calls 1 to 6 are decided and are not reopened.

**Codebase care**

- Layering doc: `ARCHITECTURE.md`, `CODING_STANDARDS.md`; the layer list is `LAYERS` in `crates/brain-repo-rules/tests/source.rs:9`.
- Patterns: one opener (`crates/brain-index/src/db.rs`, `open`), private files through `brain_platform::fs` (`create_dir_private`, `ensure_private_file`, `write_atomic`), time through `brain_platform::clock::Clock`, hooks through `hook::within` (`crates/brain/src/hook.rs`), debug-only test switches like `BRAIN_OPEN` and `BRAIN_TEST_HOOK_BUDGET_MS` (`cfg!(debug_assertions)`).
- Invariants: Rule: every screen write checks switch, pause and its open segment inside its own transaction. Prevents: a write after a pause or delete commits. Binds: S1a.T5, S1b.T2. Rule: no function returns text, title, URL or app name from the store to a caller outside `brain-screen`. Prevents: a door. Binds: S1a.T3 to T6, S1b, S4. Rule: a debug-only key or process switch is `cfg!(debug_assertions)`. Prevents: a release build with a loosened gate. Binds: S1a.T1, S1b.T4.
- Registry: `CODING_STANDARDS.md` "A config or state change is safe while the last released daemon still runs": the screen store and the second launch agent are new names an old daemon never reads (S1a.T1, S3.T4 record this). Plugin `standards/defects.json` classes are read at execution by `omit-run standards`.
- Docs that move: `README.md` (what 0.6 does), `docs/release.md` (S6), `ARCHITECTURE.md` (crate list), `docs/usage.md` (no screen usage fields).

## Review Focus

1. A pause or delete lands while the capture loop is mid-sample: nothing written afterwards (S1a.T5, `write_after_pause_is_refused`).
2. Desk's setting file is locked, missing, newer schema or the app running with no readable file: counts as capturing (S1b.T3).
3. A hook payload that names the screen folder through `~`, `$HOME`, a symlink-looking relative path, upper case, or a path inside a longer command: refused where the spec says literal, and the not-refused forms are pinned as the documented gap (S2.T1).
4. The store is opened with the wrong key, no key, or on Linux and Windows: a clear error, never an empty store read as zero hours (S1a.T6, `hours_error_is_not_zero`).
5. A prune or delete that cannot reach the file yet: `brain status` says so and the bytes go at the next checkpoint (S1a.T5, `purge_pending_is_said`).

## Second executor

none. Tests and clippy run locally on the MacBook; CI runs macOS, Linux and Windows.

## Not Built

- Screen search, `search_my_screen`, episodes, the better capture (spec non-goals, calls 2 and 5).
- A person-only door for `on`, `again`, `clients mark`, `clients remove` (spec:195, waits for the AI-opening spec). The change log and the menu line stand in (S1a.T6, S3.T2).
- Firefox and Vivaldi capture; per-person consent wording for other countries; notarisation before S6.

## Live check

- The launchd-run bare `brain` holds Accessibility and Screen Recording across `brain update`, and reads its Keychain key silently while `security find-generic-password -w` from a terminal is refused. Ordered first as S1b.T1, the spike. Needs Robin at the Mac for the permission prompts: stop and tell the chief.
- The seven steps of the spec's "Live check on Robin's Mac" (spec:271), run through the real install path, counts only: owned by S4 (steps 1 to 5, 7) and S5 (step 6), after Robin's go.
- `brain.app` draws the four icon states and the menu in the spec's order: S3.T3, with a screenshot.

## Handoffs

- The chief: one line at plan reviewed, each PR ready, and every stop. Chief merges brain PRs.
- The chief, S1a, if CI time on any job grows by more than a third (spec:157): stop, ask Robin.
- The chief, S1b.T1, if the spike fails: capture moves to a helper; stop, ask Robin.
- A continuation prompt in `~/omit-brain/_ops/4-projects/brain/continuation-prompts/` when context passes 60 percent (written by the lane, never committed to `~/omit-brain`).

## Library contract

| question | answer | library file:line |
|---|---|---|
| Does `bundled-sqlcipher-vendored-openssl` build on Windows and Linux with no `OPENSSL_DIR`? | read at S1a.T1 step 1 from `libsqlite3-sys` 0.39.1 `build.rs` (the review cites lines 214-217) and proved by the CI matrix | `~/.cargo/registry/src/*/libsqlite3-sys-0.39.1/build.rs` |
| Does `PRAGMA key` have to precede every other statement? | yes; `open_keyed` runs it before `use_wal`; proved by `keyed_open_order` | SQLCipher docs, proved by test |
| Does FTS5 stay available under SQLCipher? | yes per review (`build.rs:177`); index tests prove it | same build.rs |
| Who reads and who creates the Keychain item, and what decides a prompt? | decided by the S1b.T1 spike on the real signed binary, recorded in its report | Security.framework, spike |

---

# Slice 1a: the store and its commands

Branch `menu-bar-1a-store` from the spec branch. Everything here builds and tests on every platform with the fake probe.

### Task S1a.T1: SQLCipher build and the keyed opener

**Files:**
- Modify: `Cargo.toml` (rusqlite features), `crates/brain-index/src/db.rs`, `.github/workflows/ci.yml` (timing line only)
- Test: `crates/brain-index/tests/` (add `keyed.rs` if the crate's tests dir is flat; else the crate's existing integration file)

**Interfaces:**
- Produces: `brain_index::db::open_keyed(path: &Path, migrations: &[&str], key: &[u8; 32]) -> anyhow::Result<Connection>`. `open` calls the same body with no key. Key goes in as hex `PRAGMA key = "x'...'"` before `use_wal`.

- [ ] **Step 1:** In `Cargo.toml` change rusqlite to `features = ["bundled-sqlcipher-vendored-openssl"]`. Read `libsqlite3-sys` `build.rs` around the Windows OPENSSL_DIR check and FTS5 flag, and note the lines in the PR.
- [ ] **Step 2:** Write failing tests: `keyed_open_order` (open_keyed on a new file, close, reopen with the same key reads a migrated table), `wrong_key_is_refused` (reopen with another key errors with a message naming the file, not a panic), `plain_open_of_keyed_file_fails` (`open` on it errors), `screen_file_holds_no_plain_bytes` (insert a canary string, checkpoint, read the file bytes, assert the canary is absent; and in a plain `open` db the same canary IS present, so the test can fail).
- [ ] **Step 3:** Run `cargo nextest run -p brain-index keyed` and see the four fail to compile or fail.
- [ ] **Step 4:** Implement `open_keyed` by turning `open`'s body into a private `open_with(path, migrations, key: Option<&[u8; 32]>)`. Keep the privacy steps first.
- [ ] **Step 5:** Run `cargo nextest run --workspace` locally (macOS) and `cargo clippy --workspace --all-targets --locked -- -D warnings`; all green, including `one_connection_opener` and the existing FTS5 tests.
- [ ] **Step 6:** Push the branch early, open a draft PR, read the CI times of the three jobs against main's last run and write both in the PR. More than a third on any job: stop and tell the chief.
- [ ] **Step 7:** Commit `feat: open a database under a key, and build SQLite with SQLCipher everywhere`.

### Task S1a.T2: Probe trait, reading types and the `brain-screen` crate

**Files:**
- Create: `crates/brain-platform/src/screen.rs`, `crates/brain-screen/Cargo.toml`, `crates/brain-screen/src/lib.rs`
- Modify: `crates/brain-platform/src/lib.rs`, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `ARCHITECTURE.md`

**Interfaces:**
- Produces in `brain_platform::screen`: the plain types and the trait ported from desk's `crates/desk-screen/src/types.rs` and `probe.rs`, with no logic: `Probe`, `Reading` (app, window, url, text rows, gate signals) and the gate-signal types. Names are desk's.
- Produces: crate `brain-screen` in `LAYERS` between `brain-index` and `brain-reflex`; it depends on `brain-platform`, `brain-index`, `sha2`, `uuid`, `rusqlite`.

- [ ] **Step 1:** Write the failing repo-rule test `brain_screen_sits_above_index`: `LAYERS` lists `brain-screen` after `brain-index`; the existing layer scan fails on a fixture where `brain-index` depends on `brain-screen`.
- [ ] **Step 2:** Port `types.rs` and `probe.rs` (desk) into `screen.rs` with `Probe`'s fake kept in `brain-screen`. Check desk's `specta` derives are dropped. Compile on all targets.
- [ ] **Step 3:** Add the crate skeleton and `LAYERS` entry; run `cargo nextest run -p brain-repo-rules`.
- [ ] **Step 4:** Commit `feat: the screen probe's types in brain-platform and an empty brain-screen crate`.

### Task S1a.T3: The store and schema, ported tests first

**Files:**
- Create: `crates/brain-screen/src/store.rs`, `crates/brain-screen/src/schema.rs`, `crates/brain-screen/migrations/0001_screen.sql`, `crates/brain-screen/tests/store.rs`, `crates/brain-screen/tests/schema.rs`

**Interfaces:**
- Consumes: `db::open_keyed`, `Dirs`, `Clock`.
- Produces: `Store::open(screen_dir: &Path, key: &Key) -> anyhow::Result<Store>` (the only function outside the crate's tests that opens the store; the S1a.T7 rule names it), `Key` (32 bytes, `Debug` prints nothing), `Store` methods returning counts and times only to callers outside the crate (see T5 and T6); text-bearing methods are `pub(crate)`.

- [ ] **Step 1:** Port `desk-screen/tests/store.rs` and `tests/schema.rs` to the new names and `Store::open`; drop the `desk-db` helper (use `db::open_keyed` migrations). Each ported test asserts what desk's did. Run: fails to compile.
- [ ] **Step 2:** Port `store.rs`, `schema.rs` and the migration SQL. The `screen_settings` table keeps desk's `enabled` row. Visibility: items returning text are `pub(crate)`.
- [ ] **Step 3:** Run `cargo nextest run -p brain-screen`; green.
- [ ] **Step 4:** Commit `feat: the screen store, ported from desk with its tests`.

### Task S1a.T4: Capture loop, gates, scrubbing and the fake probe

**Files:**
- Create: `crates/brain-screen/src/{capture,clean,walk,catalogue}.rs`, `crates/brain-screen/src/fake.rs`, `crates/brain-screen/tests/{capture,gate,clean,walk}.rs`, `crates/brain-screen/tests/fixtures/scrub/*`

**Interfaces:**
- Produces: `capture::run_once(store: &Store, probe: &mut dyn Probe, now: Timestamp) -> anyhow::Result<Sample>` where `Sample` is `Written(count)`, `Skipped(Reason)` with `Reason` text-free; `fake::FakeProbe` scripted by a vec of `Reading`.

- [ ] **Step 1:** Port desk's tests for capture, gate, clean (with all scrub fixtures) and walk to the new API. Run: fail.
- [ ] **Step 2:** Port the sources. The loop is a function you call per sample (the daemon owns the thread and the ten second cadence in S1b); `run_once` checks the switch and the pause before sampling.
- [ ] **Step 3:** `cargo nextest run -p brain-screen`; green. Commit `feat: the screen capture loop, gates and scrubbing, ported from desk`.

### Task S1a.T5: Switch, pause, forget, never lists, expiry, deleted bytes

**Files:**
- Create: `crates/brain-screen/src/control.rs`, `crates/brain-screen/tests/control.rs`
- Modify: `crates/brain-screen/src/store.rs`

**Interfaces:**
- Produces on `Store`: `turn_on(now)`, `turn_off(delete: bool)`, `pause(until: Pause, now)` with `Pause::{Minutes(u32), Tomorrow}`, `resume()`, `forget(span: Span, now)` with `Span::{Last15m, LastHour, Today}`, `never_app(&str)`, `never_site(&str)`, `again_app(&str)`, `again_site(&str)`, `prune(now)`, `state(now) -> State` (`On`, `Off`, `Paused{until}`, plus `purge_pending: bool`, no app, site or text). A day runs 04:00 to 04:00 local (`Today`, `Tomorrow`), retention is 90 days.
- Every capture write is `write_segment` inside one transaction that re-reads switch, pause and the open segment's existence.

- [ ] **Step 1:** Failing tests, each named for the input that breaks it: `write_after_pause_is_refused` (probe call in flight, pause commits, the write returns Refused and the row count is unchanged), `write_after_forget_is_refused` (open segment deleted between sample and write), `tomorrow_is_next_0400_local` (cases at 03:59 and 04:00 and across a DST change), `today_starts_at_0400`, `prune_removes_older_than_90_days_every_hour` (89 and 91 day rows; a second `prune` within the hour is a no-op via the clock), `purge_pending_is_said` (a prune that cannot truncate yet sets `purge_pending`, cleared after checkpoint), `off_delete_removes_every_screen_file` (assert the folder holds no file after), `never_lists_round_trip`.
- [ ] **Step 2:** Run: fail. Implement against the signatures; port desk's day arithmetic from `screen_task.rs:17-56` and prune from `:172-191`.
- [ ] **Step 3:** Run green; commit `feat: pause, delete, never lists and expiry for the screen store`.

### Task S1a.T6: Clients, hours, the change log and the commands

**Files:**
- Create: `crates/brain-screen/src/clients.rs`, `crates/brain/src/screen_cmd.rs`, `crates/brain/tests/it/screen.rs`
- Create: `crates/brain-platform/src/screen_key.rs`
- Modify: `crates/brain/src/cli.rs` (Screen, Clients subcommands), `crates/brain/src/lib.rs`, `crates/brain/src/cli.rs` (the `Status` command; its output gets the purge line) for the purge line

**Interfaces:**
- Produces on `Store`: `client_add(name, domains: &[String], active: bool, no_ai: bool)`, `client_mark(name, no_ai: bool)`, `client_remove(name)`, `clients() -> Vec<ClientSummary{name, no_ai, active}>`, `hours(span) -> anyhow::Result<Vec<ClientMinutes{name, minutes}>>` (an unreadable store or list is `Err`, never empty), `loosened_since(now - 24h) -> Option<Loosening{kind, at}>`; every `turn_on`, `again_*`, `client_mark(.., false)` and `client_remove` records a row in a `changes` table.
- Produces: `brain_platform::screen_key::load() -> anyhow::Result<[u8; 32]>`: on release builds returns an error "the Keychain key arrives with capture (S1b)" on every platform; in debug builds reads `BRAIN_SCREEN_TEST_KEY` (64 hex). S1b.T1 replaces the release body.
- CLI per the spec's table (spec:163): `brain screen on|off [--delete]|pause [--minutes N|--tomorrow]|resume|forget 15m|hour|today|never app|site X|again app|site X|state|hours [--week]`, `brain clients [add|mark|remove]`. Output is states, counts, client names and minutes only. On Linux and Windows `brain screen` says it is macOS only.

- [ ] **Step 1:** Failing tests: `hours_error_is_not_zero` (corrupt list returns Err and exit code non-zero), `hours_prints_names_and_minutes_only` (a store seeded with canary text; stdout has no canary), `loosening_is_logged` (each of the four commands), `state_names_no_app_site_or_text`, `screen_is_macos_only_elsewhere` (cfg windows or linux), `purge_pending_in_status`.
- [ ] **Step 2:** Run: fail. Implement; commands run through `Dirs::resolve()` and write the store in one transaction each, with no use of `writer.lock`.
- [ ] **Step 3:** Run green; commit `feat: brain screen and brain clients`.

### Task S1a.T7: Repo rule, canary proof, plain-text guard

**Files:**
- Create: `crates/brain/tests/it/screen_leak.rs`
- Modify: `crates/brain-repo-rules/tests/source.rs`, `crates/brain/tests/it/main.rs`

**Interfaces:**
- Produces repo rule `screen_store_has_one_door`: a text scan that fails when `Store::open` of `brain_screen` or the file name `screen.db` appears in a source file outside `crates/brain-screen`, `crates/brain/src/screen_cmd.rs`, and the daemon's capture module (path fixed in S1b; until then no third allow entry). Planted cases: the string in `mcp.rs`, in `hook.rs`, in a doc comment, behind `use brain_screen::Store as S`, and `brain_screen::store::Store::open`. Each is red.
- Produces the leak test `screen_text_never_leaves`: seeds the store through `FakeProbe` with a canary in title, URL, app name and text; walks the MCP tool list and the CLI command list (clap's `Command::get_subcommands`); each command is run against the test's own `BRAIN_HOME`, or left out in a named table with its reason (`update`, `start`, `stop`, `connect`, `daemon`, `meet`, `release-verify`); a command in neither list fails the test. It asserts the canary is in no output, runs a usage report, and opens the store file with plain SQLite to assert the canary's bytes are absent.

- [ ] **Step 1:** Write both, and the `no_dashes_in_new_text` scan over the files this plan lists as created. Run: the rule tests pass on the planted cases only once the rule exists; run first to see them fail.
- [ ] **Step 2:** Implement the rule. Run `cargo nextest run screen_text_never_leaves screen_store_has_one_door`; green.
- [ ] **Step 3:** Run the whole workspace and clippy; update `README.md` and `ARCHITECTURE.md`. Commit.
- [ ] **Step 4:** Push, wait for green CI on the three OSes, run the final opus review (below), fix, report to the chief.

**Review for S1a (risky: encryption).** Subagent review on sonnet after T1 (encryption and opener) and the final opus adversarial review over the slice diff.

---

# Slice 1b: capture on a Mac

Branch `menu-bar-1b-capture` from 1a. Task 1 is the spike and comes before anything else.

### Task S1b.T1: The launchd, Keychain and permission spike

**Files:**
- Create: `docs/reviews/2026-12-02-menu-bar-spike.md` (the report), `scripts/spike-screen-key.sh`
- Modify: `crates/brain-platform/src/screen_key.rs` (real body), `crates/brain-platform/Cargo.toml` (macOS dependency for Security.framework: prefer the `security-framework` crate if the lockfile carries one, else `objc2-security`; name it in the commit)

**Interfaces:**
- Produces: `screen_key::load()` on macOS creates the 32 byte key once in the login Keychain, under a scratch service name in the spike and `nz.omit.brain.screen` after, with an access list holding only the omit team requirement (no `apple:` partition), and reads it back with no prompt for a team-signed caller.

- [ ] **Step 1:** Using a scratch service name and a scratch `BRAIN_HOME`, create and read the item from a binary signed with the team identity the way `scripts/install-meet.sh` signs; run `security find-generic-password -w -s <scratch>` and record whether it is refused or prompts. Record results, counts only.
- [ ] **Step 2:** Run a bare `brain` under launchd with a scratch label and ask for Accessibility and Screen Recording. The permission prompts need Robin at the screen: STOP here and send the chief one line asking Robin to click through, with the exact steps. After the answer, repeat across a `brain update` (a rebuilt signed binary with the same identity) and record whether the grants survive.
- [ ] **Step 3:** If any of the three fails (silent key read, refused terminal read, grants kept), stop and report: capture moves to a helper the menu starts, which changes the design.
- [ ] **Step 4:** Delete the scratch Keychain item, scratch label and plist. Commit the report and the real `screen_key::load`.

### Task S1b.T2: The macOS probe in `brain-platform`

**Files:**
- Create: `crates/brain-platform/src/screen/mac/{mod,ax,ocr,browser,system}.rs`, `crates/brain-platform/src/screen/permissions.rs`, macOS-only tests

**Interfaces:**
- Produces: `brain_platform::screen::MacProbe: Probe`; `permissions::first_missing() -> Option<Permission>` and `permissions::request(Permission)`; ported from `desk-screen/src/mac/*` and `permissions.rs` with the Screen Time schema tests under `cfg(target_os = "macos")`.

- [ ] **Step 1:** Port the macOS tests first (they compile only on macOS; mark with `macos-tests` in the crate metadata as desk does). Run: fail.
- [ ] **Step 2:** Port the sources, adding the objc2 dependencies under `cfg(target_os = "macos")` only. Run on this Mac; green. Verify Linux and Windows build in CI.
- [ ] **Step 3:** Commit `feat: the macOS screen probe, ported from desk`.

### Task S1b.T3: Desk detection, failing closed

**Files:**
- Create: `crates/brain-platform/src/screen/desk.rs`, `crates/brain-screen/src/desk.rs`, tests alongside

**Interfaces:**
- Produces: `brain_platform::process::bundle_running(id: &str) -> Vec<Pid>` (macOS by NSWorkspace, elsewhere empty) and `brain_screen::desk::capturing(probe: &dyn DeskProbe, settings: &Path, now) -> Capturing` with `Capturing::{No, Yes, Unknown}`; `Unknown` is treated as `Yes` by every caller. The settings read is read-only, at most once a minute while desk runs.

- [ ] **Step 1:** Failing tests: `desk_not_running_is_not_capturing`, `desk_running_enabled_is_capturing`, `desk_capturing_fails_closed` (one case each: busy `-shm`, missing file, newer schema, unreadable permissions, a zero byte file, each returns Yes), `setting_is_read_once_a_minute`.
- [ ] **Step 2:** Implement; read desk's `enabled` from `screen_settings` (`desk-screen/src/store.rs:147-151`) through a read-only SQLite open that never creates `-shm`; fixtures are synthesised files, never desk's live one.
- [ ] **Step 3:** Green; commit.

### Task S1b.T4: The daemon's capture loop and the menu lock rule

**Files:**
- Create: `crates/brain/src/screen_capture.rs` (the third allowed file in `screen_store_has_one_door`), `crates/brain-platform/src/screen/menu.rs`
- Modify: `crates/brain/src/daemon.rs`, `crates/brain/src/screen_cmd.rs` (state reports desk and menu), `crates/brain-repo-rules/tests/source.rs` (allow entry), `crates/brain/tests/it/daemon.rs`

**Interfaces:**
- Produces: `menu::running(accept: &MenuIdentity) -> bool` asking macOS by pid for bundle id `nz.omit.brain.menu` with a signature meeting the team requirement `brain update` checks (`docs/release.md:29`; reuse `crates/brain-platform/src/codesign.rs`); in debug builds `BRAIN_TEST_MENU_PID` names the accepted process. A thread in the daemon samples every 10 seconds only while `menu::running`, `desk::capturing` is No and the switch is on; prune runs now and hourly regardless of the menu.

- [ ] **Step 1:** Failing tests with a fake probe and fake menu: `no_menu_no_sample`, `menu_quits_capture_stops_reopen_resumes`, `two_capturers_never` (desk Yes: zero rows), `prune_runs_without_menu`, `a_file_lock_is_not_a_menu` (a process holding a lock file does not count), `debug_menu_switch_absent_in_release` (a repo scan that `BRAIN_TEST_MENU_PID` appears only under `cfg!(debug_assertions)`).
- [ ] **Step 2:** Implement; wire into the daemon beside its other timers (`RECHECK_EVERY` style constants); the loop never holds `writer.lock`.
- [ ] **Step 3:** Run workspace tests and a real run: build, sign as install-meet does, run the daemon on a scratch `BRAIN_HOME` with the debug menu switch, and count rows rising on this Mac. This touches only scratch data; Robin's real data is untouched. Needs the permissions from T1.
- [ ] **Step 4:** Subagent review (sonnet) of T1 to T4 diff, then CI, final opus review, report.

---

# Slice 2: the read guard

Branch `menu-bar-2-guard` from main.

### Task S2.T1: `brain hook pre-tool`

**Files:**
- Create: `crates/brain/src/pre_tool.rs`, `crates/brain/tests/it/pre_tool.rs`
- Modify: `crates/brain/src/hook.rs`, `plugin/hooks.json`, `crates/brain/tests/it/screen_leak.rs`

**Interfaces:**
- Produces: `pre_tool::decide(payload: &str, dirs: &Dirs, home: &Path) -> Option<String>`: a deny decision (Claude Code's `PreToolUse` JSON, `permissionDecision: "deny"` with a one-line reason naming no path content) when `tool_input` (`file_path`, `path`, `command`, `pattern`, `notebook_path`) contains any of three fixed strings: brain's screen folder, desk's screen folder (verify the real folder name from desk's Tauri identifier before writing it), brain's held meetings folder (`meetings::held`). No file or database read. `hook::main` takes `pre-tool` beside `post-write`, outside the reflex points. `plugin/hooks.json` gets a `PreToolUse` entry with matcher `Bash|Read|Grep|Glob|Edit|Write|NotebookEdit`.

- [ ] **Step 1:** Failing tests: `read_of_the_store_is_denied`, `bash_cat_is_denied`, `bash_sqlite3_is_denied`, `grep_is_denied`, `held_meetings_are_denied`, `desk_folder_is_denied`, `other_paths_pass` (the vault, `~/.claude`), `runtime_built_path_passes` (documents the gap; the test says so), `deny_exits_zero`, `over_budget_says_nothing` (with `BRAIN_TEST_HOOK_BUDGET_MS` low and a slow stub, no output) and `answers_inside_budget` (pins a timing well under 250 ms over a 1 MB command string).
- [ ] **Step 2:** Run: fail. Implement; extend `screen_text_never_leaves` to run the guard on a `Read`, a `Bash cat`, a `Bash sqlite3` and a `Grep` naming the store.
- [ ] **Step 3:** `connect` installs the plugin's hooks: check `crates/brain/tests/it/connect.rs` still passes, and a test `hooks_json_has_pre_tool` fails on the old file. Record the old daemon's behaviour on the new hook entry (it ignores it) per the standards entry.
- [ ] **Step 4:** Subagent review (sonnet) of the guard; CI; final opus review; report.

---

# Slice 3: the menu for screen

Branch `menu-bar-3-menu` from slice 1b's branch or main.

### Task S3.T1: Package, state model, command runner

**Files:**
- Create: `plugins/menu/Package.swift`, `plugins/menu/Sources/MenuCore/State.swift`, `plugins/menu/Sources/MenuCore/Runner.swift`, `plugins/menu/Sources/MenuCore/MenuModel.swift`, `plugins/menu/Tests/MenuCoreTests/*`

**Interfaces:**
- Produces: `State` decoded from `brain screen state --json` (add `--json` to the Rust command in this task with a test `state_json_has_no_text`); `Runner.run(["screen","pause","--minutes","60"])` over a protocol so tests inject a fake; `MenuModel.items(state) -> [Item]` returning the spec's menu for recording, paused (with "until 15:40" or "until tomorrow"), off, desk-is-recording-too and the loosening line ("Turned on by a command at 14:02").

- [ ] **Step 1:** Failing Swift tests for each of the four states' item lists, word for word from the spec (spec:98-125), and for the loosening line.
- [ ] **Step 2:** Implement `MenuModel`; `swift test` green. Package targets macOS 26 as `plugins/meet/Package.swift:7`.
- [ ] **Step 3:** Commit.

### Task S3.T2: The app: icon, menu, actions

**Files:**
- Create: `plugins/menu/Sources/brain-menu/{main,StatusItem,Frontmost}.swift`, assets

**Interfaces:**
- Consumes: `MenuModel`, `Runner`. Bundle id `nz.omit.brain.menu`, no Dock icon (`LSUIElement`). The menu refreshes by reading `brain screen state` only, on open and every 5 seconds while open, and the icon every 15 seconds. "Don't record <frontmost app>" names the app from `NSWorkspace`, never the store; the site comes from the front browser's own window title only when the menu knows a browser is front. "Turn on screen context..." asks the spec's one question (spec:140). "Turn off..." asks keep or delete.

- [ ] **Step 1:** Failing tests on the action table: each menu action maps to exactly one `brain` argv (Pause for an hour, Pause until tomorrow, Resume, the three Delete items, Don't record app and site, Not recorded list entries, Turn on, Turn off with keep or delete). Quit does not run `brain`.
- [ ] **Step 2:** Implement the status item with the four icon states (off, screen recording, paused, call recording; call recording comes in S5, the state exists now).
- [ ] **Step 3:** Run `swift build`, sign as `install-meet.sh` does, launch, take a screenshot of each state, check the order. Commit.

### Task S3.T3: Second launch agent and the install script

**Files:**
- Modify: `crates/brain-platform/src/service.rs`, `crates/brain/src/` (the `start` and `stop` commands), `crates/brain/tests/it/service.rs`
- Create: `scripts/install-menu.sh`, `scripts/install-menu.test.sh`

**Interfaces:**
- Produces: `service::Agent { label, args }`; `Launchctl::start(&self, home, agent: &Agent, plist)` and `stop(agent)`; `LABEL` stays `nz.omit.brain`, new `MENU_LABEL = "nz.omit.brain.menu"`. `brain start` installs both, `brain stop` removes both.

- [ ] **Step 1:** Failing tests with the stub launchctl (existing pattern in `it/service.rs`): `start_installs_both_agents`, `stop_removes_both`, `plist_for_menu_runs_the_app_executable`, and a regression `start_still_replaces_a_loaded_daemon_agent`.
- [ ] **Step 2:** Implement; `install-menu.sh` builds and signs the app and puts it where the agent points; its test uses stub tools like `sign-macos.test.sh`.
- [ ] **Step 3:** Commit, CI, final opus review, report to chief. Robin can use the menu after this with `scripts/install-menu.sh`.

---

# Slice 4: the switch from desk

Branch `menu-bar-4-switch` from slices before it. This slice touches Robin's real data only on his go. Everything below is built and tested on synthetic files; the live run stops for his go.

### Task S4.T1: Dry run on a copy, counts only

**Files:**
- Create: `crates/brain-screen/src/switch.rs`, `crates/brain-screen/tests/switch.rs`, `crates/brain/src/screen_cmd.rs` (`brain screen switch --dry-run <path>`)

**Interfaces:**
- Produces: `switch::plan(desk_dir: &Path) -> anyhow::Result<Plan{segments, settings, never_apps, never_sites, chat_optins, clients}>` all counts; `brain screen switch --dry-run <folder>` prints counts and nothing else, opens desk's files read-only through a copy in a scratch folder (it never opens a file in desk's own folder when given the real one: it copies first, with a size check).

- [ ] **Step 1:** Failing tests on a synthesised desk folder (built by the test with desk's schema, not copied from Robin's file): `plan_counts_match`, `dry_run_prints_counts_only` (canary in titles), `real_folder_is_copied_not_opened` (the original's mtime and bytes unchanged, no `-shm` created in it).
- [ ] **Step 2:** Implement; commit.

### Task S4.T2: Move, keep, delete, and the client list copy

**Files:**
- Modify: `crates/brain-screen/src/switch.rs`, `crates/brain/src/screen_cmd.rs`

**Interfaces:**
- Produces: `switch::move_history(desk: &Path, store: &Store) -> anyhow::Result<Moved>` in one transaction that checks row counts equal and keeps each row's times; `switch::keep(desk: &Path)` sets `0700` and `0600`; `switch::delete(desk: &Path)` removes the folder; `switch::copy_clients(crm: &Path, store)` from desk's `crm.sqlite` match index, read-only, keeping core's company ids. `brain screen switch --move|--keep|--delete` run only when `desk::capturing` is No; a Yes or Unknown refuses.

- [ ] **Step 1:** Failing tests: `move_keeps_times_and_counts`, `move_is_one_transaction` (a failure midway leaves the store empty), `move_refused_while_desk_captures`, `keep_sets_modes`, `delete_only_the_screen_folder`, `moved_rows_expire_on_schedule`, `copy_clients_keeps_ids_and_no_ai_marks`, `unreadable_index_is_an_error_not_an_empty_list`.
- [ ] **Step 2:** Implement, run, commit.

### Task S4.T3: The menu's switch flow and the live run

**Files:**
- Modify: `plugins/menu/Sources/MenuCore/MenuModel.swift`, Swift tests

- [ ] **Step 1:** Failing Swift tests for the flow: Turn on while desk captures shows "desk is recording your screen. Turn it off in desk's menu, keeping its history, and brain takes over." and does not start; when desk stops, brain asks the call 1 choice and offers "Delete desk's copy (316 MB)" only after a move; "desk is recording too. Turn it off in desk." line.
- [ ] **Step 2:** Implement. CI, subagent review (sonnet) of S4.T1 to T3, then the final opus review.
- [ ] **Step 3:** STOP. Send the chief one line: slice 4 is ready and the live run on Robin's real desk file and the live check (spec:271, steps 1 to 5 and 7) waits for his go. After the go, run the dry run on a copy, report counts, then the switch, then the seven-step live check through the real install path, each step asserting it was reached. Ledger `Live check: <step>: <what was seen>`.

---

# Slice 5: calls from the menu

Branch `menu-bar-5-calls`.

### Task S5.T1: `--from-menu` and `--client` on the Rust side

**Files:**
- Modify: `crates/brain/src/meetings.rs`, `crates/brain/src/cli.rs`, `crates/brain/tests/it/meetings.rs`

**Interfaces:**
- Produces: `brain meet --from-menu --client yes|no`; `--client` is accepted only with `--from-menu`; the Rust side strips `--client` and its answer as it strips `--no-ai` (`meetings.rs:46`) and passes `--from-menu` through; `notes_dir` decides the destination as today.

- [ ] **Step 1:** Failing tests: `client_yes_holds_the_call`, `client_no_goes_to_vault_when_ai_on`, `client_without_from_menu_is_refused`, `from_menu_is_passed_to_brain_meet` (fake `brain-meet` records argv), `terminal_meet_unchanged` (existing tests stay green).
- [ ] **Step 2:** Implement; commit.

### Task S5.T2: The line protocol Terminal in `brain-meet`

**Files:**
- Create: `plugins/meet/Sources/MeetCore/LineTerminal.swift`, `plugins/meet/Tests/MeetCoreTests/LineTerminalTests.swift`
- Modify: `plugins/meet/Sources/brain-meet/main.swift`

**Interfaces:**
- Consumes: the `Terminal` protocol (`Record.swift:8-17`). Produces: `LineTerminal: Terminal`, JSON lines out for `say`, `ask`, `status`; answers and keys are lines in; `stop`, `discard`; stdin closing is `keep`. The exact JSON is the builder's, written down in `docs/` beside the code and pinned by a test.

- [ ] **Step 1:** Failing tests: `consent_is_asked_before_capture` (record never starts until the `ask` is answered yes), `closed_pipe_keeps_audio`, `stop_and_discard_keys`, `status_lines_carry_silent_sides`.
- [ ] **Step 2:** Implement; `swift test`; commit.

### Task S5.T3: The panel and call states in the app

**Files:**
- Create: `plugins/menu/Sources/brain-menu/CallPanel.swift`, `plugins/menu/Sources/MenuCore/CallModel.swift`, tests

- [ ] **Step 1:** Failing tests: `record_disabled_until_client_answered`, `cancel_starts_nothing`, `stop_and_delete_asks_first` ("Delete this recording? Nothing is kept."), `unwritten_recording_offers_write_up_and_delete`, `call_state_overrides_the_icon`, `check_runs_brain_meet_check_through_the_protocol`.
- [ ] **Step 2:** Implement the panel text from spec:211-214 word for word. The app, as the starting process, owns the microphone permission.
- [ ] **Step 3:** CI, subagent review (sonnet) of S5.T2 (consent), final opus review, report. Live check step 6 (30 second call from the menu) after Robin's go.

---

# Slice 6: release

Branch `menu-bar-6-release`. Releases still ask: build and test everything, then stop for Robin before any signing secret or tag is used.

### Task S6.T1: Sign, notarise, pack, update-check

**Files:**
- Modify: `.github/workflows/release.yml`, `scripts/sign-macos.sh`, `scripts/sign-macos.test.sh`, `scripts/build-pkg.sh`, `crates/brain/src/update.rs`, `docs/release.md`, `pkg/`

**Interfaces:**
- Produces: `brain.app` and `brain-meet` signed and notarised in the `macos-sign` job, in the macOS archive and `brain.pkg` (home only, no admin password); `brain update` checks both signatures as it checks `brain`'s (`docs/release.md:29`).

- [ ] **Step 1:** Failing tests: extend `sign-macos.test.sh` for the two new artifacts (stub Apple tools); `update_refuses_an_unsigned_menu_app` and `update_accepts_a_team_signed_one` in `it/update.rs`; the CI `pkg` job asserts the installed app and agent land in the home folder.
- [ ] **Step 2:** Implement; CI green; subagent review; final opus review.
- [ ] **Step 3:** STOP before any release tag or secret use; tell the chief.

## Self-review notes

- Spec coverage: every spec section maps to a task: menu (S3), capture (S1a, S1b), clients (S1a.T6, S4.T2), no-AI (S1a.T7, S2), calls (S5), switch (S4), packaging (S3.T3, S6), live check (S1b.T1, S4, S5), calls 1 to 6 (spec calls section, committed a291503).
- Own store: the screen store is a separate file in the data folder and shares no table, crate or migration with it; `rusqlite` features are the one shared line (`Cargo.toml`), so whichever PR lands second rebases that line. No slice needs own store first.
