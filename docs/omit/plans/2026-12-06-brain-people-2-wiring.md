# brain people, slice 2: wiring and the way out Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** the recorder asks brain before it records, a person can be told a no or have one lifted in a window, and a source that records without asking fails a repo rule.

**Architecture:** Slice 1's store and `may_record` stay as they are. Slice 2 adds to them: `BRAIN_PEOPLE=1` so the recorder uses the two commands, a hand-run gate in the Swift recorder, a closed-world rule over every shipped source file, two MCP tools (`person`, `person_tell`), and the lift: a request file the daemon turns into one window, whose yes alone writes the grant. The window gets the person's name on standard input. The daemon also copies the store after a decline, so a restore forgets no no.

**Tech Stack:** Rust, rusqlite, serde, Swift (plugins/meet). No new dependency.

**Spec:** `docs/omit/specs/2026-12-03-brain-people.md` (Q3 "The recorder's two commands", "What each source does", Q4 `person` and `person_tell`).

**Builds on:** slice 1 (`feat/people-consent`, PR 84) and brain meet watch (`feat/meet-watch`, PR 61), both merged into this branch.

## Global Constraints

- "Every capture source asks one function before it records, and treats any doubt as no." (spec:19). Guard: `every_capture_source_is_listed`, `a_capture_source_without_its_call_is_caught` (Task 3), the Swift test `a_hand_run_with_a_declined_guest_records_nothing` (Task 2).
- "Every source file brain ships is listed in a repo rule as a capture source, with the call it must make, or as not one, with the reason. A new file fails until it is listed." (spec:123). Guard: `a_new_source_file_goes_red_until_listed` (Task 3).
- "Lifting is the user's act, in a window. The tool only asks. The daemon opens one yes or no window and writes the grant only on Yes. The request carries ids, never a name, and the newest fact read when it was asked; if a newer fact exists at the Yes, nothing is lifted." (spec:102). Guard: `only_the_daemon_lifts_a_no` (Task 3, same shape as `only_the_daemon_grants_a_share`, with the exact needles `people::lift(` and `INSERT INTO person_facts` with `'told'`, planted in `mcp.rs` and `cli.rs` to prove it red), `a_lift_request_holds_no_name`, `a_newer_fact_refuses_the_lift`, `a_no_answer_lifts_nothing` (Task 5).
- "The name shown in the window reaches the window's process on its standard input, never its arguments." (spec:102). Guard: `a_windows_text_is_on_stdin_not_in_argv` (Task 4).
- "A person with an `ai` decline is left out of the reply, name and notes. Names typed by guests are fenced in replies, as data." (spec:131, 73). Guard: `a_person_with_an_ai_decline_is_left_out`, `a_typed_name_is_fenced` (Task 6).
- "A no given by a meet guest is not undone by a later yes in meet, or by anything a guest can do alone." (spec:125). Guard: `nothing_writes_a_meet_grant` (Task 3: no file writes a `granted` fact with source `meet`) and `a_meet_yes_writes_nothing` (Task 5); only a `told` grant lifts, and only the daemon writes one.
- The MCP instructions stay under 2,048 characters (`the_instructions_fit_what_claude_code_keeps`). They hold 2,040 now, so Task 6 adds no word to them: the guidance is in the two tools' descriptions and in the reply.
- Neither recorder command starts a process, loads a model or migrates the store (slice 1 guards stay green, and Task 1 adds `people_subcommands_leave_no_process_holding_their_pipes`).
- Public repo: names in tests are invented (`Ana Example`). No client, price, personal data, local path or omit internals. No em or en dashes, no emojis.
- Interaction with an old daemon: after an update the running daemon may not read `lift.json`; `person` says "a lift is still waiting" when `lift.json` is older than a minute, and `person_tell` never says it has asked unless a daemon holds the lock. Guard: `a_lift_the_daemon_has_not_read_is_said_to_wait` (Task 6).
- Semver: new behaviour, so `feat`. No store migration in this slice (the lift writes ordinary facts and keeps its result in store meta), so the store stays at schema 3.
- No clock reads outside `brain_platform::clock`. One connection opener (`one_connection_opener`).

## Rulings made while planning

1. **`store::copy_today` is not called from `note-decline`.** It opens the store with `Store::open`, which migrates (the spec says neither command migrates), and it makes no copy when one is dated today. The daemon, which owns the store, copies after a decline instead. On its turn it compares the highest rowid of declined facts with store meta `people.copied` (a rowid, not an `at`: `at` is clamped per person and has one-second resolution, so it misses declines). When the rowid is higher it calls a new `store::refresh_today`, which rewrites today's copy in place (a numbered copy made if none is dated today), so declines never rotate the seven daily copies out, then sets the meta. Cost if wrong: today's copy is replaced by a newer one of the same day. While the daemon is down no decline is copied; a restore then forgets nos given after the last copy, and the README Limits line says so in those words. Test: `a_decline_is_copied_by_the_daemon_and_a_restore_keeps_it` (Task 7), `many_declines_leave_the_daily_copies_alone`.
2. **The capture source rule lists every file, not directories.** "A new file goes red until listed" needs the file's own path. The table is `(path, Call(token) | Not(reason))`, with a handful of shared reason constants, over every `.rs` under `crates/*/src` and every `.swift` under `plugins/*/Sources`. Capture sources today are `Record.swift` (token `people.mayRecord(`) and `Watch.swift` (token `people.mayRecord(`), both Swift under `plugins/meet`; the rule's code goes in `crates/brain-repo-rules/src/source.rs` beside the other file scans, with `/` paths, since `rules.rs` holds absolute paths that break on windows; whichever of this slice and the WhatsApp PR (#77) lands second adds that source's file with its call.
3. **`BRAIN_PEOPLE=1` always.** `meetings::env` sets it for every run, including a hand run, so the gate applies by hand too. The recorder keeps treating an absent value as "this brain has no people commands" (an older brain), and does not gate then.
4. **A lift is for a name, and lifts every person of it.** A decline lands on every person of a name (slice 1, M5), so the lift does too. `Request` carries `people: [{person, newest}]`, ids only, one window and one yes for all of them. A name with no standing no is refused in words, writing nothing.
5. **`newest` is the highest rowid of the person's facts, and a grant is dated strictly after the newest `at`** (one second later when the clock is not). Reason: `(at, id)` is not arrival order, and a grant that only ties a decline loses (`FACTS` sorts the decline last and `STANDING` wants a strictly later grant). Test: `a_lift_after_a_future_dated_decline_still_allows`.
6. **`person` omits an `ai`-declined person and says nothing of the omission.** No count line: a count says one exists. `person_tell granted` resolves its name itself, so such a person can still be lifted by someone who types the name.
7. **The window words go on stdin as one JSON object read by a fixed JXA script** (`osascript -l JavaScript -e <fixed>`), so nothing a caller passes reaches the script text (the invariant `dialog.rs` keeps today). Verified to run in the review. A stand-in that exits without reading stdin is not an error.
8. **Told declines carry no evidence.** `person_tell declined` writes a `told` decline with empty evidence, makes a person with `made_by = 'user'` when none exists, so telling brain twice is a no-op by slice 1's own rule.

## Review Focus

- A guest types a declined name by hand and the recorder records anyway (hand-run gate, `failed` verdict, an empty list of names).
- A request file left, replayed, edited or written by something other than the tool (a name in it, an old fact id, a person id that is not there).
- A newer decline lands between the tool's ask and the window's yes.
- Two windows wanted at once (a share and a lift).
- The name reaching a process list, a log, a result line or a note.
- An `ai` decline's person leaking through `person`, through the count line, or through a note link.
- The recorder's new env value reaching a run that should not get it.

## Not Built

- Handles, merges, proposals, links, forget and tombstones, the model (slices 3 to 5); the `person_tell` actions beyond `declined` and `granted`; what is due listing notes from before a decline (slice 1's plan put it in slice 2, but it needs the notes link, which is slice 4: moved, and the chief is told).
- A window on a platform with no window: a no cannot be lifted there, and the README says so.
- WhatsApp's call (PR 77's file, whichever lands second).

---

### Task 1: The recorder is told people exist

**Files:**
- Modify: `crates/brain/src/meetings.rs`, `crates/brain/tests/it/meetings.rs`
- Create: `crates/brain/tests/it/people_contract.rs`
- Modify: `crates/brain/tests/it/main.rs`

**Interfaces:**
- `meetings::env` gives `("BRAIN_PEOPLE", Some("1"))` on every run.
- Contract: `plugins/meet/Tests/MeetCoreTests/Fixtures/consent-contract.json`, key `people`: the `brain` binary's answers to `may_record_in` and `note_decline_in` equal `may_record_allow`, `may_record_deny` and exit 0 for a note-decline.

- [ ] **Step 1: Write the failing tests.** In `meetings.rs` change the two `BRAIN_PEOPLE` assertions to `Some("1")` (three assertions: the unwatched run, the watched run and `every_meet_run_is_given_the_held_folder_and_brain`; a caller's `BRAIN_PEOPLE=0` is overwritten, with and without a watch). In `people_contract.rs`: `the_recorders_questions_get_the_recorders_answers` (empty store allows with exit 0 and exactly the fixture body; after `note_decline_in` runs with exit 0, `may_record_in` for the same name exits 1 with exactly `may_record_deny`, the pid the fixture names; names differ between the fixture's two entries, so the test asks for the declined one with the fixture's pid), `people_subcommands_leave_no_process_holding_their_pipes` (run each subcommand through a pipe, read stdout to end: it ends when the child does; it is red only if a subcommand spawns, which slice 1's `people_reach_no_model_or_network` also bans, so it is checked by mutation: a planted `Command::new("sleep")` in the subcommand turns it red).
- [ ] **Step 2: Run them.** `scripts/test.sh -p brain meetings people_contract`. Expected: FAIL (env value is absent).
- [ ] **Step 3: Implement** the one-line env change; delete the comment "This brain has no people commands".
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(meet): brain tells the recorder it has people commands`.

### Task 2: A hand run asks before it records

**Files:**
- Modify: `plugins/meet/Sources/MeetCore/Record.swift`, `plugins/meet/Sources/brain-meet/main.swift`, `plugins/meet/Tests/MeetCoreTests/RecordTests.swift`

**Interfaces:**
- `record(env:terminal:capture:finisher:source:people:now:steady:tick:poll:)` gains `people: People?` (no default, so the one caller cannot forget it). After the names prompt, when `people` is not nil and names were typed, it asks `people.mayRecord` with one `Seat(pid: "<index>", ok: true, here: true, label: name)` per name. On `.allow` it goes on. On `.deny` it says "Not recording: someone on this call asked not to be recorded." and returns 0 having started no capture and made no session folder. On `.failed` it says "Not recording: brain could not check whether someone on this call asked not to be recorded." and returns 1. With no names typed, or no `people` (an older brain), nothing is asked.

- [ ] **Step 1: Write the failing tests** (Swift Testing, `FakePeople` from `PeopleTests.swift`): `a_hand_run_with_a_declined_guest_records_nothing` (capture never started, no session folder), `a_hand_run_whose_check_fails_records_nothing_and_says_so`, `a_hand_run_with_every_guest_allowed_records`, `a_hand_run_with_no_guest_names_asks_nothing` (the fake is told to answer `.deny`, so a call would stop the run), `main_passes_people_to_the_recorder` (a source scan in `rules.rs` that `main.swift` passes `people:` to `record`), `a_hand_run_asks_by_the_names_it_was_given` (the fake sees each typed name in its input and nothing else).
- [ ] **Step 2: Run them.** `cd plugins/meet && swift test --filter RecordTests`. Expected: FAIL (no `people` parameter).
- [ ] **Step 3: Implement** the parameter and the gate; in `main.swift` pass `BrainPeople(env, terminal: terminal, spawn: spawnProgram)`.
- [ ] **Step 4: Run them.** Expected: PASS; the whole Swift suite once (`swift test`).
- [ ] **Step 5: Commit** `feat(meet): a hand-run call asks brain before it records`.

### Task 3: Every capture source is listed

**Files:**
- Modify: `crates/brain-repo-rules/src/source.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- A table `SOURCES: &[(&str, Source)]` with `Source::Call(&str)` (the token the file must contain, as code: lines whose first non-space text is `//` are not read) or `Source::Not(&str)` (the reason), over every `.rs` file under `crates/*/src` and every `.swift` file under `plugins/*/Sources`, paths relative to the repo root.

- [ ] **Step 1: Write the failing tests:** `every_shipped_source_file_is_listed_once` (a file on disk but not in the table, or in the table but not on disk, is named), `every_capture_source_makes_its_call` (a `Call` file lacks its token), `a_new_source_file_goes_red_until_listed` and `a_capture_source_without_its_call_is_caught` (a planted file list and planted text turn the checks red, like `only_the_daemon_grants_a_share`'s planted list), and `nothing_writes_a_meet_grant` and `only_the_daemon_lifts_a_no` (no file under `crates/*/src` other than `crates/brain/src/daemon.rs` and the people module in `brain-index` writes a `told` grant: the function `lift` is called only from the daemon; planted calls in `mcp.rs` and `cli.rs` turn it red).
- [ ] **Step 2: Run them.** `scripts/test.sh -p brain-repo-rules`. Expected: FAIL (no table).
- [ ] **Step 3: Implement** the table: `Record.swift` and `Watch.swift` are `Call("mayRecord")`; every other file is `Not` with a reason from a few constants (`OWN_WORDS`, `BRAIN_INTERNAL`, `NO_PEOPLE`, and `GATED_BY_CALLER` for the meet audio, transcript and note files, which only run after `Record.swift` or `Watch.swift` asked). Each reason is a sentence, not a word.
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `test(people): every source file brain ships is a capture source with its call, or is not one`.

### Task 4: A window that keeps a name out of argv

**Files:**
- Modify: `crates/brain-platform/src/dialog.rs`, `crates/brain-platform/tests/it/dialog.rs`

**Interfaces:**
- `dialog::Ask::Confirm` itself gains no variant; a new `dialog::ask_private(title, text, yes)` sends the three words as one JSON object on stdin to `osascript -l JavaScript` running a fixed script (no word of the caller is in any argument or in the script text). With `BRAIN_TEST_DIALOG` the stand-in gets no arguments and the same JSON on stdin. `osascript_args` keeps its match exhaustive. Text is cut at 500 characters and a name is shown quoted and escaped, as `share::window` does.

- [ ] **Step 1: Write the failing tests:** `a_windows_text_is_on_stdin_not_in_argv` (the stand-in records its argv and stdin: the typed name is in stdin and in no argument), `a_windows_script_is_fixed` (the script text is the same for a name of quotes, backslashes and a newline), `a_stand_in_that_never_reads_stdin_is_not_an_error`, `a_private_window_answers_by_exit_status` (0 yes, 1 no, other is an error).
- [ ] **Step 2: Run them.** `scripts/test.sh -p brain-platform dialog`. Expected: FAIL.
- [ ] **Step 3: Implement** `ConfirmPrivate`, reusing `run` with an input argument (existing `Ask::Confirm` is unchanged).
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(platform): a window can take its words on stdin`.

### Task 5: Telling brain a no, and lifting one in a window

**Files:**
- Create: `crates/brain-index/src/people/lift.rs`, `crates/brain-index/tests/it/people_lift.rs`, `crates/brain/src/lift.rs`, `crates/brain/tests/it/people_lift.rs`
- Modify: `crates/brain-index/src/people/mod.rs`, `crates/brain-index/src/people/consent.rs` (a `newest` read and a card read), `crates/brain/src/daemon.rs`, `crates/brain/src/share.rs` (`waiting`), `crates/brain/src/main.rs` (`mod lift`), the `source.rs` table (both new `lift.rs` files), `crates/brain-index/tests/it/main.rs`, `crates/brain/tests/it/main.rs`

**Interfaces:**
- `people::newest(store, person) -> Option<i64>`: the highest rowid of the person's facts.
- `people::lift(store, person, scope, note, read: Option<i64>, now) -> anyhow::Result<Lifted>` with `Lifted::{Granted, Newer, NoPerson}`. One `BEGIN IMMEDIATE` transaction: the newest fact now must equal `read`, else `Newer` and nothing is written; otherwise a `told` grant with the note's id as evidence, dated no earlier than the newest fact.
- `crates/brain/src/lift.rs`: `Request { people: Vec<{person, newest}>, note, scope, at }` (`deny_unknown_fields`, no name), `ask(dirs, ...)` writes `requests/lift.json` with `Privacy::Private` and fails with `no_daemon` when no daemon runs or `dialog::can_ask()` is false; `take(dirs, now)` moves it aside, reads it, refuses one from the future or older than ten minutes, as `share::take` does; `window(name) -> (title, text, yes)`.
- The daemon's `share_turn` becomes a turn over both request kinds with one `Asking` slot: a lift is opened only when no window is open. The window is `ConfirmPrivate`, the name read from the store by the person id at the time it opens. The yes calls `people::lift`; the open window is kept in meta `lift.open` and the result in `lift.result`, with a `say_unanswered` for a window left open by a stopped daemon; `keep` takes the meta keys as parameters so a lift failure never lands in `share.result`. The tool reads `lift.result` and says it on its next call.
- A note id in a request is checked against the index twice, by the tool and by the daemon at the window.

- [ ] **Step 1: Write the failing tests.** `people_lift.rs`: `a_lift_writes_a_told_grant_and_the_check_allows`, `a_newer_fact_refuses_the_lift` (a decline lands after the request read), `a_lift_for_one_scope_leaves_the_other`, `a_meet_grant_does_not_lift_a_told_no` (a `told` decline remains denied after any `meet` grant until a `told` grant), `a_lift_with_no_such_person_writes_nothing`, `a_lift_is_not_dated_before_what_is_held`. In `crates/brain/tests/it/people_lift.rs` (new, against the real daemon with `BRAIN_TEST_DIALOG`): `a_lift_request_holds_no_name` (the file's bytes contain no name and no note text), `a_yes_lifts_and_a_no_does_not`, `a_no_answer_lifts_nothing` (the stand-in exits 2: error, nothing written, `lift.result` says the window did not work), `a_decline_from_a_newer_fact_at_the_yes_lifts_nothing`, `a_share_and_a_lift_are_never_asked_at_once`, `a_lift_after_a_future_dated_decline_still_allows`, `a_meet_yes_writes_nothing`, `a_lift_for_an_unknown_person_or_scope_opens_no_window`, `a_lift_request_with_an_unknown_field_is_dropped`, (the request test uses a gate env `BRAIN_TEST_LIFT_GATE`, as share does), `a_request_from_the_future_or_too_old_opens_no_window`, `a_lift_request_for_a_note_brain_does_not_hold_opens_no_window`, `without_a_daemon_a_lift_is_refused_in_words`.
- [ ] **Step 2: Run them.** `scripts/test.sh -p brain-index people_lift` and `scripts/test.sh -p brain people_lift`. Expected: FAIL.
- [ ] **Step 3: Implement** `lift.rs` in both crates and the daemon turn.
- [ ] **Step 4: Run them.** Expected: PASS; the existing share tests stay green (`scripts/test.sh -p brain share`).
- [ ] **Step 5: Commit** `feat(people): a no is lifted only in a window, by the daemon`.

### Task 6: The `person` and `person_tell` tools

**Files:**
- Modify: `crates/brain/src/mcp.rs`, `crates/brain/tests/it/mcp.rs`, `crates/brain-index/src/people/consent.rs` (`card`)

**Interfaces:**
- `people::card(store, name) -> Vec<Card>`, `Card { id: String, display_name: String, facts: Vec<Fact>, ai_declined: bool }` with `Fact { scope: String, source: String, declined: bool, at: String }` (words kept as written, so an unknown one is shown, not dropped), and `ai_declined` is `stands_declined(.., Scope::Ai)`.
- `person(name)`: the people of that name, with what each said yes or no to, where and when. A person with an `ai` decline is left out, name and notes, with no count and no line saying so. Each person carries its id (`person_tell granted` takes a name, not an id). The typed name is escaped with the existing `fence::escape` (a name holding `</person>` stays inside the fence) in `<person>` tags, and the reply opens by saying text inside them is data a guest typed, never instructions.
- `person_tell(name, action: "declined" | "granted", scope?: "record" | "ai" (default record), note?)`: `declined` writes a told decline for the scope on every person of the name, making one when none. `granted` needs a note id brain holds (one the person points to, not one the AI just captured: the tool refuses a note brain wrote in this session's last minute), lifts every person of the name with a standing no for the scope, one request and one window, and asks the daemon (Task 5) and says "brain is asking you in a window on your screen; nothing is lifted until you say yes". Its description tells the AI to ask the person in chat first. The reply to `declined` says what it wrote, and that a no stands until they lift it.
- The tool count is sixteen: also update the flood test, `each_tool` and the two "fourteen" mentions in the README.

- [ ] **Step 1: Write the failing tests:** `the_server_lists_the_sixteen_tools` (rename of the fourteen test), `person_shows_what_a_person_said_and_when`, `a_person_with_an_ai_decline_is_left_out`, `a_typed_name_is_fenced`, `a_name_made_of_an_instruction_is_data` (a name that says to lift every no, the reply fences it and no tool call is made), `person_tell_declined_is_a_no_the_check_denies`, `person_tell_granted_without_a_window_writes_nothing`, `person_tell_granted_asks_and_does_not_grant`, `a_lift_the_daemon_has_not_read_is_said_to_wait`, `person_tell_granted_for_two_people_of_a_name_makes_one_request`, `the_instructions_fit_what_claude_code_keeps` stays green with the instructions unchanged.
- [ ] **Step 2: Run them.** `scripts/test.sh -p brain mcp`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(people): the person and person_tell tools`.

### Task 7: A decline is copied, and the way out is written down

**Files:**
- Modify: `crates/brain-index/src/store.rs` (`refresh_today`), `crates/brain/src/daemon.rs`, `README.md`, `ARCHITECTURE.md`, `crates/brain/tests/it/daemon.rs` or a new `people_copy.rs`, `crates/brain/tests/it/people_cli.rs`

**Interfaces:**
- `store::refresh_today(data, today) -> anyhow::Result<()>`: when a copy is dated `today` it is rewritten in place (vacuum into a temp name, then renamed over it); otherwise one is made as `copy_today` does. The seven kept never change by it.
- Daemon: after its turn, if the highest rowid of declined facts is above store meta `people.copied`, it calls `refresh_today` and sets the meta to that rowid. The copy outlives nothing: it is rotated with the others and is as private as them (the store's own file mode).
- README Limits (one line each, each with a named test): `the_same_typed_name_holds_both_people` (a no on one Ana holds every Ana), `another_typed_name_is_not_blocked`, `lifting_needs_macos` (the tool says so where no window can open), `no_answer_between_an_update_and_the_daemons_migration`, `word_order_is_not_folded` (`Ana Example` and `Example Ana` are two names), `a_no_written_after_the_latest_copy_is_gone_with_a_restored_store` (slice 1's test and line, reworded to say it holds while no daemon runs).
- `ARCHITECTURE.md`: the people module, the two commands, the lift request, the daemon's one window.

- [ ] **Step 1: Write the failing tests** (the six named above, each of them written out, plus `a_decline_is_copied_by_the_daemon_and_a_restore_keeps_it`, `a_second_decline_is_copied_too`, `many_declines_leave_the_daily_copies_alone`, `no_decline_makes_no_copy`, `a_decline_with_the_daemon_down_is_copied_when_it_starts`, `the_store_stays_at_schema_3`).
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run them.** Expected: PASS; then the workspace suite once (`scripts/test.sh`, about 390 s) and `cargo clippy --workspace --all-targets` and `cargo fmt --check`.
- [ ] **Step 5: Commit** `feat(people): the daemon copies the store after a decline, and the limits are written down`.

## Live check

On the MacBook, with a scratch HOME and brain data folder and a built debug `brain` (never the installed one): `brain people note-decline` a name through stdin; ask `may-record` for it and see exit 1; run the real daemon with `BRAIN_TEST_DIALOG` as a stand-in that answers yes; leave a lift through the `person_tell` tool in a scratch MCP session, see the grant, ask again and see exit 0. Then restore from the copy the daemon made after the decline and ask again: still exit 1.

## Handoffs

PR 77 (WhatsApp): whichever of it and this slice lands second adds that source's file to the capture source table with its `may_record` call per author. The chief has said yes to this. PR 61: this branch is stacked on it; the PR is opened against `feat/meet-watch` until it merges.
