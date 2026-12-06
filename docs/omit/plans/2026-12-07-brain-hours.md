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

**Amended 7 December 10:12, folded 10:40:** spec section 4's new rule order (room decision lines, lane rooms as `room` signs, then repository, branch, web, title). H2.T1 adds `room` and `branch` to `project_signs.kind`; H2.T3's `typed` flag excludes a session's first turn, and its classifier takes a `Signals` value instead of `Sessions`; H2.T3b reads room posts through brain's own `room` module for decision lines. Order of work 1 becomes H2.T1, H2.T2, H2.T3, H2.T3b. Briefs and PR names are not read: briefs are one person's files outside the vault (a `room` sign carries what a brief names), and nothing on the Mac records a PR name for a minute.

## Global Constraints

- "Every other door stays as the menu bar spec built it: no MCP tool, hook, reflex or command reads the screen store, and its one-door rule and canary proof stand unchanged." (spec:12)
  - Guard: test: `screen_store_has_one_door` (H1.T3), unchanged rule, `crates/brain-hours` not in its allowed list.
  - Guard: test: `screen_text_never_leaves` (H1.T3), extended to assert the canary is absent from `hours.db` bytes and from every `hours`/`clients` tool and command output.
- "This amends the menu bar spec: the port stores no text table, and history moved at the switch comes across without its text (its call 1 moves segments only)." (spec:14)
  - Guard: test: `screen_schema_has_no_text_table` (H1.T1), reads `sqlite_master` and fails on `screen_text` or `screen_links`.
  - Guard: test: `capturer_reads_no_window_text` (H1.T1), with the FakeProbe's privacy set to `Normal` (its default `Unknown` returns before text is read) and its `window_text` and `ocr_window` queues holding a value, a tick leaves them untouched.
- "Unmarking a client, or removing a client that is marked, happens only on the person's yes in a window." (spec:17)
  - Guard: test: `loosening_needs_the_window` (H2.T1), with the dialog stubbed to No the mark holds, with Yes it goes; the MCP tool and CLI both reach the same function.
- "The model stage is switched on only by the person's yes in a window." (spec:49) This plan builds no model call. Guard: test: `no_model_endpoint_in_sources` (H2.T4), a scan of `crates/**/*.rs` outside `crates/brain-repo-rules` for `api.anthropic.com`, `/v1/messages` and a `Command::new("claude")`, one planted case each.
- "Neither opens the screen store, and nothing they print carries screen text, a title, a URL or an app name." (spec:34) Guard: test: `hours_outputs_carry_no_screen_metadata` (H3.T2), canary in title, URL and app name of seeded segments, every `brain hours` form and the `hours` tool checked.
- The person's real old-capture files and screen are untouched: every test builds its folders in a `tempfile` dir. Guard: the menu bar plan's `real_folder_is_copied_not_opened` pattern, and test: `bridge_never_opens_a_real_path` (H4.T1) once that slice has its go.
- No em or en dashes, no emojis in tracked text. Guard: test: `nothing_a_person_reads_holds_a_dash_or_an_emoji` (existing, `crates/brain-repo-rules/tests/rules.rs:677`); it reads `docs/*.md` only, so H2.T1 widens it to every tracked `.md` and `.rs` fixture under `docs/` and `crates/*/tests/fixtures/`, with a planted dash in a nested doc.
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

1. Two terminals typed into within the same 10 minutes: the repository rule takes the newest exchange only, never splits (H2.T3 `repo_rule_takes_the_newest_typed_session`).
2. A session in a worktree, a submodule, a folder with no git, or a `.git` file pointing nowhere: worktree resolves to its main repo, the rest fall through to the next rule without an error (H2.T3 `repo_resolution_shapes`, one case each).
3. A segment crossing 04:00 or a block boundary: split at the boundary, minutes add up to the segment (H2.T2 `span_split_at_day_boundary`).
4. Imported span of client A over a screen span of client B: B loses the overlap, A gets it, the day total is unchanged (H3.T3 `import_wins_overlap_across_clients`).
5. The weekly window answered No, then the daemon restarts: it asks again at the next 09:00, not at once and not twice (H3.T1 `weekly_ask_survives_restart_once`).

## Second executor

none. Tests and clippy run locally on the MacBook; CI runs macOS, Linux and Windows.

## Not Built

- Slice 5 (capture on a Mac and the switch): menu bar plan slices 1b, 3 and 4 with the amendments of H1; it needs Robin at the Mac for permissions and his go for the switch. Its own plan revision when the chief starts it.
- Slice 6 (the model stage): ships off and waits for one reviewed week under 80 percent (chief, 7 December). Its own plan then. The filter of spec section 5 is built with it, since nothing goes to a model before.
- The `hours` agent tool's reopen of a locked week by a window: built (H3.T2); a person-only door for screen `on`/`again` stays as the menu bar plan left it.
- Re-running the title, line and branch rules on a directory change: titles, lines and branches are not kept in `hours.db` (spec 1), so only the repository and web rules recompute.
- Rex catalogue entries as `terminal`: belongs to the macOS probe in slice 5 (catalogue entries are data the fake probe does not exercise).

## Live check

- The repository rule on real session shapes: the spike of H2.T3 step 1 reads the person's own `~/.claude/projects` records' field shapes (keys and `turn_origin` values only, counts, no text) and saves a redacted sample as the fixture. Owner: the executor, before H2.T3 builds on it.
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

Menu bar plan tasks S1a.T6 and S1a.T7, with: no `clients`, `client_*` or `hours` on `Store`; `brain screen hours` is not built here (H3.T2 builds `brain hours`, and `brain screen hours` becomes an alias of it); `brain clients` moves to H2.T1. `screen_text_never_leaves` also seeds the canary through a segment that H2's classifier sees, and asserts the canary's bytes are absent from `hours.db` (the part that needs H2 lands as a failing-then-green step in H2.T3). Step 3 of S1a.T7 (opus review, push, PR) is this task's last step, PR marked ready only after H2.

---

# H2: hours store, directory and rules (spec slice 2)

### Task H2.T1: `brain-hours`, the directory and `brain clients`

**Files:**
- Create: `crates/brain-hours/Cargo.toml`, `crates/brain-hours/src/lib.rs`, `crates/brain-hours/src/store.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain-hours/migrations/0001_hours.sql`, `crates/brain/src/clients_cmd.rs`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `crates/brain-repo-rules/tests/rules.rs` (the dash scan's reach), `crates/brain/src/cli.rs`, `crates/brain/src/lib.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/daemon.rs`, `crates/brain/tests/it/mcp.rs` (the tool count test), `ARCHITECTURE.md`, `README.md` (`## Commands`)
- Create: `crates/brain-hours/tests/it/main.rs`, `crates/brain/tests/it/clients.rs`

**Interfaces:**
- Produces: `Hours::open(data_dir: &Path) -> anyhow::Result<Hours>` on `<data>/hours.db` through `db::open(.., Durability::Full)`; tables `clients(id TEXT PK, name, active, no_ai)`, `client_domains`, `client_contacts`, `projects(id, client_id, name, active)`, `project_signs(project_id, kind CHECK IN ('repo','url','word','room','branch'), value)` (a `room` sign's value is a room name, a `branch` sign's a branch name prefix), `loosen_requests(id, client_id, kind CHECK IN ('unmark','remove'), at, answer NULL)`, `settings(key, value)`.
- `Hours::client_add` (an existing id is updated, and its no-ai mark becomes old OR new, never loosened), `domain_add`, `contact_add`, `client_mark(id, no_ai: bool)`, `client_remove(id)`, `project_add`, `sign_add`, `directory() -> Directory`. `client_mark(.., false)` and `client_remove` of a no-ai client do not act: they write a `loosen_requests` row and return `Loosen::Asked`. The daemon's turn (beside `share_turn`) asks "Let an AI model read screens about <name> when it sorts your hours?" through `dialog::ask`; only `Answer::Yes` applies it.
- CLI `brain clients [add|domain|contact|mark|unmark|remove|project|sign|list]`; MCP tool `clients` with the same actions. On Linux and Windows the loosening window is not available, so `unmark` and `remove` of a no-ai client are refused there with that reason.
- The hours switch (spec 8): `settings.hours` is `off` until the person's yes; `Hours::is_on()`. The daemon asks when the old capture's segment file exists (`<old app support>/screen/screen.db`) and the switch was never answered; slice 5 adds brain's own capture as a second trigger. Nothing runs while off, the bridge included. `brain hours on` asks the same window (power users, or after a No); `brain hours off` needs no window. The agent tool cannot switch hours. The question: "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week.", with a second paragraph "Reading your Claude Code sessions is off, so terminal work will not be placed." only while sessions are off. No is kept and not asked again. No span is written while off.

- [ ] **Step 1:** `layers_point_down` red with the crate unlisted; add to `LAYERS` after `brain-index`.
- [ ] **Step 2:** Failing tests: `directory_round_trip`, `loosening_needs_the_window` (dialog via `BRAIN_TEST_DIALOG` returning No then Yes; CLI and MCP both), `tightening_needs_no_window`, `hours_db_is_owner_only`, `hours_question_text` (both forms, exact strings), `nothing_counted_until_yes` (a closed segment while off writes no span).
- [ ] **Step 3:** Implement; green; commit `feat: brain-hours, the client directory, and only the person loosens a no-ai mark`.

### Task H2.T2: spans, union, keys, deletes

**Files:**
- Create: `crates/brain-hours/src/spans.rs`
- Modify: `crates/brain-hours/migrations/0001_hours.sql` (same unshipped migration), `crates/brain-hours/src/lib.rs`

**Interfaces:**
- Produces: tables, in the unshipped `0001_hours`:
  - `hour_spans(key TEXT PK, start_ms, end_ms, client_id NULL, project_id NULL, out INTEGER NOT NULL DEFAULT 0, app_kind TEXT CHECK IN ('terminal','editor','browser','other'), source CHECK IN ('rules','model','person','import'), first_client NULL, seen_hash NULL, written_at_ms)`. `client_id` NULL with `out = 0` is unassigned; `out = 1` is moved out of the count by the person.
  - `weeks(start_ms PK, asked_at_ms NULL, locked_at_ms NULL)`: a week is locked by its row, whether or not it has spans.
- Produces: `Hours::put_span(Span) -> anyhow::Result<Put>` with `Put::{Written, Replaced, Locked}`, decided in this order, one test each:
  1. the span's week is locked and the source is not `person` with a reopen open: `Locked`, nothing written (`put_span_refuses_a_locked_week`);
  2. the key exists: replace every field but `first_client` (`put_span_replaces_by_key`, `first_client_is_never_rewritten`);
  3. otherwise insert, `first_client` = `client_id` (`put_span_inserts`).
- Produces: `Hours::day_totals(day_start_ms) -> anyhow::Result<Vec<ClientMinutes { client_id, name, minutes, by_source: [u32; 4] }>>`, an unreadable store an `Err`, never an empty list (`hours_error_is_not_zero`). Overlap, decided in this order: a minute covered by spans of several clients goes to the highest source, `person > import > model > rules`, and among equal sources to the newest `written_at_ms`; then per client the union of the minutes it won; `out` spans win their minutes for nobody. Minutes are whole: seconds summed per client per day, then rounded down.
- Produces: `Hours::drop_unlocked(start_ms, end_ms)` deletes spans wholly inside and trims spans partly inside, in unlocked weeks only.
- Produces: `brain_platform::clock::day_start(t: Timestamp, tz: &TimeZone) -> Timestamp` (04:00 local) and `week_start` (Monday 04:00), used by every hours task and, on rebase, by the screen store's "today".
- [ ] **Step 1:** Failing tests: `put_span_replaces_by_key`, `first_client_is_never_rewritten`, `span_split_at_day_boundary`, `union_counts_overlap_once`, `import_wins_overlap_across_clients` (here at library level), `person_wins_over_all`, `equal_sources_newest_wins`, `out_counts_for_nobody`, `drop_unlocked_leaves_locked`, `drop_unlocked_trims_partial`, `minutes_round_down_per_day`.
- [ ] **Step 2:** Implement; green; commit. (Wiring screen deletes to `drop_unlocked` is H1.T2.)

### Task H2.T3: the four rules and the classifier hook

**Files:**
- Create: `crates/brain-hours/src/classify.rs`, `crates/brain-hours/src/repo.rs`, `crates/brain-hours/tests/fixtures/sessions/` (redacted sample)
- Modify: `crates/brain-index/src/sessions.rs` (one query), `crates/brain-index/migrations/sessions/` (a new migration `NNNN_typed`, NNNN the next free number: `exchanges.typed INTEGER NOT NULL DEFAULT 0`), `crates/brain/src/sessions/parse.rs` (sets `typed = 1` only when the exchange opened on a turn the person typed: not `nobody`, not `injected`, `parse.rs:234-246`), `origin/menu-bar-1a-store:crates/brain/src/screen_cmd.rs` or the place the Capturer is built (wires `on_close`), `origin/menu-bar-1a-store:crates/brain/tests/it/screen_leak.rs`

**Interfaces:**
- Consumes: `Directory` (H2.T1), `put_span` (H2.T2).
- Produces: `pub struct Segment { uid: String, bundle_id: String, title: String, url: String, started_at: i64, ended_at: i64, private: bool, app_type: AppType }` in `brain_hours`, the one shape both the Capturer (H1.T1) and the bridge (H4.T1) hand over; `AppType` is `brain_hours`' own small enum (`Terminal`, `Editor`, `Browser`, `Other`), mapped from the catalogue by the caller.
- Produces: `Sessions::typed_before(at_ms: i64, within_ms: i64) -> anyhow::Result<Option<Typed { cwd: Option<String>, branch: Option<String> }>>` (newest `exchanges` row with `typed = 1` and `at` in `[at_ms - within_ms, at_ms]`; `exchanges.at` is milliseconds, `0001_sessions.sql:12`). `typed = 1` only when the exchange opened on a typed turn and is not its session's first exchange (a launch prompt also has origin `human`): `take_file` decides it against the store and the exchanges earlier in the same read, so a read that resumes mid-file still knows. Rows written before the migration are `typed = 0`, so the repository rule decides nothing for older sessions until they are read again; the spike counts how many that is.; `repo::resolve(cwd: &Path) -> Option<Repo { top: PathBuf, remote: Option<String> }>` reading `.git` as a folder or a `gitdir:` file and its `commondir`, then `config`'s `remote "origin"` url, no subprocess; `classify(seg: &Segment, dir: &Directory, signals: &Signals) -> Decision { client_id: Option<String>, project_id: Option<String>, rule: Rule }`, where `Signals { line: Option<Line>, typed: Option<Typed> }` is what the caller found for the segment (`None` for each when sessions are off or nothing was found), so `brain-hours` reads neither the session store nor rooms; rules in the spec's amended order, named not numbered in code and tests: private, line (H2.T3b), repository, branch, web, title words, with `Decision.rule` a `Rule` enum instead of a `u8`; the line and repository window `REPO_WINDOW_MS: i64 = 600_000`. `AppType` for the bridge comes from the old store's `screen_apps.type`, and for both callers `com.superlogical.rex` is `Terminal` (read from Rex's `Info.plist`, 7 December).
- Rule 3 reuses `domain_rule_matches` from the port (on rebase) or ports it here first. Title folding: one `fold(s: &str) -> String` (lowercase, accents folded through `unicode-normalization` NFKD, already in `Cargo.lock`, `&` as " and ", punctuation as space, spaces collapsed, padded with a space each side); a match needs the folded name padded too.

- [ ] **Step 1 (spike):** Count, from the person's session files, `turn_origin` values and how many exchanges open on a typed turn (counts only, no text, nothing committed). Build the fixture synthetically from those shapes, with its Claude Code version noted. Write the counts in the commit body.
- [ ] **Step 2:** Failing tests: `private_is_not_counted`, `repo_rule_takes_the_newest_typed_session`, `repo_rule_off_when_sessions_off`, `repo_rule_ignores_untyped_turns` (a peer, a room-watcher and a hook turn each open an exchange; none decides), `typed_is_set_only_for_typed_turns`, `first_exchange_is_never_typed` (also across two reads of one file), `branch_sign_decides_after_repo`, `repo_resolution_shapes` (worktree, submodule, no git, dangling gitdir), `web_longest_match_wins`, `title_word_needs_exactly_one`, `undecided_is_unassigned`. (The `hours.db` canary assertion lands with H1.T3.)
- [ ] **Step 3:** Implement `record(seg: &Segment, hours: &mut Hours, sessions) -> anyhow::Result<()>`, which classifies and writes one span per segment cut at block and day boundaries, key `seg:<uid>:<block start>`; green; commit `feat: classify closed segments by repository, site and title into hours`.

### Task H2.T3b: decision lines from rooms

The person works through agent sessions; their decisions reach the rooms as lines quoting them at a minute ("Ana 09:14: ...", "Ana 09:14 (via the cfo): ..."). A terminal or editor segment takes the client of the newest such line at or before it.

**Files:**
- Create: `crates/brain/src/hours_lines.rs`
- Modify: `crates/brain/src/room.rs` (one reader), `crates/brain-hours/src/classify.rs`, `crates/brain-hours/src/directory.rs` (the name setting)
- Test: `crates/brain/tests/it/hours_lines.rs`, `crates/brain-hours/tests/it/main.rs`

**Interfaces:**
- Produces: `room::posted_between(vault: &Vault, from: Timestamp, to: Timestamp) -> anyhow::Result<Vec<Message>>`, every room's posts whose file-name time is in `[from, to)`, through `post_names` and `read_post` (so links are refused as `read_last` refuses them); an unreadable post is skipped and counted, never an error for the rest.
- Produces: `brain_hours::Line { at_ms: i64, room: String, text: String }` and `hours_lines::lines(posts: &[Message], name: &str, tz: &TimeZone) -> Vec<Line>`: each `<name> HH:MM` in a post's body, optionally followed by a parenthesis and a colon, is one line; its text runs to the next `<name> HH:MM` or the end of the paragraph; its minute is that local time on the post's local day, or the day before when it is later than the post. A post quoting the same minute twice gives one line. Sorted by minute.
- Produces: `hours_lines::Lines` holding the lines of `[from - 10 min, to + 2 h)` for one pass (quotes are posted after the minute they cite), and `Lines::before(at_ms) -> Option<&Line>`: the newest line in `[at_ms - REPO_WINDOW_MS, at_ms]`. The capture hook and the bridge build one per pass, never one per segment.
- The person's name is `settings.decision_name` in `hours.db`, set with `brain clients name <name>` and the `clients` tool; unset means the line rule decides nothing. No name is in the code.
- The line rule in `classify`, terminal and editor segments only: the line's folded text names exactly one client (name, or a `word` sign of one client's project) gives that client; else the post's room has a `room` sign gives its client; else it does not decide and the next rule runs. Line text is held only for the pass: never written to `hours.db`, never in a span, a log or `brain hours` output.

- [ ] **Step 1:** Failing tests: `line_parse_shapes` (plain, colon, "(via the cfo):", two lines in one paragraph, a time with no name, another name), `line_minute_is_local_on_the_post_day` (a post at 00:10 quoting 23:58 is the day before), `newest_line_in_window_decides`, `line_older_than_window_decides_nothing`, `line_naming_two_clients_falls_to_room_sign`, `room_sign_decides`, `line_rule_skips_browser_segments`, `no_name_set_no_line_rule`, `posted_between_skips_an_unreadable_post`, `posted_between_refuses_a_linked_room`, `line_text_never_reaches_hours_db` (a canary in a line, the `hours.db` bytes after a pass).
- [ ] **Step 2:** Implement; green; clippy; commit `feat: hours take the client from the person's decision lines in rooms`.

### Task H2.T4: recompute on directory change, and the no-model scan

**Files:**
- Modify: `crates/brain-hours/src/spans.rs`, `crates/brain-hours/src/directory.rs`, `crates/brain-hours/src/classify.rs`, `crates/brain-repo-rules/tests/source.rs`

**Interfaces:**
- Produces: `seen_hash` on `hour_spans`, written by H2.T3: HMAC-SHA256 under a key kept in `hours.db` settings of `repo:<top>` when the repository rule found a repository, else `host:<host>` for a browser, else NULL. The repository and host are never stored in clear (spec 4, amended with this fold). A directory change hashes each changed `repo` sign's path and each changed domain, and re-runs the repository and web rules for unlocked `rules` spans whose `seen_hash` matches; `url` signs with a path prefix and the title rule are not re-run; the line and branch rules are not re-run either (their signals are not kept).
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
- Modify: `crates/brain/src/clients_cmd.rs`

**Interfaces:**
- Consumes: `db::open_read_only(path) -> anyhow::Result<Option<Connection>>` (main, `crates/brain-index/src/db.rs:154`, `SQLITE_OPEN_READ_ONLY`); no new opener. A read-only open of the old capture's live WAL file while it writes worked with `sqlite3 "file:...?mode=ro"` on 7 December; `bridge_reads_a_live_wal_file` pins it.
- Produces: `brain clients import-old <crm file>`: reads the old CRM cache's `entries` row keyed `match-index:5` (JSON with `companies`, `domains`, `contacts`, `noAi` or `nda`), and adds each company with its domains, contacts and no-ai mark, keeping the company ids; a run again adds only what is missing and never loosens a mark. A missing `noAi` and `nda` imports nothing and says the list cannot be checked.

- [ ] **Step 1:** Failing tests: `import_old_clients_round_trip`, `import_old_never_loosens`, `import_old_without_no_ai_list_imports_nothing`.
- [ ] **Step 2:** Implement; green; commit `feat: brain clients import-old, the client list from the old capture`.

### Task H4.T1: classify the old capture's segments

**Files:**
- Modify: `crates/brain/src/hours_bridge.rs`, `crates/brain/tests/it/hours_bridge.rs`, `crates/brain/src/daemon.rs` (the bridge opens the old file through `db::open_readonly`, never `brain_screen::Store`, so `screen_store_has_one_door` is unchanged)

**Interfaces:**
- Consumes: `record` (H2.T3), `db::open_read_only`.
- Produces: `bridge_pass(old: &Path, since: i64, hours: &mut Hours, sessions) -> BridgeOutcome { segments: u32, gap: Option<GapReason> }`, run hourly from the daemon while hours is on and brain's own capture has not started; the first pass starts from the oldest segment, so history back to the first capture is classified; reads `screen_segments` columns `uid, bundle_id, title, url, started_at, ended_at, private` only; key `seg:old:<uid>:<block>`; a missing, locked, zero-byte or unknown-schema file gives `gap` and writes nothing; `brain hours` shows a gap for that hour, never zero.

- [ ] **Step 1:** Failing tests against tempdir copies only: `bridge_reads_no_text_table` (a `screen_text` table with a canary exists; the query plan and output never touch it), `bridge_is_idempotent`, `bridge_gap_on_bad_file` (one case each), `bridge_never_opens_a_real_path`, `bridge_stops_at_switch`, `bridge_backfills_from_the_oldest`, `bridge_reads_a_live_wal_file` (a writer connection in the test commits rows that stay in its WAL), `bridge_skips_locked_weeks`, `bridge_needs_hours_on`.
- [ ] **Step 2:** Implement; green; cold review of the reader (sonnet `omit:adversarial-reviewer`); PR; the live counts run waits on the chief.
