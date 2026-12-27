# Room post from stdin Implementation Plan

> **For agentic workers:** Use omit:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `brain room post --stdin` reads the post's text from stdin, so a script can post a body without putting it in the process's arguments, where any user on the machine can read it with `ps`.

**Architecture:** One change in the CLI (`crates/brain/src/cli.rs`, `RoomAction::Post`): a `--stdin` flag, and the positional `text` becomes optional, required unless `--stdin` is given and refused alongside it. With `--stdin`, the text is stdin read to its end, at most `MAX_NOTE_BYTES + 1` bytes. Everything after it (`room::post`, the guard, the empty check at `room.rs:327`, addressee copies) is unchanged, since it receives the same `&str`.

**Tech Stack:** Rust; clap 4 (`required_unless_present`, `conflicts_with`); `std::io::Read`. No new dependency.

**Spec:** none; the requirement is one line from the operator: a post body must not be readable by another local user while it posts. Principle 5 (local first: a post's text leaves the poster's process only to the room) and principle 2 (no wait: reading stdin adds none).

## Container check

No cache, IPC or storage layer. The text reaches `room::post` by the same path as before. MCP `room_post` already takes its text over JSON-RPC, never argv, so a session can use it today; the flag is for scripts and shell posts, which are most posts the operator's tooling makes.

A bare `-` was considered and rejected: the last release, given `-`, posts the one character `-` and exits 0, so a body would be lost with no error. A new flag is a name the last release cannot see: it refuses it with exit 2 (`CODING_STANDARDS.md`, "safe while the last released daemon still runs").

## Global Constraints

- `--stdin` reads the text from stdin; a positional text is posted as given, `-` included. Guard: test: `room_post_stdin_reads_the_text` and test: `room_post_text_dash_is_posted_as_given`.
- `--stdin` with a positional text is refused, and no text at all is refused. Guard: test: `room_post_stdin_with_text_is_refused` and test: `room_post_without_text_or_stdin_is_refused`.
- An empty or whitespace-only stdin is refused with exit 1 and `empty` in stderr, and nothing is posted. Guard: test: `room_post_stdin_empty_posts_nothing`.
- A stdin over `MAX_NOTE_BYTES` is refused with `at most 2 MiB` by a length check on the raw bytes, before the trim and the UTF-8 decode, so neither can hide a cut (whitespace just before the cut, or a character straddling it). Non-UTF-8 stdin is refused. Guard: test: `room_post_stdin_over_the_note_cap_posts_nothing` (three inputs) and test: `room_post_stdin_not_utf8_posts_nothing`.
- A leading byte order mark is dropped, so a file saved with one keeps its `For <name>:` address line. Guard: test: `room_post_stdin_drops_a_leading_byte_order_mark`.
- The flag is a CLI meaning only; `room::post` and MCP `room_post` are unchanged. Guard: the existing MCP room tests.
- Not a test: that a body never reaches argv. A body sent on stdin never reaches the process's arguments whatever brain does, so a `ps` test of brain could not fail. What holds the property is the caller using `--stdin`; that is checked live on the caller's side (Handoffs).

Codebase care:
- layering: `ARCHITECTURE.md`, rooms under "Processes"; the CLI parses, `room` writes.
- patterns: tests in `crates/brain/tests/it/room.rs` through the harness `brain()` command (`tests/it/main.rs`); stdin with `write_stdin`, as in `tests/it/brief.rs:74`.
- registry: `CODING_STANDARDS.md` release-safety, met by a new flag name.
- docs: `docs/rooms.md` gains one line on `--stdin`, marked "(from the next release)" (principle 8).
- size: `cli.rs` is already over the 500-line guideline; this adds a few lines and does not restructure it. The PR says so.

## Task 1: `room post --stdin`

**Files:**
- Modify: `crates/brain/src/cli.rs` (`RoomAction::Post` fields and doc comments, and the handler near line 1571)
- Modify: `crates/brain/tests/it/room.rs`
- Modify: `docs/rooms.md`

- [ ] **Step 1: failing tests** in `room.rs`:
  - `room_post_stdin_reads_the_text`: `room post --stdin --room lane-bo --as bo` with a two-line body on stdin; `room read` shows the body, titled by its first line.
  - `room_post_text_dash_is_posted_as_given`: `room post - --room lane-bo --as bo` posts `-`.
  - `room_post_stdin_with_text_is_refused`: `room post x --stdin` exits 2; the room has no post.
  - `room_post_without_text_or_stdin_is_refused`: `room post --room lane-bo` exits 2.
  - `room_post_stdin_empty_posts_nothing`: stdin `""` and stdin `"  \n"` each exit 1 with `empty` in stderr; the room has no post.
  - `room_post_stdin_over_the_note_cap_posts_nothing`: three inputs each exit 1 with `at most 2 MiB`, no post: `MAX_NOTE_BYTES + 1` bytes; text then whitespace across the cut then a tail; a run of a two-byte character past the cap.
  - `room_post_stdin_not_utf8_posts_nothing`: exit 1, no post.
  - `room_post_stdin_stops_reading_at_the_cap`: `MAX_NOTE_BYTES + 1` bytes with stdin left open; brain exits 1 within 30 s, which only a bounded read can do.
  - `room_post_stdin_drops_a_leading_byte_order_mark`: a BOM then `For ana: ...` is copied to lane-ana.

  Run `scripts/test.sh -E 'test(room_post_stdin) | test(room_post_text_dash) | test(room_post_without)'`. Expected: the stdin tests FAIL (`--stdin` is unknown); the dash, both-given and neither-given tests already pass and pin the shape.
- [ ] **Step 2:** `text: Option<String>` with `required_unless_present = "stdin"`, and `#[arg(long, conflicts_with = "text")] stdin: bool`, each with a doc comment. In the handler, the text is the positional, or stdin read to bytes through `take(MAX_NOTE_BYTES + 1)`, refused over `MAX_NOTE_BYTES`, decoded as UTF-8, with a leading BOM dropped.
- [ ] **Step 3:** Run the new tests, then `scripts/test.sh -E 'binary(it) & test(room)'`. Expected: PASS. `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo fmt --check` clean.
- [ ] **Step 4:** Commit: `feat(room): room post --stdin reads the text from stdin, so a script's post never sits in ps`

## Handoffs

- To the omit operator's lanes, once the installed brain has this release: the cross-account template switches from `"$(cat file)"` to `--stdin < file`, and its live check is one real post with `ps -ww -o command=` of the posting process showing no body.

## Not Built

- A bare `-`: the last release posts it silently (Container check).
- A `--file` flag: stdin covers it (`--stdin < file`).
- A change to `room::post` or the MCP tools: they never took text from argv.
