# Secret Guard for Claude Code Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A prompt holding a secret is stopped before Claude Code sends it, the person gets the clean text to paste, and brain stores none it can recognise in past sessions.

**Architecture:** One detector in `brain-note` answers both "is there a secret" and "what does the text look like without it". The command hook brain already installs, `brain hook prompt`, runs it first. No mod, no plugin change and no new state, so every connected Claude Code gets the guard when brain updates.

**Tech Stack:** Rust with `regex`, already a dependency.

**Spec:** `docs/omit/specs/2026-12-22-secret-guard-design.md`

**Ruled** (spec, "Rulings"): `password: something` is kept out of storage only, `send anyway:` lets a false alarm through, and this slice is the command hook alone.

## Container check

The spec's `## Container check` keeps brain's detector and brain's prompt hook. This plan goes further and adds no layer at all: the mod the spec designs is left to its own plan. A command hook cannot change the text, so the cost is two keystrokes: clear the box and paste.

## Global Constraints

- "Every check runs on the person's computer and nothing is sent anywhere." (spec:7)
  Guard: Task 1 test: `the_detector_names_no_network_client`
- "The message never repeats the secret." (spec:150)
  Guard: Task 2 test: `no_message_holds_the_secret`
- "It stays inside the 250 ms budget with no daemon and no network." (spec:60)
  - 250 ms: measured on a release build in the live check; CI only catches quadratic work. Guard: Task 2 test: `a_large_paste_is_guarded`
  - No daemon. Guard: Task 2 test: `a_prompt_with_a_key_is_blocked_before_any_reflex`
  - No network. Guard: Task 1 test: `the_detector_names_no_network_client`
- "Stopping it is the default and nothing is remembered: repeating the same prompt stops it again, so doing what the message says can never send the secret." (spec:66)
  Guard: Task 2 test: `the_same_prompt_twice_is_stopped_twice`
- "All fixtures are made up and built at run time, so CI's gitleaks job stays clean." (spec:224)
  Guard: the `gitleaks` job in `.github/workflows/ci.yml`.

Codebase care:
- Layering: `ARCHITECTURE.md`. Detection lives in `brain-note`, hook words in `brain`.
- Patterns to follow: a hook says nothing and exits 0 on any failure (`within` in `crates/brain/src/hook.rs`). An outside program is named by an override that tests point away from the real one (`confined` in `crates/brain/tests/it/main.rs`).
- Invariants: a hook never exits non-zero; Binds: T2. A new shape never removes something `holds_secret` held before; Prevents a stored secret on upgrade; Binds: T1, T3. No secret reaches a panic message, a trace or a log; Binds: T2. No test reaches the developer's clipboard; Binds: T2.
- Repo rules that bind: `a_change_to_the_key_rule_comes_with_rules` and `confined_isolates_external_binaries` in `crates/brain-repo-rules/tests/rules.rs`; `platform_code_lives_in_one_crate` in `crates/brain-repo-rules/tests/source.rs`, so anything that differs by OS lives in `brain-platform`.
- Coding standards: "A config or state change is safe while the last released daemon still runs." The scrub record is a new meta name an older binary never reads; Binds: T3.
- Docs that move: `ARCHITECTURE.md` (what `brain hook` does), `docs/limits.md`, `docs/features.md`.
- Size: `disclosure.rs` is already 543 lines, so it shrinks.

## Review Focus

- A recovery kit wrapped across lines: every group is taken out, not the first line only. Pinned in Task 1.
- The person presses Enter again without clearing the box: stopped again. Pinned in Task 2.
- A slow or missing clipboard tool: the prompt is still stopped and the message does not claim a copy. Pinned in Task 2.
- A memory note holding a test card: stubbed, and an existing copy leaves search. Pinned in Task 3.
- Ordinary developer text full of long ids, hashes and paths: passes unchanged. Pinned in Task 1.

## Second executor

none

## Not Built

- The mod and its one-Enter refill: its own plan, after measuring the box, a long collapsed paste and the prompt's origin in the terminal, the Desktop Code tab and VS Code (spec, "Order").
- Codex, Gemini CLI and Antigravity guards: the first slice is Claude Code (spec, "Order").
- Section 3's traces, gap log, refusals in `capture`, `correct` and room posts, and masking in notes: a second plan, proposed for Wednesday 30 December (spec, "Rulings"). Until it lands brain can still store a secret there.
- The leak notice: its own slot. Task 3 keeps what it will read.
- The markers in what brain writes: the sync plan. This plan only reads them.
- A prompt sent with `send anyway:` is recorded in traces like any other until the second plan.
- Name and value split over lines: not stopped, because name and value matches are storage only.

## Live check

- Terminal, Desktop Code tab and VS Code, one fake of each stopped kind, typed and pasted: absent from a local listener's request, from prompt history, from the transcript, from the paste cache, from `traces.db`, from `brain.db` and from `cache.db`.
- A release build answers a 200 KB prompt inside 250 ms.
- The false alarm table redone with `count_redact` over the developer's own past prompts, counts only.

## Handoffs

- sync plan lane: the detector reads `brain-kit1:`, `brain-invite1:` and `brain-ticket1:`; its kit page must write them, and the parsers in `brain-wire`, `brain-sync` and `brain-seal` (`codes.rs`) must strip them; kits are base32 `A-Z2-7`, a typed `1` read as `I`.

## Library contract

Claude Code's command hook, the only outside surface:

| question | answer | where |
|---|---|---|
| How a prompt is stopped | stdout `decision: block` with exit 0 | `plugin/hooks.json` runs the call with `\|\| true` |
| Keeping the prompt out of the block message | `hookSpecificOutput.suppressOriginalPrompt` | claude-code.d.ts, lines 1336 to 1339 |
| What happens when the hook says nothing | the prompt goes | `within` in `crates/brain/src/hook.rs` |
| What the box holds after a block | the original text, secret included | spec, "Claude Code, measured" |

---

### Task 1: The detector finds spans

**Files:**
- Create: `crates/brain-note/src/secrets.rs`, `crates/brain-note/src/redact.rs`, `crates/brain-note/tests/it/redact.rs`, `crates/brain-note/examples/count_redact.rs`
- Modify: `crates/brain-note/src/disclosure.rs`, `crates/brain-note/src/lib.rs`, `crates/brain-note/tests/it/main.rs`, `crates/brain-repo-rules/tests/rules.rs`, `crates/brain-note/Cargo.toml` (`serde_json` as a dev dependency), `Cargo.lock`

**Interfaces:**
- Produces:
  - `pub enum SecretKind { RecoveryKit, Invite, Ticket, Token, PrivateKey, AddressPassword, Card }`, `pub fn name(self) -> &'static str`: "recovery kit", "invite", "ticket", "API key or token", "private key", "password", "card number"
  - `pub struct Redacted { pub clean: String, pub kinds: Vec<SecretKind>, pub may_send: bool }`; `kinds` holds each kind once; `may_send` is false when any hit carries one of brain's markers
  - `pub fn redact(text: &str) -> Option<Redacted>`

- [ ] **Step 1: Write the failing tests** in the new test file. Every secret is built from parts at run time.
  - `each_stop_level_kind_is_replaced`: one case per shape, Basic authorization included; `redact(&format!("use {s} now")).unwrap().clean == "use [secret removed] now"`, and `holds_secret` is true.
  - `an_address_keeps_its_scheme_and_host`.
  - `brains_own_are_found_with_and_without_a_marker`: each form; the invite as `brain1-` with four hex parts and a ticket, the clean text holding no part of it.
  - `a_wrapped_kit_is_removed_whole`: wrapped at 39 columns, with and without the marker, any case; the clean text holds no group of it and keeps the sentence after it.
  - `a_part_of_a_kit_passes`: 11 groups, no marker.
  - `only_a_marked_secret_may_never_be_sent`: `may_send` false for each marker, true for a token and a marker-less ticket.
  - `a_card_needs_an_issuer_and_luhn`: spaces and dashes are found; one digit changed, and a Luhn number with no issuer, are not.
  - `a_name_and_value_is_not_stopped`: `redact("password: hunter22x")` is `None`, `holds_secret` true.
  - `overlapping_hits_are_replaced_once`: a bearer token that is also a JWT.
  - `ordinary_text_passes`: nanosecond timestamps, long numeric ids, a long dotted base64url token, a list of four letter words one to a line, a sentence naming `brain-kit1:`, git hashes, UUIDs, file paths, base64 of prose, long ids, code that names a key, a paragraph of four letter words.
  - In `rules.rs`, `the_detector_names_no_network_client`: `reaches_out` over `secrets.rs`, `redact.rs` and `disclosure.rs`.
- [ ] **Step 2:** `scripts/test.sh -p brain-note -p brain-repo-rules`. Expected: does not compile, `redact` not found.
- [ ] **Step 3: Implement.** Move the key rule out of `disclosure.rs` into `secrets.rs` (`SECRETS`, `PLACEHOLDER`, the patterns beside it, `stands_in`, `find_secret`); spans, cards and brain's own shapes go in `redact.rs`. Patterns with no `name` group each carry a `SecretKind`. `holds_secret` and `holds_secret_as_written` are both also true when `redact` is `Some`. `redact` matches the text as given, taking `\r\n` as a line break, and changes nothing outside its spans.
  - An address: only the password is replaced, `scheme://user:[secret removed]@host`. The pattern gains a capture group for it, and overlapping or touching spans merge.
  - Markers are `brain-(kit1|invite1|ticket1):`, any case, with at least 16 characters of payload after them, so prose naming a marker passes. A space or line break may follow the colon.
  - A kit: groups of four of `A-Z` and `1-7`, any case, separated by a dash, a line break, or both, with spaces or tabs allowed around the break and never between groups on one line. A break is crossed only into a line whose first group is followed by a dash, a line break or the end, so `-` at a line end carries on and a following sentence does not. Marker-less, it takes 12 or more groups and at least 8 dashes. Marked, the span runs over every such group after the marker, the last one short or not, and takes `0`, `8` and `9` too.
  - An invite (`brain-invite1:` or `brain1-`) and a ticket: a run of `A-Za-z0-9_.-`. `brain1-` needs its four hex parts. A line break is carried over only into a line that is one token of 8 or more characters holding a digit, `-`, `_` or `.`. A marker-less ticket may hold breaks anywhere inside its 32, dot, 86.
  - A marker-less ticket and a card may not touch another letter, digit, `_`, `-` or `.` followed by one.
  - New shapes, one table row and test case each: gitleaks v8.28.0 `sendgrid-api-token`, `shopify-access-token`, `shopify-custom-access-token`, `shopify-private-app-access-token`, `shopify-shared-secret`, `pypi-upload-token`, `digitalocean-pat`, `linear-api-key`, `postman-api-token`, and brain's own `GOCSPX-`. Cards: 13 to 19 digits with single spaces or dashes, the issuer ranges of Visa, Mastercard, American Express, Discover, Diners, JCB and UnionPay, then Luhn.
  - `RULES` goes from 15 to 17, and `rule_pin` hashes `secrets.rs` and `redact.rs` as well as the range left in `disclosure.rs`. `count_redact` reads one JSON string a line on stdin and prints a count per kind, never text. The pin test and `the_pin_moves_with_the_rule_and_with_rules` take their new start anchor in `disclosure.rs`. Tests add a kit wrapped after a dash and with trailing spaces, a ticket wrapped at 80 columns, and `brain1-test` as ordinary text.
- [ ] **Step 4:** `scripts/test.sh -p brain-note -p brain-index -p brain-repo-rules`. Expected: PASS, and `disclosure.rs` under 500 lines.
- [ ] **Step 5:** Commit `feat: find secrets as spans, with brain's own, more key shapes and cards`.

### Task 2: The prompt hook stops it

**Files:**
- Create: `crates/brain/src/prompt_guard.rs`, `crates/brain-platform/src/clipboard.rs`
- Modify: `crates/brain-platform/src/lib.rs`, `crates/brain/src/hook.rs`, `crates/brain/src/main.rs`, `crates/brain/tests/it/main.rs`, `crates/brain-repo-rules/tests/rules.rs`, `ARCHITECTURE.md`
- Test: `crates/brain/tests/it/hook.rs`

**Interfaces:**
- Consumes: `brain_note::redact`
- Produces: `pub fn say(prompt: &str, left: Duration) -> Option<String>`, where `left` is what remains of the budget `within` started (`widened().unwrap_or(BUDGET)` less the time gone, never below zero); `prompt_guard` is declared beside `mod hook` in `main.rs`: the hook's JSON, or `None` to let the prompt on. `Format` gains `Codex`, which is `ClaudeCode` everywhere but here.

The decision, first match wins, one test a row:

| # | Condition | Result | Test |
|---|---|---|---|
| 1 | Not the Claude Code door | pass | `the_codex_door_is_not_guarded` |
| 2 | `redact` finds nothing | pass | `a_clean_prompt_is_silent` |
| 3 | Begins `send anyway:` (leading space and case ignored) and `may_send` | pass | `send_anyway_lets_a_false_alarm_through` |
| 4 | Begins `send anyway:`, marked secret | block | `brains_own_are_never_sent` |
| 5 | Clipboard took the clean text | block, message A | `the_clean_text_goes_to_the_clipboard` |
| 6 | Otherwise | block, message B | `a_slow_or_missing_clipboard_still_blocks` |

Block is `{"decision":"block","reason":<message>,"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","suppressOriginalPrompt":true}}`, printed alone.
- Message A: `brain stopped this prompt: it held your <kinds>. Nothing was sent. The clean text is on your clipboard: clear the box, paste, press Enter.`
- Message B: `brain stopped this prompt: it held your <kinds>. Nothing was sent. Take it out of the box and send again.`
- When `may_send`, both add: ` If it is not a secret, start the prompt with "send anyway:".`
- `<kinds>` is each kind's name once, joined `a`, `a and b`, `a, b and c`.

- [ ] **Step 1: Write the failing tests**, the six above and:
  - `a_prompt_with_a_key_is_blocked_before_any_reflex`: `traces.db` holds no run, and no daemon is started.
  - `the_same_prompt_twice_is_stopped_twice`.
  - `no_message_holds_the_secret`: every kind, both messages, stderr included.
  - `a_large_paste_is_guarded`: 200 KB ending in a fake key is blocked under the widened test budget, with a clipboard stub that never reads its stdin.
  - Add the guard path to `a_hook_never_exits_non_zero`.
- [ ] **Step 2:** `scripts/test.sh -p brain hook`. Expected: FAIL.
- [ ] **Step 3: Implement.** `run` takes the `Format`; `prompt_guard::say` runs as soon as stdin is parsed, before `Dirs::resolve` and `Config::find`. The clipboard is `brain_platform::clipboard::copy(text: &str, within: Duration) -> bool`: `BRAIN_CLIPBOARD` when set (handed UTF-8 on every OS), else `pbcopy` on macOS, `wl-copy` when `WAYLAND_DISPLAY` is set and `xclip -selection clipboard` otherwise on Linux, `clip.exe` with UTF-16LE and a mark on Windows. One program, never a second try. stdout and stderr are null and stdin is written from its own thread, so a program that never reads cannot hold the hook. The wait is `left` less 50 ms, and at most 100 ms unless a test widened the budget; at its end the child is killed and reaped, and the block is printed with message B. `confined` sets `BRAIN_CLIPBOARD` to a missing path and `confined_isolates_external_binaries` requires it. Stubs are a shell script, and a `.cmd` on Windows. The writing thread drops stdin when done and is never joined after a timeout. Stubs start no process of their own, and no unit test in `brain-platform` runs `copy` without the override. The pass for `send anyway:` checks the prefix without copying the prompt. `parse` sets `Format::Codex` for the codex door and every `ClaudeCode` match arm in `main` takes both; the guard runs only for the prompt point with a string `prompt`.
- [ ] **Step 4:** `scripts/test.sh -p brain -p brain-repo-rules`. Expected: PASS.
- [ ] **Step 5:** Commit `feat: the prompt hook stops a prompt that holds a secret`.

### Task 3: Stored copies, status and limits

**Files:**
- Modify: `crates/brain-index/src/sessions.rs`, `crates/brain/src/connect.rs`, `crates/brain/src/cli.rs`, `docs/limits.md`, `docs/features.md`
- Create: `crates/brain/tests/it/status.rs`, built on every OS
- Test: `crates/brain/tests/it/sessions.rs`, `crates/brain/tests/it/main.rs`, `crates/brain/tests/it/import.rs`

**Interfaces:**
- Consumes: `brain_note::holds_secret`, `brain_note::redact`
- Produces: `pub fn guarded_lines(dirs: &Dirs) -> Vec<String>` in `connect`; truth meta `secret_found:<kind>` holding the date of the latest dropped turn that held that kind, and its app. The value is `<RFC 3339 time> <app>`; the app is Codex or Antigravity by the turn's `uuid` prefix, else Claude Code; the later time wins. A secret found only in a title records nothing.

Every reader of `holds_secret` now reaches cards and the new shapes, and keeps doing what it does: memory import stubs the note, provider import and follow withhold it, the brief leaves `MEMORY.md` out, tutorial and memory trim skip it, reindex and upgrade leave memory copies unsearched, past sessions drop the turn.

- [ ] **Step 1: Write the failing tests.**
  - `a_memory_holding_a_card_is_stubbed_and_leaves_search`.
  - `a_stored_kit_is_gone_after_an_upgrade`: a turn and a title seeded under an older version are gone, and `secret_found:recovery kit` holds the turn's own date and app and nothing of the kit. A turn dropped for a name and value records nothing.
  - `status_names_each_app_and_whether_a_pasted_secret_is_guarded`, in a module that runs on every OS: `Claude Code: pasted secrets are stopped before they are sent`; each other connected app: `<app>: pasted secrets are not guarded`. A pinned Claude Code and a pinned Codex are listed. A settings file that cannot be read gives `<app>: brain cannot tell whether pasted secrets are guarded`. A store with a Claude Code caller and no installed plugin does not say guarded.
- [ ] **Step 2:** `scripts/test.sh -p brain sessions connect import`. Expected: FAIL.
- [ ] **Step 3: Implement.** `scrub` takes the truth transaction before the cache one, and commits what `redact` found in the turns it removes before it commits their removal; the `brain` version is set after. `guarded_lines` counts an app as connected when the store has a caller for it that is not revoked, or the readers behind `connect::unpinned` find it; it does not take their early returns for pinned installs or floors. `status` prints the lines. `docs/features.md` says the guard comes from the next release. Each limits bullet ends with its test's name: apps with no hook (the status test), a kit copied in part (`a_part_of_a_kit_passes`), name and value (`a_name_and_value_is_not_stopped`), Codex (`the_codex_door_is_not_guarded`). Files, images, attachments, `@` files, tool output, cloud sessions, phones and a scheduled prompt replacing the clipboard go in the same section's prose. Claude Code is said to be guarded only when its own settings show brain's plugin registered and enabled; a caller row or a staged folder alone is `not guarded`, and unreadable settings are `cannot tell`. A Codex caller row counts as connected. `status --json` does not carry these lines. The limits prose also names: Claude Desktop is only detected on macOS, and set-aside and legacy session stores are not scrubbed.
- [ ] **Step 4:** `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5:** Commit `feat: status says which apps are guarded, and the scrub keeps what it found`.

### Task 4: Live check

- [ ] Run each `## Live check` item and ledger it as `Live check: <item>: <what was seen>`. The Desktop and VS Code items need the person at the Mac.
- [ ] Do not release until Robin has ruled whether the upgrade may delete past turns holding a secret. On a no, those turns are left out of search and kept.
