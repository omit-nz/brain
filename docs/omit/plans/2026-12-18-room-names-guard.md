# Room names guard Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A post that names a client is never written into a guarded room.

**Architecture:** Every post brain writes goes through `room::write` (`crates/brain/src/room.rs:309`), so the check is there, once. A `Guard` loaded from `rooms-guard.toml` rides on `Config`; `post` and `write` take it, so a new writer cannot compile without one.

**Tech Stack:** Rust; `regex`, `unicode-normalization`, `toml`, `serde`, all already dependencies of `crates/brain`.

**Spec:** `docs/omit/specs/2026-12-18-room-names-guard-design.md`

## Container check

The spec adds no cache, IPC or storage layer. A separate vault for the guarded model was considered and rejected (spec, "Not a second vault"). The one new file is configuration; it is a file of its own because of what an older release does to `config.toml` (spec, "What it does").

## Global Constraints

- No real client name, client slug or client folder path in any test, doc, fixture, default or PR text. Guard: ruled at final review over the diff; made-up names only.
- The refusal never holds the matched word. Guard: test: `a_guarded_room_refuses_a_listed_name_and_never_says_it`
- Fails closed. Guard: test: `a_guarded_room_with_no_readable_list_refuses_every_post`, test: `a_guard_file_that_does_not_parse_refuses_every_post`
- With no guard file nothing changes. Guard: the existing room tests.

Codebase care:
- layering: `ARCHITECTURE.md`; rooms are under "Processes".
- patterns: config is loaded through `Config::find`; invisible characters are `room::UNSEEN` (`crates/brain/src/room.rs:92`).
- invariants: one writer of posts, `room::write`; Prevents a path round the guard; Binds: T2.
- registry: `CODING_STANDARDS.md` "safe while the last released daemon still runs"; Binds: T2 (a new file name it never writes).
- docs: `docs/rooms.md`, `ARCHITECTURE.md`.

## Review Focus

- A name written with another dash or a control character inside, or only visible in the file name made from the title: refused. Pinned in T1 and T2.
- A list saved with CRLF ends or a byte order mark: names still match. Pinned in T1.
- A name of punctuation only on a list: ignored, never matching every post. Pinned in T1.
- A client folder added with no list yet, a linked one included: posts refused, naming the file. Pinned in T2.
- An unread ask whose quoted title names a client, bound for a guarded room: not written, the other asks still post. Pinned in T2.
- A post to an open room copied into a guarded one: the original stays, the copy is named as not made. Pinned in T2.

## Second executor

none

## Not Built

- A check of hand-written or edited posts: the spec's Limits.
- A check of `config.toml` keys: replaced by the separate file.

## Live check

- [after merge: maintainer] With a release holding this installed, a post of a made-up listed name into a guarded room is refused on this Mac.

## Handoffs

- maintainer: the guard file to write on each computer and that it holds only from the release that carries it.

## Library contract

none

---

### Task 1: the guard

**Files:**
- Create: `crates/brain/src/room_guard.rs`, `crates/brain/tests/fixtures/client-names.json`
- Modify: `crates/brain/src/main.rs` (`mod room_guard;`; `lib.rs` cannot see `room`), `crates/brain/src/room.rs` (`UNSEEN` becomes `pub(crate)`)

**Interfaces:**
- Produces: `pub struct Guard` (`Default` guards nothing; `Clone`, `Debug`); `Guard::load(config_dir: &Path) -> Guard`; `pub fn check(&self, room: &str, said: &[&str]) -> anyhow::Result<()>`; `pub fn broken(&self) -> Option<&str>`; `pub(crate) const FILE: &str = "rooms-guard.toml"`.
- A private `matcher(list: &str) -> Option<Regex>`, one for each list: `None` when the list holds no usable name, which refuses, so one empty list among several is refused. Text and names have `UNSEEN` characters removed, then NFC. A name is split on the separator class `[\s_\p{Pd}\p{Cc}\x{2212}]`, each part `regex::escape`d, joined by that class any number of times, matched `(?i)` between start, end or a character that is neither `\p{L}` nor `\p{N}`.
- The file: both keys required, `guarded` not empty, `deny_unknown_fields`. Each `guarded` entry is a room name with an optional closing `*`. Missing is judged by `symlink_metadata`, so a dangling link is broken and not missing; missing is `Default`, anything else that fails is the broken state. A parse error is said without quoting the file.
- A `*` part takes every directory entry that is not a plain file (not `is_folder`, which skips links); any error refuses.
- Refusals: `refused: names a client in <list>`, `refused: <list> is missing, empty or unreadable`, `refused: <guard file> cannot be used: <why>`.

- [ ] **Step 1: the fixture and failing tests.** `the_matcher_agrees_with_the_shared_fixture`: the JSON is `{"names": [...], "match": [...], "miss": [...]}` of made-up names, holding only what the omit plugin's matcher also does: case; spaces, hyphens, underscores and none; accents composed and decomposed; a name against a digit or letter; CRLF and a byte order mark. Read with `include_str!`. `the_matcher_reads_past_what_the_eye_does`: a zero width space, a U+2011 hyphen, a control character, a punctuation-only line.
- [ ] **Step 2:** `cargo nextest run -p brain room_guard` fails to compile.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** tests pass.
- [ ] **Step 5:** commit `feat(rooms): a guard that says whether a post names a client`.

### Task 2: every post goes through it

**Files:**
- Modify: `crates/brain/src/room.rs` (`post`, `write` take `guard: &Guard`), `crates/brain/src/config.rs` (`#[serde(skip)] pub guard: Guard`, set in `find`), `crates/brain/src/cli.rs:1484`, `crates/brain/src/mcp.rs:490,1380`, `crates/brain/src/slips.rs:312`, the test callers of `post` and `write`
- Create: `crates/brain/tests/it/room_guard.rs`
- Test: `crates/brain/tests/it/main.rs` (`mod room_guard;`), `crates/brain/tests/it/mcp.rs`, `crates/brain/tests/it/slips.rs`

**Interfaces:**
- `write` calls `guard.check(room, &[author, title, text, the file's base name, every extra value])` before it creates anything.
- `Config::out_of_bounds` gains the broken guard's reason, so `brain status` says it.
- Paths in a test's TOML are literal strings (single quotes), for Windows.

- [ ] **Step 1: failing tests**, through the binary, lists under the test's own temp folder:
  - `a_guarded_room_refuses_a_listed_name_and_never_says_it` (text, title, author, room name each; stderr holds the list path, not the name; no file made; an unguarded room takes the same post)
  - `a_guarded_room_with_no_readable_list_refuses_every_post` (empty `names_lists` entry, relative path, missing, empty, unreadable as a directory in its place, `*` matching nothing, one folder of two without the file, a linked folder without it)
  - `a_guard_file_that_cannot_be_used_refuses_every_post` (does not parse, empty, `guarded = []`, a mistyped key; `brain status` names it)
  - `a_guarded_pattern_covers_each_room_it_starts` (`lane-bot*` refuses in `lane-bot-2`, not in `lane-ana`)
  - `a_name_only_in_the_file_name_is_refused` (`acme, widgets renewal` with `acme widgets` listed)
  - `a_copy_into_a_guarded_room_is_not_made_and_is_named`
  - `a_copy_whose_original_room_names_a_client_is_not_made` (`posted_in`)
  - `an_open_room_takes_a_post_while_a_list_is_broken`
  - `room_post_refuses_a_listed_name_in_a_guarded_room` (MCP)
  - `an_unread_ask_that_names_a_client_stays_out_of_a_guarded_room`
- [ ] **Step 2:** run them; each but `an_open_room_takes_a_post_while_a_list_is_broken` fails on its assertion, the post having landed.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `scripts/test.sh` passes.
- [ ] **Step 5:** commit `feat(rooms): refuse a client name in a guarded room`.

### Task 3: docs

**Files:**
- Modify: `docs/rooms.md`, `ARCHITECTURE.md`

- [ ] **Step 1:** a "Rooms that must not see a name" section in `docs/rooms.md`, "From the next release", with the spec's example and rules; one sentence in the Rooms paragraph of `ARCHITECTURE.md`.
- [ ] **Step 2:** `scripts/test.sh` passes.
- [ ] **Step 3:** commit `docs: the room names guard`.
