# brain hours Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hours per client per day, from screen metadata and the repository the person typed into, kept in their own store, reviewed weekly.

**Architecture:** Finish the screen port of draft PR #47 (menu bar slice 1a) without its text and client tables, add a `brain-hours` crate that owns `hours.db` (the client directory and spans) and the rules classifier, call the classifier from the Capturer when a segment closes, and give the person a weekly window and an agent tool. The screen store keeps its one door.

**Tech Stack:** Rust workspace, rusqlite (SQLCipher build from S1a.T1), jiff, serde, the existing `brain_platform::dialog` and MCP server.

**Spec:** `docs/omit/specs/2026-12-07-brain-hours-design.md`

Builds on `origin/menu-bar-1a-store:docs/plans/2026-12-02-brain-menu-bar.md` on `origin/menu-bar-1a-store` ("menu bar plan"). Its global constraints, codebase care and review focus hold here unless a line below amends them.

## Order of work

Chief of staff, 7 December 09:58 (on Robin's word via the cfo): hours is the top brain priority, and the bridge goes first, rules only, no model, back to the oldest old-capture segment (26 October), as soon as Robin says yes to it. So the tasks run in this order, on one branch `worktree-brain-hours-bridge` from `origin/main`:

1. H2.T1, H2.T2, H2.T3 (the classifier takes `brain_hours::Segment`; wiring it into the Capturer moves to H1.T1).
2. H4.T0 and H4.T1 (the opener, the client list import, the bridge with its backfill). Tests use tempdir copies only; the first run on the real file waits for Robin's yes.
3. H3.T2 (`brain hours` and the `hours` tool), so the cfo can read counts.
4. Then H1 (the port, on its own branch rebased onto the bridge's merge), H2.T4, H3.T1, H3.T3.

## Global Constraints

- "Every other door stays as the menu bar spec built it: no MCP tool, hook, reflex or command reads the screen store, and its one-door rule and canary proof stand unchanged." (spec:12)
  - Guard: test: `screen_store_has_one_door` (H1.T3), unchanged rule, `crates/brain-hours` not in its allowed list.
  - Guard: test: `screen_text_never_leaves` (H1.T3), extended to assert the canary is absent from `hours.db` bytes and from every `hours`/`clients` tool and command output.
- "This amends the menu bar spec: the port stores no text table, and history moved at the switch comes across without its text (its call 1 moves segments only)." (spec:14)
  - Guard: test: `screen_schema_has_no_text_table` (H1.T1), reads `sqlite_master` and fails on `screen_text` or `screen_links`.
  - Guard: test: `capturer_reads_no_window_text` (H1.T1), the FakeProbe's `window_text` and `ocr_window` queues hold a value and a tick leaves them untouched.
- "Unmarking a client, or removing a client that is marked, happens only on the person's yes in a window." (spec:17)
  - Guard: test: `loosening_needs_the_window` (H2.T1), with the dialog stubbed to No the mark holds, with Yes it goes; the MCP tool and CLI both reach the same function.
- "The model stage is switched on only by the person's yes in a window." (spec:49) This plan builds no model call. Guard: test: `no_model_endpoint_in_sources` (H2.T4), a repo scan for `api.anthropic.com` and `/v1/messages` outside `crates/brain-repo-rules`, planted case.
- Hours outputs carry no title, URL or app name (Done 2). Guard: test: `hours_outputs_carry_no_screen_metadata` (H3.T2), canary in title, URL and app name of seeded segments, every `brain hours` form and the `hours` tool checked.
- The person's real desk files and screen are untouched: every test builds its folders in a `tempfile` dir. Guard: the menu bar plan's `real_folder_is_copied_not_opened` pattern, and test: `bridge_never_opens_a_real_path` (H4.T1) once that slice has its go.
- No em or en dashes, no emojis in tracked text. Guard: test: `no_dashes_in_tracked_text` (menu bar S1a.T1, already on the branch).
- No Claude attribution, no personal contact details in code or fixtures: fixtures use `example.test` names. Guard: the user's commit hook; fixtures checked in review.

**Codebase care**

- Layering: `ARCHITECTURE.md`, `CODING_STANDARDS.md`, `LAYERS` in `crates/brain-repo-rules/tests/source.rs:9`. `brain-hours` goes after `brain-index` and before `brain-screen` (H2.T1): `brain-screen` calls it, never the reverse.
- Patterns: one opener, `brain_index::db::open` (`crates/brain-index/src/db.rs:21`), for `hours.db` (owner-only, unkeyed, as brain's other stores); private files through `brain_platform::fs`; time through `brain_platform::clock::Clock` and `jiff`; a yes or no through `brain_platform::dialog::ask` on its own thread, polled from the daemon loop as `share_turn` does (`crates/brain/src/daemon.rs:124-130`, `:217-220`); MCP tools through `self.blocking(...)` as `room_post` does (`crates/brain/src/mcp.rs:891`).
- Invariants:
  - Only the capture module and the `brain screen` commands open the screen store; hours code receives closed segments as values. Prevents: a second door. Binds: H1.T3, H2.T3.
  - A span key is unique; writing an existing key replaces it. Prevents: a rerun counting twice. Binds: H2.T2, H3.T3, H4.T1.
  - `first_client` is written once, on insert, never on update. Prevents: accuracy measured against itself. Binds: H2.T2, H3.T2.
  - A day runs 04:00 to 04:00 local, a week Monday 04:00 to Monday 04:00, through the same function the screen store uses for "today". Prevents: two day boundaries. Binds: H2.T2, H3.T1.
- Registry (`CODING_STANDARDS.md`): "A config or state change is safe while the last released daemon still runs": `hours.db` is a new file an old daemon never opens (recorded in H2.T1).
- Docs that move: `README.md` (only what ships), `ARCHITECTURE.md` (crate list), `docs/usage.md` (`brain hours`, `brain clients`), the menu bar spec's sentences on clients, `company_seconds` and the text table (H1.T1 amends them, citing this spec).

## Review Focus

1. Two terminals typed into within the same 10 minutes: rule 2 takes the newest exchange only, never splits (H2.T3 `rule2_takes_the_newest_typed_session`).
2. A session in a worktree, a submodule, a folder with no git, or a `.git` file pointing nowhere: worktree resolves to its main repo, the rest fall through to rule 3 without an error (H2.T3 `repo_resolution_shapes`, one case each).
3. A segment crossing 04:00 or a block boundary: split at the boundary, minutes add up to the segment (H2.T2 `span_split_at_day_boundary`).
4. Imported span of client A over a screen span of client B: B loses the overlap, A gets it, the day total is unchanged (H3.T3 `import_wins_overlap_across_clients`).
5. The weekly window answered No, then the daemon restarts: it asks again at the next 09:00, not at once and not twice (H3.T1 `weekly_ask_survives_restart_once`).

## Second executor

none. Tests and clippy run locally on the MacBook; CI runs macOS, Linux and Windows.

## Not Built

- Slice 5 (capture on a Mac and the switch): menu bar plan slices 1b, 3 and 4 with the amendments of H1; it needs Robin at the Mac for permissions and his go for the switch. Its own plan revision when the chief starts it.
- Slice 6 (the model stage): ships off and waits for one reviewed week under 80 percent (chief, 7 December). Its own plan then. The filter of spec section 5 is built with it, since nothing goes to a model before.
- The `hours` agent tool's reopen of a locked week by a window: built (H3.T2); a person-only door for screen `on`/`again` stays as the menu bar plan left it.
- Re-running rule 4 (title words) on a directory change: titles are not kept in `hours.db` (spec 1), so only rules 2 and 3 recompute.
- Rex catalogue entries as `terminal`: belongs to the macOS probe in slice 5 (catalogue entries are data the fake probe does not exercise).

## Live check

- Rule 2 on real session shapes: the spike of H2.T3 step 1 reads the person's own `~/.claude/projects` records' field shapes (keys and `turn_origin` values only, counts, no text) and saves a redacted sample as the fixture. Owner: the executor, before H2.T3 builds on it.
- The weekly window draws and answers on the Mac: H3.T1, a debug build with a test week, screenshot.
- [after merge: the chief] The bridge's counts on Robin's Mac (H4), only after his go.

## Handoffs

- The chief: one line when the plan is reviewed, at each PR ready, and at every stop.
- The chief: H4 starts only on Robin's go for the bridge (spec question 1).
- lane-human-touch: the import JSON shape (`brain hours import`) once H3.T3 is merged, so core's later push can send `touch_log` spans.

## Library contract

none new. rusqlite, jiff and the dialog are used as the menu bar plan and main already use them.

---

# H1: take over #47 (spec slice 1)

Branch `worktree-brain-hours-1` from `origin/menu-bar-1a-store`, rebased onto `origin/main`. The PR body credits PR #47 and closes it in favour of this one.

### Task H1.T1: rebase, and the store without text or clients

**Files:**
- Modify: `origin/menu-bar-1a-store:crates/brain-screen/migrations/0001_screen.sql`, `origin/menu-bar-1a-store:crates/brain-screen/src/store.rs`, `origin/menu-bar-1a-store:crates/brain-screen/src/capture.rs`, `origin/menu-bar-1a-store:crates/brain-screen/src/lib.rs`, `origin/menu-bar-1a-store:docs/specs/2026-12-02-brain-menu-bar.md`
- Test: in-crate test modules of `brain-screen`

**Interfaces:**
- Produces: the migration without `screen_text`, `screen_links`, `clients`, `client_domains`, `client_contacts`, and `screen_segments` without `company_id`. `Store::company_seconds` and `Attributor` deleted with every caller and test. `Capturer::new(probe, store)` keeps its other methods; a closed segment is handed to `Capturer::on_close: Option<Box<dyn FnMut(&brain_hours::Segment)>>` (set by `with_on_close`; `Segment` is defined in H2.T3), and the hook calls H2.T3's classifier and `put_span`.

- [ ] **Step 1:** Rebase onto `origin/main`; resolve; `cargo nextest run --workspace --locked` green before any change. Record conflicts in the commit body.
- [ ] **Step 2:** Failing tests: `screen_schema_has_no_text_table`, `capturer_reads_no_window_text`, `closed_segment_is_handed_over_once` and `capture_close_writes_a_span` (the closed segment of a seeded client domain lands as a `rules` span) (two key changes, three ticks: two `Segment`s, in order, none for the open one).
- [ ] **Step 3:** Remove the tables, readers, `Attributor` and text reads; add `on_close`. Grep `company_id`, `Attributor`, `company_seconds`, `screen_text`, `screen_links` across tracked files: each hit removed or, in the menu bar spec, amended with "see the brain hours spec".
- [ ] **Step 4:** Green, clippy `-D warnings`; commit `feat: the screen store keeps no text and no clients; closed segments are handed over`.

### Task H1.T2: switch, pause, forget, never lists, expiry, deleted bytes

Menu bar plan task S1a.T5 as written, plus: `forget(span)` and `turn_off(delete: true)` call `Capturer`-independent hook `Store::on_forget: Option<Box<dyn FnMut(i64, i64)>>` with the span's start and end, so hours can drop unlocked spans (H2.T2 wires it). Test added: `forget_reports_its_span` (Last15m at a fixed clock reports exactly `[now-900, now)`).

### Task H1.T3: commands, key source, one door, canary

Menu bar plan tasks S1a.T6 and S1a.T7, with: no `clients`, `client_*` or `hours` on `Store`; `brain screen hours` is not built here (H3.T2 builds `brain hours`, and `brain screen hours` becomes an alias of it); `brain clients` moves to H2.T1. `screen_text_never_leaves` also seeds the canary through a segment that H2's classifier sees, and asserts the canary's bytes are absent from `hours.db` (the part that needs H2 lands as a failing-then-green step in H2.T3). Step 3 of S1a.T7 (opus review, push, PR) is this task's last step, PR marked ready only after H2.

---

# H2: hours store, directory and rules (spec slice 2)

### Task H2.T1: `brain-hours`, the directory and `brain clients`

**Files:**
- Create: `crates/brain-hours/Cargo.toml`, `crates/brain-hours/src/lib.rs`, `crates/brain-hours/src/store.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain-hours/migrations/0001_hours.sql`, `crates/brain/src/clients_cmd.rs`
- Modify: `Cargo.toml` (workspace member), `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `crates/brain/src/cli.rs`, `crates/brain/src/lib.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/daemon.rs`, `ARCHITECTURE.md`

**Interfaces:**
- Produces: `Hours::open(data_dir: &Path) -> anyhow::Result<Hours>` on `<data>/hours.db` through `db::open`; tables `clients(id TEXT PK, name, active, no_ai)`, `client_domains`, `client_contacts`, `projects(id, client_id, name, active)`, `project_signs(project_id, kind CHECK IN ('repo','url','word'), value)`, `loosen_requests(id, client_id, kind CHECK IN ('unmark','remove'), at, answer NULL)`, `settings(key, value)`.
- `Hours::client_add`, `client_mark(id, no_ai: bool)`, `client_remove(id)`, `project_add`, `sign_add`, `directory() -> Directory`. `client_mark(.., false)` and `client_remove` of a no-ai client do not act: they write a `loosen_requests` row and return `Loosen::Asked`. The daemon's turn (beside `share_turn`) asks "Let an AI model read screens about <name> when it sorts your hours?" through `dialog::ask`; only `Answer::Yes` applies it.
- CLI `brain clients [add|mark|unmark|remove|project|sign|list]`; MCP tool `clients` with the same actions.
- The hours switch (spec 8): `settings.hours` is `off` until the person's yes; `Hours::is_on()`. The daemon asks once a source exists (brain's screen context on, or the bridge started) and the switch was never answered: "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week.", with a second paragraph "Reading your Claude Code sessions is off, so terminal work will not be placed." only while sessions are off. No is kept and not asked again. No span is written while off.

- [ ] **Step 1:** `layers_point_down` red with the crate unlisted; add to `LAYERS` after `brain-index`.
- [ ] **Step 2:** Failing tests: `directory_round_trip`, `loosening_needs_the_window` (dialog via `BRAIN_TEST_DIALOG` returning No then Yes; CLI and MCP both), `tightening_needs_no_window`, `hours_db_is_owner_only`, `hours_question_text` (both forms, exact strings), `nothing_counted_until_yes` (a closed segment while off writes no span).
- [ ] **Step 3:** Implement; green; commit `feat: brain-hours, the client directory, and only the person loosens a no-ai mark`.

### Task H2.T2: spans, union, keys, deletes

**Files:**
- Create: `crates/brain-hours/src/spans.rs`
- Modify: `crates/brain-hours/migrations/0001_hours.sql` (same unshipped migration), `crates/brain-hours/src/lib.rs`

**Interfaces:**
- Produces: table `hour_spans(key TEXT PK, start, end, client_id NULL, project_id NULL, source CHECK IN ('rules','model','person','import'), first_client NULL, locked INTEGER)`; `Hours::put_span(Span)` (replace by key, `first_client` kept from the first insert); `Hours::day_totals(day_start: i64) -> Vec<ClientMinutes { client_id, name, minutes, by_source: [u32; 4] }>`; `Hours::drop_unlocked(start, end)`; `day_start(t: Timestamp, tz) -> Timestamp` shared with the screen store's "today" (moved to `brain_platform::clock` if it lives in `brain-screen`, so both crates use one).
- Union: per client the minutes covered by the union of its spans; across clients, priority `person > import > model > rules` for the overlapped time (spec 7).

- [ ] **Step 1:** Failing tests: `put_span_replaces_by_key`, `first_client_is_never_rewritten`, `span_split_at_day_boundary`, `union_counts_overlap_once`, `import_wins_overlap_across_clients` (here at library level), `person_wins_over_all`, `drop_unlocked_leaves_locked` , `expiry_leaves_hours` (a 91 day old span survives the screen prune).
- [ ] **Step 2:** Implement; wire `Store::on_forget` to `drop_unlocked` where the commands open both; green; commit.

### Task H2.T3: the four rules and the classifier hook

**Files:**
- Create: `crates/brain-hours/src/classify.rs`, `crates/brain-hours/src/repo.rs`, `crates/brain-hours/tests/fixtures/sessions/` (redacted sample)
- Modify: `crates/brain-index/src/sessions.rs` (one query), `origin/menu-bar-1a-store:crates/brain/src/screen_cmd.rs` or the place the Capturer is built (wires `on_close`), `origin/menu-bar-1a-store:crates/brain/tests/it/screen_leak.rs`

**Interfaces:**
- Consumes: `Directory` (H2.T1), `put_span` (H2.T2).
- Produces: `pub struct Segment { uid: String, bundle_id: String, title: String, url: String, started_at: i64, ended_at: i64, private: bool, app_type: AppType }` in `brain_hours`, the one shape both the Capturer (H1.T1) and the bridge (H4.T1) hand over; `AppType` is `brain_hours`' own small enum (`Terminal`, `Editor`, `Browser`, `Other`), mapped from the catalogue by the caller.
- Produces: `Sessions::typed_cwd_before(at: i64, within_secs: i64) -> anyhow::Result<Option<String>>` (newest `exchanges` row with `agent = 0` and `at` in `[at - within, at]`); `repo::resolve(cwd: &Path) -> Option<Repo { top: PathBuf, remote: Option<String> }>` reading `.git` as a folder or a `gitdir:` file and its `commondir`, then `config`'s `remote "origin"` url, no subprocess; `classify(seg: &Segment, dir: &Directory, sessions: Option<&Sessions>) -> Decision { client_id: Option<String>, project_id: Option<String>, rule: u8 }`; rule 2 window `REPO_WINDOW_SECS: i64 = 600`.
- Title folding: one `fold(s: &str) -> String` (lowercase, accents folded, `&` as " and ", punctuation as space, spaces collapsed, padded with a space each side); a match needs the folded name padded too.

- [ ] **Step 1 (spike):** Read field names and `turn_origin` values (counts only) from the person's session files; confirm person-typed exchanges are stored with `agent = 0` and hook, room-watcher and peer turns are not; save a redacted sample with its Claude Code version as the fixture. Write the result in the commit body. If peer turns land as `agent = 0`, stop and tell the chief.
- [ ] **Step 2:** Failing tests: `private_is_not_counted`, `rule2_takes_the_newest_typed_session`, `rule2_off_when_sessions_off`, `rule2_ignores_agent_turns`, `repo_resolution_shapes` (worktree, submodule, no git, dangling gitdir), `web_longest_match_wins`, `title_word_needs_exactly_one`, `undecided_is_unassigned`. (The `hours.db` canary assertion lands with H1.T3.)
- [ ] **Step 3:** Implement `record(seg: &Segment, hours: &mut Hours, sessions) -> anyhow::Result<()>`, which classifies and writes one span per segment cut at block and day boundaries, key `seg:<uid>:<block start>`; green; commit `feat: classify closed segments by repository, site and title into hours`.

### Task H2.T4: recompute on directory change, and the no-model scan

**Files:**
- Modify: `crates/brain-hours/src/spans.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain-repo-rules/tests/source.rs`

**Interfaces:**
- Produces: column `seen TEXT NULL` on `hour_spans`, written by H2.T3: `repo:<top>` when rule 2 found a repository, else `host:<host>` for a browser, else NULL; never a title. A directory change re-runs rules 2 and 3 from `seen` for unlocked `rules` spans whose `seen` matches the changed sign; rule 4 is not re-run, since titles are not kept.
- Repo rule `no_model_endpoint_in_sources`.

- [ ] **Step 1:** Failing tests: `adding_a_repo_sign_reclaims_unassigned`, `recompute_leaves_model_person_import_and_locked`, `recompute_keeps_first_client`, `no_model_endpoint_in_sources` (planted case).
- [ ] **Step 2:** Implement; green; commit. Push; CI green on three OSes.

---

# H3: review (spec slice 4)

### Task H3.T1: the weekly window

**Files:**
- Create: `crates/brain/src/hours_week.rs`
- Modify: `crates/brain/src/daemon.rs`, `crates/brain-hours/src/spans.rs`

**Interfaces:**
- Produces: `week_due(now, tz, settings) -> Option<WeekStart>`: true at the first loop turn at or after Monday 09:00 local for the last unlocked week, then once a day at 09:00 until locked; the last ask is kept in `settings` (`week_asked_at`). The window text: "Your hours for last week are ready: " then `<name> <h> h <m> min` per client by minutes, then `Unassigned <h> h <m> min`, then " Do they look right?"; buttons "Looks right" and "Not now". Yes calls `Hours::lock_week(start)`; No shows nothing further (the next ask says "Ask Claude to fix them" as its second line).

- [ ] **Step 1:** Failing tests: `week_ask_monday_after_nine`, `week_ask_not_before_nine`, `weekly_ask_survives_restart_once`, `yes_locks_the_week`, `no_asks_again_tomorrow`, `week_text_matches_spec` (exact string for a fixed week).
- [ ] **Step 2:** Implement; green; screenshot from a debug build (Live check); commit.

### Task H3.T2: `brain hours`, the `hours` tool, fixes, accuracy

**Files:**
- Create: `crates/brain/src/hours_cmd.rs`, `crates/brain/tests/it/hours.rs`
- Modify: `crates/brain/src/cli.rs`, `crates/brain/src/mcp.rs`, `crates/brain-hours/src/spans.rs`, `docs/usage.md`

**Interfaces:**
- Produces: `brain hours [--week [START]] [--json]`; `brain screen hours` aliases it. JSON per day: `{day, clients: [{id, name, minutes, by_source: {rules, model, person, import}}], unassigned_minutes, reviewed}`, per week `accuracy: {attributed_minutes, moved_minutes, unassigned_minutes, active_minutes}`, per day `model: {calls: 0, tokens_in: 0, tokens_out: 0, cost_usd: 0}` (zero until slice 6). Pinned by one test.
- MCP tool `hours`: actions `week` (same data plus unassigned stretches as `{start, end, app_type}`), `move {start, end, to: client_id | "out"}` (writes `person` spans), `reopen {week}` (asks the person in a window; only Yes unlocks).

- [ ] **Step 1:** Failing tests: `hours_json_shape` (pinned), `hours_outputs_carry_no_screen_metadata`, `move_writes_person_spans`, `move_on_locked_week_is_refused`, `reopen_needs_the_window`, `accuracy_counts_against_first_client`.
- [ ] **Step 2:** Implement; green; commit.

### Task H3.T3: `brain hours import`

**Files:**
- Modify: `crates/brain/src/hours_cmd.rs`, `crates/brain/tests/it/hours.rs`

**Interfaces:**
- Produces: `brain hours import` reads JSON `[{id, client_id, start, end, source}]` from standard input; key `import:<source>:<id>`; an unknown client id is refused per row and counted, never guessed.

- [ ] **Step 1:** Failing tests: `import_is_idempotent`, `import_wins_overlap_across_clients` (end to end), `import_unknown_client_refused`.
- [ ] **Step 2:** Implement; green; commit; push; CI green; opus adversarial review of the H1 to H3 branch, verify, fix, PR ready; tell the chief. Hand the import shape to lane-human-touch.

---

# H4: the bridge (spec slice 3), first in order, real run only on Robin's yes

### Task H4.T0: a read-only opener, and the client list from the old capture

**Files:**
- Create: `crates/brain/src/hours_bridge.rs`, `crates/brain/tests/it/hours_bridge.rs`
- Modify: `crates/brain-index/src/db.rs`, `crates/brain-repo-rules/tests/source.rs` (`one_connection_opener` names the new opener), `crates/brain/src/clients_cmd.rs`

**Interfaces:**
- Produces: `db::open_readonly(path: &Path) -> anyhow::Result<Connection>`: `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI` on `file:<path>?mode=ro`; a missing file is an error and nothing is created; a file with a `-wal` but no `-shm` is an error (a read would create one). A read-only open of the old capture's live WAL file while it writes worked with `sqlite3 "file:...?mode=ro"` on 7 December. On rebase, menu bar S1a.T1's opener of the same name is replaced by this one.
- Produces: `brain clients import-old <crm file>`: reads the old CRM cache's `entries` row keyed `match-index:5` (JSON with `companies`, `domains`, `contacts`, `noAi` or `nda`), and adds each company with its domains, contacts and no-ai mark, keeping the company ids; a run again adds only what is missing and never loosens a mark. A missing `noAi` and `nda` imports nothing and says the list cannot be checked.

- [ ] **Step 1:** Failing tests: `readonly_open_creates_nothing`, `readonly_open_refuses_wal_without_shm`, `readonly_open_reads_a_live_wal_file` (a writer connection in the test holds an open write transaction's committed rows in the WAL), `import_old_clients_round_trip`, `import_old_never_loosens`, `import_old_without_no_ai_list_imports_nothing`.
- [ ] **Step 2:** Implement; green; commit `feat: a read-only opener, and the client list from the old capture`.

### Task H4.T1: classify the old capture's segments

**Files:**
- Modify: `crates/brain/src/hours_bridge.rs`, `crates/brain/tests/it/hours_bridge.rs`, `crates/brain/src/daemon.rs` (the bridge opens the old file through `db::open_readonly`, never `brain_screen::Store`, so `screen_store_has_one_door` is unchanged)

**Interfaces:**
- Consumes: `classify`, `put_span`, `db::open_readonly`.
- Produces: `bridge_pass(old: &Path, since: i64, hours: &mut Hours, sessions) -> BridgeOutcome { segments: u32, gap: Option<GapReason> }`, run hourly from the daemon while hours is on and brain's own capture has not started; the first pass starts from the oldest segment, so history back to the first capture is classified; reads `screen_segments` columns `uid, bundle_id, title, url, started_at, ended_at, private` only; key `seg:old:<uid>:<block>`; a missing, locked, zero-byte or unknown-schema file gives `gap` and writes nothing; `brain hours` shows a gap for that hour, never zero.

- [ ] **Step 1:** Failing tests against tempdir copies only: `bridge_reads_no_text_table` (a `screen_text` table with a canary exists; the query plan and output never touch it), `bridge_is_idempotent`, `bridge_gap_on_bad_file` (one case each), `bridge_never_opens_a_real_path`, `bridge_stops_at_switch`, `bridge_backfills_from_the_oldest`.
- [ ] **Step 2:** Implement; green; cold review of the reader (sonnet `omit:adversarial-reviewer`); PR; the live counts run waits on the chief.
