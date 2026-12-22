# Secret Guard for Claude Code Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A secret pasted into Claude Code is taken out before the prompt is sent, and brain stores none it can recognise in past sessions.

**Architecture:** One detector in `brain-note` answers both "is there a secret" and "what does the text look like without it". `brain hook guard` serves a small mod, and `brain hook prompt` runs the same check as the backstop when mods are off.

**Tech Stack:** Rust (regex, sha2, getrandom, all already dependencies), one JavaScript mod file.

**Spec:** `docs/omit/specs/2026-12-22-secret-guard-design.md`

**Written on the spec's leans, not yet ruled:**
- a) Stop and refill for one Enter. If the ruling is "send cleaned", Task 4's typed branch becomes the rewrite it already has for untyped prompts.
- b) `password: something` is kept out of storage only. If the ruling is "stop too", Task 1's `guard` also runs the name and value pattern.

## Container check

The spec's `## Container check` keeps the existing container. The existing container is brain's detector and brain's prompt hook. Both stay. The mod is added because a command hook cannot change the text or refill the box (spec:25-28). No cache, daemon or protocol is added. The one new state is a small file of salted digests for a repeated send.

## Global Constraints

- "Every check runs on the person's computer and nothing is sent anywhere." (spec:7)
  Guard: Task 2 test: `the_guard_answers_with_no_daemon_and_no_network`
- "The message never repeats the secret." (spec:150)
  Guard: Task 3 test: `no_message_holds_the_secret`
- The prompt is never passed as a command line argument (spec:50).
  Guard: Task 4 test: `the prompt goes to brain on stdin`
- The hook stays inside its 250 ms budget (`hook::BUDGET`).
  Guard: Task 3 test: `a_large_paste_is_guarded_inside_the_budget`
- "All fixtures are made up and built at run time, so CI's gitleaks job stays clean." (spec:224)
  Guard: the `gitleaks` job in `.github/workflows/ci.yml`, already required.

Codebase care:
- Layering: `ARCHITECTURE.md`. Detection lives in `brain-note`, hook words in `brain`.
- Pattern to follow: a hook says nothing and exits 0 on any failure (`crates/brain/src/hook.rs`, `within`). Plugin files are templates listed in `FILES` (`crates/brain/src/plugin.rs`).
- Invariants: a hook never exits non-zero; Binds: T2, T3. A new shape never removes something `holds_secret` held before; Prevents a stored secret on upgrade; Binds: T1, T5. No secret or prompt reaches a panic message, a trace or a log; Binds: T2, T3.
- Coding standards: "A config or state change is safe while the last released daemon still runs." The digest file is a new name an older binary never reads; Binds: T2.
- Docs that move: `docs/limits.md`, `docs/features.md`.

## Review Focus

- A slash command whose arguments hold a key: a rewrite is not applied to commands, so it must be dropped, not rewritten. Pinned in Task 4.
- A false alarm sent twice with mods on: the second send passes the mod and then meets the command hook, which must also pass it. Pinned in Task 3.
- A prompt typed from a phone over the bridge: drop it and leave the terminal's box alone. Pinned in Task 4.
- The person types while the refill is waiting: their new draft is not overwritten. Pinned in Task 4.
- The clipboard tool is missing: the message must not say the clean text is on the clipboard. Pinned in Task 3.

## Second executor

none

## Not Built

- Codex, Gemini CLI and Antigravity guards: unmeasured (spec, "Not measured"). The command hook guards only the Claude Code door.
- Section 3's other stores (traces, the gap log, refusals in `capture`, `correct` and room posts, masking notes): a second plan. Until it lands, "brain stores no secret it can recognise" holds for past sessions and for prompts stopped here only.
- The leak notice and the clipboard watch: their own layers, later slots.
- The kit, invite and ticket markers in what brain writes: the sync plan. This plan only reads them.
- Name and value split over lines: not stopped, because name and value matches are storage only (spec:93).

## Live check

- The refill in the Claude Desktop Code tab and the VS Code panel, with a long collapsed paste.
- The terminal, a fake key typed and pasted: absent from a local listener's request, from prompt history, from the transcript and from the paste cache. The same with mods off.
- The false alarm table redone with the shipped rules over the developer's own past prompts, counts only.

## Handoffs

- sync plan lane: the detector reads `brain-kit1:`, `brain-invite1:` and `brain-ticket1:`; its kit page must write them.

## Library contract

Claude Code mod API, read from the engine's types (`claude-code.d.ts`, 2.1.354):

| question | answer | where |
|---|---|---|
| Who sends a prompt | `e.origin.kind`: `composer`, `bridge`, `sdk`, `peer`, `scheduled-trigger` and others | `PromptOrigin` |
| Can a hook change it | `next({ ...e, text })`; `{ drop: reason }` stops it | `prompt.submit` |
| When a rewrite is not applied | slash commands (`e.command`), and `e.isMeta` starting a turn | `PromptSubmitInput` |
| What a broken mod does | the prompt goes through | `prompt.submit` remarks |
| Running brain | `$.process.run(argv, { stdin, timeoutMs })` | `ProcessRunInit` |
| The box | `$.prompt.read()`, `$.prompt.fill({ text })`; `isFilled: false` headless or under a dialog | `prompt.read`, `prompt.fill` |

---

### Task 1: The detector finds spans

**Files:**
- Modify: `crates/brain-note/src/disclosure.rs`
- Modify: `crates/brain-note/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub enum SecretKind { RecoveryKit, Invite, Ticket, Token, PrivateKey, AddressPassword, Card }` with `pub fn name(self) -> &'static str`: "recovery kit", "invite", "ticket", "API key or token", "private key", "password", "card number"
  - `pub struct Guarded { pub clean: String, pub kinds: Vec<SecretKind> }`
  - `pub fn guard(text: &str) -> Option<Guarded>`
  - `pub const MARKERS: &str = r"brain-(?:kit1|invite1|ticket1):[A-Za-z0-9_.-]{8,}"`, matched without case

- [ ] **Step 1: Write the failing tests.** In the module's tests. Every secret is built from parts at run time.
  - `each_stop_level_kind_is_replaced`: one case per kind, plus Basic authorization; `guard(&format!("use {s} now")).unwrap().clean == "use [secret removed] now"`, and `holds_secret` is true.
  - `an_address_keeps_its_scheme_and_host`: the clean text still starts with `postgres://` and ends with the host.
  - `brains_own_are_found_with_and_without_a_marker`: each marker form; 12 dashed base32 groups of four; `brain1-` and hex; 32 base64url characters, a dot, 86 more.
  - `a_part_of_a_kit_passes`: 11 groups, no marker, is `None`.
  - `a_card_needs_an_issuer_and_luhn`: a test card number with spaces and with dashes is found; the same with one digit changed, and a Luhn-valid number with no issuer range, are `None`.
  - `a_name_and_value_is_not_stopped`: `guard("password: hunter22x")` is `None` while `holds_secret` is true.
  - `two_secrets_and_overlaps_are_replaced_once`: a bearer token that is also a JWT gives one `[secret removed]`.
- [ ] **Step 2:** `cargo nextest run -p brain-note disclosure`. Expected: does not compile, `guard` not found.
- [ ] **Step 3: Implement.** Move the patterns of `SECRETS` that have no `name` group into a list of `(SecretKind, Regex)`; `holds_secret_as_written` checks both lists. Add the marker and marker-less shapes. Add every rule of gitleaks v8.28.0 config/gitleaks.toml whose expression starts with a literal prefix of three or more characters and is not already covered, one table row and one test case each (SendGrid `SG.`, Shopify `shp..._`, PyPI `pypi-AgEIcHlwaS5vcmc`, Google `GOCSPX-` among them). Its generic rule is not ported (spec:107). Cards: 13 to 19 digits with single spaces or dashes, issuer ranges for Visa, Mastercard, American Express, Discover, Diners, JCB and UnionPay, then Luhn. `holds_secret` is also true when `guard` is `Some`. `RULES` goes from 15 to 16.
- [ ] **Step 4:** `scripts/test.sh -p brain-note -p brain-index`. Expected: PASS.
- [ ] **Step 5:** Commit `feat: find secrets as spans, with brain's own, more key shapes and cards`.

### Task 2: `brain hook guard`

**Files:**
- Create: `crates/brain/src/guard.rs`
- Modify: `crates/brain/src/hook.rs`, `crates/brain/src/lib.rs`
- Test: `crates/brain/tests/it/hook.rs`

**Interfaces:**
- Consumes: `brain_note::guard`
- Produces:
  - `pub enum Verdict { Pass, Stop { clean: String, kinds: Vec<SecretKind>, may_repeat: bool } }`
  - `pub fn check(data: &Path, text: &str, now: Timestamp) -> Verdict`
  - `brain hook guard`: stdin is the prompt text, raw. Silence means pass. A hit prints `{"clean": "...", "message": "..."}`, the message being `brain took your <kinds> out before it was sent. Press Enter to send the rest.`

- [ ] **Step 1: Write the failing tests.**
  - `the_guard_answers_with_no_daemon_and_no_network`: a fresh `Home`, no `init`, a fake key on stdin, gets the JSON and exit 0.
  - `a_clean_prompt_is_silent`.
  - `the_same_text_passes_once_more_within_two_minutes`: unit test on `check` with a given clock: stop, then pass at 119 s as often as asked, stop again at 121 s.
  - `brains_own_never_pass_a_second_time`: kit, invite, ticket.
  - `the_allowance_file_holds_no_text`: the file does not contain the secret or any 8 character run of it.
- [ ] **Step 2:** `scripts/test.sh -p brain guard hook`. Expected: FAIL.
- [ ] **Step 3: Implement.** `guard` is handled in `hook::main` for the Claude Code door only, before `Config::find`, inside `within`. The allowance is `guard-allow.json` in the data folder: a random salt and `(sha256(salt + text), at)` pairs, expired ones dropped on write, written with `write_atomic`. An entry is not consumed when used: the mod and the command hook both read it.
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit `feat: brain hook guard answers with the prompt's clean text`.

### Task 3: The command hook backstop

**Files:**
- Modify: `crates/brain/src/guard.rs`, `crates/brain/src/hook.rs`
- Test: `crates/brain/tests/it/hook.rs`

**Interfaces:**
- Consumes: `guard::check`
- Produces: `brain hook prompt` on the Claude Code door prints, on a hit, `{"decision":"block","reason":<message>,"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","suppressOriginalPrompt":true}}` and nothing else.

- [ ] **Step 1: Write the failing tests.**
  - `a_prompt_with_a_key_is_blocked_before_any_reflex`: the block JSON; `traces.db` holds no run.
  - `the_clean_text_goes_to_the_clipboard`: a stub `pbcopy` first on `PATH` records its stdin; the message ends `Clear the box, paste, press Enter.`
  - `with_no_clipboard_tool_the_message_does_not_claim_one`: empty `PATH`; the message is `brain stopped this prompt: it held your <kinds>. Take it out and send again.`
  - `no_message_holds_the_secret`.
  - `a_repeat_passes_the_guard_then_the_hook`: `hook guard`, `hook guard` again (silent), then `hook prompt` with the same text is not blocked.
  - `the_codex_door_is_not_guarded`.
  - `a_large_paste_is_guarded_inside_the_budget`: 200 KB ending in a fake key, no widened budget, is blocked.
- [ ] **Step 2:** `scripts/test.sh -p brain hook`. Expected: FAIL.
- [ ] **Step 3: Implement.** `Format` gains `Codex`, which behaves as `ClaudeCode` everywhere but here. The clipboard is written through `pbcopy` on macOS, `wl-copy` then `xclip -selection clipboard` on Linux, `clip.exe` with UTF-16LE and a mark on Windows. For kinds that may repeat, the message adds `If it is not a secret, send the same text again.`
- [ ] **Step 4:** Run the same command. Expected: PASS.
- [ ] **Step 5:** Commit `feat: the prompt hook stops a prompt that holds a secret`.

### Task 4: The mod

**Files:**
- Create: `plugin/guard.js`, `plugin/guard.test.ts`
- Modify: `plugin/hooks.json`, `crates/brain/src/plugin.rs`

**Interfaces:**
- Consumes: `brain hook guard` (Task 2), `brain_note::MARKERS` (Task 1)
- Produces: `guard.js` in the staged plugin's hooks folder, named by `"modules": ["./guard.js"]`.

- [ ] **Step 1: Write the failing tests.** `guard.test.ts` uses `claude-code/testing` with `$.process.run` mocked.
  - `the prompt goes to brain on stdin`: argv holds no part of the text.
  - `a typed prompt is dropped and the box refilled clean`: the box holds the dropped text first, then the clean text.
  - `a box the person has typed in is left alone`, with the message then ending `Delete it from the box.`
  - `a box never refilled within 2 s is left alone`.
  - `a slash command with a key is dropped`.
  - `a bridge prompt is dropped and the box untouched`.
  - `a peer or scheduled prompt is rewritten`; with `isMeta` it is dropped.
  - `a failed check lets a plain key through and stops a marker`.
  - In Rust: `the_mods_marker_pattern_is_the_detectors` (the string in `guard.js` equals `MARKERS`) and `the_plugin_names_the_mod` (staged `guard.js` carries the exe path and caller, and `hooks.json` lists the module).
- [ ] **Step 2:** `scripts/test.sh -p brain plugin` and, on a staged copy, `claude plugin test .`. Expected: FAIL.
- [ ] **Step 3: Implement.** `export const register` with one `prompt.submit` hook. It runs `[BRAIN, "hook", ...CALLER, "guard"]` with `timeoutMs: 500`; a throw or non-zero exit counts as failed. The refill is started without being awaited and polls `$.prompt.read()` every 50 ms for 2 s, filling only when the box equals the dropped text. `stage()` writes a `.js` file's path JSON-escaped, as for `.json`. `guard.js` joins `FILES`.
- [ ] **Step 4:** Run both. Expected: PASS.
- [ ] **Step 5: Probe an older Claude Code.** Install 2.1.286 into a temporary directory, load the staged plugin with an isolated config, send `hi`. Record whether the plugin and its command hooks still load. If they do not, write `modules` only when the connected `claude --version` is 2.1.287 or later, with a test.
- [ ] **Step 6:** Commit `feat: a mod takes a pasted secret out and refills the box`.

### Task 5: Status, past sessions and the docs

**Files:**
- Modify: `crates/brain/src/connect.rs`, `crates/brain/src/cli.rs`, `docs/limits.md`, `docs/features.md`
- Test: `crates/brain/tests/it/connect.rs`, `crates/brain/tests/it/sessions.rs`

**Interfaces:**
- Consumes: `brain_note::holds_secret` (Task 1)
- Produces: `pub fn guarded_lines(dirs: &Dirs) -> Vec<String>` in `connect`, one line per connected app.

- [ ] **Step 1: Write the failing tests.**
  - `status_names_each_app_and_whether_a_pasted_secret_is_guarded`: `Claude Code: pasted secrets are stopped before they are sent`; Codex, Gemini, Antigravity and Claude Desktop: `<app>: pasted secrets are not guarded`.
  - `a_stored_kit_is_gone_after_an_upgrade`: seed `transcripts.db` under an older version with a fake kit in a turn and a title, open with the current one, find neither.
- [ ] **Step 2:** `scripts/test.sh -p brain connect sessions`. Expected: the status test fails; the upgrade test passes once Task 1 is in, and fails on `origin/main`.
- [ ] **Step 3: Implement** `guarded_lines`, call it where `status` adds `connect::unpinned`, and write the limits: apps with no hook, phones, files and tool output, prose with no known shape, a kit copied in part.
- [ ] **Step 4:** `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5:** Commit `feat: status says which apps are guarded`.

### Task 6: Live check

- [ ] Run each `## Live check` item and ledger it as `Live check: <item>: <what was seen>`. The Desktop and VS Code items need the person at the Mac.
