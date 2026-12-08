# brain hours Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hours per client per day, from screen metadata and the repository the person typed into, kept in their own store, reviewed weekly.

**Architecture:** Finish the screen port of draft PR #47 (menu bar slice 1a) without its text and client tables, add a `brain-hours` crate that owns `hours.db` (the client directory and spans) and the rules classifier, call the classifier from the Capturer when a segment closes, and give the person a weekly window and an agent tool. The screen store keeps its one door.

**Tech Stack:** Rust workspace, rusqlite (SQLCipher build from S1a.T1), jiff, serde, the existing `brain_platform::dialog` and MCP server.

**Spec:** `docs/omit/specs/2026-12-07-brain-hours-design.md`

Builds on `origin/menu-bar-1a-store:docs/plans/2026-12-02-brain-menu-bar.md` on `origin/menu-bar-1a-store` ("menu bar plan"). Its global constraints, codebase care and review focus hold here unless a line below amends them.

## Order of work

Chief of staff, 7 December 09:58 (on Robin's word via the cfo): hours is the top brain priority, and the bridge goes first, rules only, no model, back to the oldest old-capture segment (26 October), as soon as Robin says yes to it. So the tasks run in this order, on one branch `worktree-brain-hours-bridge` from `origin/main`:

1. H2.T1, H2.T2, H2.T3, H2.T3b (the classifier takes `brain_hours::Segment`; wiring it into the Capturer moves to H1.T1).
2. H4.T0 and H4.T1 (the opener, the client list import, the bridge with its backfill). Tests use tempdir copies only; the first run on the real file waits for Robin's yes.
3. H3.T2 (`brain hours` and the `hours` tool), so the cfo can read counts.
4. Then H1 (the port, on its own branch rebased onto the bridge's merge), H2.T4, H3.T1, H3.T3.

**Amended 7 December 10:12, folded 10:40:** spec section 4's new rule order (room decision lines, lane rooms by their `client:` line, then repository, branch, web, title). H2.T1 adds `branch` to `project_signs.kind`; H2.T3's `typed` flag excludes a session's first turn, and its classifier takes a `Signals` value instead of `Sessions`; H2.T3b reads room posts through brain's own `room` module for decision lines. Order of work 1 becomes H2.T1, H2.T2, H2.T3, H2.T3b. What the plan leaves out of the spec's new order is in `## Not Built`.

## Global Constraints

- "Every other door stays as the menu bar spec built it: no MCP tool, hook, reflex or command reads the screen store, and its one-door rule and canary proof stand unchanged." (spec:12)
  - Guard: test: `screen_store_has_one_door` (H1.T3), unchanged rule, `crates/brain-hours` not in its allowed list.
  - Guard: test: `screen_text_never_leaves` (H1.T3), extended to assert the canary is absent from `hours.db` bytes and from every `hours`/`clients` tool and command output.
- "This amends the menu bar spec: the port stores no text table, and history moved at the switch comes across without its text (its call 1 moves segments only)." (spec:14)
  - Guard: test: `screen_schema_has_no_text_table` (H1.T1), reads `sqlite_master` and fails on `screen_text` or `screen_links`.
  - Guard: test: `capturer_reads_no_window_text` (H1.T1), with the FakeProbe's privacy set to `Normal` (its default `Unknown` returns before text is read) and its `window_text` and `ocr_window` queues holding a value, a tick leaves them untouched.
- "Unmarking a client, or removing a client that is marked, happens only on the person's yes in a window." (spec:17)
  - Guard: test: `loosening_needs_the_window` (H2.T1), with the dialog stubbed to No the mark holds, with Yes it goes; the MCP tool and CLI both reach the same function.
- "The model stage is switched on only by the person's yes in a window." (spec:49) This plan builds no model call. Guard: test: `no_model_endpoint_in_sources` (H2.T1), a scan of `crates/**/*.rs` outside `crates/brain-repo-rules` for the model doors (`api.anthropic.com`, `/v1/messages`, `claude` run with `-p` or `--print`, `reqwest` outside its files on main), one planted case each and a `claude mcp add` that passes.
- "Neither opens the screen store, and nothing they print carries screen text, a title, a URL or an app name." (spec:34) Guard: test: `hours_outputs_carry_no_screen_metadata` (H3.T2), canary in title, URL and app name of seeded segments, every `brain hours` form and the `hours` tool checked.
- The person's real old-capture files and screen are untouched: every test builds its folders in a `tempfile` dir. Guard: the menu bar plan's `real_folder_is_copied_not_opened` pattern, and test: `bridge_never_opens_a_real_path` (H4.T1) once that slice has its go.
- No em or en dashes, no emojis in tracked text. Guard: test: `nothing_a_person_reads_holds_a_dash_or_an_emoji` (existing, `crates/brain-repo-rules/tests/rules.rs:677`); it reads top-level `docs/*.md` among other places, so H2.T1 widens it to every tracked `.md` under `docs/` and every file under `crates/*/tests/fixtures/`, with a planted dash in a nested doc, and fixes the one file it then catches.
- No Claude attribution, no personal contact details in code or fixtures: fixtures use `example.test` names. Guard: the user's commit hook; fixtures checked in review.

**Codebase care**

- Layering: `ARCHITECTURE.md`, `CODING_STANDARDS.md`, `LAYERS` in `crates/brain-repo-rules/tests/source.rs:9`. `brain-hours` goes after `brain-index` and before `brain-screen` (H2.T1): `brain-screen` calls it, never the reverse.
- Patterns: one opener, `brain_index::db::open` (`crates/brain-index/src/db.rs:38`), for `hours.db` (owner-only, unkeyed, as brain's other stores); private files through `brain_platform::fs`; time through `brain_platform::clock::Clock` and `jiff`; a yes or no through `brain_platform::dialog::ask` on its own thread, polled from the daemon loop as `share_turn` does (`crates/brain/src/daemon.rs:124-130`, `:217-220`); MCP tools through `self.blocking(...)` as `room_post` does (`crates/brain/src/mcp.rs:891`).
- Invariants:
  - Only the capture module and the `brain screen` commands open the screen store; hours code receives closed segments as values. Prevents: a second door. Binds: H1.T3, H2.T3.
  - A span key is unique; writing an existing key replaces it. Prevents: a rerun counting twice. Binds: H2.T2, H3.T3, H4.T1.
  - `first_client` is written on insert, follows `rules` rewrites until the week is asked, and is frozen from the ask. Prevents: accuracy measured against itself, or against the machine's own late correction. Binds: H2.T2, H3.T2.
  - A day runs 04:00 to 04:00 local, a week Monday 04:00 to Monday 04:00, through the same function the screen store uses for "today". Prevents: two day boundaries. Binds: H2.T2, H3.T1.
  - Times in `brain-hours` are milliseconds, named `*_ms`. Prevents: a missing `* 1000` putting spans in 1970. Binds: H2, H4.T1, H1.T1.
- Registry (`CODING_STANDARDS.md`): "A config or state change is safe while the last released daemon still runs": `hours.db` is a new file an old daemon never opens (recorded in H2.T1); `transcripts.db`'s `0002_typed` is refused by the last released daemon as `Newer` until it updates (recorded in H2.T3).
- Docs that move: `README.md` (only what ships), `ARCHITECTURE.md` (crate list), `docs/usage.md` (`brain hours`, `brain clients`), the menu bar spec's sentences on clients, `company_seconds` and the text table (H1.T1 amends them, citing this spec).

## Review Focus

1. Two terminals typed into within the same 10 minutes: the repository rule takes the newest exchange only, never splits (H2.T3 `repo_rule_takes_the_newest_typed_session`).
2. A session in a worktree, a submodule, a folder with no git, or a `.git` file pointing nowhere: a worktree resolves to its main repository, a submodule is its own repository, the rest fall through to the next rule without an error (H2.T3 `repo_resolution_shapes`, one case each).
3. A segment crossing 04:00 or a block boundary: `record` cuts it, each piece takes the signals at its own end, and the pieces add up to the segment (H2.T3 `span_split_at_day_boundary`, `long_segment_takes_each_block_signal`).
6. A decision line or a typed turn read after its segment was first classified: the next pass places it, and `first_client` follows until the week is asked (H2.T3b `late_line_reclassifies_on_next_pass`).
4. Imported span of client A over a screen span of client B: B loses the overlap, A gets it, the day total is unchanged (H3.T3 `import_wins_overlap_across_clients`).
5. The weekly window answered No, then the daemon restarts: it asks again at the next 09:00, not at once and not twice (H3.T1 `weekly_ask_survives_restart_once`).

## Second executor

none. Tests and clippy run locally on the MacBook; CI runs macOS, Linux and Windows.

## Not Built

- Slice 5 (capture on a Mac and the switch): menu bar plan slices 1b, 3 and 4 with the amendments of H1; it needs Robin at the Mac for permissions and his go for the switch. Its own plan revision when the chief starts it.
- Slice 6 (the model stage): ships off and waits for one reviewed week under 80 percent (chief, 7 December). Its own plan then. The filter of spec section 5 is built with it, since nothing goes to a model before.
- The `hours` agent tool's reopen of a locked week by a window: built (H3.T2); a person-only door for screen `on`/`again` stays as the menu bar plan left it.
- Lane briefs and PR names as signals (spec 4, amended order (2) and (4)): briefs are files of one person's own agent setup outside the vault, and nothing on the Mac records which PR was in front of the person at a minute. The room's `client:` line, posted by lane-swap from the brief at lane start, carries what a brief names (chief of staff, 7 December 10:36: stands only on that condition).
- A lane's room deciding without a decision line (spec 4 (2)): a typed session does not know which room it posts to, so a room's client decides only through a decision line posted in that room (chief, 10:36: stands).
- The line rule over browser and other segments (spec 4 (1) places it over every segment): limited to terminal and editor pieces, since a line says what the person decided, not what a browser window in front of them was for (chief, 10:36: stands).
- A keyed hash of repositories and hosts for recompute (spec 7): the bridge re-reads the old segments on a directory change instead (H2.T4); brain's own capture does the same in slice 5.
- Rex catalogue entries as `terminal`: belongs to the macOS probe in slice 5 (catalogue entries are data the fake probe does not exercise).

## Live check

- The repository rule on real session shapes: the spike of H2.T3 step 1 reads the person's own `~/.claude/projects` records' field shapes (keys and origin values only, counts, no text) and builds a synthetic fixture from them. Owner: the executor, before H2.T3 builds on it.
- The line rule on real room shapes: H2.T3b step 0, masked counts only. The person's name comes from `config.me`, already set on the Mac.
- The weekly window, the hours switch window and the loosening window each draw and answer on the Mac: H2.T1 and H3.T1, a debug build, a screenshot each.
- An agent rehearsal: a headless Claude session over a scratch hours store, asked to fix last week's hours, uses the `hours` tool's `week` and `move` and never asks for titles; three runs (H3.T2).
- [after merge: the chief] The bridge's counts on Robin's Mac (H4), only after his go.

## Handoffs

- The chief: one line when the plan is reviewed, at each PR ready, and at every stop.
- The chief: H4 starts only on Robin's go for the bridge (spec question 1).
- lane-human-touch: the import JSON shape (`brain hours import`) once H3.T3 is merged, so core's later push can send `touch_log` spans.

## Library contract

none new. rusqlite, jiff and the dialog are used as the menu bar plan and main already use them.

---

## Review findings owed before H1 and H3.T1

Cold review 1 (`.omit/reviews/cold-plan-reviewer-1.md`) was folded for the bridge-first tasks (H2, H4, H3.T2). These are folded into H1 and H3.T1 before either starts, by the session that starts them: I1 (where `on_close` is wired: the daemon's capture thread of slice 5, so H1 adds only the hook and a test), I2 (`on_close` is `Box<dyn FnMut(&Segment) -> anyhow::Result<()> + Send>`, a failed write is logged and retried at the next close), I3 (a segment open at stop is closed at its last sample on the next start, then handed over), I10 (H1.T3 lists every S1a.T6 test it drops), I15 (No's second line "Ask Claude to fix them", and the exact week text), M1, M3 (`forget` returns its span instead of a callback; `off --delete` drops every unlocked span without opening the screen store), M6 (the windows share the daemon's one-window-at-a-time slot, `daemon.rs:706`), M7 (import times are epoch milliseconds, exit status 1 when any row is refused, `source` is a lowercase word).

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

Menu bar plan tasks S1a.T6 and S1a.T7, with: no `clients`, `client_*` or `hours` on `Store`; `brain screen hours` is not built here (H3.T2 builds `brain hours`, and `brain screen hours` becomes an alias of it); `brain clients` moves to H2.T1. `screen_text_never_leaves` also seeds the canary through a segment that H2's classifier sees, and asserts the canary's bytes are absent from `hours.db` (H1.T3 owns that assertion; H2.T3b's `line_text_never_reaches_hours_db` covers lines). Step 3 of S1a.T7 (opus review, push, PR) is this task's last step, PR marked ready only after H2.

---

# H2: hours store, directory and rules (spec slice 2)

Folded 7 December 10:55: cold review 2 (`.omit/reviews/cold-plan-reviewer-2.md`, local), 3 blockers, 17 important, 19 minor, all taken; the two scope findings (I13, M19) are lines in `## Not Built` and go to the chief.

Shared contract for every H2 task, so no caller picks its own:

- Times are milliseconds since 1970 everywhere in `brain-hours` (`*_ms` fields); the port's seconds and the old capture's are converted at the caller's edge.
- `record` cuts a segment at 5-minute wall-clock blocks and at 04:00, then classifies each piece with the signals at its end (`min(block end, segment end)`). `put_span` never splits; `day_totals` clips a span that crosses 04:00 (an import's).
- Signals arrive late: a session file is read only once quiet for 10 minutes (`crates/brain/src/sessions/mod.rs:33`) and a room quote is posted after the minute it cites. So every pass (the bridge's hourly pass now, the capture's in slice 5) re-runs `record` over the segments that ended in the last 24 hours; keys replace, so a re-run never counts twice.
- `first_client` follows a `rules` rewrite until the week is asked (`weeks.asked_at_ms` set), and is frozen from then on; accuracy counts moves against it from the ask. A late signal is the machine's own correction, not the person's move.

### Task H2.T1: `brain-hours`, the directory, `brain clients`, the switch, and the no-model guard

**Files:**
- Create: `crates/brain-hours/Cargo.toml`, `crates/brain-hours/src/lib.rs`, `crates/brain-hours/src/store.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain-hours/migrations/0001_hours.sql`, `crates/brain-hours/tests/it/main.rs`, `crates/brain/src/clients_cmd.rs`, `crates/brain/src/hours_cmd.rs` (`on` and `off` only; H3.T2 adds the rest), `crates/brain/tests/it/clients.rs`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`, `no_model_endpoint_in_sources`), `crates/brain-repo-rules/tests/rules.rs` (the dash scan's reach), `docs/omit/plans/2026-12-06-knowledge-service-1-release.md` (its 6 em dashes, which the widened scan catches), `crates/brain/src/cli.rs`, `crates/brain/src/main.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/config.rs` (`hours.old_capture`), `crates/brain/tests/it/mcp.rs` (the tool count test), `ARCHITECTURE.md`, `README.md` (`## Commands`), `CODING_STANDARDS.md` (registry line), `Cargo.lock` (the new member)

**Interfaces:**
- Produces: `Hours::open(data_dir: &Path) -> anyhow::Result<Hours>` on `<data>/hours.db` through `db::open(.., Durability::Full)` (`crates/brain-index/src/db.rs:38`); tables `clients(id TEXT PK, name, active, no_ai)`, `client_domains`, `client_contacts`, `projects(id, client_id, name, active)`, `project_signs(project_id, kind CHECK IN ('repo','url','word','branch'), value)` (a `branch` sign's value is a branch name prefix). A room's client is not a sign: it is read from the room (H2.T3b), so no hand-kept list exists (chief of staff, 7 December 10:36), `loosen_requests(id, client_id, kind CHECK IN ('unmark','remove'), at_ms, answer NULL)`, `settings(key, value)`.
- `Hours::client_add` (an existing id is updated, and its no-ai mark becomes old OR new, never loosened), `domain_add`, `contact_add`, `client_mark(id, no_ai: bool)`, `client_remove(id)`, `project_add`, `sign_add`, `directory() -> Directory`. `client_mark(.., false)` and `client_remove` of a no-ai client do not act: they write a `loosen_requests` row and return `Loosen::Asked`. The daemon's hours turn asks "Let an AI model read screens about <name> when it sorts your hours?" through `dialog::ask`; only `Answer::Yes` applies it. Where `dialog::can_ask()` is false (`crates/brain-platform/src/dialog.rs:47`) the request is refused with that reason, never left waiting; no `cfg!` in `brain`.
- One window at a time (cold review 1 M6, folded here): the hours turn opens a window only while no share, trim or other hours window is open, through the `asking.is_some()` slot the trimmer already takes (`daemon.rs:706`).
- CLI `brain clients [add|domain|contact|mark|unmark|remove|project|sign|list]`; MCP tool `clients` with the same actions.
- The hours switch (spec 8): `settings.hours` is `off` until the person's yes; `Hours::is_on()`. The daemon asks when `hours.old_capture` in `config.toml` names a file that exists and the switch was never answered; slice 5 adds brain's own capture as a second trigger. The old capture's path is a config value set on the person's Mac, so no product path is in the code and no test sees the real home. `brain hours on` asks the same window (power users, or after a No); `brain hours off` needs no window. The agent tool cannot switch hours. The question: "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week.", with a second paragraph "Reading your Claude Code sessions is off, so terminal work is placed only from your decisions in rooms." only while sessions are off. No is kept and not asked again.
- `put_span` (H2.T2) refuses every write while hours is off, so a closed segment, the bridge, an import and a move are all covered by one check.
- `no_model_endpoint_in_sources` (moved here from H2.T4, so the bridge ships under it): a scan of `crates/**/*.rs` outside `crates/brain-repo-rules` for `api.anthropic.com`, `/v1/messages`, `"-p"` or `"--print"` among the arguments of a `Command::new("claude")`, and `reqwest` outside the files that use it on main today (the usage report and the updater, listed by name). Planted cases: one per pattern, and a `connect.rs`-shaped `claude mcp add` that must pass (`connect.rs:38`).
- Registry line: "`hours.db` is a new file an old daemon never opens."

- [ ] **Step 1:** `layers_point_down` red with the crate unlisted; add to `LAYERS` after `brain-index`.
- [ ] **Step 2:** Failing tests: `directory_round_trip`, `loosening_needs_the_window` (dialog via `BRAIN_TEST_DIALOG` returning No then Yes; CLI and MCP both), `add_never_loosens` (an `add` over a marked id with no mark, CLI and MCP), `tightening_needs_no_window`, `loosening_waits_for_the_open_window`, `hours_db_is_owner_only`, `hours_question_text` (both forms, exact strings), `nothing_counted_until_yes` (on `put_span`), `no_model_endpoint_in_sources` (planted cases), the widened dash scan with a planted dash in a nested doc.
- [ ] **Step 3:** Implement; green; commit `feat: brain-hours, the client directory, and only the person loosens a no-ai mark`.

### Task H2.T2: spans, union, keys, deletes

**Files:**
- Create: `crates/brain-hours/src/spans.rs`
- Modify: `crates/brain-hours/migrations/0001_hours.sql` (same unshipped migration), `crates/brain-hours/src/lib.rs`, `crates/brain-platform/src/clock.rs`, `crates/brain-hours/tests/it/main.rs`

**Interfaces:**
- Produces: tables, in the unshipped `0001_hours`:
  - `hour_spans(key TEXT PK, start_ms, end_ms, client_id NULL, project_id NULL, out INTEGER NOT NULL DEFAULT 0, app_kind TEXT CHECK IN ('terminal','editor','browser','other'), source CHECK IN ('rules','model','person','import'), rule TEXT NULL, first_client NULL, written_at_ms)`. `rule` names the rule that decided a `rules` span (`line`, `repository`, `branch`, `web`, `title`), NULL when undecided or not `rules`. `client_id` NULL with `out = 0` is unassigned; `out = 1` is moved out of the count by the person.
  - `weeks(start_ms PK, asked_at_ms NULL, locked_at_ms NULL)`: a week is locked by its row, whether or not it has spans.
- Produces: `Hours::put_span(Span) -> anyhow::Result<Put>` with `Put::{Written, Replaced, Locked, Off}`, decided in this order, one test each:
  1. hours is off: `Off`, nothing written (`nothing_counted_until_yes`);
  2. the span's week is locked: `Locked`, nothing written (`put_span_refuses_a_locked_week`); a reopen (H3.T2) unlocks the week, so there is no other case;
  3. the key exists: replace every field; `first_client` follows only while the source is `rules` and the week was never asked (`put_span_replaces_by_key`, `first_client_frozen_once_asked`);
  4. otherwise insert, `first_client` = `client_id` (`put_span_inserts`).
- Produces: `Hours::day_totals(day_start_ms) -> anyhow::Result<Day { clients: Vec<ClientMinutes { client_id, name, minutes, by_source: [u32; 4] }>, unassigned_minutes, active_minutes }>`; an unreadable store is an `Err`, never an empty day (`hours_error_is_not_zero`). Overlap, resolved per instant by a sweep over span edges: an instant covered by assigned or `out` spans goes to the highest source, `person > import > model > rules`, and among equal sources to the newest `written_at_ms`; `out` wins its instants for nobody; unassigned spans take no instant from an assigned one and count only as active time where nothing assigned covers them. Then seconds per client per day, rounded down to whole minutes. Spans are clipped to the day.
- Produces: `Hours::drop_unlocked(start_ms, end_ms)` deletes spans wholly inside and trims spans partly inside, in unlocked weeks only.
- Produces: `brain_platform::clock::day_start(t: Timestamp, tz: &TimeZone) -> Timestamp` (04:00 local) and `week_start` (Monday 04:00), used by every hours task and, on rebase, by the screen store's "today".
- [ ] **Step 1:** Failing tests: `put_span_inserts`, `put_span_replaces_by_key`, `put_span_refuses_a_locked_week`, `first_client_frozen_once_asked`, `union_counts_overlap_once`, `import_wins_overlap_across_clients` (library level), `person_wins_over_all`, `equal_sources_newest_wins`, `out_counts_for_nobody`, `unassigned_never_takes_assigned_time`, `day_totals_clips_an_import_across_four`, `hours_error_is_not_zero`, `drop_unlocked_leaves_locked`, `drop_unlocked_trims_partial`, `minutes_round_down_per_day`, `day_start_is_four_local` (a daylight saving change day included).
- [ ] **Step 2:** Implement; green; commit. (Wiring screen deletes to `drop_unlocked` is H1.T2.)

### Task H2.T3: the typed flag, the rules, and `record`

**Files:**
- Create: `crates/brain-hours/src/classify.rs`, `crates/brain-hours/src/repo.rs`, `crates/brain-hours/src/fold.rs`, `crates/brain-index/migrations/sessions/0002_typed.sql`, `crates/brain-platform/src/screen/catalogue.rs` (`domain_rule_matches`, `normalise_host`, `split_web_url` ported from `origin/menu-bar-1a-store` at the same path, `:221`, so H1's rebase finds them in place), `crates/brain/tests/fixtures/sessions/typed/` (synthetic, shaped from the spike)
- Modify: `crates/brain-index/src/sessions.rs` (`Exchange.typed`, the `MIGRATIONS` entry at `:21`, `keep()`'s INSERT and UPDATE at `:725-748`, `take_file`'s first-exchange check, `Typed`, `typed_before`), `crates/brain-index/src/people/name.rs` (the shared character mapping), `crates/brain-index/tests/it/sessions.rs` (`ex()` at `:19-20` builds `Exchange`), `crates/brain/src/sessions/parse.rs` (the origin allow list and `turnPosition`, and its test at `:482`), `crates/brain-platform/src/lib.rs`, `CODING_STANDARDS.md` (registry line)
- Test: `crates/brain-hours/tests/it/main.rs` (classify, repo, fold, record), `crates/brain/src/sessions/parse.rs` unit tests (typed), `crates/brain-index/tests/it/sessions.rs` (typed_before, migration)

**Interfaces:**
- Produces: `pub struct Segment { uid: String, bundle_id: String, title: String, url: String, started_at_ms: i64, ended_at_ms: i64, private: bool, app_type: AppType }` in `brain_hours`, the one shape both the Capturer (H1.T1) and the bridge (H4.T1) hand over; `AppType` is `brain_hours`' own small enum (`Terminal`, `Editor`, `Browser`, `Other`), mapped by the caller: for the bridge from the old store's `screen_apps.type`, and for both callers the person's terminal multiplexer bundle ids are `Terminal`.
- The typed flag. An exchange is `typed = 1` only when all hold: its opening turn's origin is `human` (string or `kind`; an allow list, so `sdk`, `peer`, `scheduled`, `system`, `task_notification` and any new origin are not typed; a record with no origin, from older versions, falls back to the `PEER` check, `parse.rs:31`); it is not an agent exchange (`parse.rs:209`); and it is not the session's launch prompt: `turnPosition.promptIndex == 0` where the record carries it, else the first exchange of its session (decided in `take_file` against the store, since a fork file copies records under a new session id). Cold review 2 counted 506 `sdk` user records in 600 files, 185 past the first turn; none may be typed.
- Migration `0002_typed`: `ALTER TABLE exchanges ADD COLUMN typed INTEGER NOT NULL DEFAULT 0; DELETE FROM reads;`, so every session file still on disk is read again and old exchanges gain the flag; the re-read runs at the existing `BATCH_BYTES` per turn, and the step 1 spike states how long that is on the measured total. Registry line: "the last released daemon and `brain mcp` refuse `transcripts.db` as `Newer`, read no sessions and search none until updated", shown by a test opening a v2 store with the v1 list.
- Produces: `Sessions::typed_before(at_ms: i64, within_ms: i64) -> anyhow::Result<Option<Typed { cwd: Option<String>, branch: Option<String> }>>`: the newest `typed = 1` exchange with `at` in `[at_ms - within_ms, at_ms]`. The hours caller opens the session store with `db::open_existing` (`db.rs:68`), so it never creates a store the person never switched on, and passes `None` when sessions are off or paused.
- Produces: `repo::resolve(cwd: &Path) -> Option<Repo { top: PathBuf, remote: Option<String> }>`, no subprocess: a `.git` folder is the repository; a `.git` file's `gitdir:` with a `commondir` (a worktree) resolves to the main repository; a `gitdir:` without `commondir` (a submodule) is its own repository; a dangling `gitdir:` or no `.git` up to the root is `None`. `remote` is `config`'s `remote "origin"` url in one normal form: lowercased host and path, no scheme, user, port or `.git` (`git@host:org/repo.git` and `https://host/org/repo` are equal). A `repo` sign matches on that form or on a path prefix of `top`.
- Produces: `fold(s: &str) -> String` in `brain-hours`: the character mapping of `brain_index::people::name::Name::new` (`crates/brain-index/src/people/name.rs:18`, NFKD, marks dropped, case round trip, stroke letters), made one function both call, except that punctuation becomes a space instead of being dropped, `&` becomes " and ", spaces collapse, and the result is padded with a space each side, since title words need their word breaks; a match needs the folded name padded too.
- Produces: `classify(seg: &Segment, dir: &Directory, signals: &Signals) -> Decision { client_id: Option<String>, project_id: Option<String>, rule: Option<Rule> }`, with `Signals { lines: Vec<Line>, room_clients: Vec<(String, String)>, typed: Option<Typed> }` (the lines at the newest minute in the window, H2.T3b) and `Rule::{Line, Repository, Branch, Web, Title}`. Rules in the spec's amended order, named not numbered: private (not counted), line (H2.T3b), repository, branch (a typed exchange's `branch` against `branch` signs, longest prefix), web (`domain_rule_matches` over host and path against `url` signs and client domains, longest match), title words (exactly one client name or one project `word` sign in the folded title). Line, repository and branch decide only for `Terminal` and `Editor` segments. `SIGNAL_WINDOW_MS: i64 = 600_000` bounds lines and typed turns.
- Produces: `record(seg: &Segment, key_prefix: &str, dir: &Directory, hours: &mut Hours, signals: impl Fn(i64) -> anyhow::Result<Signals>) -> anyhow::Result<Recorded>`: cuts at blocks and 04:00, asks `signals` at each piece's end, classifies, writes one span per piece through `put_span`, key `<key_prefix>:<uid>:<piece start ms>` (`seg` for the capture, `seg:old` for the bridge). `brain-hours` reads neither the session store nor rooms: the `brain` crate builds the closure from `Sessions::typed_before` and `hours_lines::Lines` (H2.T3b), and hands the same closure shape to the bridge (H4.T1) and the capture hook (H1.T1). A `signals` error leaves that piece unwritten and is returned, never written as unassigned.

- [ ] **Step 1 (spike):** Count, from the person's session files, user records by `turnOrigin` x `promptSource` x `entrypoint` x whether `turnPosition` is present, the exchanges each part of the typed flag admits, the total bytes the re-read covers, and from the old capture's segments the length distribution of terminal segments (counts only, no text, nothing committed). Build the fixture synthetically from those shapes, with the Claude Code versions noted. Write the counts in the commit body.
- [ ] **Step 2:** Failing tests: `private_is_not_counted`, `repo_rule_takes_the_newest_typed_session`, `typed_is_only_human_origin` (a `peer`, an `sdk`, a room-watcher, a hook and an agent turn each open an exchange; none is typed; a `human` one past the first turn is), `launch_prompt_is_never_typed` (`turnPosition` present and absent), `fork_file_first_exchange_is_not_typed`, `typed_migration_reads_every_file_again`, `old_daemon_refuses_typed_store`, `repo_rule_off_when_sessions_off` and `repo_rule_off_when_paused` (at the `brain` caller, with a typed exchange in the store), `hours_never_creates_the_session_store`, `branch_sign_decides_after_repo`, `repo_resolution_shapes` (folder, worktree, submodule, no git, dangling gitdir), `remote_normal_form`, `web_longest_match_wins`, `title_word_needs_exactly_one`, `undecided_is_unassigned`, `long_segment_takes_each_block_signal`, `span_split_at_day_boundary` (pieces add up to the segment), `signals_error_writes_nothing`.
- [ ] **Step 3:** Implement; green; clippy; commit `feat: classify closed segments into hours by the typed-into repository, branch, site and title`.

### Task H2.T3b: decision lines from rooms

The person works through agent sessions; their decisions reach the rooms as lines quoting them at a minute. A terminal or editor piece takes the client those lines name.

**Files:**
- Create: `crates/brain-hours/src/lines.rs`, `crates/brain/src/hours_lines.rs`
- Modify: `crates/brain/src/room.rs` (one reader and its unit tests), `crates/brain/src/main.rs` (`mod hours_lines`), `crates/brain-hours/src/classify.rs`, `crates/brain-hours/src/lib.rs`
- Test: `crates/brain-hours/tests/it/main.rs` (parse, tie, rule), `crates/brain/src/room.rs` unit tests (`posted_between`), `crates/brain/src/hours_lines.rs` unit tests (window, two passes)

**Interfaces:**
- The person's name is `config.me` (set at setup), its first word, matched case-insensitively. No new setting and no name in the code.
- Produces: `room::posted_between(vault: &Vault, from: Timestamp, to: Timestamp) -> anyhow::Result<Posted { posts: Vec<Message>, unreadable: usize }>`: every room's posts whose file-name time is in `[from, to)`, through `post_names` and `read_post`. A linked `rooms/` folder fails the call; a linked room or an unreadable post is skipped and counted.
- Produces: `brain_hours::lines(posts: &[(Timestamp, &str, &str)], name: &str, tz: &TimeZone) -> Vec<Line>` (post time, room, body; the frontmatter title is not read, it repeats the body's first line), pure, `Line { at_ms, room, text }`. Grammar, checked against the step 0 spike's counted shapes: a stamp is `<name> HH:MM` or `<name>'s HH:MM`, the name case-insensitive, followed by `:`, `,`, a parenthesis, a space or the end. The line's text is the sentence holding the stamp (from the previous `.`, `;` or paragraph start to the next), so a trailing citation "(... Ana 09:14)" carries the words before it. Its minute is that local time on the post's local day, or the day before when it is more than 5 minutes later than the post (clock skew); a local time that does not exist is taken by `jiff`'s compatible disambiguation. One post stamping one minute twice gives one line, its texts joined.
- Produces: `hours_lines::Lines`, built once per pass from `posted_between(from - SIGNAL_WINDOW_MS, to + 2 h)` (quotes are posted after the minute they cite), and `Lines::at(at_ms) -> Vec<Line>`: every line at the newest stamped minute in `[at_ms - SIGNAL_WINDOW_MS, at_ms]`. `unreadable` is returned with the pass's outcome and said once in the daemon's log line (H4.T1).
- A room's client: the newest post in that room at or before the line's minute whose whole body is one line `client: <client id or name>` (lowercase `client:`, one space), posted by lane-swap at lane start (format sent to the chief 10:37). The id is matched against `clients.id`, else the folded name; `client: none` clears; an unknown value decides nothing. `hours_lines::Lines` keeps each room's client lines from `room::client_lines(vault) -> anyhow::Result<Vec<(String /*room*/, Timestamp, String /*value*/)>>`, which reads every post of every room once per pass (posts are small; the step 0 spike counts the read time on the person's vault), and hands them to `classify` beside the lines as `Signals.room_clients`.
- The line rule in `classify`: each line at that minute gives a client by its folded text naming exactly one client (name, or a `word` sign of one client's project), else by its room's client line; the rule decides only when every line that gives a client gives the same one (a quote relayed into several rooms); otherwise the next rule runs. Line text is held only for the pass: never written to `hours.db`, never in a span, a log or `brain hours` output.

- [ ] **Step 0 (spike):** Count stamp shapes over the person's room posts (names and digits masked, nothing kept), and build the parse fixture synthetically from them.
- [ ] **Step 1:** Failing tests: `line_parse_shapes` (plain, colon, comma, possessive, "(via the cfo):", trailing citation, two stamps in one paragraph, a time with no name, another name, lowercase name), `line_minute_is_local_on_the_post_day` (a post at 00:10 quoting 23:58 is the day before; one quoting 00:12 is the same day), `newest_minute_in_window_decides`, `line_older_than_window_decides_nothing`, `line_naming_two_clients_falls_to_room_client`, `room_client_line_decides`, `newest_client_line_before_the_minute_wins`, `client_none_clears`, `unknown_client_id_leaves_it_unplaced`, `client_line_by_name_folded`, `relayed_line_in_two_rooms_decides_only_if_they_agree`, `line_rule_skips_browser_segments`, `late_line_reclassifies_on_next_pass` and `typed_exchange_read_late_reclassifies` (at the `brain` caller, two passes), `line_text_never_reaches_hours_db` (a canary in a line, the `hours.db` bytes after a pass), `posted_between_skips_an_unreadable_post`, `posted_between_skips_a_linked_room`, `posted_between_refuses_a_linked_rooms_folder`.
- [ ] **Step 2:** Implement; green; clippy; commit `feat: hours take the client from the person's decision lines in rooms`.

### Task H2.T4: recompute on directory change

**Files:**
- Modify: `crates/brain-hours/src/spans.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain/src/hours_bridge.rs`

**Interfaces:**
- A directory change (any client, domain or sign added, changed or removed) sets `settings.bridge_since` back to the start of the oldest unlocked week, so the bridge's next pass re-runs `record` over every unlocked old segment with the new directory. Keys replace; `model`, `person` and `import` spans have other keys and are not touched; locked weeks are refused by `put_span`. This covers every rule, the line and branch rules included, since their signals are read again. No hash of repositories or hosts is kept (spec 7's recompute for brain's own capture moves to slice 5, which re-reads its own segments the same way).

- [ ] **Step 1:** Failing tests: `adding_a_repo_sign_reclaims_unassigned`, `adding_a_client_reclaims_its_room_lines`, `recompute_leaves_model_person_import_and_locked`, `recompute_keeps_frozen_first_client`.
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
- Modify: `crates/brain/src/clients_cmd.rs`

**Interfaces:**
- Consumes: `db::open_read_only(path) -> anyhow::Result<Option<Connection>>` (main, `crates/brain-index/src/db.rs:178`, `SQLITE_OPEN_READ_ONLY`); no new opener. A read-only open of the old capture's live WAL file while it writes worked with `sqlite3 "file:...?mode=ro"` on 7 December; `bridge_reads_a_live_wal_file` pins it.
- Produces: `brain clients import-old <crm file>`: reads the old CRM cache's `entries` row keyed `match-index:5` (JSON with `companies`, `domains`, `contacts`, `noAi` or `nda`), and adds each company with its domains, contacts and no-ai mark, keeping the company ids; a run again adds only what is missing and never loosens a mark. A missing `noAi` and `nda` imports nothing and says the list cannot be checked.

- [ ] **Step 1:** Failing tests: `import_old_clients_round_trip`, `import_old_never_loosens`, `import_old_without_no_ai_list_imports_nothing`.
- [ ] **Step 2:** Implement; green; commit `feat: brain clients import-old, the client list from the old capture`.

### Task H4.T1: classify the old capture's segments

**Files:**
- Modify: `crates/brain/src/hours_bridge.rs`, `crates/brain/tests/it/hours_bridge.rs`, `crates/brain/src/daemon.rs` (the bridge opens the old file through `db::open_read_only`, never `brain_screen::Store`, so `screen_store_has_one_door` is unchanged)

**Interfaces:**
- Consumes: `record` (H2.T3), `db::open_read_only`.
- Produces: `bridge_pass(old: &Path, vault: &Vault, me: &str, sessions: Option<&Sessions>, hours: &mut Hours, now: Timestamp) -> BridgeOutcome { segments: u32, unreadable_posts: usize, gap: Option<GapReason> }` in the `brain` crate, run hourly from the daemon while hours is on and brain's own capture has not started; it builds one `Lines` for the pass and the `signals` closure H2.T3's `record` takes; it reads from `settings.bridge_since` minus 24 hours (H2.T2's re-run window) and the first pass starts from the oldest segment, so history back to the first capture is classified; times are converted to milliseconds here; reads `screen_segments` columns `uid, bundle_id, title, url, started_at, ended_at, private` only; key `seg:old:<uid>:<block>`; a missing, locked, zero-byte or unknown-schema file gives `gap` and writes nothing; `brain hours` shows a gap for that hour, never zero.

- [ ] **Step 1:** Failing tests against tempdir copies only: `bridge_reads_no_text_table` (a `screen_text` table with a canary exists; the query plan and output never touch it), `bridge_is_idempotent`, `bridge_gap_on_bad_file` (one case each), `bridge_never_opens_a_real_path`, `bridge_stops_at_switch`, `bridge_backfills_from_the_oldest`, `bridge_reads_a_live_wal_file` (a writer connection in the test commits rows that stay in its WAL), `bridge_skips_locked_weeks`, `bridge_needs_hours_on`.
- [ ] **Step 2:** Implement; green; cold review of the reader (sonnet `omit:adversarial-reviewer`); PR; the live counts run waits on the chief.
