# Live rooms, part 1 (one machine) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A session hears a room post within 1 s, with no polling loop: `brain room watch`, woken by the room folder's own file events, started by the agent from a new `room_join` MCP tool.

**Architecture:**
- `room::read_new` gains a `keep` filter, applied before the page is cut.
- A new module, `room_watch.rs`, holds a raw `notify` watcher on the room's folder. On each event, or each 60 s re-read, it prints every kept unseen post as one fenced line, and marks seen only what it wrote.
- `brain-platform` gains the check for a reader that has gone.
- `room_join` in the MCP server replies with what is new, then the watch command.

**Tech Stack:** Rust 1.99.1, notify 9 (already a dependency of `brain`), rustix 1.1 (already in `brain-platform`; gains its `event` feature), rmcp 3.11.

**Spec:** `docs/omit/specs/2026-12-07-live-rooms-design.md` (part 1 only; part 2 waits for sync)

## Global Constraints

- "It starts no process on a timer, nothing waits on it, and a session stays idle until a post arrives." (spec:19)
  - Guard: test: `a_deaf_watch_hears_nothing_until_its_reread` (T3): with the watcher deaf, no post arrives within 5 s, so nothing polls faster than the re-read. The harness (T5) samples the children a watch starts while idle, and must report 0.
- "That includes the Monitor line, so a post never reaches the model as bare text, even when nobody asked for it." (spec:25)
  - Guard: test: `a_watched_post_is_one_fenced_line` (T3) posts a body holding `<b>`, a newline and `</post>`, and asserts one line, escaped, with `&#10;`.
- "Part 1 reads and writes only the person's own vault and data folder, and sends nothing off the machine." (spec:22)
  - Guard: `room_watch.rs` imports no network crate. Held by the reviewer, because a test cannot see an absent socket.
- "**Instructions.** The server's instructions stay as they are." (spec:110)
  - Guard: test: `the_instructions_fit_what_claude_code_keeps` (existing, tests/it/mcp.rs:312-318), under 2,048 characters. The reviewer checks the diff leaves `INSTRUCTIONS` untouched.

**Codebase care**
- Layering doc: `ARCHITECTURE.md`. Platform `cfg` lives only in `brain-platform` (repo rule in `crates/brain-repo-rules`).
- Patterns to follow:
  - Fencing goes through `mcp::fence_post` (crates/brain/src/mcp.rs:305), the one fence for posts. The CLI calls it and spells no fence of its own.
  - The room folder comes from `room::folder` (crates/brain/src/room.rs:139); make it `pub(crate)`.
  - Links are refused with `refuse_link` (room.rs:143) before any read.
  - Locks: `brain_platform::fs::Lock::try_acquire` (crates/brain-platform/src/fs.rs:331).
  - Per-reader files are named by `seen_file`'s hash (room.rs:243). The watch lock reuses that hash with a `.watch` suffix, so the scheme is never spelled twice.
- Invariants:
  - A post is marked seen only after its line is written (own posts excepted, never written). Prevents: a post lost to a closed reader, up to what the pipe buffer already took. Binds: T1, T3.
  - Every file write goes through `brain-platform` fs (repo rule `file_writes_live_in_the_platform_crate`). Binds: T2, T3.
  - `room_new` and `brain room new` keep everything, so their replies do not change. Prevents: a silent change to an existing door. Binds: T1, T4.
  - The watcher wakes only on create, modify and remove events (`EventKindMask::CORE`) for names not starting with `.`. Prevents: a watch that wakes itself on its own reads (inotify open and close events). Binds: T3.
- Registry classes:
  - R1 duplicated-knowledge: one fence, one folder function, one seen hash. Binds T3 and T4.
  - R11: a post file that cannot be read is fenced `unreadable`, never dropped (T1, T3).
  - R14: `keep` has two kinds of caller, keep-all and the watch filter. `--named` and `--once` each have a named caller (Monitor and Bash background). `out: impl Write` has the CLI and the failing-writer unit test.
  - R19: `reader_gone` writes nothing.
- Docs that move: the mcp.rs module doc (tool count and list), the ARCHITECTURE rooms line if it lists room commands. README waits for the release (Not Built).

## Review Focus

1. **A burst.** More than a page waits. All of it prints, oldest first, across pages, none twice. Pin: test: `a_burst_prints_every_post_once_in_order` (T3).
2. **Ten posts in one second.** `-2` sorts before `-10`. Pin: test: `a_tenth_post_in_one_second_sorts_after_the_second` (T1).
3. **A post file removed or made unreadable before the watch reads it.** It prints the `unreadable` fence, and the watch goes on. Pin: test: `an_unreadable_post_is_fenced_and_the_watch_goes_on` (T3), which plants a file of bytes that are not UTF-8.
4. **`rooms/` or the room folder is a link.** The watch refuses before it watches. Pin: test: `a_watch_refuses_a_linked_room` (T3), unix only.
5. **A bad room name or reader name.** Refused, exit 1, nothing created. Pin: test: `a_watch_refuses_a_bad_room_name` (T3).

## Second executor

none

## Not Built

- README lines for `room_join` and `watch`. Vision 8: a public line says only what the published release does. The release PR updates the tool count and the rooms section, as #11 did for 0.2.3.
- Push through `claude/channel` or the session inbox socket. The spec's "Not in part 1": one is a research preview, the other's wire format is undocumented.
- Usage counts for rooms: the spec defers them to part 2.
- Part 2: waits for sync (the chief of staff's ruling, 7 Dec 09:35).

## Live check

- `room_join` then Monitor, in a real Claude Code session with this build's MCP server: a post from another terminal arrives as a Monitor event in under 1 s. Owner: this lane, Task 6.
- A Monitor deadline, or a session end, ends or abandons the watch. The next watch under the name takes over, and a post made in between arrives after it. Owner: Task 6.
- The `--once` path from a Bash background command wakes the session on a post. Owner: Task 6.

## Handoffs

- The chief of staff gets the PR number, and the before and after figures, in chief-inbox once CI is green.
- The lane template (`~/.claude-bot/templates/cross-account-messages.md`) and `chief-inbox-watch.sh` gain `brain room watch --once` only after a release. The chief of staff owns that change; it is posted with the PR.

## Library contract

**notify 9.0.0**

| question | answer | library file:line |
|---|---|---|
| Backend on macOS | FsEventWatcher (FSEvents), with the default features | notify-9.0.0/src/lib.rs:647-648 |
| Flags | FileEvents, NoDefer, WatchRoot: the first event arrives without a latency wait | notify-9.0.0/src/fsevent.rs:435-437 |
| Event kinds by default | Includes access (open and close) events; `with_event_kinds(EventKindMask::CORE)` limits them to create, modify and remove | notify-9.0.0/src/config.rs:266-278; daemon.rs:813-817 |
| How a rename into the folder shows | `Modify(Name(_))` on the new path; the `.brain-` temp path is seen too, and the name filter drops it | fsevent.rs:319-345 |
| What it holds in memory only | events not yet received from the channel; a dropped watcher stops delivery | (mpsc channel; daemon.rs:762-768) |
| A setter for symlinks | `with_follow_symlinks(false)` | notify-9.0.0/src/config.rs:144 |

**rustix 1.1.6:** `event::poll` with a zero timeout returns at once; asking for `OUT` is what makes macOS report `HUP` on a pipe whose reader closed. Library sources in ~/.cargo/registry; the T2 test is the proof on each platform CI runs.

**rmcp 3.11.0:** no new library surface. `room_join` is a tool like `room_new` (mcp.rs:914-945).

---

### Task 1: `read_new` keeps only what its caller wants, under a lock of its own

**Files:**
- Modify: `crates/brain/src/room.rs`
  - `read_new` (room.rs:249-306) gains its `keep` filter and takes a per-pair lock.
  - `post_names`' sort (room.rs:175) orders `-2` before `-10`.
  - `folder`, `refuse_link` and `seen_file` become `pub(crate)`.
- Modify: `crates/brain/src/cli.rs` (`RoomAction::New` passes `room::keep_all`), `crates/brain/src/mcp.rs:924` (`room_new` passes `room::keep_all`)
- Test: `crates/brain/src/room.rs` (`#[cfg(test)] mod tests`, a module of the `brain` binary)

**Interfaces:**
- Produces:
  - `pub fn read_new<T>(vault: &Vault, data: &Path, room: &str, reader: &str, keep: impl Fn(&Post) -> bool, render: impl FnOnce(&Page) -> (T, usize)) -> anyhow::Result<T>`.
    - The page holds only kept unseen posts, oldest first, at most `PAGE`.
    - `more` counts the kept unseen posts beyond the page.
    - `render` returns how many from the front of the page count as shown.
    - The lock is `data/<seen_file hash>.lock`, replacing `rooms.lock`.
  - `pub fn keep_all(_: &Post) -> bool`.
  - `pub(crate) fn folder(room: &str) -> PathBuf`, `pub(crate) fn refuse_link(..)`, `pub(crate) fn seen_file(room: &str, reader: &str) -> PathBuf`.

- [ ] **Step 1: Write the failing tests**
  - `a_skipped_post_stays_unseen`: posts by a, b and c. `keep` = author is not "b" pages two. Then `keep_all` returns exactly b's.
  - `a_kept_post_behind_a_full_page_of_skipped_ones_is_found`: 60 posts by "x", then one by "y". `keep` = author is "y" returns that one, with `more == 0`.
  - `a_tenth_post_in_one_second_sorts_after_the_second`: names `T-x.md`, `T-x-2.md`, `T-x-10.md` are ordered base, 2, 10.
  - `a_held_reader_does_not_hold_another`: hold one pair's lock in the test. `read_new` for another reader in the same room returns at once (within 2 s).
- [ ] **Step 2: Run them to see them fail**
  - Run: `cargo nextest run -p brain --bin brain room::tests`
  - Expected: they fail to compile (`read_new` takes 5 arguments).
- [ ] **Step 3: Implement it**
  - Read each unseen name's post once, filter by `keep`, take `PAGE`.
  - Sort by the base name, then by the number after the last `-` when that part is all digits.
- [ ] **Step 4: Run them, then the room and mcp suites**
  - Run: `cargo nextest run -p brain --bin brain room::tests` and `cargo nextest run -p brain --test it room:: mcp::`
  - Expected: all pass.
- [ ] **Step 5: Commit**
  - `fix(room): read_new keeps only the posts its caller wants, and same-second posts sort by number`

### Task 2: platform pieces: a reader that has gone, and a plain folder

**Files:**
- Modify: `crates/brain-platform/Cargo.toml` (rustix features gain `"event"`, and `"pipe"` for the test)
- Modify: `crates/brain-platform/src/process.rs`, `crates/brain-platform/src/fs.rs`

**Interfaces:**
- Produces: `pub fn reader_gone(fd: impl std::os::fd::AsFd) -> bool` under `#[cfg(unix)]`.
  - It is a `rustix::event::poll` on the fd, asking for `OUT` with a zero timeout. It returns true when revents holds `HUP` or `ERR`. It writes nothing.
  - Under `#[cfg(not(unix))]`, `pub fn reader_gone<T>(_: T) -> bool { false }`: Windows learns at the next write.
- Produces: `pub fn create_dirs(root: &Path, rel: &Path) -> io::Result<()>` in fs.rs.
  - It makes each missing part of `rel` under `root` as an ordinary folder.
  - Through `checked` (fs.rs:34), it refuses a link anywhere on the way.

- [ ] **Step 1: Write the failing tests**
  - `a_closed_pipe_reader_is_gone` (unix): an open reader means not gone; a dropped reader means gone.
  - `create_dirs_makes_each_part_and_refuses_a_link` (unix): `a/b` made under a temp root. A `link -> elsewhere` at `a` fails, and nothing is made under `elsewhere`.
- [ ] **Step 2: Run them to see them fail**
  - Run: `cargo nextest run -p brain-platform a_closed_pipe_reader_is_gone create_dirs_makes_each_part_and_refuses_a_link`
  - Expected: a compile error.
- [ ] **Step 3: Implement both.**
- [ ] **Step 4: Run them.**
  - Expected: PASS on macOS. Linux runs in CI.
- [ ] **Step 5: Commit**
  - `feat(platform): tell whether a pipe's reader has gone, and make a plain folder`

### Task 3: `brain room watch`

**Files:**
- Create: `crates/brain/src/room_watch.rs` (`mod room_watch;` in main.rs beside `mod room;`)
- Modify: `crates/brain/src/cli.rs` (`RoomAction::Watch` and its arm in `room_cmd`), `crates/brain/src/room.rs` (`pub fn names(text: &str, name: &str) -> bool`)
- Test: `crates/brain/tests/it/room.rs`; unit tests in `crates/brain/src/room_watch.rs` and `room.rs`

**Interfaces:**
- Consumes: T1 `read_new`, `folder`, `refuse_link` and `seen_file`; T2 `reader_gone` and `create_dirs`; `mcp::fence_post(&Post) -> String`.
- Produces: `brain room watch [--room R] [--as NAME] [--named] [--once]`. Defaults as `new`: room `squads`, and `--as` from config `me`.
  - `pub fn watch(vault: &Vault, data: &Path, room: &str, reader: &str, named: bool, once: bool, out: &mut impl Write) -> anyhow::Result<()>`.
  - The CLI passes stdout. The unit test passes a writer that fails, which is the second caller.

**Behaviour, in order:**
1. Check the room and reader names, `refuse_link` `rooms/` and the room folder, then `create_dirs` the room folder.
2. Write a fresh uuid into `data/<seen_file hash>.watch` (with `write_atomic`, private).
3. Start a `notify::RecommendedWatcher`.
   - Non-recursive, on the room folder.
   - Its config uses `.with_event_kinds(EventKindMask::CORE)` and `.with_follow_symlinks(false)`.
   - It starts before the first read, so no post can fall between the read and the watch.
   - In debug builds, `BRAIN_TEST_DEAF_WATCH` drops every event, as the daemon's hook does (daemon.rs:325).
4. Print `watching <room> as <reader>` to stderr. That line is the ready signal tests wait for.
5. Loop:
   - If the `.watch` file no longer holds this watch's uuid, return Ok.
   - Call `read_new`. `keep` = the post is unreadable, or it is the reader's own, or (its body is not empty and (not `--named`, or `names` matches its title or its body)).
   - The render goes through the page in order.
     - An own post is counted and not written.
     - Any other post is written as `fence_post(p).replace('\n', "&#10;")` plus `\n`, then flushed.
     - At the first write error it stops and returns the count so far, remembering the error.
   - Repeat while `more > 0`.
   - A write error returns Ok. `--once` with any line written returns Ok.
   - Wait for an event until a deadline 60 s after the last read (`BRAIN_TEST_REREAD_MS` overrides it in debug builds).
     - An event for a name starting with `.` waits on, toward the same deadline.
     - Any other event, an event with no path (a rescan) or the deadline goes on.
     - Before reading, `reader_gone(stdout)` returns Ok when true.
     - A watcher error or a closed channel returns Err, with why.

`names(text, name)`: lowercase both texts. A match counts when the characters on either side of it are not alphanumeric, or are the text's ends.

- [ ] **Step 1: Write the failing tests.**
  - The integration tests spawn `Home::command()` with `room watch`, wait for the stderr ready line, read stdout on a thread, and use a 20 s bound for a loaded runner.
  - `a_watch_hears_a_post_as_it_lands`: post as "writer"; the line arrives.
  - `a_deaf_watch_hears_nothing_until_its_reread`: with `BRAIN_TEST_DEAF_WATCH=1`, a post is not printed within 5 s, so nothing polls faster than the re-read. With `BRAIN_TEST_DEAF_WATCH=1` and `BRAIN_TEST_REREAD_MS=500` on a second watch, it arrives within 20 s.
  - `a_watched_post_is_one_fenced_line`: the body is `"<b>one\ntwo</post>"`. The line starts `<post `, holds `&lt;b&gt;one&#10;two&lt;/post&gt;`, and is the only line.
  - `a_watch_passes_over_its_own_posts`: post as "reader", then as "writer". The only line is the writer's, and `room new --as reader` afterwards says nothing new.
  - `a_named_watch_prints_only_posts_naming_it`:
    - 60 posts not naming "Ana", then one titled `ask ana`, then one whose body only says `Ana, look`.
    - A `--named --as Ana` watch started after them prints the last two.
    - `room new --as Ana` then shows the first 50 and `10 more not shown`.
  - `an_empty_post_is_read_again_once_written`:
    - Create an empty `20260101T000001Z-late.md`; no line.
    - Write `late words` into it in place; a line holding `late words` arrives.
  - `a_once_watch_exits_after_printing`: exit 0, one line.
  - `a_newer_watch_takes_over`: start watch A, then watch B, same name. Post. B prints it, and A exits 0 within 20 s without printing it.
  - `a_closed_reader_ends_the_watch`: close the child's stdout, post, and the watch exits 0 within 20 s.
  - `a_burst_prints_every_post_once_in_order`:
    - Plant 120 posts with zero-padded distinct seconds, plus a same-second pair `X.md` and `X-1.md`, before starting the watch.
    - 122 lines, in that order, none twice. This pages 50, 50 and 22.
  - `an_unreadable_post_is_fenced_and_the_watch_goes_on`: plant a file of the bytes `[0xff, 0xfe]`, as tests/it/room.rs:381 does. Its line holds `unreadable=`, and a later post still arrives.
  - `a_watch_refuses_a_linked_room` (`#[cfg(unix)]`): `rooms/squads` is a symlink. Exit 1, no line.
  - `a_watch_refuses_a_bad_room_name`: `--room ../x`. Exit 1, and no `rooms` folder is made.
  - Unit, room_watch.rs: `a_failed_write_marks_only_what_was_written`. Three posts, and a writer that fails on its second line. `watch` returns Ok, and `read_new` with `keep_all` afterwards returns the second and third.
  - Unit, room.rs: `names_matches_whole_words_only`.
    - Matches: `names("ask Ana now", "ana")` and `names("chief of staff: go", "Chief of Staff")`.
    - No match: `!names("banana", "ana")`.
- [ ] **Step 2: Run them to see them fail**
  - Run: `cargo nextest run -p brain --test it room::` and `cargo nextest run -p brain --bin brain room`
  - Expected: they fail (clap rejects `watch`, and `names` is undefined).
- [ ] **Step 3: Implement** `watch`, `names` and the CLI arm.
- [ ] **Step 4: Run them, the same two commands**
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `feat(room): brain room watch hears a room as posts land`

### Task 4: `room_join`

**Files:**
- Modify: `crates/brain/src/mcp.rs`
  - Add `RoomJoinArgs` and the `room_join` tool beside `room_new`.
  - Extract `room_new`'s render into `fn new_reply(name: &str, page: &Page) -> (String, usize)`, used by both.
  - Update the module doc to sixteen tools, naming `room_join`.
- Test: `crates/brain/tests/it/mcp.rs`
  - Rename `the_server_lists_the_fifteen_tools` to `the_server_lists_the_sixteen_tools` and add `room_join`.
  - Add the new tests.

**Interfaces:**
- Produces: `room_join(room?, as?, named?)`.
- The reply:
  - `new_reply`'s text, then a blank line.
  - `Hear it live: run this with your Monitor tool, and run it again when the Monitor's time runs out:`
  - The command line.
  - `With no Monitor tool, run it in the background with --once added and run it again after each post; with neither, call room_new at the start of each turn.`
- The command line:
  - `[BRAIN_HOME=<q> ]<q current_exe> room watch --room <q room> --as <q reader>[ --named]`.
  - `<q x>` is `x` in single quotes, with each `'` written `'\''`.
  - The `BRAIN_HOME=` prefix appears when the server's environment holds `BRAIN_HOME`.
- The tool description: `Join a room and hear its posts as they land: gives what is new, then the command that wakes this session on each new post. Use it when this session should follow a room.`

- [ ] **Step 1: Write the failing tests**
  - `room_join_gives_what_is_new_then_the_watch_command`:
    - Post as "chief". `room_join` with `as` "lane".
    - The reply holds the fenced post, then a line that starts `BRAIN_HOME='<the test's home>' '` and ends ` room watch --room 'squads' --as 'lane'`.
    - A following `room_new` as "lane" says `Nothing new in squads.`
  - `room_join_reads_as_the_server_name_by_default`: a server started `--as "board"`. The line ends `--as 'board'`.
  - `room_join_quotes_a_name_with_a_quote`: `as` = `o'brien`. The line holds `--as 'o'\''brien'`.
  - `room_join_named_adds_the_flag`: the line ends ` --named`.
  - The tools/list test, updated as above.
- [ ] **Step 2: Run them to see them fail**
  - Run: `cargo nextest run -p brain --test it mcp::`
  - Expected: FAIL, unknown tool.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them**
  - Run: `cargo nextest run -p brain --test it mcp::`
  - Expected: PASS, including `the_instructions_fit_what_claude_code_keeps`.
- [ ] **Step 5: Commit**
  - `feat(mcp): room_join gives what is new and the command that hears the room live`

### Task 5: measure after; the counted before; the spec's last figures

**Files:**
- Modify: `scripts/room-wake.py`
  - Commit the `--posts 0` change already in the worktree.
  - Count watch-mode processes by sampling the watch's children (`pgrep -P <pid>`) every second of the idle window, not as a constant.
- Modify: `docs/omit/specs/2026-12-07-live-rooms-design.md`: fill `BEFORE_PROCS` from the counted poll run, and add an "After" list beside "Measured today".

- [ ] **Step 1:** Check `uptime`, then `cargo build --release -p brain`.
- [ ] **Step 2:** Run `python3 -I scripts/room-wake.py --brain target/release/brain watch`.
  - Expected: median and worst under 1 s, and `0 processes started by a timer`.
- [ ] **Step 3:** Fill the spec from that run and from the counted poll run (`--posts 0 --idle 600 poll`, already running on 7 Dec). Keep both outputs for the PR body.
- [ ] **Step 4: Commit**
  - `docs: live rooms before and after, from the same script`

### Task 6: live check in a real session

- [ ] With this build's binary, on a scratch HOME and BRAIN_HOME (never the person's rooms), run `claude -p` with an MCP config naming this build as the brain server, and a prompt to call `room_join` and run what it says with Monitor.
  - Post from a terminal. Ledger the latency seen.
  - Let the watch end and restart it. A post made in between arrives after the restart.
  - Run the `--once` path from a Bash background command the same way.
  - Ledger each as `Live check: <item>: <what was seen>`.
