# Cold review 1: screen context spec (docs/omit/specs/2026-12-18-screen-context-design.md, commit 5fd2cd4e)

### Verdict

**NOT READY**

[holes: 7]

[stop: rethink-boundary]

[doc: ef278ca4ae8063bf6710bbe3f8e78d392ae6282585b674ea32fecba855ddbb58]

The spec is four designs in one (app bundle, tray and hotkey, on-device decider, entry store and search door), 266 lines against a "about 150" limit (rules.md `## Size`). Seven structural holes sit in it, listed under the finding ids B1 to B7. Rethink the boundary one layer up: ship the bundle (slice A) and the probes with segments and rules-only hours first, and write the decider and entry door as their own spec once the earlier specs' walls are amended.

### Findings

#### Blockers

[finding: B1] No `## Container check`, and a new storage layer with no stage trace. The spec opens with Open questions (line 5) and has no section asking whether an OS boundary, separate folders or deleting code solves it. Entries plus "their search index" in a second encrypted store (lines 94, 183) are a new storage layer; no measured stage trace shows a latency problem that needs it. CONFIRMED (read the whole file). Cheaper answer: segments, the port's gates and the hours spec's rules-only classification already place time by client (hours spec lines 15, 35 `docs/omit/specs/2026-12-07-brain-hours-design.md`); the decider, entries and the search door are a separate spec that can wait for measured misses of rules-only hours. Planning from this spec commits to llama.cpp, a second index and three OS probes at once.

[finding: B2] Question 3 can never leave shadow, and Done 1 and check 2 cannot pass while it is there. Lines 153 and 193: questions 3 and 4 ship in shadow, "decisions are written, entries are not", and the keep threshold is "set from them once 50 of each exist". Labels come from entries the person deletes (no) or keeps (yes) and entries found through search (line 193). In shadow no entry exists, so no "no" label can accrue; only the shortcut and agent "keep more like this" give yes labels. The 50 "no" labels never arrive. Meanwhile Done 1 (line 30) says each stretch "kept as an entry", section 10 step 2 (line 232) needs the payment page to become an entry, and the fixtures (line 225) have "20 that must keep". The keep threshold has no value anywhere. CONFIRMED by reading lines 153, 193, 225, 232. A plan cannot write the threshold, the label source or the check that passes.

[finding: B3] A no-ai client's text reaches the local model, against Vision 6 and the spec's own line 21. Line 149: "A placed client marked no-ai drops the stretch and writes no entry". The client is only known after question 2 runs on the stretch's text, so that text has already gone to the model. Line 21 says "no-ai content reaches no model, the local one included" and VISION.md:19 / :17 say content tagged no-ai reaches no model. The section 3 gate (line 125) catches only signs in the address, title or folder; a stretch whose no-ai nature shows only in the body is read by the model first. CONFIRMED. Fix needs either a gate that does not depend on the model's placement, or the claim has to drop "the local one included".

[finding: B4] Entries through `search_my_brain` contradict the menu bar spec's wall and the hours spec, and the spec lists those as kept. Line 60 says it keeps "the read guard hook and the canary proof"; line 42 says "call 5 stands". The menu bar spec's goal 3 (`/tmp` copy of `docs/specs/2026-12-02-brain-menu-bar.md:26`) says no screen text, title, URL or app name reaches a model by any MCP tool, and its canary (`:199`) asserts that across every tool; call 5 (`:88`) is no screen search. The hours spec line 14 and line 50 keep "no MCP tool, hook, reflex or command reads the screen store". Entries carry the scrubbed window title and a line of screen text (line 174-175) and are returned to the model session (line 183). Question 1 admits the alternative but the spec is "written as if it is taken", so the body contradicts two earlier specs without amending them, and line 223's canary is redefined ("only through the entry door") rather than kept. CONFIRMED. Say which spec is amended; an `<seen>` block of screen text also needs the VISION 6 consent on the other people shown in it, which is not discussed.

[finding: B5] The first update to a bundle cannot be verified by an installed brain. Line 70 says an install with a bare binary "is moved to the bundle by the first update that ships it". The installed (old) `brain update` verifies the unpacked folder by `brain` at the folder root and `lib/<runtime>` (`crates/brain/src/update.rs:219-223`, `meets`), each a plain file. A bundle-only archive has neither, so every old install refuses the release. The release check `the_release_checks_what_an_update_checks` and `docs/release.md:29` pin the same layout. The "4 h" price (line 73) has no bridging release (both layouts in one archive for one version) and no test that an old updater accepts it. CONFIRMED against `update.rs:219-223`.

[finding: B6] "One system window" on every OS does not exist off macOS. Lines 81, 82, 233 and Vision 3 need the consent window, the mark prompt and "the window above says why not" on Windows and Linux. `crates/brain-platform/src/dialog.rs:47-49`: `supported()` is `cfg!(target_os = "macos")`, and `Ask` has only `Confirm` (`:32-38`). Also `crates/brain-platform/src/service.rs:13` `SUPPORTED = cfg!(target_os = "macos")`, so there is no login-start for the daemon on Windows or Linux, yet the tray lives in the daemon and section 10 step 6 restarts it. No slice builds a Windows or Linux dialog, text answer or service. CONFIRMED. Turning on screen context (the only consent) has no way to be asked on two of three OSes.

[finding: B7] The tray-in-the-daemon design is under-specified where it breaks. Lines 78 and 83 move "the daemon's work off the main thread" on macOS only. `crates/brain/src/daemon.rs:502` `run` is a plain loop with threads (`:228`, `:1030`, `:1153`), about 1,400 lines with tests; this refactor is in no slice's price. `tray-icon` on Windows needs a message pump on the creating thread and on Linux needs a GTK main loop and GTK3 (and an appindicator library) at load time; the one `brain` binary is also the CLI and hook program on headless Linux and CI. SUSPECTED (crate behaviour from knowledge, not run): the Linux binary either fails to start without GTK3 or the tray must be dlopened behind a feature. The spec does not say. Plan writers cannot size slice 6 or keep `brain` startable for hooks.

#### Important

[finding: I1] Main has no encrypted store. Line 59 presents the port's encrypted store as available. The port's workspace turns rusqlite to `bundled-sqlcipher-vendored-openssl` (`origin/menu-bar-1a-store:Cargo.toml:14`) and adds `db::open_keyed`; main has `bundled` only (`Cargo.toml:15`) and no `open_keyed` (grep over `crates`, no hit). The port's `db.rs` differs from main's by 700 lines. Taking SQLCipher back means vendored OpenSSL on Windows and macOS builds and a changed `db.rs` that all stores pass through. CONFIRMED. Slice 1 ("from the port, rebased") hides this in one line. The `one_connection_opener` rule (`crates/brain-repo-rules/tests/source.rs:317-323`) bans `Connection::open` outside `db.rs`, so a keyed opener must live there too; the spec does not mention it.

[finding: I2] When the text is read is not defined, and two lines conflict. Line 90 reads window text "once per stretch"; line 97 closes a stretch after the person has been on other windows for 2 minutes; line 99 pixels are of "the focused window". At close the window is no longer focused, and the port's `read` reads the frontmost app only (`origin/menu-bar-1a-store:crates/brain-screen/src/capture.rs:177-190`). The privacy re-check "window changed while read" (line 122) is then undefined. Is text read at 30 s, at close, or last? A plan writer must guess. The end-of-stretch read for a 15-minute stretch also captures only its final state.

[finding: I3] The budget undercounts the model calls. Line 159 times "four questions" per stretch, but question 2 is up to 20 yes/no calls (line 149) and question 4 up to 30 (line 151), about 52 calls on up to 6,000 characters. Line 167's 20 s CPU limit and line 165's one stretch a minute are measured in a unit the design does not fix. Also question 4 runs for stretches question 3 says no to (shadow, line 153). Whether the prompt prefix is cached across questions is not said. CONFIRMED by reading.

[finding: I4] Real runtime is never in the canary. Line 223 uses a fake probe and the decider's request "never logged"; the actual leak surface is `llama-server` (its stdout, request logging at verbose levels, prompt cache, slot files, crash output), a child process whose output brain would pipe. Section 9 runs the canary with a fake decider (line 103 "fake probe and a fake decider"). Done 2 ("no pixel, window text or OCR text written to any file, log or temp file") is therefore unproved for the runtime. Also swap and hibernation write memory buffers to disk; "never written to disk" (line 51, "even briefly") overclaims. SUSPECTED for llama-server specifics (not run).

[finding: I5] "Key readable by brain alone" holds on macOS only. Menu bar spec `:15`, `:198` call 3 rely on a key only team-signed programs read. Section 8 line 208 gives DPAPI (any process of the same user can decrypt) and Secret Service (any session client can read unless the desktop prompts). On Windows and Linux an agent's shell, which the menu spec says runs as the same user (`:198` point 5), can open the store. The spec presents one rule for three OSes. CONFIRMED against the menu bar spec's own argument; the platform behaviour is from knowledge.

[finding: I6] Section 8 rows with technical gaps. (a) `XGetImage` of a window (line 206) returns obscured or black pixels for composited or GL windows without XComposite redirection. (b) "Secure input" (line 119) exists on macOS only; the table gives no Windows or Linux equivalent, nor idle and screen-lock probes (the port's `Probe` has `idle_secs` and `screen_locked`, `origin/menu-bar-1a-store:crates/brain-platform/src/screen/probe.rs:22-23`), which are gates on line 118. (c) ScreenCaptureKit window capture needs macOS 14 for `SCScreenshotManager` (the port's source uses it, the port's source); no minimum macOS is stated, and macOS 15 re-asks Screen Recording permission on a schedule, which line 37 ("permissions survive an update") does not cover. (d) `Windows.Media.Ocr` needs an installed OCR language; unaddressed. Rows for UIA `IsPassword`, EWMH, StatusNotifierItem and DPAPI are right.

[finding: I7] A provisioning-profile expiry can stop brain from launching. A restricted entitlement (`keychain-access-groups`) with an expired or revoked embedded profile makes macOS refuse to launch the bundle, and `brain update` runs in that binary; line 73 only writes the expiry in `docs/release.md`. The self-update that would ship a fresh profile cannot run. SUSPECTED (platform behaviour). Add a renewal date check to release and a fallback.

[finding: I8] Slice 0's "launchd agent into the bundle" may not be enough for permission attribution. The port branch's last commit is "the daemon starts brain.app through LaunchServices, so macOS charges the app for call permissions" (`origin/menu-bar-1a-store` d554c302). The spec's launch agent runs the binary in the bundle directly (line 70, `service.rs:40-70` plist) with `ProcessType Background`, which also throttles the tray and hotkey handling. Spike on line 72 tests survival of grants, not first-grant attribution from launchd. Decide which launch route is spiked.

[finding: I9] Hours spec and decider: consent and shape. Open question 4 replaces the hours spec's hosted stage (`hours spec:14`, `:133-142`), but the hours spec's consent (its own window, ships off until a reviewed week is under 80 percent, `:10`) and its 5-minute/60-second block rule (`:137`) are not carried over or retired; the spec has stretches (line 97) and hour spans "after each pass" (line 95) with no mapping from stretch to block. Also the hours filter list (`:124-131`) and section 3's gates are two lists of one fact (R1).

[finding: I10] The budget test is not buildable. Line 159: constants "pinned by a test that fails when a release exceeds them by a third" over energy impact, p95 and resident memory per machine class; CI has no such machine. Name what runs where, or drop it.

[finding: I11] Unverified model and licence. Line 14: "NVIDIA Nemotron 3.5 Decision 8B ... OpenMDW 1.1, about 9 GB". I could not verify the model, its licence terms for redistribution fetched by brain, or that `llama-server` serves it. SUSPECTED. Slice 0 measures it, but the licence is a gate for the default, and the llama.cpp release assets per OS (Metal build, Windows CPU, Linux) with their libraries are not named for the pinned SHA-256 list.

[finding: I12] Size and scope. 266 lines against about 150 (rules.md `## Size`); slice A plus slice 6 alone each touch more than 5 files. The slices (lines 244-253) mix a ~16 h bundle slice with measurements and three OS ports; slice 1 as one PR would exceed the 800-line source limit (store, gates, scrub, queue, trait, four questions, entries, index, deletes, expiry, canary, repo rule). Split.

#### Minor

[finding: M1] Line 14: between 16 and 24 GB with the 4-bit failing its fixtures, what is the default? Stated only for 24 GB or more and below 16 GB.

[finding: M2] Line 93 keeps "a hash of the input" for 90 days; a hash of short scrubbed text is guessable. Keep the length, not the hash, or salt it.

[finding: M3] Line 59 says "no OS probe was ever written"; the port is right, but the port's source macOS probe (ax.rs, browser.rs, ocr.rs, system.rs, 931 lines) is the source for slice 3 and the spec does not name it. Slice 3 would be priced better citing it.

[finding: M4] Line 72's spike uses `security find-generic-password` to test refusal; a data protection item is not reachable by the `security` tool at all, so the spike passes for the wrong reason. Test with a differently signed program of the same team.

[finding: M5] Line 70 names a bundle `nz.omit.brain`, while the menu bar spec's separate app is `nz.omit.brain.menu` (`:142`). The spec does not say the Swift app's slices (the menu spec's slices 2 and 3) are cancelled.

[finding: M6] The default shortcut Control Alt Shift K (line 82) is unchecked against Windows' reserved Office shortcuts; the line leaves clashes to the builder, fine, but "changeable in the tray" needs a text-capture window, see B6.

### Claims Checked

| Claim | Result |
|---|---|
| `brain_platform::screen` holds only host matching (`catalogue.rs:1-42`) | Held; `normalise_host`, `domain_rule_matches`, `split_web_url` only. |
| Hours bridge reads segment rows read only (`crates/brain/src/hours_bridge.rs:1-4`) | Held. |
| ONNX Runtime (`Cargo.toml:14`), Core ML reranker (`coreml.rs:1-3`) | Held. |
| SHA-256-pinned fetch (`coreml.rs:19-20`) | Held (`MODEL_URL`, `MODEL_SHA256`). |
| Platform rule `source.rs:249-280` | Held: `platform_code` at 249, `platform_manifests` at 264. |
| Port's capture constants (`capture.rs:15-19`) | Held: SAMPLE 10, IDLE 120, OCR_MIN 50. |
| Gates at `capture.rs:178-204`, `:256-273` | Held (`read`, `private`, `unchanged`). |
| `dialog.rs:32-44` asks yes or no only | Held, and `supported()` is macOS only (`:47-49`), see B6. |
| `service.rs:10` signs with `nz.omit.brain` | Held (`LABEL`); `SUPPORTED` macOS only `:13`. |
| Port is `d554c302`, closed PR #47 | Commit exists; PR state not checked. |
| Port holds an encrypted store | Held on the branch, absent on main (I1). |
| `docs/release.md` "What a release holds" / bare binary | Held (`:5-9`); archive layout `brain`+`lib/` (`:7`). |
| `sign-macos.sh` signs bare `brain` and the library, no entitlements | Held (head of script). |
| e2ee plan Task 9 needs an app bundle for the data protection keychain | Held: Step 3b of the b2 plan says exactly this and that a bundle is "not priced"; the spec prices it at 16 h. |
| Hours spec: hosted model stage, ruled 7 Dec | Held (`:14`, `:133-142`); the spec reverses it in question 4, openly. |
| Menu bar spec calls 1, 3, 4, 5 | Held as numbered (`:13-15`, `:185`, `:198`, `:88`). |
| Keychain data protection class needs entitlement and profile | Matches platform knowledge, not run. |
| Per-OS rows: macOS (NSWorkspace, AX, SCK, Vision), Windows (UIA, WGC, Windows.Media.Ocr, DPAPI), Linux (EWMH, AT-SPI, SNI, Secret Service) | Mostly right; gaps in I5, I6. |
| Tray-in-daemon with launchd | Mechanism possible (LSUIElement, main-thread loop) but unpriced, B7, I8. |

### Commands Run

- `pwd && git log --oneline -3` (repo confirmed, head 5fd2cd4e).
- `shasum -a 256` of the spec (hash above).
- `git show origin/menu-bar-1a-store:...` for `capture.rs`, `probe.rs`, `store.rs`, `Cargo.toml`, tree listing; `git show origin/worktree-brain-menu-bar-spec:...`; `git show origin/docs/b2-e2ee-sync-plan:...` (Task 9 at lines 497-512 confirmed).
- greps for `open_keyed`, `sqlcipher`, `supported`, `SUPPORTED`, `libonnxruntime` in the worktree.
- Read `update.rs:215-235`, `service.rs:1-80`, `source.rs:249-340`, `sign-macos.sh`, `docs/release.md`.
- Listed `the port's source`; grepped it for ScreenCaptureKit. No `.db` file opened. Nothing in the spec's own commands was runnable (it gives none).

### Questions For The Author's Human

1. Is the container answer "rules-only hours plus segments first, decider later"? If yes, B1, B2, B3, B4, I3, I4, I9, I10, I11 move to a later spec.
2. Does question 1 (entries to sessions) amend the menu bar spec's goal 3 and the hours spec's walls? Which is the authority?
3. Are Windows and Linux in this release or only macOS? B6 and B7 and slices 4 to 6 depend on it.
4. Is the shadow period meant to be forever on the threshold until labels exist, or is a first threshold set by hand from the 60 fixtures?

### Deferred Contradictions

- Question 3's shadow mode (line 153) against Done 1 and the real-screen check 2 (lines 30, 232): collide on whether entries exist before the threshold.
- Question 6's memory floor (line 14) against the budget's "memory the model file's size plus 1 GB" (line 166): the 16 to 24 GB band is undecided.
- "Decide at implementation time" items (line 259: situation layout and question wording "pinned by the fixtures") feed the fixtures in line 225 that run in CI before wording exists.

### Not Checked

- Whether PR #47 is closed (needs `gh`); the Nemotron model, its licence and `llama-server` support (needs the internet); `tray-icon`/`global-hotkey` Linux load-time dependencies (needs a build); keychain behaviour with a Developer ID profile (needs the macOS spike the spec itself schedules); Windows and Linux platform behaviour (no such machines here).
