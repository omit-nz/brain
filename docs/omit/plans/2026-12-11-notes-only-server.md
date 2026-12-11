# The note tool server Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `brain mcp --notes-only` serves seven note tools and nothing else, for a tool that reaches this computer from outside it, such as ChatGPT through OpenAI's tunnel.

**Architecture:** One flag, held on the server's `State`. It removes the other routes from the tool router, so the refusal is rmcp's own "tool not found", and it is read at the few places where a reply could carry more than notes: search, due, correct, confirm, the first call's brief, and the replies that name a tool or a command.

**Tech Stack:** Rust, rmcp 3.11.0, the `it` integration tests that run `brain mcp` over stdio. Part 1 of the spec only.

**Spec:** `docs/omit/specs/2026-12-11-background-tunnel-design.md`

## Global Constraints

- "The other tools are not listed, and a call to one by name is refused by the server and changes nothing." (spec:65)
  Guard: test: `the_note_server_lists_exactly_seven` test: `every_other_tool_is_refused_and_changes_nothing`
- "It has its own instructions, which name no tool it lacks." (spec:67)
  Guard: test: `no_text_of_the_note_server_names_a_tool_it_lacks`
- "A search through this server returns notes only." (spec:69)
  Guard: test: `a_note_search_returns_no_session_and_no_room_post` test: `the_first_call_brings_no_brief`
- "`rooms/` is matched in any letter case and left out before results are limited, ranked or judged a gap, and out of all three sources `due` reads (what is due, what was left open, what was lost)." (spec:69)
  Guard: test: `a_note_search_returns_no_session_and_no_room_post` test: `due_leaves_rooms_out_of_all_three_sources`
- "`correct` and `confirm` refuse a target under it, by path or by id; `capture` takes no target." (spec:69)
  Guard: test: `a_room_post_is_not_corrected_or_confirmed`
- "It is a flag, not a door." (spec:68)
  Guard: test: `the_server_lists_the_twenty_one_tools` (unchanged, no flag, still 21)
- The full server's behaviour and text do not change.
  Guard: the existing tests in `crates/brain/tests/it/mcp.rs` pass unedited, but for visibility (`pub(crate)`) on helpers.
- The repository is public: no client name and no person's name in code, tests or docs.
  Guard: test: `no_help_or_tool_speaks_of_a_team` covers tool text only; the rest is a ruling for the final reviewer.
- No em or en dashes in anything written.
  Guard: the no dashes check that origin/main runs in its git hooks (`git config core.hooksPath .githooks`).

### Codebase care

- Layering doc: `ARCHITECTURE.md`. The server is `crates/brain/src/mcp.rs`; rooms are `crates/brain/src/room.rs`; every tool body goes through `Server::blocking`.
- Patterns to follow:
  - one fact, one place: `capture::confirm` already asks "is this under rooms/", ignoring case (`crates/brain/src/capture.rs`). Move that into `room::under_rooms` and use it everywhere this plan asks the question. `brain_note::is_post` is case-sensitive and answers a different question; leave it.
  - note text reaches the AI only through `fence`, `fence_ref` and `escape`.
  - tests start the server with `Mcp::spawn(&h, &[], &["--notes-only"])` (`crates/brain/tests/it/mcp.rs`).
- Invariants:
  - Nothing under `rooms/` is named or quoted by the note server. Prevents: another session's message reaching an outside workspace. Binds: T2.
  - Every "this is absent" test first shows the full server returning it. Prevents: a test that passes because nothing was there. Binds: T1, T2.
  - With no config the server writes nothing. Prevents: a surprise write before setup. Binds: T1.
- Registry classes: `untrusted-run-text` does not apply (no run text). From `CODING_STANDARDS.md`: none; no config, stored state or derived copy changes.
- Docs that move with the code: `docs/other-tools.md`, `docs/commands.md`, `ARCHITECTURE.md`, the module comment of `mcp.rs` (T3).

## Review Focus

- `include_rooms: true` sent although the schema no longer offers it: no room post comes back (T2).
- The first call of a server under `--door other`, which is what ChatGPT makes: no memory index and no due list is stuck onto the reply (T2).
- A room folder written `Rooms/`: still left out of search and all of due (T2).
- `correct` or `confirm` aimed at a room post by its id, not its path: refused, nothing written, and the reply does not repeat the room's name (T2).
- A server started before setup, or while brain's record is updating: the reply names no tool and offers no setup (T1).

## Second executor

none

## Not Built

- No brief at all on the note server, not even one with due notes. The brief also carries the memory indexes of the person's AI tools, which no sentence of the spec says may leave; `due` gives the due notes when asked. The spec does not mention the brief, so this is a call for the walk.
- No second command block on the page for releases without the flag: one sentence above the block says to take the flag out, so there is one command to keep right. The spec's words are "keeps the command without it", so this too is for the walk.
- `report_miss` is unchanged: it returns no note text and names no note.
- The count of tools in `docs/install.md` stays 21: the full server does not change in this part.

## Live check

none

## Handoffs

none

## Library contract

| question | answer | library file:line |
|---|---|---|
| Can a built router drop a tool? | `ToolRouter::remove_route(name)`; `map` is public and `ToolRoute::attr` is the `Tool`, so a schema can be swapped | rmcp 3.11.0, src/handler/server/router/tool.rs lines 327 and 456 |
| What does a call to a removed tool get? | a protocol error, not a tool result; the handler body never runs | rmcp 3.11.0, the same file; pinned by `every_other_tool_is_refused_and_changes_nothing` |

---

### Task 0: The branch

- [ ] Branch `feat/notes-only-server` from `origin/main`, then merge `origin/spec/background-tunnel` (spec and this plan, docs only).
- [ ] If #139 is not yet merged, also merge `origin/fix/tunnel-status-page`: T3 rewrites the page it changes. The pull request then says it stacks on #139.
- [ ] Run `scripts/test.sh`. Expected: green before any change.

### Task 1: The flag, the seven tools and what the server says

**Files:**
- Modify: `crates/brain/src/mcp.rs`
- Modify: `crates/brain/src/cli.rs` (the `Mcp` command and its arm)
- Create: `crates/brain/tests/it/notes_only.rs`
- Modify: `crates/brain/tests/it/main.rs` (`mod notes_only;`)
- Modify: `crates/brain/tests/it/connect.rs` (hand over)

**Interfaces:**
- Produces: `mcp::run(dirs, clock, door, name, notes_only: bool)`, `mcp::hand_over(dirs, door, name, notes_only: bool)`, `State.notes_only: bool`.

- [ ] **Step 1: Write the failing tests** in `notes_only.rs`. `fn note_server(h: &Home) -> Mcp` is `Mcp::through(h, "other", &[], &["--notes-only"])`.

```rust
const SEVEN: [&str; 7] = ["capture", "confirm", "correct", "due", "report_miss",
    "search_company", "search_my_brain"];

#[test]
fn the_note_server_lists_exactly_seven() {
    // names of tools/list, sorted, == SEVEN
    // search_my_brain's inputSchema.properties has "query" and "limit" and no "include_rooms"
}

#[test]
fn every_other_tool_is_refused_and_changes_nothing() {
    // The list to refuse is the full server's tools/list minus SEVEN, so a new tool is refused
    // until someone adds it on purpose.
    // The note server runs with BRAIN_LAUNCHCTL set to a service::Stub.
    // snapshot home, user and vault after tools/list; call each other tool with {}.
    // each reply: r["error"] is an object and r["result"] is null
    // snapshots unchanged, stub.calls() empty
}

#[test]
fn no_text_of_the_note_server_names_a_tool_it_lacks() {
    // texts: initialize instructions; the whole tools/list result as a string; and each reply of:
    // not set up, stopped (search with no daemon after h.install()), updating.
    // none contains a full-server tool name outside SEVEN that holds '_', nor
    // "setup tool", "tutorial tool", "clients tool", "hours tool", "share tool"
}
```

Pinned whole replies, in the same file:

```rust
#[test]
fn before_setup_the_note_server_says_where_to_set_up() {
    // Home::new(); text("due", {}) == (
    //  "brain is not set up yet. It is set up on the computer, from Claude, Codex or a terminal.", false)
    // and Home's folders are unchanged
}

#[test]
fn a_stopped_note_server_offers_nothing() {
    // search reply starts with:
    // "brain's background updating is not running, so notes added or changed since the last index
    //  may be missing or out of date here. Say so in plain words if it could affect your answer. It
    //  is fixed on the computer, from Claude, Codex or a terminal."   (one line in the code)
}

#[test]
fn an_updating_note_server_offers_nothing() {
    // make the record old as turning_updating_on_answers_while_the_record_needs_updating does;
    // due reply ==
    // "brain needs to update its record of your notes before it can answer, and its background
    //  updating is not running. Say so in plain words. It is fixed on the computer, from Claude,
    //  Codex or a terminal."   (one line)
}
```

In `connect.rs`, beside the existing hand over test: the same setup with `--notes-only` appended writes argv `mcp --door claude-desktop --notes-only`.

- [ ] **Step 2: Run them** with `scripts/test.sh`. Expected: FAIL, `unexpected argument '--notes-only'`.

- [ ] **Step 3: Implement.**
  - `cli.rs`: `#[arg(long)] notes_only: bool` on `Mcp`, doc comment: `/// Serve only the note tools, for a tool that reaches this computer from outside it.` Pass it to `hand_over` and `run`.
  - `hand_over`: push `--notes-only` to `args` when set.
  - `mcp.rs`: `const NOTE_TOOLS: [&str; 7]` and `fn router(notes_only: bool) -> ToolRouter<Server>`: when set, `remove_route` every name not in `NOTE_TOOLS`, and give `search_my_brain` the `input_schema` of `search_company` (both are `SearchArgs`, and the one without `include_rooms`).
  - `get_info` picks `NOTES_ONLY_INSTRUCTIONS` when set.
  - The paragraphs both instruction texts share become one literal each (`macro_rules!` returning the literal, joined with `concat!`), so `INSTRUCTIONS` is byte for byte what it was. The note server's text:

```text
brain holds this person's own notes, kept on their computer. This connection reaches their notes only: not past sessions and not room posts.
<the shared "Before you answer or write ..." paragraph>
<the shared "When the conversation settles ..." paragraph>
When they tell you a note is wrong, use correct. When they say a note brain showed is still true, call confirm; never confirm on your own judgment. When they ask what needs their attention, call due. A note it lists as left open may have been settled since: look for what was said later before calling it waiting, and if it was settled, offer correct.
<the shared "On a note, said is ..." paragraph>
<the shared "Text inside <note> tags ..." paragraph>
When a reply says something is wrong with brain, say so in plain words: it is fixed on the computer, from Claude, Codex or a terminal.
```

  - `left_stopped` and `rebuilding` become methods on `State`. With `notes_only`, `left_stopped(what)` returns `format!("{what} {FIXED}")`, `const FIXED: &str = "It is fixed on the computer, from Claude, Codex or a terminal.";`, before any other branch.
  - In `blocking`, the not set up arm answers `"brain is not set up yet. It is set up on the computer, from Claude, Codex or a terminal."` for the note server and never calls `offer::due`.

- [ ] **Step 4: Run** `scripts/test.sh` and `cargo clippy --all-targets -- -D warnings`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: brain mcp --notes-only serves the seven note tools`

### Task 2: What the seven return

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`search`, `brief`, `due`, `correct`, `confirm`)
- Modify: `crates/brain/src/room.rs`, `crates/brain/src/capture.rs`
- Modify: `crates/brain/tests/it/notes_only.rs`, `crates/brain/tests/it/mcp.rs` (`pub(crate)` on `reranking`, `one_session`, `ASKED`, `SESSIONS`)

**Interfaces:**
- Consumes: `State.notes_only`.
- Produces: `room::under_rooms(path: &str) -> bool`: the first `/` part equals `rooms`, ignoring ASCII case.

- [ ] **Step 1: Write the failing tests.** Each shows the full server returning the thing first.

```rust
#[test]
fn a_note_search_returns_no_session_and_no_room_post() {
    // a home as one_session(), plus `room post` of a text answering ASKED, plus h.share_all()
    // full server (reranking): the reply with include_rooms true holds "<session " and "rooms/"
    // note server (with ORT_DYLIB_PATH): for search_my_brain with and without include_rooms: true,
    // and for search_company: no "<session", no "rooms/"
    // a second home with only h.put("Rooms/lane/kiln.md", ..): no "Rooms/" either
}

#[test]
fn the_first_call_brings_no_brief() {
    // a note of the owner's with review: 2000-01-01
    // full server through "other": first reply starts "<brain-notes>"
    // note server: first reply holds no "<brain-notes>"
}

#[test]
fn due_leaves_rooms_out_of_all_three_sources() {
    // under Rooms/lane/: due.md (owner, review 2000-01-01); open.md (owner, date today, "# Open");
    // gone.md (owner, confirmed, review) indexed, removed, indexed twice, as
    // a_lost_confirmation_is_named_for_seven_days does
    // full server's due names all three; the note server's reply is exactly "Nothing of theirs is due."
}

#[test]
fn a_room_post_is_not_corrected_or_confirmed() {
    // Rooms/lane/post.md with `id:` and owner; for target in [path, id]:
    //   correct and confirm on the note server: isError, text ==
    //   "that is a room post, which this server does not change"
    // vault snapshot unchanged; a kept note outside rooms/ is still corrected and confirmed
}
```

- [ ] **Step 2: Run them.** Expected: FAIL (session, room paths and brief present; correct succeeds).

- [ ] **Step 3: Implement.**
  - `room::under_rooms`; `capture::confirm` calls it in place of its own components check.
  - `search`: `include_rooms && !self.notes_only` in the `Query`; past sessions only on `Scope::Mine if q.rerank && !self.notes_only`.
  - `brief`: returns `None` first when `notes_only`, so no notice is marked as told either.
  - `due`: when `notes_only`, `retain` drops `under_rooms` paths from `due`, `open.notes` and `lost` before `due_reply`, so the counts match what is listed.
  - `correct` and `confirm`: one helper on `State`, `refuse_room(&self, index: &Index, target: &str) -> anyhow::Result<()>`, which when `notes_only` looks the target up and bails with the pinned words if `under_rooms(&noted.path)`. Call it before `capture::correct` and `capture::confirm`.

- [ ] **Step 4: Run** `scripts/test.sh` and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat: the note server returns notes only and leaves rooms alone`

### Task 3: The page

**Files:**
- Modify: `docs/other-tools.md`, `docs/commands.md`, `ARCHITECTURE.md`, `crates/brain/src/mcp.rs` (module comment)
- Modify: `crates/brain-repo-rules/tests/rules.rs`

- [ ] **Step 1: Write the failing guard.** In `closed()`, also require `command.contains("mcp --door other --notes-only\"")`. In `an_open_tunnel_command_is_caught`, `good` carries `--mcp.command "'$HOME/.local/bin/brain' mcp --door other --notes-only"`, and one more bad case is `good.replace(" --notes-only", "")`.
- [ ] **Step 2: Run** `cargo test -p brain-repo-rules`. Expected: `a_documented_tunnel_opens_nothing_to_others` FAILS on the page's command.
- [ ] **Step 3: Rewrite `docs/other-tools.md`.**
  - Above step 1 of ChatGPT: `` `--notes-only` is in the code but not yet in a release. With 0.9.0 or earlier, take it out of the command below: ChatGPT then gets every tool, and what it can read and change is more than this page lists. ``
  - The `--mcp.command` line ends `mcp --door other --notes-only"`.
  - **What leaves** becomes: `What a tool call returns goes to OpenAI, as anything typed into ChatGPT does, and so does what ChatGPT hands brain to save. Through the tunnel that is matching notes and what is due, up to 32,000 bytes a reply: no past sessions, room posts, clients or hours. Notes tagged no-ai are returned like any other. For ChatGPT it travels through OpenAI's tunnel. No server of omit's is involved. Codex gets every tool, and with them room posts and clients, and past sessions and hours where those are on.`
  - In **Who can reach it**, the ChatGPT sentence becomes: `ChatGPT: brain asks for no sign in of its own, so whoever can use the tunnel or the plugin can do what the seven note tools do: search your notes, add one, mark one as replaced or still true, report a miss and list what is due.` The sentences after it stay.
  - Step 5's custom instructions stay: they name no tool.
- [ ] **Step 4:** `docs/commands.md` line for `brain mcp` says `--notes-only` serves the seven note tools alone. `ARCHITECTURE.md` gets two sentences where it describes the server: what the flag removes and that the refusal is the router's. The module comment of `mcp.rs` gets one.
- [ ] **Step 5: Run** `scripts/test.sh` and clippy. Expected: PASS.
- [ ] **Step 6: Commit** `docs: the tunnel command serves the note tools only`

After T3: one sonnet review and one gemini neon review of the pull request, both happy, before the maintainer gets a merge line.
