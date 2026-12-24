# Name guard 4: the memory, the window, `status` and `accept` Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A name that leaves a source stops every check that reads `names.toml` until the person says yes in a window.

**Architecture:** `brain-names` keeps keyed fingerprints of every configured value in one owner-only file, `names-seen`, and compares without a lock. `brain` turns a gone value into a refusal and a request file; the daemon takes the request and asks one yes or no.

**Tech Stack:** Rust 2024; `hmac` 0.13, `sha2` 0.11 and `getrandom` 0.3, all in the lockfile.

**Reuse:** `brain_platform::fs` (`write_atomic`, `Lock`), `brain_platform::dialog` (`ask`, `can_ask`), the request folder of `crates/brain/src/share.rs`, the window thread of `share_turn` in `crates/brain/src/daemon.rs`, `brain_names::load` and `crates/brain/tests/it/names.rs` home helpers. `share.rs` `take` is not reused: its moved-aside file exists to report a lost request, and here the next check leaves another.

**Spec:** `docs/omit/specs/2026-12-23-name-guard-design.md` ("The memory holds no names")

## Container check

The spec's `## Container check` stands: one matcher in brain.

## Global Constraints

- "A list can shrink by mistake, and a deleted record leaves nothing behind to say it went. So brain remembers what it has seen, as keyed fingerprints and never as names, in one owner-only file in its data folder, `names-seen`: 32 random bytes of key and the fingerprints." (spec:122)
  - no names. Guard: test: `no_file_the_guard_writes_holds_a_name`
  - owner only. Guard: test: `the_memory_is_owner_only`
- A refusal never says how to forget and never names the memory file. Guard: test: `no_refusal_names_the_memory_file`
- Nothing on stdout, stderr or in `status` holds an entry. Guard: test: `no_output_names_an_entry_or_a_folder`, existing, extended to `status`, `accept` and a waiting check.
- Every name in code, tests and text is made up. Guard: none is possible in CI (spec); the author runs the machine's own check before each push.
- Under 800 lines of code against `feat/name-guard-records`. Guard: the last step counts them.

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-names` sits on `brain-platform` alone.
- patterns: writes go through `brain_platform::fs` (`file_writes_live_in_the_platform_crate`); exit codes and `guarded` of `crates/brain/src/names.rs`.
- invariants: fail closed. A memory that cannot be read is an error. Binds T1, T2.
- invariants: one gate. The command, the room guard, `status` and the daemon compare through one function. Binds T2, T3.
- registry `CODING_STANDARDS.md`, last release: `names-seen` and `requests/names` are new names no release reads. Binds T1, T2.
- registry `CODING_STANDARDS.md`, derived copy: `names-seen` is derived from the sources. Value edited or removed: asked. Added: remembered without asking. Moved between sources or reordered: nothing. Returned before a yes: nothing waits. The file edited by the person: asked. Deleted: forgotten. Binds T1.
- docs: `docs/rooms.md`, `crates/brain-names/CONTEXT.md`, `processes/databases.md`, `ARCHITECTURE.md`, the spec's status line.

## Review Focus

- Two sources hold one value and one drops it: nothing waits (T1).
- A check with `--ref` that adds a client on a branch: the branch's names are not remembered, so the next check without it passes (T1).
- A read only data folder with a removed name: exit 3, never clean (T2).
- A person says no, then removes a second name: asked again, about two (T3).
- The window cannot open (the program fails): the set is not held as refused (T3).

## Second executor

none

## Not Built

- A tool or terminal way to answer: the spec says brain offers none.
- A keychain for the key: the spec's open question, recommended no.
- Client marks on notes: after the people and CRM work.

## Live check

- [after merge: the maintainer] The real window on macOS: remove a made-up name from a list, answer no, then `brain names accept` and answer yes.

## Handoffs

none

## Library contract

| question | answer | where |
|---|---|---|
| Does `Lock::try_acquire` wait on a writer | no: `None` at once; it retries only against a reader's probe | `crates/brain-platform/src/fs.rs` `try_acquire` |
| What does `dialog::ask` answer on the 300 second give-up | `Answer::No` | `crates/brain-platform/src/dialog.rs` |

---

### Task 1: The memory

**Files:**
- Create: `crates/brain-names/src/seen.rs`, `crates/brain-names/tests/it/seen.rs`
- Modify: `crates/brain-names/src/{lib.rs,list.rs,records.rs,sources.rs}`, `crates/brain-names/Cargo.toml`, `crates/brain-names/tests/it/main.rs`

**Interfaces:**
- Produces: `Source.values: Vec<String>`: each value that gives an entry before `except`, trimmed of white space and byte order marks; empty for a `--list` source; from a `git` source, the configured ref only.
- Produces: `pub const SEEN_FILE: &str = "names-seen";`
- Produces: `pub struct Gone { pub count: usize, pub sources: BTreeSet<usize> }` (also holding the fingerprints, private), source numbers from 1.
- Produces: `pub enum Waiting { Nothing, Gone(Gone), Damaged(Damaged) }` where `Damaged` holds the SHA-256 of the unreadable bytes.
- Produces: `pub fn compare(data: &Path, sources: &[Source]) -> io::Result<Waiting>`: reads only. `Err` for a file that is there and cannot be read.
- Produces: `pub fn remember(data: &Path, sources: &[Source])`: under `names-seen.lock` (`try_acquire`), adds new values and updates source numbers, writing only when something changed; a lock or write that fails is ignored.
- Produces: `pub fn hold(data, &Waiting) -> io::Result<bool>` (keeps the set as refused; `false` when it already is), `pub fn release(data) -> io::Result<()>` (drops what is held), `pub fn accept(data, &Waiting, sources) -> io::Result<()>` (removes only the counted fingerprints, or for `Damaged` starts a new file with the current values).

File, strict: `names-seen 1`, `key <64 hex>`, optional `held <64 hex>`, then `<source> <64 hex>` lines. Fingerprint: HMAC-SHA-256 of the value's bytes. `held` is the HMAC of the sorted gone fingerprints. A damaged file cannot hold its own refusal, so that one is `names-seen.held`, holding the SHA-256 of the damaged bytes.

`compare`, `remember` and `accept` take sources that are all usable; a caller with an unusable one has already refused, and each returns `Err` for one.

- [ ] **Step 1: Failing tests** in `crates/brain-names/tests/it/seen.rs`, over `load` with `files` sources: `a_value_that_left_is_gone_and_a_new_one_is_not` (remember two, remove one, add one: `Gone { count: 1, sources: {1} }`); `a_move_a_reorder_and_a_second_holder_ask_nothing`; `a_rewrite_in_another_case_is_gone`; `except_the_legal_word_and_free_mail_ask_nothing` (records source: add `except`, nothing gone); `a_list_and_a_ref_are_not_remembered`; `a_damaged_file_is_said_and_accept_starts_again`; `a_file_that_cannot_be_read_is_an_error` (a directory at `names-seen`); `held_is_the_same_set_alone` (hold true, hold false, remove another, hold true; release, hold true); `accept_removes_only_what_it_counted`; `two_writers_keep_both_sets_and_one_key` (remember from two source sets in turn); `the_memory_is_owner_only` (`cfg(unix)` mode 0600 through the `brain_platform` helper; answer only on Windows); `no_file_the_guard_writes_holds_a_name` (every file under the data folder, searched for each fixture name and its lower case).
- [ ] **Step 2:** `scripts/test.sh -p brain-names` fails to compile.
- [ ] **Step 3:** Implement. `records.rs` gains `pub(crate) fn values(records: &[Record]) -> Vec<String>` from the same per-record walk as `entries`, so an ignored contact is in neither.
- [ ] **Step 4:** `scripts/test.sh -p brain-names -p brain-repo-rules` passes; clippy `-D warnings`.
- [ ] **Step 5:** Commit `feat(names): remember what was seen, as fingerprints`.

### Task 2: Every check and room asks the memory; `status` and `accept`

**Files:**
- Create: `crates/brain/src/names_seen.rs`
- Modify: `crates/brain/src/{main.rs,names.rs,room_guard.rs,cli.rs}`
- Test: `crates/brain/tests/it/names.rs`, `crates/brain/tests/it/room_guard.rs`

**Interfaces:**
- Consumes: T1.
- Produces: `pub const REQUEST: &str = "names";` (in `share::REQUESTS`), `pub fn leave_request(data: &Path) -> io::Result<()>`.
- Produces: `pub fn gate(data: &Path, sources: &[Source]) -> Result<(), &'static str>`: remembers, then compares; anything waiting leaves a request if it can and is an error. Words: `a name listed before is gone, so nothing is checked until the person answers` and `what brain remembers of the names cannot be read, so nothing is checked`.
- Produces: `pub fn state(config: &Path, data: &Path) -> (Vec<String>, bool)`: a line for each source that cannot be used (as written) and one with the count waiting and source numbers; `true` when usable and nothing waits.

Rules (spec "When a list is wrong", "What a guard calls"): `--only-lists` never calls `gate`. A room post to a guarded room calls `gate` after the sources load without error. With no `names.toml` and `names-seen` there, guarded rooms refuse. `names status` prints `state`'s lines, or `ready`, and exits 0 or 3. `names accept`: nothing waiting is exit 0; otherwise `release`, leave the request, exit 0; no window (`can_ask` false), no daemon, an unusable source, or a request that cannot be written is exit 3 with why. `brain status` shows the waiting line once, from the room guard when it has rules and from `state` when it has none and `names.toml` or `names-seen` is there.

- [ ] **Step 1: Failing tests:** `a_name_swapped_for_another_stops_every_check` (check, rewrite the list, check: exit 3, stdout empty, `requests/names` there; put it back: clean); `a_removed_name_in_a_read_only_data_folder_exits_3`; `only_lists_reads_no_memory`; `status_says_what_waits` (0 `ready`, then 3 with `1`); `accept_with_nothing_waiting_exits_0`; `accept_with_no_daemon_exits_3`; `no_refusal_names_the_memory_file` (waiting and damaged, check, status, accept, room post); extend `no_output_names_an_entry_or_a_folder`; in `room_guard.rs` `a_gone_name_refuses_guarded_rooms_only` and `a_memory_with_no_names_toml_refuses`. The `usage_is_exit_2` cases gain `status --word` and `accept extra`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass, with `scripts/test.sh -p brain -E 'test(/^(names|room_guard|room|cli)::/)'` and clippy.
- [ ] **Step 5:** Commit `feat(names): stop checks when a listed name is gone`.

### Task 3: The daemon's window, and the docs

**Files:**
- Modify: `crates/brain/src/{names_seen.rs,daemon.rs}`, `docs/rooms.md`, `crates/brain-names/CONTEXT.md`, `processes/databases.md`, `ARCHITECTURE.md`, the spec
- Test: `crates/brain/tests/it/names.rs`

**Interfaces:**
- Produces: `pub struct Asking` and `pub fn turn(dirs: &Dirs, open: &mut Option<Asking>)`: one look that never waits, as `share_turn` is. The daemon calls it beside `share_turn`, at the same poll, when a window is open or a request is there.

Order of a turn: an open window's answer is read first (yes: `accept`; no: nothing, the set is already held; error: `release`, said on stderr). Otherwise the request is removed, sources loaded, and if any is unusable or `names.toml` is missing no window opens. Then `compare`, then `hold`; a `false` opens nothing. `hold` comes before the window, so a daemon that stops with it open leaves it unanswered. Window: title `Forget removed names?`, button `Forget them`, text `<n> name(s) that brain checked for before are gone from source <numbers> of names.toml. brain cannot say which. Forget them? Until you answer yes, nothing is checked.` For a damaged file: `What brain remembers of the names it checks for cannot be read. Start again from the lists as they are now?`, button `Start again`.

- [ ] **Step 1: Failing tests** with the daemon and `BRAIN_TEST_DIALOG` as `tests/it/share.rs` uses them: `a_yes_lets_checks_through_again`; `a_no_is_not_asked_again_until_accept` (the stub appends to a count file: one line after two checks, two after `accept`); `a_second_removal_is_asked_about_as_two`; `a_window_that_fails_holds_nothing`; `no_window_while_a_source_is_unusable`; `a_damaged_memory_is_asked_and_yes_starts_again`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Docs: `docs/rooms.md` says what stops checks, the window, `status`, `accept`, and that where no window opens the person deletes `names-seen` in brain's data folder, as does a person who stops using `names.toml`; the spec's status line; the other files a line each. `scripts/test.sh -p brain-repo-rules`.
- [ ] **Step 6:** Commit `feat(names): ask the person before forgetting a name`; count code lines against `feat/name-guard-records`; push; draft PR.
