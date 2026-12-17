# Cold review 2: screen context parts 1 and 2 (docs/omit/specs/2026-12-18-screen-context-1-capture-design.md, -2-decider-design.md)

### Verdict

**NOT READY**

Part 1 (capture) is PLAN AFTER FIXES: no blocker of its own, but its one consent window is made false by part 2. Part 2 (decider) is NOT READY on three blockers. Review 1's stop is cleared: the split removed most of the holes; three structural ones remain, all in part 2 or at the seam between the parts.

[holes: 3]

[doc: 28e0a3fb5a23be6a8a0a1c85ad0943710dee50c54006e86c733d8b0ac1c4609f] (part 1)

[doc: c8b276c338844aa037ae646b6e1baa030156ad924c09795ef0f165b3ed34cf94] (part 2)

Note: HEAD moved while I reviewed (07fae090 at dispatch, 959091c0 when I finished; history was rewritten, the two spec files are byte-identical by hash). Review 1 at HEAD has also been edited (its private repo name removed); the closure table below uses review 1's finding ids, which did not change.

### Review 1 closure

| Review 1 | Status | Where |
|---|---|---|
| B1 container check, new storage layer | Part 1: closed (Container check, part 1 line 21-23). Part 2: still open, see B1 below | part 2 line 24-26 |
| B2 shadow mode could never leave shadow | Closed. Entries from day one, threshold set from 20+20 fixtures, labels only move it (part 2 line 56). New gaps in I9 | part 2 line 56 |
| B3 no-ai text reaches the model | Moved and partly closed: part 1 line 71 clears text on a name match before anything sees it. A no-ai page with no name in it still reaches the local model; part 2 line 18 says it cannot. See I5 | part 1 line 71 |
| B4 entries contradict the menu bar and hours walls | Answered by part 2 open question 1, which names the two walls it amends. The amendment is incomplete and the question's alternative is false. See B2, I4 | part 2 line 9 |
| B5 old updater cannot verify a bundle | Closed in outline by the bridge release (part 1 line 44). Install mechanics open, see I3 | part 1 line 44 |
| B6 no dialog or login start off macOS | Answered by open question 3 and slices 4, 5. Collides with the e2ee plan, see I6 | part 1 lines 11, 105, 119-120 |
| B7 tray in the daemon | Closed: helper process `brain-tray` (open question 2). Open: Linux hosts and how the tray starts, see I8 | part 1 lines 10, 99 |
| I1 no encrypted store on main | Closed (part 1 line 60). Minor M1 | |
| I2 when text is read | Closed (part 1 line 55, per sample past 30 s) | |
| I3 call count and budget | Closed (part 2 line 56 "1 to 22 calls", line 64 "20 calls a minute"); GPU left, see I11 | |
| I4 real runtime in the canary | Closed (part 2 Done 5, section 5). Paging said in part 1 Done 2 | |
| I5 key readable by brain alone | Closed (part 1 line 94, `docs/limits.md`) | |
| I6 per-OS rows | Closed for (a) pixels, (c) macOS 14/15, (d) OCR language. (b) Wayland idle and lock still weak, see I8 | |
| I7 profile expiry | Closed by the 180-day check at signing (part 1 line 46); M5 | |
| I8 launch route | Answered by the spike, which decides (part 1 lines 45, 47) | |
| I9 hours consent and shape | Mapping closed (part 2 line 12); the hours spec text it retires is not amended, see I5 below | |
| I10 budget test unbuildable | Closed (part 2 line 67 says no CI job measures it) | |
| I11 unverified model, licence | Moved to slice 0 and open question 5; the model is still unverifiable by me (SUSPECTED) | part 2 lines 13, 89 |
| I12 size | Closed: 124 and 93 lines against about 150 (rules.md `## Size`); part 2 slice 1 is still probably over 800 source lines, M7 | |
| M1 16-24 GB band | Closed (part 2 line 13) | |
| M2 hash of input | Closed (part 2 Done 2: never the text or a hash of it) | |
| M3 name the probe source | Closed by "the port" for macOS; the port's capture.rs/probe.rs is the source (part 1 line 3) | |
| M4 spike used `security` | Closed (part 1 line 47: a program signed by the same team with another identifier) | |
| M5 bundle ids, Swift app | Closed in part 1 line 100 for the Swift app being unbuilt; what it carried is homeless, see I7 | |
| M6 shortcut text capture | Closed: shortcut fixed, no change window (part 1 line 101) | |

### Findings

#### Blockers

[finding: B1] [gate: scope] Part 2's Container check (line 24-26) lists what is kept and what is new, but never asks whether an OS boundary, separate folders or deleting code solves it, and the new storage layer has no stage trace. The entries table with its own words and vector index inside the screen store (line 73), plus a loopback HTTP runtime (line 58), are a new storage layer and a new IPC layer; nothing measured shows rules-only hours (the hours spec's classifier, `docs/omit/specs/2026-12-07-brain-hours-design.md:104`) misses enough to need them. Slice 0 (line 89) measures models, not the misses of the rules it would replace. CONFIRMED by reading. Review 1 B1 named the cheaper answer (segments and rules-only hours first, decider after measured misses) and part 2 neither takes it nor rules it out. A plan written from this commits to llama.cpp, a second index and a 9 GB download on a guess. Needed: a sentence ruling out the cheaper answer with a measurement behind it (count of undecided 5-minute blocks on a real week after the rules), or slice 0 gains that count and slices 1 to 4 wait on it.

[finding: B2] Entries "held from every model" and "no session sees them" cannot hold, and the open question 1 alternative is false. Part 2 line 14 (question 6) says a held entry is found "in the tray or `brain screen kept`, no session sees it", and line 9's alternative says entries "for the person only (the tray and `brain screen kept`)" leave both walls standing. But an agent's shell runs `brain screen kept` as the same user and gets the text printed; the menu bar spec says exactly this about hours (`brain screen hours` ... "an agent's shell can run it like any command", the maintainer's call 6, and wall point 5 "brain has no command that prints the text", `docs/specs/2026-12-02-brain-menu-bar.md:198`). The read guard refuses paths only (`:197`). CONFIRMED against the cited spec. Part 1 line 106 says "`brain screen` commands as the menu bar spec, none printing screen text", which part 2 line 78 then contradicts by adding `brain screen kept`. A plan has no way to build a person-only door (a tty check, a tray-only action, a window) because none is named. Held entries and the "walls stand" alternative both need one named mechanism, or the claim goes.

[finding: B3] [gate: scope] The one consent in part 1 is untrue once part 2 ships. Part 1 line 105 asks "Let brain keep a private record of what is on your screen, on this computer only?". Part 2 then reads window text with a local model after a ~9 GB fetch (line 58, 13), and returns entries (scrubbed title, a line of screen text, client) to the person's AI sessions through `search_my_brain` (line 73), which are the AI vendor's hosted models. "On this computer only" is false for kept entries; VISION.md:17 allows leaving the machine only "where they said yes: their own devices, their sync, their AI vendor", and :19 asks consent before reading anything about another person. Part 2 has no "turning on" section: no window or yes for the model, for the 9 GB download or for entries reaching sessions; Q4 only deletes hours' hosted yes. CONFIRMED by reading both. A plan writer must invent the consent words and the second yes. Needed: part 2 states the question(s), where the yes is kept, and that part 1's wording changes when part 2 is on.

#### Important

[finding: I1] Part 1 §3 gates "a no-ai client ... by its name or a contact in the title or the window's folder" (line 71) and "a folder or site the person marked private" (line 72), but no probe, table row or `Probe` method gives a window's folder. The port's `Probe` (`origin/menu-bar-1a-store:crates/brain-platform/src/screen/probe.rs:21-33`) has no document-path call, and §4's table (lines 82-92) has no such row for any OS. The hours spec matches folders on the cwd of an agent session (`:124-131`), a source the screen capture does not have. CONFIRMED. A plan cannot build the gate without inventing a signal per OS, and a gate with no signal fails open.

[finding: I2] Stretch id, mark and decision rows have no storage. Part 2 line 71 keys entries by "the stretch's id so a rerun writes nothing more", line 56 and Done 2 keep "decision rows", labels live somewhere, and part 1 line 54 gives segments a "mark". The port's schema (`origin/menu-bar-1a-store:crates/brain-screen/migrations/0001_screen.sql`) has `screen_segments` with bundle_id, title, url, started_at, ended_at, company_id, private: no mark, no app name column (it comes from `seen_app`), no stretch, no decisions, no entries. Part 1 line 58 defines a stretch as in-memory grouping of segments with no id. Part 1 says "as the port" (line 54). CONFIRMED. A plan writer must invent the migration, the stretch id (first segment's uid?) and what a restart does to a half-decided stretch whose text was in memory.

[finding: I3] Install mechanics of the bridge release are missing. Part 1 line 44 puts both layouts in the archive and says the new updater checks the bundle. But `brain update` replaces the whole `brain-current` folder (`crates/brain/src/update.rs:3-6`, `.bundle_install_path(current)` at `:268`), so after the old updater installs the bridge release the install runs the root bare copy, not the bundle. Nothing says what moves the install onto the bundle: who relinks `~/.local/bin/brain`, rewrites the launchd plist (`crates/brain-platform/src/service.rs:40-70` runs `exe daemon`), and starts the tray. Also unpriced or unnamed: `brain.pkg` and `scripts/build-pkg.sh`, `scripts/verify-mcpb.sh` (the extension's `server/brain` must equal the archive's `brain`, release.md "mcpb" paragraph) and `the_release_checks_what_an_update_checks` (`scripts/sign-macos.sh` header). "A later release drops the root copies" strands any install that skips the bridge release; its old updater refuses with no recovery. CONFIRMED against update.rs and release.md.

[finding: I4] Part 2 amends two walls (line 9) and leaves the rest of the menu bar spec's wall standing in contradiction. Unamended: the one-door repo rule (`menu bar spec:191`, `Store::open` only in the capture module and the `brain screen` modules) which `search_my_brain` through "one function of the screen crate" (part 2 line 73) is not on its list; the canary `screen_text_never_leaves` (`:199`), which asserts the canary is in no MCP tool output, and part 2 line 84 promises "the kept one's line is only in the store" while Q1 puts that line in `search_my_brain` output; the read guard and wall point 5 (`:198`). Part 1 line 107 says the read guard and canary stay "unchanged". Two specs state the canary two ways. CONFIRMED. A plan writer cannot tell which test to red-green. Also the hours spec line 14 "Nothing from the block is kept after it is classified" is contradicted by entries; Q4 amends only its hosted stage.

[finding: I5] Part 2 against the hours spec and Vision. (a) Hours' "Metadata first ... text only where metadata cannot decide" (`hours:15`, `:81` text read only when the block is undecided) is dropped without saying so: part 1 line 55 reads text for every stretch past 30 s when the model is on. (b) Hours' filter replaces every contact name, email and phone in the text with a placeholder before a model sees it (`hours:130`); neither part carries this, and entries put a title and a line of text with other people's names, emails and phones into sessions (VISION.md:19). (c) No-ai: part 2 line 52 says a placed no-ai client's "name never appeared", but line 52 builds its candidates from "the hours rules' nearest" clients and asks "Is this work for <name>?"; if a no-ai client is a candidate its name does appear, and if no-ai clients are excluded the branch is dead code. A page of a no-ai client that carries no name or domain passes part 1's name match and is read by the local model, against VISION.md:17 "content tagged no-ai reaches no model" and part 2 line 18. CONFIRMED by reading; the Vision point is a reading of "model" that includes a local one. State the reading, and amend or retire the hours spec text.

[finding: I6] Duplicate platform work with the e2ee sync plan. Part 1 builds `MessageBoxW` and `zenity` dialogs (line 105; slices 4, 5) and per-OS key stores (DPAPI, Secret Service, line 89). The e2ee plan builds both as well: Task 9 `brain-platform/src/secret.rs` with `store/load/forget` over keyring-core crates for all three OSes, and Task 9b `dialog::Ask::{Show, Type}` with a PowerShell window on Windows and words on stdin, never a file or argument (`origin/docs/b2-e2ee-sync-plan:docs/omit/plans/2026-12-18-b2-e2ee-sync-plan.md:525-570`). Different mechanisms for one fact (R1, R2), and `dialog.rs:49` writes words to a temp file today, which the e2ee plan forbids. Neither spec names the owner or the order. Part 1 line 9 does share the bundle with Task 9, correctly (`:527`). Needed: one owner for `secret.rs` and `dialog.rs`; part 1 consumes them.

[finding: I7] Part 1 line 100 drops the menu bar spec's Swift app, `nz.omit.brain.menu`, and with it items the menu spec gave it: "Client hours this week" and "Record a call..." with the call panel (menu spec Done 2, `:24`, menu list at `:100-112`). Part 1's menu list omits them without saying they move or are cancelled. Also the menu spec's `brain.app` and part 1's `Brain.app` differ only by case on a case-insensitive disk. A plan has two specs that disagree on who ships calls from the menu.

[finding: I8] Per-OS rows that do not hold or are unfinished. (a) Linux tray hosts: stock GNOME has none, so "no tray host: capture stays off" (line 95) means off by default on the most common desktop; Done 1 and Done 7 do not say GNOME is out. SUSPECTED (platform behaviour, not run). (b) `tray-icon` on Linux loads GTK3 and an appindicator library at start; the spec does not list them as an install requirement or say `brain-tray` degrades. (c) What starts `brain-tray`: the login-start row (line 91) names launchd, Task Scheduler and systemd for the daemon, with an XDG autostart "for the tray" on Linux only; macOS and Windows tray start is unstated. (d) Release layout for Windows and Linux gains a second binary; `docs/release.md:7` holds `brain` and `lib/` only, and `meets` checks `brain` and the library (`update.rs:217-235`). (e) Wayland idle and lock "logind" (line 87): the session idle hint follows the desktop's own idle timeout, not the 120 s of `IDLE_SECS` (port `capture.rs:16`). SUSPECTED. (f) Mark in under a second (Done 5, line 31): `brain screen mark` is a separate process and nothing in the spec says how it reaches the daemon's open stretch (the repo has `brain_platform::ipc`, `crates/brain-platform/src/ipc.rs:1`, unused here); writing the mark into the encrypted store from a second process also needs a second-writer rule.

[finding: I9] Part 2 pieces a plan writer must guess. (a) `Decider::ask` returns "P(yes)" (line 43); with `llama-server` that needs the first-token log-probabilities of "Yes" and "No" and a prompt format per model; neither is stated, and the 0.3/0.7/0.2 thresholds mean nothing without it. (b) "the hours rules' nearest first" (line 52) has no definition: the hours rules order decides one client, not a ranking (`hours:104`). (c) The starting threshold "keeps all 20 must-keep and at most 1 of 20 must-not" (line 56) may have no solution; the spec says no fallback (off? 0?). (d) Labels: "kept" counts as a yes (line 56) but every undeleted entry is kept; the label needs an event. A tray "Delete last hour" is a privacy delete, not a "wrong entry" no, yet "deleted within a week is a no". (e) `Kind history` (line 71) is a note kind with due-review behaviour (`crates/brain/src/mcp.rs:240`, `Kind::History`); entries live outside the notes, so what the kind means is unstated.

[finding: I10] Part 2 §2 "lowest priority" is not enough for a Metal model. Background QoS (line 63) lowers CPU scheduling, not GPU contention; Q8 8B with up to ~2,000 prompt tokens per stretch on the GPU can stall the display. Slice 0 measures CPU, memory, latency and energy (line 67), not frame drops or interactive latency while a call runs. Vision 2 "nothing waits on it" is unmeasured. SUSPECTED.

[finding: I11] Part 2 adds a server instruction line (line 73), but `INSTRUCTIONS` is held under 2,048 characters by test (`crates/brain/tests/it/mcp.rs:488`); a new line costs a trim, and the repo's own rule is that trims are rehearsed. Not in a slice.

#### Minor

[finding: M1] Part 1 line 60 says the workspace switches to `bundled-sqlcipher-vendored-openssl`; main's line is `features = ["bundled", "functions"]` (`Cargo.toml:15`) and the port's drops `functions` (`origin/menu-bar-1a-store:Cargo.toml:14`). The switch must keep `functions` or it breaks main.

[finding: M2] R1: the 6,000-character text limit sits in part 1 line 55, part 2 line 47 and the hours spec `:138`; the 2-hour and 90-day figures are in both parts. One owner each.

[finding: M3] Part 2 line 65 and line 89 name "the Windows VPS" and "Saturday" in a public repository. Not secrets, but internal infrastructure and scheduling words; say "a Windows machine without a GPU".

[finding: M4] Part 2 line 58: a "random port" for `llama-server` has no way to report the port back; pick a free port first and accept the race, or use a socket. Crash dumps and core files of the runtime are outside the folders the canary scans (Done 5 says "any file the runtime wrote"). SUSPECTED.

[finding: M5] Part 1 line 46: a 180-day margin at signing says nothing for an installed app whose profile expires later; say what `brain status` does when the profile is about to lapse. SUSPECTED.

[finding: M6] Part 1 line 101 says no shortcut on Wayland; the table (line 87) says Wayland has password-field, text and address by AT-SPI "same", but a Chromium browser exposes its address only with accessibility on; Done 1 says "(Wayland with accessibility on)". Say browsers are gated until the spike, as line 68 does for Windows and Linux.

[finding: M7] Part 2 slice 1 (line 90): decider trait, four questions, decisions, queue ageing, entries, index and deletes is one PR well over 800 source lines (rules.md `## Size`). Split.

[finding: M8] Part 2 Done 1 (line 30): "decided within the budget" gives no time bound; the budget is calls per minute (line 64). State a latency.

### Claims Checked

| Claim | Result |
|---|---|
| Update checks `brain` and `lib/<runtime>` at the folder root (part 1 line 44, `update.rs:217-235`) | Held: `meets` is at `update.rs:217-244`; the check is by plain file, `:222-230`. |
| Old updater swaps the whole folder | Held, `update.rs:3-6`, `:268`. Basis of I3. |
| `Lock` for liveness (`fs.rs:514-516`) | Held: struct at `fs.rs:516`, `Lock::is_held` exists as a shared probe. |
| One opener rule (`source.rs:317-323`) | Held: `connection_openers` at `source.rs:317`. |
| `Cargo.toml:15` rusqlite `bundled` | Held, with `functions` (M1). |
| `dialog.rs:47-49`, `service.rs:13` macOS only | Held: `supported()` at `dialog.rs:48`, `SUPPORTED` at `service.rs:13`. |
| `<session>` block shape (`mcp.rs:308-323`) | Held: `fence_session` at `mcp.rs:308`. |
| SHA-256 pinned fetch (`coreml.rs:19-20`) | Held. |
| Port at `d554c302`, `open_keyed` | Held: `db.rs:27` on the port branch; main has none. |
| Port's capture constants, gates, scrub | Held (`capture.rs:15-17`, `:177-274`); scrub functions exist (`scrub_title`, `scrub_url`, `scrub_text`). Port reads and stores text on every sample (`add_text`, `:166-169`), so "without its text tables" is a rewrite of the loop, not a rebase. |
| Menu bar spec: "The menu bar item", three deletes, Turn off, Don't record, Not recorded, 90 day expiry, one capturer, calls 1 and 4 | Held (`:92-112`, `:20-27`, `:13-16`). |
| Hours spec section 1, section 5 filter list | Held (`:77-83`, `:122-131`); the filter list's contact replacement is lost, I5. |
| e2ee plan Task 9 needs `Brain.app` | Held (`b2 plan:527`); Task 9b duplicates dialog work, I6. |
| `docs/limits.md` exists | Held. |
| `LAYERS` has no `brain-screen` or tray crate | Held (`source.rs:9-20`); the specs do not say which layer holds the store or `brain-tray`. The part 1 plan puts `brain-screen` between `brain-hours` and `brain-release`. |
| `brain_platform` has no priority, power or spawn-at-priority code | Held (grep over `crates/brain-platform/src`); slice 2 builds it. |
| Review 1's ids all addressed | See the closure table. |
| Public repo holds no private names | Specs: none except M3. Review 1 at HEAD had its private repo name removed by a rewrite. Part 1's plan names "the Windows VPS" (not read in depth). |
| Nemotron 3.5 Decision 8B, its licence, `llama-server` serving it | SUSPECTED, cannot verify; gated by slice 0. |

### Commands Run

- `pwd`, `git log --oneline -3` (repo confirmed; HEAD changed to 959091c0 during the run), `wc -l`, `shasum -a 256` of both specs.
- `git show origin/menu-bar-1a-store:` for the migration, `probe.rs`, `capture.rs`, `Cargo.toml`, `db.rs`; `git show origin/worktree-brain-menu-bar-spec:docs/specs/2026-12-02-brain-menu-bar.md`; `git show origin/docs/b2-e2ee-sync-plan:...b2-e2ee-sync-plan.md` (Task 9 and 9b found at lines 525-570, not 497-512).
- `sed`/`grep` over `update.rs`, `service.rs`, `dialog.rs`, `fs.rs`, `source.rs`, `Cargo.toml`, `mcp.rs`, `coreml.rs`, `release.md`, `sign-macos.sh`, the hours spec, VISION.md, ARCHITECTURE.md, rules.md. No `.db` file opened. `gh repo view` confirms the repo is public.

### Questions For The Author's Human

1. Do entries reach the person's AI sessions at all (part 2 Q1)? If yes, what is the second yes and what does the first window say (B3, B2)? If no, how is "no session sees it" built when `brain screen kept` is runnable by an agent's shell (B2)?
2. Is the decider worth building before the count of undecided hours blocks after the rules is known (B1)?
3. Who owns `secret.rs` and `dialog.rs`: this part or the e2ee plan, and which lands first (I6)?
4. Are the menu bar spec's call recording and client hours dropped from the menu or moved (I7)?
5. Is stock GNOME in or out of Done 1 (I8)?

### Deferred Contradictions

- Spike-decided launch route (part 1 line 45) against slice 3's launchd and the bridge relink (I3): both read the same decision; the spike sits inside slice A, so slice 3 waits on it.
- Part 2 line 56 (threshold from fixtures) against line 83 (fixtures run in CI against a fake decider): the starting value is set by slice 0 only; a plan that lands slice 1 first has no value. Fix by pinning the order.

### Not Checked

- The model, its licence and `llama-server` flags (needs the internet); `tray-icon` Linux dependencies and GNOME's tray behaviour (needs a build and a desktop); Windows and Linux platform behaviour; keychain access with a Developer ID profile (the spike); Wayland idle via logind.
- The part 1 plan (`docs/omit/plans/2026-12-18-screen-context-1-capture.md`) beyond its first 50 lines.
