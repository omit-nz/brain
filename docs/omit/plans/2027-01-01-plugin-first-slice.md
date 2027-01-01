# Plugin first slice Implementation Plan

> **For agentic workers:** Execute this plan task by task in the session that holds it. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A script plugin, turned on by one yes, reads new notes in one folder and adds steps to the work list.

**Result:** An agent writes the follow ups folder and asks to turn it on, the person says yes in brain's window, the agent runs it, and a step from a meeting note shows in `brain work open --all`. Running it again adds nothing.

**Architecture:** A script plugin is `plugins/<name>/plugin.toml` and `main.js` in brain's data folder. The yes is brain's own record of a hash over both files, written only by the daemon. A run is a hidden `brain` command in a child process that the caller kills at a deadline; inside it QuickJS-NG runs the script with two host calls.

**Tech Stack:** Rust, `rquickjs` 0.15 (QuickJS-NG, MIT), `sha2`, `toml`.

**Reuse:** the consent window and request file of `crates/brain/src/share.rs` and `crates/brain/src/daemon.rs`; the door `brain show` reads through (`crates/brain/src/cli.rs`); the work verbs in `crates/brain-work/src/verbs.rs`; `write_atomic` from `brain-platform`. The engine trial is on branch `trial/plugin-script-engine`.

**Spec:** none committed. The decisions are in Global Constraints.

## Container check

There is no spec. The question: can this live in what brain already has? Extensions (`crates/brain/src/extension.rs`) run a program as the person, so nothing can limit what it reads. A limit needs code that reaches notes only through brain, which is a script inside brain. The folder, the consent window, the read door and the work verbs are all existing ones. No new table, no schema step, no new IPC.

## Global Constraints

- Manifest keys are exactly `api = 1`, `name`, `reads` (vault folders), `work` (only `"add"`). Any other key is refused, so a plugin cannot write the question. Guard: test: `a_manifest_with_an_unknown_key_is_refused` (Task 1).
- The yes holds for exact content: any change to either file ends it. Guard: test: `an_edit_to_either_file_ends_the_yes` (Task 2).
- Only the daemon records a yes. Guard: test: `only_the_daemon_turns_a_plugin_on` in `crates/brain-repo-rules` (Task 2).
- A plugin reads no note a model is held from. Guard: test: `a_no_ai_note_never_reaches_a_script` (Task 3).
- A run ends by its deadline, also inside a built in call. Guard: test: `a_script_stuck_in_a_built_in_call_is_killed` (Task 4).
- `work add` writes `brain.db`, never `work.db`. Guard: test: `a_run_adds_to_brain_db_and_makes_no_work_db` (Task 4).
- A re-read adds nothing twice. Guard: test: `a_second_run_over_a_changed_note_adds_only_the_new_line` (Task 4).
- No public line says this is released. Guard: review; the slice adds no README claim.

Codebase care:
- layering: `ARCHITECTURE.md` and `crates/brain/CONTEXT.md`. Platform code stays in `brain-platform`.
- patterns: consent is a request file the daemon takes and asks about (`share::ask`, `share::take`); files are written with `write_atomic(&dirs.data, rel, bytes, Privacy::Private)`.
- invariants: The work call and the ref store are reached only through one module, `script::steps`. Prevents: a second writer of refs when they move to the feed's apply function. Binds: T4.
- defect classes: none matched beyond the three in `CODING_STANDARDS.md` (state safe under the last released daemon: binds T1, T4, new key and file names only).
- docs that move: `crates/brain/CONTEXT.md` (T5), the plugin guide (T5).

## Review Focus

- A `reads` folder that is `..`, absolute, private, the inbox or a link: refused at load. Task 1: `a_folder_outside_the_vault_is_refused`.
- The state file is missing, cut short or hand edited: a missing one starts fresh, a broken one stops the run with its path. Task 4: `a_broken_state_file_stops_the_run`.
- A script that throws half way: notes not marked seen, steps already added are not added twice. Task 4: `a_run_that_fails_reads_its_notes_again`.
- A script that adds thousands of steps or a huge title: capped at 100 adds a run and 500 characters a title. Task 4: `a_run_stops_at_its_caps`.
- Two runs of one plugin at once: the second is refused. Task 4: `a_second_run_at_once_is_refused`.

## Second executor

none

## Not Built

- `put`, `fetch`, secrets, search, a timer, `done`: the next slices.
- A view of the steps: the next PR.
- A window on Linux and Windows: asking there says windows are macOS only, as sharing does.
- The names check on step titles: it is not on main.

## Live check

- The window on macOS reads right and a yes turns the plugin on: Task 2, by the person at the screen.
- The engine builds on Linux and Windows: Task 4, seen in CI on the draft PR.

## Handoffs

- feed contract piece 2 owner: the refs file shape, for the move into `apply`.

## Library contract

- `rquickjs`: a runtime takes `set_memory_limit`, `set_max_stack_size` and `set_interrupt_handler`; some built in calls never poll the handler (trial: `join` ran 9.3 s past a 1 s limit), so the deadline is the parent's kill.
- `rquickjs`: a context with no module loader refuses `import` and `import()` (trial).

---

### Task 1: Manifest, hash and the record of a yes

**Files:**
- Create: `crates/brain/src/script/mod.rs`, `crates/brain/src/script/manifest.rs`
- Modify: `crates/brain/src/main.rs`
- Test: unit tests in `manifest.rs`

**Proof:** the unit tests pass.

**Interfaces:**
- Produces: `pub struct Loaded { pub name: String, pub reads: Vec<String>, pub adds: bool, pub script: String, pub hash: String }`
- Produces: `pub fn load(vault: &Vault, save: &Path, folder: &Path) -> anyhow::Result<Loaded>`, the plugin in `folder`, which is named for it.

- [x] **Step 1:** Write failing tests: `a_manifest_with_an_unknown_key_is_refused` (`ask = "x"` is an error naming `ask`), `an_edit_to_either_file_changes_the_hash`, `a_folder_outside_the_vault_is_refused` (`".."`, `"/tmp"`, `"private/"`, the inbox, a linked folder).
- [x] **Step 2:** Run `scripts/test.sh -p brain -E 'test(script)'`; expect failure to compile.
- [x] **Step 3:** Implement. The name rule is the one in `extension::find`, and the folder name equals `name`. The hash is SHA-256 over each file's length then bytes. Each `reads` entry goes through `share::resolve`, which already refuses the five cases; the empty string (whole vault) is refused too. Both files are read once and the bytes hashed are the bytes returned. Files over 256 KB are refused.
- [x] **Step 4:** Run the same command; expect PASS.
- [x] **Step 5:** Commit `feat(plugins): a script plugin's manifest and the hash a yes holds for`.

### Task 2: The one yes

**Files:**
- Create: `crates/brain/tests/it/script.rs`
- Modify: `crates/brain/src/share.rs`, `crates/brain/src/daemon.rs`, `crates/brain/src/script/mod.rs`, `crates/brain/tests/it/main.rs`
- Test: `crates/brain/tests/it/script.rs`, `crates/brain-repo-rules/tests/rules.rs`

**Proof:** with `BRAIN_TEST_DIALOG` answering yes, asking then waiting leaves `approved` true; answering no leaves it false.

**Interfaces:**
- Consumes: `load`.
- Produces: `pub fn approved(dirs: &Dirs, loaded: &Loaded) -> anyhow::Result<bool>`, over store meta key `plugin.approved.<name>`, which holds the notes folder's id and the hash, so a yes for one notes folder does not carry to another.
- Produces: `pub fn list(dirs: &Dirs) -> anyhow::Result<Vec<String>>` (folders holding a `plugin.toml`), `pub fn remove(dirs: &Dirs, name: &str) -> anyhow::Result<()>` (clears the yes, archives the folder).
- Produces: `pub fn ask(dirs: &Dirs, vault: &Vault, name: &str, now: Timestamp, no_daemon: impl FnOnce() -> String) -> anyhow::Result<()>`, leaving a plugin request file, beside the share one, with name, hash and time.

- [x] **Step 1:** Write failing tests: `an_edit_to_either_file_ends_the_yes`, `a_yes_turns_a_plugin_on`, `a_no_leaves_it_off`, `a_yes_to_files_changed_while_the_window_was_open_holds_nothing`, `only_the_daemon_turns_a_plugin_on` (the meta key is written only in `daemon.rs`, with a planted case).
- [x] **Step 2:** Run them; expect FAIL.
- [x] **Step 3:** Implement. Move the take, stale and lost request handling of `share::take` into one function over a file name and use it for both. The window's words are brain's alone: `Turn on the plugin "follow-ups"?` then `It can read the notes in meetings/ and add steps to your work list. It cannot reach the network or your files.` The yes button is `Turn on`. The daemon stores the hash from the request only if the files still hash to it. One window at a time, as now.
- [x] **Step 4:** Run `scripts/test.sh -p brain -p brain-repo-rules`; expect PASS.
- [x] **Step 5:** Commit `feat(plugins): the daemon asks before a plugin is turned on`.

### Task 3: The reading door

**Files:**
- Create: `crates/brain/src/script/notes.rs`
- Modify: `crates/brain/src/cli.rs`
- Test: `crates/brain/tests/it/script.rs`

**Proof:** a folder with one plain and one `#no-ai` note lists only the plain one.

**Interfaces:**
- Produces: `pub struct ScriptNote { pub id: String, pub path: String, pub title: String, pub lines: Vec<String>, pub hash: String }`
- Produces: `pub fn notes(dirs: &Dirs, config: &Config, vault: &Vault, folder: &str, asking: Option<&str>) -> anyhow::Result<Vec<ScriptNote>>`; `asking` is the tool's caller id, so the floors that hold it hold the script (Task 4: `run` passes it to `plugin-host`). Unit tests are in `notes.rs`, since no command reaches it before Task 4.

- [x] **Step 1:** Write failing tests: `a_no_ai_note_never_reaches_a_script`, `a_left_out_note_never_reaches_a_script`, `a_folder_lists_its_notes_and_no_others`.
- [x] **Step 2:** Run them; expect FAIL.
- [x] **Step 3:** Move the `read_out` closure of `cli::show` into a function both call, and read every file through it with the model audience. `show` keeps its behaviour, pinned by its existing tests. Notes are resolved through the index as `show` resolves them, so folder floors apply once switched on.
- [x] **Step 4:** Run `scripts/test.sh -p brain`; expect PASS.
- [x] **Step 5:** Commit `feat(plugins): a plugin reads notes by the door show uses`.

### Task 4: The run

**Files:**
- Create: `crates/brain/src/script/host.rs`, `crates/brain/src/script/steps.rs`
- Modify: `crates/brain/Cargo.toml`, `Cargo.toml`, `crates/brain/src/cli.rs`, `crates/brain-work/src/verbs.rs`
- Test: `crates/brain/tests/it/script.rs`

**Proof:** the follow ups example run on a folder with one `I will send it` line prints one added step, and `brain work open --all` shows it.

**Interfaces:**
- Consumes: `load`, `approved`, `notes`.
- Produces: the MCP tool `plugin_run` (moved here from Task 5, so the run is tested through a real door).
- Produces: `pub fn run(name: &str, asking: Option<&str>) -> anyhow::Result<Ran>` where `pub struct Ran { pub read: usize, pub added: Vec<String> }`; it spawns `brain plugin-host <name>` (hidden), reads its one JSON line and kills it after 10 s.
- Produces: `brain_work::verbs::add_as(conn, writer, now_ms, id: &str, title: &str) -> Result<Outcome, WriteError>`; `add` calls it with a new id.
- Produces: `script::steps::add(work, plugin, reference, title) -> anyhow::Result<Option<String>>`, `None` when the ref is already there.

- [x] **Step 1:** Write failing tests: `the_follow_ups_example_adds_a_step`, `a_run_adds_to_brain_db_and_makes_no_work_db`, `a_second_run_over_a_changed_note_adds_only_the_new_line`, `a_run_that_fails_reads_its_notes_again`, `a_run_without_a_yes_does_nothing`, `a_script_stuck_in_a_built_in_call_is_killed` (`const a=[]; a.length=2**28; a.join('')` with a short test deadline), `a_broken_state_file_stops_the_run`, `a_run_stops_at_its_caps`, `a_second_run_at_once_is_refused`, `a_folder_not_granted_cannot_be_read`.
- [x] **Step 2:** Run them; expect FAIL.
- [x] **Step 3:** Implement. `plugin-host` loads and checks the yes itself, then runs the bytes it hashed: 64 MB memory, 512 KB stack, no module loader, host calls `newNotes(folder)` and `work.add({title, ref})` only. State is `plugins/<name>/state.json`, `{"version":1,"seen":{<id>:<hash>},"refs":{<ref>:<node id>}}`, written atomically: refs after each add, `seen` only after the run ends well. The node id is a UUID version 5 of plugin name and ref, so a crash between the write and the state file cannot add a step twice. The writer is `Writer::Bridge("plugin.<name>")`. A `plugins/<name>/run.lock` refuses a second run.
- [x] **Step 4:** Run `scripts/test.sh`; expect PASS.
- [x] **Step 5:** Commit `feat(plugins): run a script plugin under its limits`.

### Task 5: The agent tools, the example and the guide

**Files:**
- Modify: `crates/brain/src/mcp.rs`, `crates/brain/CONTEXT.md`
- Create: `docs/plugins.md`, `crates/brain/tests/it/fixtures/follow-ups/plugin.toml`, `crates/brain/tests/it/fixtures/follow-ups/main.js`
- Test: `crates/brain/tests/it/script.rs`

**Proof:** over MCP: `plugins` lists the example as off, `plugin_turn_on` with a yes, `plugin_run` returns the added step.

**Interfaces:**
- Consumes: `list`, `ask`, `run`, `remove`.
- Produces: MCP tools `plugins` (read only; returns the guide and each plugin's state), `plugin_turn_on`, `plugin_run`, `plugin_remove`, each over `name`.

- [ ] **Step 1:** Write failing test `the_example_works_end_to_end_over_mcp`, loading the two fixture files, and `the_guide_example_is_the_fixture`.
- [ ] **Step 2:** Run them; expect FAIL.
- [ ] **Step 3:** Implement. The guide is `docs/plugins.md`, compiled in with `include_str!`. Tool descriptions say to ask the person in chat first, as `share` does. The guide says the feature is not in a release yet.
- [ ] **Step 4:** Run `scripts/test.sh`; expect PASS.
- [ ] **Step 5:** Commit `feat(plugins): agent tools, the follow ups example and its guide`.
