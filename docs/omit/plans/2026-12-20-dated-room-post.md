# Dated Room Post Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A room post can be given a time; the daemon posts it then, and it wakes whoever watches, its own author included.

**Architecture:** A held post is one JSON file in brain's per-machine data folder, made only after every check a post makes now. The daemon loop gains one deadline that lists the held files and posts the due ones through the same writer every post uses. No scheduler, no new process, no new kind of wake.

**Tech Stack:** Rust, `jiff` for times and zones, `uuid` v7, `serde_json`; all already dependencies of `crates/brain`.

**Spec:** `docs/omit/specs/2026-12-16-dated-room-post-design.md`

## Container check

The spec's `## Container check`, kept: a session already wakes on a room post, so this is a held post and one check in the daemon loop that already runs. No scheduler, process, wake kind, recurrence or natural-language dates.

## Global Constraints

- "`--at` takes `YYYY-MM-DD HH:MM` in the machine's time zone, or RFC 3339 with an offset." (spec:24). Stored as a UTC instant in whole seconds. Refused: a bare date, and anything that is neither form.
  - Guard: test: `a_local_time_is_held_as_its_instant`, test: `a_time_that_cannot_be_kept_is_refused_and_nothing_is_held` (T1)
- "A time at or before now is refused. A local time that does not exist or occurs twice (DST) is refused with the advice to give an offset." (spec:24)
  - Guard: test: `a_time_that_cannot_be_kept_is_refused_and_nothing_is_held` (T1)
- "Scheduling runs every check `room::post` makes on room, author, title, text and size, and not the addressee freshness check." (spec:25). One code path: the composer `room::write` uses.
  - Guard: test: `a_time_that_cannot_be_kept_is_refused_and_nothing_is_held`, test: `a_session_cannot_schedule_as_the_owner` (T1)
- A held post is in the data folder, never in the vault, and is not searchable before its time.
  - Guard: test: `a_held_post_is_listed_and_is_in_no_room_and_no_search` (T1)
- A due post is authored `<author> (scheduled)`, carries `scheduled_for` and `scheduled_id`, and is written once.
  - Guard: test: `a_due_post_is_written_once_and_the_held_file_goes`, test: `a_held_file_put_back_is_not_posted_again` (T2)
- A scheduled post is never a reply to an ask.
  - Guard: test: `a_scheduled_post_answers_no_ask` (T4)
- No new dependency, no new process, no new kind of wake: `room_watch.rs` is not edited.
  - Guard: the tasks' `**Files:**` blocks (a ruling).
- Feature, so every behaviour commit is `feat(room): ...`; other commit types as `scripts/semver.sh` lists them. No dashes or emojis in committed text, no attribution. Public repo: made-up names only (ana, bo), no home paths.
  - Guard: CI `semver.sh pr` (commit subjects are typed) and `scripts/no-dashes.sh`. That the type is `feat` and the names are made up is read by the reviewers: no check can tell.

### Codebase care

- Layering doc: `ARCHITECTURE.md` (the Rooms paragraph).
- Patterns: `room::write` is the one writer of a post and the one place `room_guard` is asked; platform file calls only through `brain_platform::fs` (`create_new`, `write_atomic`, `remove`, `Lock::acquire`); test-only intervals through `daemon::test_ms`; time only through the `Clock` passed in.
- Invariants:
  - Every post is written by one writer: keeps the guard and frontmatter rules from being skipped. Binds: T1, T2.
  - A look that fails for one held post goes on to the next: one bad file cannot stop the rest. Binds: T2.
  - Whoever reads and then changes a held file holds `room-scheduled.lock` from the read to the change: a cancel cannot be undone by an error write. Binds: T2, T3.
  - A config or state change is safe while the last released daemon still runs (`CODING_STANDARDS.md`): a new folder `room-scheduled/`, which the released binary never reads, and new frontmatter keys it ignores. Its watch compares the author exactly, so the suffixed author is nobody's own there too. Binds: T1, T2.
- Docs that move: `ARCHITECTURE.md` and `docs/rooms.md` (T5), `docs/commands.md` (T1, T3; the test `the_docs_name_the_commands_the_cli_has` in `cli.rs` requires every command there). The README does not describe `brain room`.

## Where the code is now (read at 194eef61, newer than the spec)

Two things landed after the spec was written; this plan decides them.

- **Posts carry a session** (`room::write` adds `session` from `CLAUDE_CODE_SESSION_ID`, and `room::post` refuses a session posting as the owner). A scheduled post carries **the session that scheduled it**, kept in the held file from that same environment variable. The daemon's own environment is never read for it. A session is refused scheduling as the owner.
- **A room guard** can refuse a post (`guard.check` inside `room::write`). It is asked at scheduling and again at firing. A refusal at firing is a stored failure, like any other.

## Review Focus

- A vault folder that is away at the due time: held, error shown, nothing created where the vault was. T2.
- A body that fits 2 MiB when scheduled but not once the late line is added: refused at scheduling. T5.
- A held file that is not JSON (half written by hand, a future shape): `scheduled` names it, the other posts still fire. T2.
- A daemon started from a shell inside an agent session: its session id is on no scheduled post. T2.
- A time given with an offset and a fraction of a second: kept to the second, so the once check finds its own post. T2.

## Second executor

none

## Not Built

- Recurrence and natural-language dates: the spec's Container check.
- Listing and cancelling over MCP: spec, "Listing and cancelling are CLI only."
- Routing a scheduled post to whoever asked its author: the spec, line 41, says a scheduled post is not a reply. Only addressee copies are made.
- Starting a session that is not running: spec, "What it does not do".
- A per-OS timer (`at`, a launchd job per post): spec, Container check.

## Live check

- [after merge: maintainer] One real post scheduled five minutes ahead with the released build wakes a `room watch --once`.
- [after merge: maintainer] A post due while the machine sleeps is made within 30 s of the wake.
- [after merge: maintainer] A fresh session asked to be reminded in a room at a time calls `room_post` with `at`, over 3 runs; record how many did.

## Handoffs

none

## Library contract

none

## Files

- Create `crates/brain/src/scheduled.rs`: the held post: its shape, `schedule`, `list`, `cancel`, `fire`.
- Create `crates/brain/tests/it/scheduled.rs` (add `mod scheduled;` to `crates/brain/tests/it/main.rs`).
- Modify `docs/commands.md`, `docs/rooms.md`, `crates/brain/src/room.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/slips.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/main.rs`, `ARCHITECTURE.md`, `crates/brain/tests/it/daemon.rs`.

**How to run a test** (every task): `cargo test -p brain --test it scheduled::<name>`; all of them: `scripts/test.sh`.

Red first means: the test is run and seen failing on the line it is about before the code is written. A CLI flag that does not exist yet fails at argument parsing, so for those tests also undo the behaviour once it is in (the mutation named in the step) and read the panic line.

---

### Task 1: Hold a post

**Files:**
- Create: `crates/brain/src/scheduled.rs`, `crates/brain/tests/it/scheduled.rs`
- Modify: `docs/commands.md` (`room scheduled`), `crates/brain/src/room.rs` (`post`, `write`), `crates/brain/src/cli.rs` (`RoomAction`, `room_cmd`), `crates/brain/src/main.rs`, `crates/brain/tests/it/main.rs`

**Interfaces:**
- Consumes: `brain_note::mark::read(root) -> Result<Option<Mark>, MarkError>`, `daemon::running(dirs)`, `brain_platform::fs::{create_dir_private, create_new, Privacy}`.
- Produces, in `room.rs`:

```rust
/// Everything a post is made of. `write` fills `id` and `session` itself.
pub(crate) struct Draft<'a> {
    pub room: &'a str, pub author: &'a str, pub text: &'a str, pub title: Option<&'a str>,
    pub now: Timestamp, pub id: uuid::Uuid, pub session: Option<&'a str>,
    pub extra: &'a [(&'a str, &'a str)],
}
pub(crate) struct Composed { pub title: String, pub note: String, pub base: String }
/// Every check `write` makes, and the note it would write. Writes nothing.
pub(crate) fn compose(guard: &Guard, d: &Draft) -> anyhow::Result<Composed>;
pub(crate) fn write_draft(vault: &Vault, guard: &Guard, d: &Draft) -> anyhow::Result<Posted>;
/// The name rules, and no session signs as its owner.
pub(crate) fn check_author(author: &str, me: &str) -> anyhow::Result<()>;
```

`write` keeps its signature and becomes `write_draft` with `Uuid::now_v7()` and `push::session()`. `post` calls `check_author`. No behaviour of either changes; the existing room tests are the guard.

- Produces, in `scheduled.rs`:

```rust
pub(crate) const HELD: &str = "room-scheduled";          // folder under the data dir
pub(crate) const LOCK: &str = "room-scheduled.lock";
pub(crate) const SUFFIX: &str = " (scheduled)";
pub(crate) const LATE_AFTER: SignedDuration = 5 minutes;
#[derive(Serialize, Deserialize)]
pub(crate) struct Held {
    pub id: Uuid, pub room: String, pub author: String /* as given */, pub title: Option<String>,
    pub text: String, pub kind: Option<String> /* Kind::name */, pub at: Timestamp,
    pub session: Option<String>, pub vault: Uuid, pub room_existed: bool,
    pub error: Option<String>,
}
pub(crate) fn parse_at(at: &str, now: Timestamp, tz: &TimeZone) -> anyhow::Result<Timestamp>;
pub(crate) struct Ask<'a> { room, author, me, text: &str, title: Option<&str>, kind: Option<room::Kind>, at: &str }
pub(crate) fn schedule(vault: &Vault, data: &Path, guard: &Guard, now: Timestamp, ask: &Ask) -> anyhow::Result<Held>;
/// Every held file, soonest first; one that cannot be read comes as its name and why.
pub(crate) fn list(data: &Path) -> anyhow::Result<Vec<Result<Held, (String, String)>>>;
```

A held file is `<HELD>/<id>.json`, made with `create_new` and `Privacy::Private`. `schedule` runs, in order: refuse a text that is empty once trimmed (before anything is appended to it), `check_room`, `check_author`, `parse_at`, the mark's id (none readable refuses), then `compose` of the biggest note firing could write. One function, `fn draft(held: &Held, late: bool, tz)`, returns the text and extra keys both `schedule` and `fire` use; `schedule` composes its late form with the keys of a copy too (`copy_of`, `posted_in`) and the held session, so what is accepted can always be written.

`parse_at` tries `Timestamp` first (RFC 3339 with an offset), else the text must be exactly `YYYY-MM-DD HH:MM` (16 characters, checked before `strptime`, since jiff's civil parse drops an offset and reads a bare date as midnight), resolved with `.to_ambiguous_zoned(..).unambiguous()`; the result is cut to whole seconds.

The late line is `\n(posted late: it was due <YYYY-MM-DD HH:MM +HH:MM>)` in the machine's zone, built by one `fn late_line(at, tz) -> String` that T2 uses too.

CLI: `room post --at <time>` calls `schedule` and prints `held <id> for <at, local with offset>`; when `!daemon::running(dirs)` it also prints `nothing will be posted until brain daemon is running`. The help of `--at` says to open a reminder to yourself with `For <your name>`, since a `--named` watch gives only posts that name the reader. `--room` and `--json` are tested in step 1. `room scheduled [--room <r>] [--json]` prints one line per held post: id, time with offset, room, author, title, then the error if any, or `waits for vault <id>` when the current vault's mark differs, or `the vault is missing`. It is dispatched in `room_cmd` before `Vault::open`; `--room` here is optional with no default.

- [ ] **Step 1: Write the failing tests** in `crates/brain/tests/it/scheduled.rs`, `--now` `2026-11-26T08:00:00Z` (`T`), `TZ` set on every command.
  - `a_held_post_is_listed_and_is_in_no_room_and_no_search`: `room post "For ana: pelicans" --as ana --at <T+1h>`; no file under `rooms/`; `room scheduled` lists room, author `ana`, title; after an index run, a search with rooms included finds an ordinary room post about pelicans and not this one.
  - `a_local_time_is_held_as_its_instant`: under `TZ=Pacific/Auckland`, `--at "2026-11-27 09:00"` holds `at` `2026-11-26T20:00:00Z` and prints `2026-11-27 09:00 +13:00`; `scheduled --room squads --json` lists it and `--room ops` does not; with the vault folder renamed away `scheduled` says `the vault is missing`.
  - `a_vault_with_no_mark_refuses`: delete `.brain`; refused, nothing held.
  - `scheduling_with_no_daemon_says_so_and_still_holds`: output contains `brain daemon` and one held file is in the data folder.
  - `a_time_that_cannot_be_kept_is_refused_and_nothing_is_held`: each exits 1 and holds nothing: a past time, `T` itself, `tomorrow`, `2027-09-26 02:30` and `2027-04-04 02:30`, `2027-01-01` under `TZ=Pacific/Auckland` (the message says to give an offset), empty text, room `Bad Room`, a 49 character author (60 is the limit once suffixed).
  - `a_session_cannot_schedule_as_the_owner`: with `CLAUDE_CODE_SESSION_ID` set and no `--as`, exit 1, stderr holds `cannot post as`, nothing held.
- [ ] **Step 2: Run them; all fail** (unknown argument `--at`).
- [ ] **Step 3: Refactor `room.rs`** to `compose` / `write_draft` / `check_author`; run the `room` and `slips` tests; all pass unchanged.
- [ ] **Step 4: Write `scheduled.rs` and the CLI**, run them; they pass. Mutate: drop `check_author` from `schedule`, see the owner test fail on its assertion; restore.
- [ ] **Step 5: Commit** `feat(room): a post can be held for a time`

### Task 2: Fire due posts from the daemon

**Files:**
- Modify: `crates/brain/src/scheduled.rs`, `crates/brain/src/room.rs`, `crates/brain/src/daemon.rs`
- Test: `crates/brain/tests/it/scheduled.rs`, `crates/brain/tests/it/daemon.rs` (`Daemon::start_at`)

**Interfaces:**
- Consumes: T1's `Held`, `Draft`, `write_draft`, `late_line`; `room::posts_since(vault, room, from)`, `asks::{addressees, Readers}`, `Reading`.
- Produces:

```rust
// room.rs: where `name`'s copy goes; None when it reads `room` or nothing at all.
pub(crate) fn home_of<'a>(readings: &'a [asks::Reading], room: &str) -> Option<&'a str>;
// room.rs: the ids of posts in `room` since `from` with this scheduled_id: Message gains
pub scheduled_id: Option<String>,   // frontmatter key `scheduled_id`; `copy_of` tells original from copy
// scheduled.rs: posts every held post due at `now`; returns how many. Never fails for one post.
pub(crate) fn fire(data: &Path, vault_root: &Path, config: &Config, now: Timestamp, tz: &TimeZone) -> anyhow::Result<usize>;
// daemon.rs test helper
pub(crate) fn start_at(h: &Home, now: &str, env: &[(&str, &str)]) -> Daemon;  // `brain --now <now> daemon`
```

`post` uses `home_of` inside its existing loop, keeping its staleness refusal around it.

`fire` takes `LOCK` for the whole look, then for each readable held file with `at <= now`, oldest first:
1. The vault folder must be one (`is_folder`), before anything is written under it; else fail `the vault is missing`.
2. The mark's id: absent or unreadable is a failure; readable and different means skip silently, file kept.
3. `room_existed` and the room folder is gone: fail `its room is gone`.
4. If an original (`scheduled_id` = held id, no `copy_of`) is in the room since `at`: remove the held file, next.
5. Text is `text`, plus `late_line` when `now - at > LATE_AFTER`, with frontmatter `late: true` then. Extra keys: the kind, `scheduled_for`, `scheduled_id`.
6. Copies first: for each addressee `home_of` gives (no staleness check, no asker routing, a home whose folder is gone is logged), unless that room holds one with this `scheduled_id` since `at`, `write_draft` with a new id, `copy_of` = held id, `posted_in` = room, `session` = the held session.
7. Then the original, `write_draft` with id = held id and `session` = the held session. Remove the held file.
A failure whose text differs from the stored `error` stores it with `write_atomic` and logs one line (a standing failure is said once, as the daemon does elsewhere); either way it goes on. `Config`, and so the guard, is loaded at each look. `list` reads `*.json` files only. A copy that fails is logged and does not stop the original.

Daemon: `let scheduled_every = test_ms("BRAIN_TEST_SCHEDULED_EVERY_MS").unwrap_or(30 s)`; a `next_scheduled: Instant` starting at `Instant::now()`; when due, call `fire` on the loop thread with `clock.now()` and `TimeZone::system()`, then set it again; join it into the `wait` minimum. It runs when the vault is away too, and sits before the slips tick in the turn.

- [ ] **Step 1: Write the failing tests.** Daemons start with `BRAIN_TEST_SCHEDULED_EVERY_MS=100`. Every absence is asserted only after a witness: a second, due post, sorting later, has appeared.
  - `a_due_post_is_written_once_and_the_held_file_goes`: schedule for T+1h, daemon at T+1h+3m: one post in the room `squads`, author `ana (scheduled)`, the title and `post_kind` given at scheduling, `scheduled_for`, `scheduled_id`, no `late`, held folder empty.
  - `a_post_not_yet_due_waits`.
  - `a_post_long_overdue_is_marked_late`: due T+1h, daemon at T+9h: `late: true`, last body line is the late line, first line unchanged.
  - `its_author_is_woken_by_it`: self-addressed `For ana`; after the daemon, `room watch --once --named --peek --as ana` prints it (run first, it marks nothing seen), then plain `room watch --once --as ana` does; control: ana's own ordinary post is not printed, another author's post is (witness).
  - `a_self_addressed_reminder_reaches_the_room_its_author_reads`: ana reads `lane-ana` only, post held in `ops`: a copy in `lane-ana`, and `room watch --once --room lane-ana --as ana` prints it.
  - `a_quiet_addressee_does_not_refuse_a_scheduled_post`: bo last read 3 h before; the scheduled post and its copy to bo's room are written; control: the same text posted now is refused.
  - `a_missing_vault_holds_the_post_and_says_why`: the test holds `room-scheduled.lock` (`brain_platform::fs::Lock`), starts the daemon with a due post held, moves the vault to `trash()` from `crates/brain/tests/it/daemon.rs` (made `pub(crate)`) so the daemon waits and does not follow, then drops the lock: the held JSON's `error` becomes `the vault is missing` and nothing exists at the old path; move it back: posted once.
  - `a_removed_room_stays_removed`: a room deleted after scheduling is not recreated, `scheduled` says `its room is gone`, a second due post behind it for a room that exists is posted, and over two looks the daemon's stderr holds the failure line once.
  - `another_vault_leaves_it_held`: schedule, `init` another vault, `brain index` so it has its mark, schedule a due post there, daemon past both: only the second appears, the first file stays, `scheduled` names the vault it waits for.
  - `a_held_file_put_back_is_not_posted_again`.
  - `a_failed_original_neither_loses_nor_repeats_a_copy`: the text names a made-up client and addresses bo, who reads `lane-bo`; after scheduling, add a room guard that keeps that client out of `ops` (the file `crates/brain/tests/it/room_guard.rs` writes), so only the original is refused; after two looks (two witnesses, one after the other) `lane-bo` holds one copy, `ops` none, and `scheduled` shows the guard's refusal.
  - `a_held_file_that_cannot_be_read_stops_nothing`: put a file `x.json` holding `{` among the held files: the due post fires, `scheduled` names `x.json`.
  - `the_session_is_the_scheduler_s_not_the_daemon_s`: schedule with session `aaaaaaaa-1`, daemon env `CLAUDE_CODE_SESSION_ID=bbbbbbbb-2`: the post says `aaaaaaaa-1`; one scheduled with none has no `session` key.
- [ ] **Step 2: Run; each fails** at its first wait for the post (nothing fires).
- [ ] **Step 3: Implement `home_of`, `scheduled_id`, `fire`, the daemon deadline.** Run the file; all pass. Mutate and read the panic for: the once check (look 4), the copy skip (look 6), the vault-id compare. Restore.
- [ ] **Step 4: Commit** `feat(room): the daemon posts a held post when it falls due`

### Task 3: Cancel

**Files:**
- Modify: `docs/commands.md` (`room cancel`), `crates/brain/src/scheduled.rs`, `crates/brain/src/cli.rs`
- Test: `crates/brain/tests/it/scheduled.rs`

**Interfaces:**
- Consumes: T1's `Held`, `LOCK`; T2's `scheduled_id`.
- Produces: `pub(crate) fn cancel(data: &Path, vault_root: &Path, id: &str) -> anyhow::Result<()>`; `Ok` means removed. Already posted and unknown are errors that say which. CLI `room cancel <id>` prints `cancelled <id>` or exits 1; dispatched before `Vault::open`.

Under `LOCK`. The id is a held file's name as `scheduled` shows it, ASCII letters, digits and dashes only (it becomes a file name), so an unreadable file can be removed too. With the vault there, look in every room for an original (never a copy) with that `scheduled_id` first, held file or not: found means `already posted`, and any leftover file is removed. The room of the held file alone is not enough, since there may be no file. With the vault missing, go by the file.

- [ ] **Step 1: Write the failing tests:** `a_cancelled_post_is_never_posted` (witnessed; also with the vault folder renamed away), `cancelling_after_it_was_posted_says_so` (exit 1, `already posted`; also with the held file put back, file gone), `cancelling_an_unknown_id_is_an_error` (exit 1: a random UUID, and `../x`, which removes nothing), `cancel_waits_for_the_daemon_s_lock` (the test holds `room-scheduled.lock`, spawns `room cancel`, sees it still running after 500 ms, drops the lock, sees it succeed), `a_copy_alone_is_not_already_posted` (the guard setup of the failed-original test in T2: `cancel` succeeds with only the copy made). After a successful cancel, stdout is `cancelled <id>`.
- [ ] **Step 2: Run; they fail** (unknown subcommand `cancel`).
- [ ] **Step 3: Implement; run; pass.** Mutate the posted look out; `cancelling_after_it_was_posted_says_so` fails.
- [ ] **Step 4: Commit** `feat(room): cancel a held post`

### Task 4: A scheduled post is no reply

**Files:**
- Modify: `crates/brain/src/slips.rs` (the `replied` closure in `due`)
- Test: `crates/brain/tests/it/scheduled.rs`

**Interfaces:** Consumes `Message::scheduled_id` (T2).

- [ ] **Step 1: Write the failing test** `a_scheduled_post_answers_no_ask`. The first slips tick sets the time asks are raised from, and only a known reader is owed one, so in order: `--now START unread-asks tick`; ana and bo each `room new` their rooms; ana schedules a post for START+1h whose first line is `For bo`; bo asks `For ana`; a daemon at START+1h runs until the post appears and is killed; `--now START+3h unread-asks tick` raises the slip for ana. Control: the same with an ordinary `For bo` post from ana after the ask raises none.
- [ ] **Step 2: Run; it fails** (no slip is posted).
- [ ] **Step 3: Add `&& p.4.scheduled_id.is_none()` to `replied`.** Run; pass.
- [ ] **Step 4: Commit** `feat(room): a scheduled post is not an answer to an ask`

### Task 5: `room_post` takes `at`, and the docs

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`RoomPostArgs`, `room_post`), `ARCHITECTURE.md`, `docs/rooms.md`
- Test: `crates/brain/tests/it/mcp.rs`

**Interfaces:** Consumes `scheduled::{schedule, Ask}` and `daemon::running`.

`RoomPostArgs` gains `/// Post it then instead of now: "YYYY-MM-DD HH:MM" in this computer's time, or RFC 3339. Open a reminder to yourself with "For <your name>".` `at: Option<String>`, with `#[serde(skip_serializing_if = "Option::is_none")]`: the call record serialises the whole struct, and `calls.rs` pins its shape. The reply is `Held <id> for <time> in <room>.`, plus the no-daemon line when it applies. The tool's description gains: `With at, it is posted later: use it to be reminded, or to have another session woken, at a time.`

- [ ] **Step 1: Write the failing test** `room_post_with_at_holds_and_without_it_posts_now` in `mcp.rs` (tests), following the file's existing `room_post` test: with `at`, the reply starts `Held `, one held file, no room file; without, `Posted to `. And `room_post_with_at_refuses_a_text_that_would_not_fit_when_late`: a text a few bytes under 2 MiB with the frontmatter (too long for a command line, so it goes over MCP) is taken without the late line's room and so is refused with `at`, nothing held.
- [ ] **Step 2: Run; it fails** (the `at` argument is ignored and the post is made now).
- [ ] **Step 3: Implement. Add to the Rooms paragraph of `ARCHITECTURE.md`:** where held posts live, that the daemon looks every 30 s by wall clock, the suffixed author, the held session, and that a scheduled post is no reply. In `docs/rooms.md`, say `--at`, `scheduled`, `cancel` and `room_post`'s `at`. Run `scripts/test.sh`, `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`; all clean.
- [ ] **Step 4: Commit** `feat(room): room_post can hold a post for a time`

## After the merge: the release port

Not part of the main PR. The merged behaviour is ported by hand to a branch off the latest release and released from there, with its own reviews and CI, while the main branch cannot be released. Posts on that line carry no session, so the port drops `session` from `Held` and its test.
