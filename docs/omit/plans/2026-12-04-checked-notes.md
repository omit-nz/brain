# Checked Notes Implementation Plan

**Status: not built.** Written before the storage stack; re-read its code references first.

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A pack of checked notes the person said yes to is shown to a Claude Code session when it does what the pack names, and `due` names the rules to check again.

**Architecture:** One rule file is parsed in `brain-note`; the pack folder, its triggers, the person's list and the rendering live in a `packs` module of `brain`. A new hook point `occasion`, outside the reflex engine like `post-write`, shows them. Adding a pack asks through the own store's window.

**Tech Stack:** Rust, `yaml-rust2`, `toml`, `globset`, `jiff`, `serde_json` (all already in the workspace).

**Spec:** `docs/specs/2026-12-04-checked-notes.md`

**Starts after:** brain 0.8.0 (the own store, plans 1 to 4; its own docs still call that release 0.7.0) is on `main`. It supplies `brain_platform::dialog`, the request file the daemon opens a window for, and `confirm` on the record. The code references below were read at `5b83ae6`; Task 1 re-reads them.

## Global Constraints

- "Nothing in brain's code is about any one field." (spec:5)
  Guard: test: `no_pack_code_or_message_names_law`
- "It returns `additionalContext` and has no code that can deny." (spec:108)
  Guard: test: `no_output_carries_a_decision`
- "It is not a reflex and records no payload: payloads hold whole files and mail." (spec:108)
  Guard: test: `the_occasion_hook_records_nothing`
- "Nothing from the tool call is quoted." (spec:123)
  Guard: test: `nothing_from_the_call_is_in_the_output`
- "Nothing is blocked or delayed past the hook's budget, and brain sends nothing of its own." (spec:22)
  Guard: tests: `over_budget_says_nothing_and_leaves_no_marker`, `a_malformed_payload_or_list_exits_zero`
- "Every pack string is escaped, and brain's own sentences hold none of them." (spec:123)
  Guard: test: `a_pack_cannot_leave_its_fence`
- "The whole attach, across all packs, is at most 6,000 bytes, the lines about unreadable files and packs included;" (spec:123)
  Guard: test: `two_packs_of_long_rules_and_bad_files_stay_under_the_cap`
- "brain sends nothing of its own and writes into no rule file." (spec:41)
  Guard: test: `a_pack_folder_is_byte_for_byte_after_every_command` (Task 6, once every command exists)
- "Until the yes there, nothing is recorded and no rule is shown." (spec:129)
  Guard: tests: `nothing_is_shown_before_the_window_says_yes`, `a_piped_yes_adds_nothing`, `only_the_daemon_adds_a_pack`
- "No client's name, contract or situation goes into this repository, its tests included." (spec:137)
  Guard: the final reviewer reads every fixture and rules on it. No test can know a client's name.
- No em or en dashes and no emojis.
  Guard: the repo rule `nothing_a_person_reads_holds_a_dash_or_an_emoji`

Codebase care:
- Layering: `ARCHITECTURE.md`. `brain-note` says what one file says; `brain-platform` holds every operating-system call; `brain` holds commands, hooks and MCP tools.
- Patterns: a hook that records nothing follows `crates/brain/src/post_write.rs`; text from a file is escaped with `brain::fence::escape`; private writes use `brain_platform::fs::create_new` and `write_atomic`; a window is asked for as the own store's `share` does it (request file, daemon opens it). Never a second way.
- Invariants: `A hook exits 0 and stays in its budget` Prevents a blocked prompt. Binds: T4. `Pack text is data` Prevents a pack speaking as brain. Binds: T3, T4, T5, T6. `The stored pack path is the full one given` Prevents pinning a checkout that is pruned. Binds: T2, T6.
- Repo standards: `CODING_STANDARDS.md` "Consent before a command is a question that ends the turn" (T6); "A config or state change is safe while the last released daemon still runs" (T2: `packs.toml` is a new name); "A derived copy names every later change of its source" (no copy is made).
- Docs that move: `ARCHITECTURE.md`, `README.md`, `docs/traces.md` (T7).

## Review Focus

- A pack folder that is gone or half replaced during a read: said once, never silence, never a panic (T4 `a_missing_folder_is_said_once`).
- A relative pack path, `~` or `..`: refused, so a cloned repository can never stand in for an approved pack (T2 `a_relative_folder_or_dot_dot_is_refused`).
- `packs.toml` changed by two processes at once: neither change is lost (T2 `two_edits_both_land`).
- Two tool calls finishing at once: at worst shown twice, never an error (T4 `two_hooks_at_once_leave_one_marker`).
- A rule with CRLF line ends and a BOM parses as the same rule (T2 `crlf_and_bom_parse_alike`).
- A `due` list cut to 5 still says the full count (T5 `due_counts_every_rule_it_does_not_name`).
- An attach cut at the cap says what was left out (T3 `two_packs_of_long_rules_and_bad_files_stay_under_the_cap`).

## Second executor

none

## Not Built

- Search of rules outside the notes folder: spec non-goal.
- Pack download, store, updates, paid packs: spec non-goal.
- `correct` knowing about rules: spec ruling 6.

## Live check

- Probe (Task 1, before anything is built): the real `PostToolUse`, `UserPromptExpansion` and subagent payloads, and whether an update gives an already connected session a new hook.
- The window: its words as drawn on macOS, after Task 6.
- Headless Claude Code installed by `brain connect claude-code`, scratch copy: add the synthetic pack, do the named thing, five runs each, counting only runs that reach the step; the rule appears 5 of 5 and the reply follows it at least 4 of 5 (Task 7). Also seen: a subagent's own attach; the model reports `pack add` as waiting for the window, not done; it does not call `confirm` on a rule unless told the source was read (Task 7).

## Handoffs

- Release owner, after merge: the release number and its place in the release table.
- Release owner, during the build: a stop from Task 1 (an update does not reach a connected session, or quoted text trips the secret check) or Task 4 Step 5 (cost).

## Library contract

| question | answer | where |
|---|---|---|
| Which events deliver `additionalContext` without blocking | `PostToolUse`, `UserPromptExpansion` | code.claude.com/docs/en/hooks, read 4 December 2026; confirmed by Task 1's probe |
| What a typed command sends | `UserPromptExpansion` with `command_name`, `command_args`, `prompt` | same |
| Subagent identity | `agent_id` in the input | same |
| What a call carries | `Write`, `Edit`, `Read`: `tool_input.file_path`; `Skill`: `tool_input.skill`; MCP: `tool_name` | Task 1's payloads, before Task 4 relies on them |
| Longest `additionalContext` | 10,000 characters, past which it goes to a file | code.claude.com/docs/en/hooks, read 4 December 2026 |
| `globset` anchoring and case on every platform | `case_insensitive(true)`, `literal_separator(true)`; a leading `/` against a Windows path is tested, not assumed | Task 3's tests |
| Matcher syntax | any character beyond letters, digits, `_`, `-`, space, `,` and `\|` makes it an unanchored regular expression | same |
| What the window gives | `Ask::Confirm { title, text, yes }` to `Answer::{Yes, No}`; `BRAIN_TEST_DIALOG` stub in debug builds | docs/omit/plans own store plan 2, Task 1; re-read in Task 1 |

---

### Task 1: Probe

**Files:**
- Create: `crates/brain/tests/fixtures/occasion/post-tool-use-write.json`
- Create: `crates/brain/tests/fixtures/occasion/post-tool-use-skill.json`
- Create: `crates/brain/tests/fixtures/occasion/prompt-expansion.json`
- Create: `crates/brain/tests/fixtures/occasion/subagent.json`
- Create: `crates/brain/tests/fixtures/occasion/post-tool-use-read.json`
- Create: `crates/brain/tests/fixtures/occasion/post-tool-use-mcp.json`

**Interfaces:**
- Produces: six real payloads with every string in them made synthetic: version, paths, ids, prompt, tool input and response, transcript path, plugin, skill and server names.

- [ ] **Step 1:** In a scratch `CLAUDE_CONFIG_DIR` and scratch folder, register a hook that appends its stdin to a file for `PostToolUse` (matcher `^(Write|Edit|Read|Skill|mcp__.*)$`) and `UserPromptExpansion`. Run headless sessions that write a file, read one, call an MCP tool, use a skill, type a command and use a subagent. Save the six payloads.
- [ ] **Step 2:** Time `brain hook post-write` on a non-note, 100 times, on the installed binary; ledger p50 and p95. This is the floor for the new hook.
- [ ] **Step 3:** Re-read `crates/brain/src/hook.rs`, `crates/brain/src/mcp.rs` (`due_reply`, `confirm`), `crates/brain/src/capture.rs` and `brain_platform::dialog` on the branch's base; ledger every name below that has changed.
- [ ] **Step 4:** Run `holds_secret` over a pack of quoted source text, read where it is; ledger the number of files and the number matched, nothing else, and commit nothing from them. A match means that rule would vanish: stop and report it.
- [ ] **Step 5:** On the previous release, `brain connect claude-code` into a scratch config; add a hook entry to the plugin as an update would; see whether a new session runs it. If not, ledger what an update must do, stop and report it.
- [ ] **Step 6:** Commit `test: sample hook payloads from Claude Code`.

### Task 2: A rule file and a pack

**Files:**
- Create: `crates/brain-note/src/rule.rs`
- Modify: `crates/brain-note/src/lib.rs`
- Create: `crates/brain/src/packs/mod.rs`
- Modify: `crates/brain/src/lib.rs`
- Create: `crates/brain/tests/it/packs.rs`
- Modify: `crates/brain/tests/it/main.rs`

**Interfaces:**
- Produces in `brain_note`: `pub struct Rule { pub id: String, pub title: String, pub when: Vec<String>, pub rule: String, pub act: Option<String>, pub verdict: Verdict, pub checked: jiff::civil::Date, pub ask_who: Option<String> }`, `pub enum Verdict { Verified, Partial, Unverifiable }`, `pub fn has_no_ai(raw: &str) -> bool` (asked first, so a tagged file is never parsed or named), `pub fn parse_rule(stem: &str, raw: &str, today: Date) -> Result<Rule, RuleError>`. `act` is the file's `do`.
- Produces in `brain::packs`: `pub struct Manifest { name, by, covers: String, fresh_months: u8, occasions: BTreeMap<String, Triggers> }`, `pub struct Triggers { tools, writes, reads, commands: Vec<String>, reads_outside_project: bool }`, `pub struct Pack { pub manifest: Manifest, pub rules: Vec<Rule>, pub unreadable: Vec<String> }`, `pub fn manifest(folder: &Path) -> anyhow::Result<Manifest>` and `pub fn load(folder: &Path, today: Date) -> anyhow::Result<Pack>` (the hook reads the manifest, matches, and only then loads the rules), `pub struct Added { pub name: String, pub path: PathBuf }`, `pub fn added(data: &Path) -> anyhow::Result<Vec<Added>>`, `pub fn edit(data: &Path, change: impl FnOnce(&mut Vec<Added>) -> anyhow::Result<()>) -> anyhow::Result<()>`, the one writer: read, change and save `packs.toml` under a lock (`write_atomic`, private), refusing when the file cannot be read.

- [ ] **Step 1: Failing tests** in `rule.rs` and `packs.rs`:
  `a_whole_rule_parses`; one test per refusal, each from the spec's "A rule file": id unlike the file name, missing `title`, `when`, `rule`, `verdict`, `checked` or `sources`; `rule` or `do` of 161 characters; `checked` two days ahead (tomorrow passes); `rule` or `do` on two lines; `sources: []`; a source with an empty `cite`; `verified` and `partial` with no `url` or no `quote` (passes with `withheld:`); an empty `quote` or `withheld`; a `url` that is not `https://` or `file://`; `ask` with no `who` or no question; a `status` key; `ask.who` of 101 characters or two lines.
  `crlf_and_bom_parse_alike`; `a_no_ai_tag_in_any_case_is_seen_even_on_a_broken_rule`; `a_body_hashtag_is_not_the_tag`.
  `a_when_naming_no_declared_occasion_is_unreadable`; `an_occasion_with_no_trigger_is_kept`; `a_tool_not_starting_mcp_is_refused`; `a_manifest_string_over_100_or_two_lines_is_refused` (each trigger string too); `more_than_20_occasions_or_triggers_is_refused`; `a_pack_without_covers_or_with_a_name_not_kebab_case_is_refused`; `fresh_months_is_1_to_36_default_6`.
  `load_skips_readme_dot_files_links_large_secret_and_no_ai_files` (64 KiB; the secret fixture is a synthetic key `holds_secret` matches); `a_linked_parent_folder_is_followed_each_load`; `the_saved_path_is_the_full_one_given`; `a_relative_folder_or_dot_dot_is_refused`; `two_edits_both_land`; `an_unreadable_list_is_an_error_and_is_not_saved_over`. Link tests carry a Windows arm.
- [ ] **Step 2:** `scripts/test.sh -p brain-note -p brain packs rule` fails to compile.
- [ ] **Step 3:** Implement. `parse_rule` reads the frontmatter block with `yaml-rust2` (the existing line reader takes no nested values), splitting it with `Split::parse`.
- [ ] **Step 4:** The same command passes.
- [ ] **Step 5:** Commit `feat: read a pack of checked notes`.

### Task 3: Matching, age and what is shown

**Files:**
- Create: `crates/brain/src/packs/matching.rs`
- Create: `crates/brain/src/packs/show.rs`
- Modify: `crates/brain/src/packs/mod.rs`
- Modify: `crates/brain/tests/it/packs.rs`

**Interfaces:**
- Consumes: Task 2.
- Produces: `pub enum Call<'a> { Tool(&'a str), Write(&'a Path), Read(&'a Path), Command(&'a str) }`, `pub fn occasions<'p>(manifest: &'p Manifest, call: &Call, top: Option<&Path>) -> Vec<&'p str>`, `pub fn out_of_date(checked: Date, confirmed: Option<Date>, fresh_months: u8, today: Date) -> bool`, `pub enum Shown<'a> { Rules { name: &'a str, pack: &'a Pack, folder: &'a Path, occasion: &'a str }, Unread { name: &'a str, folder: &'a Path, why: &'a str }, UnreadList }`, `pub fn render(shown: &[Shown], confirmed: &dyn Fn(&Path) -> Option<Date>, today: Date) -> String`. `name` is the name given at `add`; `render` words every problem.

- [ ] **Step 1: Failing tests:** each trigger kind and one near miss each; `a_relative_glob_matches_only_under_the_git_top`; `with_no_repository_every_read_is_outside_and_a_relative_glob_matches_nothing`; `globs_ignore_case_and_take_backslashes_as_slashes`; `a_command_matches_exactly`; `rules_come_in_id_order`; `a_confirmed_day_after_today_is_ignored`; `the_later_day_is_the_one_printed`; `the_added_name_is_shown_not_the_files`; `a_missing_folder_and_an_unreadable_list_are_worded`; `out_of_date_clamps_to_the_month_end` (31 August plus 6 months is the last day of February); `a_later_confirmed_day_resets_the_age`; `the_text_is_the_specs` (the exact block in spec ruling 4); each of `[partial]`, `[unverifiable]`, `[out of date]`, `[open question for <who>: do not treat as settled]`; `a_pack_cannot_leave_its_fence` (`</rules>` and a newline in every pack string: added name, `by`, `covers`, occasion, `rule`, `do`, `ask.who`, folder, rule id, unreadable file name); `two_packs_of_long_rules_and_bad_files_stay_under_the_cap` (ids listed while there is room, then counted); `unreadable_files_are_counted`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement with `globset` (`GlobBuilder` with `case_insensitive(true)` and `literal_separator(true)`).
- [ ] **Step 4:** They pass.
- [ ] **Step 5:** Commit `feat: match a pack's occasions and render its rules`.

### Task 4: The occasion hook

**Files:**
- Create: `crates/brain/src/occasion.rs`
- Modify: `crates/brain/src/hook.rs`
- Modify: `crates/brain/src/main.rs`
- Modify: `crates/brain/src/daemon.rs`
- Modify: `plugin/hooks.json`
- Modify: `crates/brain-repo-rules/tests/rules.rs`
- Modify: `crates/brain/tests/it/connect.rs`
- Create: `crates/brain/tests/it/occasion.rs`
- Modify: `crates/brain/tests/it/main.rs`

**Interfaces:**
- Consumes: Tasks 1 to 3, and the record's confirmed day by vault path as the own store exposes it (Task 1 Step 3 ledgers the function's name). A rule file outside the notes folder has none.
- Produces: `pub fn say(dirs: &Dirs, payload: &str) -> anyhow::Result<Option<Said>>` where `pub struct Said { pub json: String, pub markers: Vec<PathBuf> }`; `pub fn sweep(data: &Path, now: SystemTime) -> io::Result<()>` removes markers older than 30 days. Markers are `<data>/shown/<hex sha256 of session, agent_id, pack, occasion>`.

- [ ] **Step 1: Failing tests,** over Task 1's payloads: `a_write_a_read_an_mcp_call_a_skill_and_a_typed_command_each_attach_with_their_event_name`; `a_confirmed_rule_is_not_shown_out_of_date`; `a_pack_that_does_not_match_has_no_rule_file_read`; `once_per_session_agent_pack_and_occasion`; `a_subagent_is_shown_its_own`; `no_pack_added_says_nothing_and_writes_nothing`; `a_missing_folder_is_said_once`; `an_unreadable_manifest_is_said_once`; `over_budget_says_nothing_and_leaves_no_marker` (the worker has finished building the reply and the main thread is held past the budget, by a debug gate, so a marker made inside `say` fails it); `a_malformed_payload_or_list_exits_zero`; `two_hooks_at_once_leave_one_marker` (empty stderr, one marker, at least one attach); `nothing_from_the_call_is_in_the_output`; `the_occasion_hook_records_nothing` (no row in `traces.db`, no call text in the data folder); `no_output_carries_a_decision`; `old_markers_are_swept`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. `hook.rs` `within` gains the one change it needs: it writes the markers after the output is written, on the printing thread, so `post-write` passes none. The git top is found by walking up from `cwd` for `.git`, with no process spawned. The matcher is `^(Write|Edit|Read|Skill|mcp__.*)$`. Add the `PostToolUse` entry (second in the array) and the `UserPromptExpansion` entry to `plugin/hooks.json`; update the repo rule to six events and its two `PostToolUse` entries. `sweep` runs in the daemon's hourly block (the one `SEND_EVERY` gates), with a daemon test that an old marker goes. The repo rules' planted count and one-entry-per-event shape change with the hooks.
- [ ] **Step 4:** `scripts/test.sh` passes.
- [ ] **Step 5:** Time a release build's whole `brain hook occasion` process on the Mac, 100 runs each: a `Read` matching nothing with no pack, the same with a 45 rule synthetic pack, and a matching one. Ledger p50 and p95 beside Task 1's `post-write` figure. A non-matching call past 50 ms at p95, or any call past 250 ms, stops the build: report it.
- [ ] **Step 6:** Commit `feat: show a pack's rules when the session does what it names`.

### Task 5: `due`, `status` and `confirm`

**Files:**
- Modify: `crates/brain/src/mcp.rs`
- Modify: `crates/brain/src/cli.rs`
- Modify: `crates/brain/src/capture.rs`
- Modify: `crates/brain/src/packs/mod.rs`
- Modify: `crates/brain/tests/it/packs.rs`

**Interfaces:**
- Consumes: `packs::added`, `packs::load`, `packs::out_of_date`, and the same confirmed-day function as Task 4.
- Produces: `pub struct Due { pub total: usize, pub rules: Vec<DueRule>, pub unreadable: Vec<String> }`, `pub struct DueRule { pub pack: String, pub by: String, pub covers: String, pub id: String, pub verdict: Verdict, pub checked: Date, pub path: String }`, `pub fn due(data: &Path, today: Date, confirmed: &dyn Fn(&Path) -> Option<Date>) -> Due`. `path` is the vault path for a rule in the notes folder and the file's own path otherwise. `brain due --json` gives it under `rules`.

- [ ] **Step 1: Failing tests:** `due_names_rules_to_check_again_oldest_first` ("Rules to check again: N", at most 5, each with pack, who answers, what it covers, id, verdict, checked day and path); `due_counts_every_rule_it_does_not_name`; `due_rules_are_fenced_and_a_pack_cannot_leave`; `due_with_rules_and_unreadable_files_stays_under_its_byte_limit` (at most 3 unreadable names, then a count); `due_with_only_rules_does_not_say_nothing_is_due`; `due_names_an_unreadable_pack_file_and_list`; `an_occasion_with_no_trigger_still_comes_due`; `confirm_with_the_path_due_printed_ends_its_out_of_date_and_leaves_the_file`; `confirm_with_the_path_of_a_rule_outside_says_where_to_edit`; `confirms_description_says_when_to_call_it_on_a_rule`; `status_names_the_packs_and_an_unreadable_one`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement. In `due_reply` the rules sit after the notes, escaped inside their own `<rules>` fence, and their bytes are reserved before the notes are sized; `brain due` prints the same. `confirm`'s description gains: "On a rule from a pack, call it only when the person says they read its source again." Its refusal for a path inside an added pack says to update `checked` in the file there.
- [ ] **Step 4:** They pass.
- [ ] **Step 5:** Commit `feat: due names the rules to check again`.

### Task 6: The `pack` tool and command

**Files:**
- Create: `crates/brain/src/packs/ask.rs`
- Modify: `crates/brain/src/mcp.rs`
- Modify: `crates/brain/src/cli.rs`
- Modify: `crates/brain/src/daemon.rs`
- Modify: `crates/brain/tests/it/mcp.rs`
- Modify: `crates/brain/tests/it/packs.rs`
- Modify: `crates/brain-repo-rules/tests/rules.rs`

**Interfaces:**
- Consumes: `packs::{load, added, edit}`, `brain_platform::dialog`, and the shape of the base's `share.rs` (`ask`, `take`, `window`, `last_failure`) and `share_turn` in `daemon.rs`.
- Produces: MCP tool `pack { action: "list" | "add" | "remove", folder: Option<String>, name: Option<String> }`; `brain pack list|add <folder>|remove <name>`; a request file named pack.json in the data folder's requests folder, holding `{ folder, at }`; the last window's outcome in the store under `pack.result`. The command makes a relative folder full from its own directory (`std::path::absolute`, which follows no link); the tool refuses one; both refuse `..`.

- [ ] **Step 1: Failing tests,** with the `BRAIN_TEST_DIALOG` stub: `nothing_is_shown_before_the_window_says_yes`; `the_window_names_maker_coverage_rule_count_unreadable_count_and_every_trigger`; `a_pack_cannot_write_the_windows_words` (each pack string quoted; `list` and `status` escaped); `no_leaves_the_list_as_it_was`; `a_yes_after_remove_is_ignored`; `a_stale_future_or_malformed_request_opens_no_window`; `a_failed_window_is_said` (at the next `list` and in `status`); `add_with_no_daemon_says_to_start_it`; `a_taken_name_is_refused`; `a_pack_renamed_in_its_file_is_still_removed_by_its_added_name`; `add_with_no_window_says_a_pack_cannot_be_added_here`; `the_command_asks_through_the_window`; `a_piped_yes_adds_nothing` (`y` piped to the command, and the list is unchanged); `the_window_shows_the_full_path`; `only_the_daemon_adds_a_pack` (a repo rule on who adds an entry); `the_server_lists_pack_beside_the_base_tools` (add `pack` to `each_tool` and `no_tool_can_flood_a_session`; Task 1 ledgers the base's tool count); `a_pack_folder_is_byte_for_byte_after_every_command`. Window tests run where the base's `share` window tests run.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement as the base's `share` does it, every guard included: refuse when the daemon is not running; move the request aside before reading; drop a malformed, future or over-10-minute request; read the folder again in the daemon; one pack window at a time, independent of the share window; `remove` records its time and clears a waiting request, and a yes to anything asked before that adds nothing; keep the outcome. The tool replies "brain is asking in a window on the screen; nothing is shown until the yes. List packs to see the answer." The command leaves the same request and reads no answer itself. Where windows are not supported, both refuse. The window is titled "brain: add a pack?", its button "Add pack"; it lists the full path, name, "by", "covers", the rule count, the unreadable count and one line per occasion with its triggers, each pack string quoted and escaped. The server instructions do not change.
- [ ] **Step 4:** `scripts/test.sh` passes.
- [ ] **Step 5:** Commit `feat: add a pack with one yes`.

### Task 7: Docs, the repo guard and the live check

**Files:**
- Modify: `ARCHITECTURE.md`
- Modify: `README.md`
- Modify: `docs/traces.md`
- Modify: `crates/brain-repo-rules/tests/rules.rs`

- [ ] **Step 1: Failing test** `no_pack_code_or_message_names_law`: the words `law`, `legal`, `lawyer` and `solicitor`, whole and in any case, are in no line of `crates/brain-note/src/rule.rs`, `crates/brain/src/occasion.rs` or `crates/brain/src/packs/`, nor in the `pack` and `confirm` descriptions and fields the server lists. Plant each in a temporary copy and see it caught. Dashes and emojis are already held by the existing repo rule.
- [ ] **Step 2:** Docs: the layer and process lines, the hook count and tool count, that the occasion hook records nothing, and how to write a pack with a synthetic example. The README claims only that brain "shows your checked rules".
- [ ] **Step 3:** `scripts/test.sh` passes.
- [ ] **Step 4:** Run every item of the headless live check from the Live check list and the window check; ledger what was seen.
- [ ] **Step 5:** Commit `docs: packs of checked notes`.
