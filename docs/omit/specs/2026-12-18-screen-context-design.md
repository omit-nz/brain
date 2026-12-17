# Screen context: what was on screen becomes knowledge, decided on the device

Status: designed, not built. 18 December 2026. Written against `origin/main` at `8e705d36`, the screen port on `origin/menu-bar-1a-store` at `d554c302` (closed PR #47, "the port" below), the menu bar spec on `origin/worktree-brain-menu-bar-spec` (`docs/specs/2026-12-02-brain-menu-bar.md`, "the menu bar spec") and the hours spec (`docs/omit/specs/2026-12-07-brain-hours-design.md`).

## Open questions

Each is the maintainer's call. The recommendation comes first; the spec is written as if it is taken.

1. **Kept entries reach the person's AI sessions.** An entry (section 6) is short, scrubbed, and kept only after the decider said it is worth finding later. Recommended: `search_my_brain` returns entries to the session, as it returns notes and past sessions, under the client and model rules notes already follow. Alternative: entries are for the person only (a command and the menu), and no session sees them until a later release. Either way the segments, window text and pixels never reach any session.
2. **Entries live in brain's own encrypted store, not the notes folder.** A notes folder is often synced by a service that holds it in plain text. Recommended: entries and their search index live in the encrypted screen store on the device, and team sharing comes later through end-to-end encrypted sync. Alternative: write each entry as a note in a folder brain owns inside the notes folder, which syncs wherever the folder syncs.
3. **The decider may keep, never un-drop.** Fixed rules decide what is never read (section 3). The decider decides what a read stretch becomes: dropped, placed on a client, kept as an entry. It can drop more than the rules do, never less, and it never edits or deletes an existing note. Recommended, because a person deletes a wrong entry in one step and a wrong drop loses nothing they had. Alternative: the decider only proposes, and an entry is written after the person's yes, one per entry.
4. **The local decider replaces the hours spec's hosted model stage.** Recommended: hours' undecided blocks go to the same on-device decider, and the hosted call path is never built. Nothing about hours then leaves the device.
5. **The indicator is the daemon's own.** Recommended: the daemon shows the tray itself (the `tray-icon` crate, the same menu on macOS, Windows and Linux), so capture and its indicator are one process and one cannot run without the other. Alternative: the menu bar spec's separate Swift app, which needs the "is the menu running" check before every sample.
6. **The default decider and its size.** Recommended: NVIDIA Nemotron 3.5 Decision 8B at Q8 (about 9 GB, OpenMDW 1.1), on machines with 24 GB of memory or more; slice 0 measures it and a 4-bit file on all three machines, and the smaller one becomes the default under 24 GB only if its decisions match the 8-bit's on the fixture set (section 5). Below 16 GB the decider stays off and screen context keeps segments and hours only.
7. **Keys in the data protection keychain, with a provisioning profile.** Recommended: `Brain.app` carries a Developer ID provisioning profile and the `keychain-access-groups` entitlement, so the screen store's key and end-to-end sync's device key (which needs an accessibility class, and only that keychain has them) are both readable by brain alone, after first unlock, never synced to iCloud. Costs the maintainer one App ID and one profile in Apple's developer portal. Alternative: the login keychain, which needs no profile, has no accessibility class, and travels with a migration or backup.
8. **What the "keep this" shortcut keeps.** Recommended: the stretch on screen now becomes an entry at once, whatever question 3 would say, and every fixed gate still applies. If question 1 would have dropped it, it is kept but held from every model: the person finds it through the tray or `brain screen kept`, and no session sees it. Alternative: the shortcut only raises question 3's answer to yes, and question 1 can still drop it.

## Vision

- Serves 5 (local first): capture, reading, deciding and writing all run on the device. Pixels and window text are never written to disk. Nothing leaves the device unless the person said yes to it, and the decider is never a hosted model.
- Serves 6 (consent first): off until one yes; each permission an OS asks for is asked after that yes, never before; no-ai content reaches no model, the local one included.
- Serves 3 (no commands): one yes turns it on; the person sees and deletes what was kept by asking their agent, or from the tray menu. `brain screen` exists for power users and tests.
- Serves 9 (model agnostic): the decider is a trait. Any model that answers a yes or no question with a probability fits it, through any runtime that can serve one.
- Serves 2 (never in the way): deciding runs in the background at the lowest priority the OS gives, only on mains power, and nothing waits on it.
- Serves 1 (joins what they use): the work it learns from is the person's own apps and sites. It adds a store because the person has none for this.
- Bends 4 (make it work first) once: the three operating systems are built before the first is polished, because the platform code is the part most likely to change the design.

## Done means

1. On macOS, Windows and Linux (X11, and Wayland where accessibility is on), with screen context on, every active minute becomes segments in the encrypted screen store, and each stretch of work is read, decided and then dropped, placed on a client, or kept as an entry.
2. No pixel, window text or OCR text is written to any file, log or temp file on any OS. A canary test proves it (section 9).
3. A stretch any fixed rule gates (section 3) is never read beyond its metadata, never decided, and never kept.
4. The decider runs on the device, only on mains power, at background priority, and inside the budget slice 0 sets for each machine (section 5).
5. A kept entry can be found by the person through their agent (open question 1) and deleted in one step, and the tray's deletes remove entries in their span.
6. Capture runs only while the indicator shows it, on every OS.
7. "Mark this moment..." on every OS, and the shortcut on every OS but Wayland, keep what is on screen as an entry within 5 seconds, and keep nothing from a gated window.
8. On macOS brain is one signed, notarised, stapled `Brain.app`, and screen permissions and keychain items survive an update.
9. The real-screen check (section 10) passes on a Mac, a Windows machine and a Linux machine.

## Not goals

- Screen search over raw history. Segments stay countable and deletable, not searchable (the menu bar spec's call 5 stands).
- Sharing entries with a team. That waits for end-to-end encrypted sync; entries never travel in plain text.
- Generated prose. The decider answers questions with probabilities; an entry is put together from what was on screen by code (section 6).
- Calls from the menu (the menu bar spec's calls slice stays as it is).
- Mobile.

## Anti-goals

- A config key, flag or command that sends screen content to a hosted model.
- Pixels or window text on disk, even encrypted, even briefly.
- A model deciding that a gated stretch may be read.
- Capture with no indicator showing.
- Platform code outside `brain-platform` (the repo rule in `crates/brain-repo-rules/tests/source.rs:249-280` fails on it).

## Today

- **On main:** `brain_platform::screen` holds only host and address matching (`crates/brain-platform/src/screen/catalogue.rs:1-42`). Hours run from the bridge, which reads segment rows of a capture already on the computer, read only, never its text (`crates/brain/src/hours_bridge.rs:1-4`). The hours store, client directory and rules are in `brain-hours` (`ARCHITECTURE.md`, "brain-hours"). brain makes no generative model call; its models are the embedder and the reranker on ONNX Runtime (`Cargo.toml:14`) and the reranker on Core ML (`crates/brain-index/src/coreml.rs:1-3`).
- **The port** (`origin/menu-bar-1a-store`): the `Probe` trait and its fake in `brain_platform::screen` (`crates/brain-platform/src/screen/probe.rs`), a bounded accessibility walk (`screen/walk.rs`), and `crates/brain-screen` with the encrypted store, the capture loop (one sample every 10 s, idle at 120 s, OCR only under 50 characters of accessibility text, `capture.rs:15-19`), the secure input, disabled app and private window gates (`capture.rs:178-204`, `:256-273`), the never list (`never.rs`) and secret scrubbing with its fixtures (`clean.rs`, `tests/fixtures/scrub/`). It was closed unmerged when the hours spec took its place; no OS probe was ever written.
- **The menu bar spec's rulings this spec keeps:** the store is encrypted from the first slice, under a key only brain can read without a prompt; the 90 day expiry; pause, the three deletes and "Don't record" lists; one capturer on one machine; no indicator, no capture; the read guard hook and the canary proof.
- **The hours spec's rulings this spec keeps:** hours live in `hours.db`, classified by rules first; no screen text is kept beyond the block it classified.

## How it works

### 0. brain becomes an app bundle on macOS

macOS gives the Screen Recording permission, the Accessibility permission and keychain access to an app's identity, and only an app bundle can carry a provisioning profile. Today `brain` is a bare signed binary (`docs/release.md`, "What a release holds"; `crates/brain-platform/src/service.rs:10`). This slice is the shared prerequisite of screen context and of end-to-end sync's device key, and is built first.

- **Layout:** `Brain.app/Contents/MacOS/brain` is the same binary, `Contents/Info.plist` names `nz.omit.brain` (the identifier `brain` is signed with today, so an existing grant or keychain item keeps matching) with `LSUIElement` set, so there is no Dock icon. `lib/` moves to `Contents/Frameworks/`. `Contents/embedded.provisionprofile` carries the profile (open question 7).
- **Install and update:** the install folder `brain-current` holds `Brain.app` instead of the bare binary, `~/.local/bin/brain` links to `Brain.app/Contents/MacOS/brain`, and `brain update` still replaces the folder whole. The launch agent runs the binary inside the bundle and names the bundle in `AssociatedBundleIdentifiers`. An install that holds a bare binary is moved to the bundle by the first update that ships it, and the daemon restarts from the bundle.
- **Signing:** `scripts/sign-macos.sh` signs inside out (the runtime library, then the bundle) with the hardened runtime and the entitlements file, notarises the bundle, and staples it, which a bare binary cannot be. `brain update` and the release's `verify` job check the bundle with `codesign --verify --strict --deep` against the team requirement they use today.
- **Spikes in the slice, on a Mac, from a signed build:** Screen Recording and Accessibility granted to `Brain.app` survive an update that replaces the folder; the keychain item is read with no prompt after an update and while the screen is locked; `security find-generic-password` from a terminal cannot read it. If any fails, the slice stops and asks.
- **Price** (one person, signing secrets already in place): bundle layout and `Info.plist` 2 h; sign, notarise, staple and verify in the release workflow 4 h; install script, `.pkg` and update path, including moving a bare install 4 h; launch agent into the bundle 1 h; entitlements and profile embedding 2 h; the spikes above 3 h. About 16 hours, two working days. The maintainer's part: create the App ID `nz.omit.brain` and a Developer ID provisioning profile for it in the developer portal (about 15 minutes) and add the profile as a release secret. Its expiry date is read when it is made and goes in `docs/release.md`.
- **Windows and Linux** keep their binaries: neither OS ties permissions or the key store to a bundle.

### 0b. The tray and the shortcut

The daemon shows the tray on every OS through `brain_platform` (the `tray-icon` crate; the menu bar spec's menu, "The menu bar item", where it fits). On macOS the daemon's work moves off the main thread so the tray's event loop can own it.

- **Pause and resume**, the three deletes, "Don't record", "Kept today", "Turn off screen context...": as the menu bar spec and section 7.
- **Mark this moment...** asks for a tag in brain's one system window (`brain_platform::dialog`, which today asks only yes or no, `dialog.rs:32-44`, so the slice adds a one-line text answer to it). The stretch on screen gets the tag, and it is kept as an entry carrying it (as the shortcut below). A mark never opens a gate: on a gated window the window says "Nothing kept: this window is private" and keeps nothing.
- **The shortcut** (the `global-hotkey` crate; Control Option Command K on macOS, Control Alt Shift K elsewhere, changeable in the tray): "what is on screen now matters". It closes the current stretch, reads it at once and keeps it as an entry, marked kept by the person (open question 8). The tray icon blinks once to say it was kept, or the window above says why not. On Wayland, where a program cannot take a global key, the tray item is the only way.
- **No tray, no capture** (the menu bar spec's rule): if the tray cannot be shown (no display, no tray host), capture stays off and `brain status` says why. The daemon's other work goes on.

### 1. What is captured, and where it lives

| What | Read when | Where | How long |
|---|---|---|---|
| Segment metadata: app id and name, window title, browser host and path, start and end, private flag | every 10 s sample, as the port | encrypted screen store | 90 days |
| Window text from the accessibility tree | once per stretch, only if the stretch passed section 3 | memory | until the stretch is decided, at most 2 hours |
| Pixels of the focused window | only when the accessibility text is under 50 characters, once a stretch | memory | for one OCR call |
| OCR text | as pixels | memory | as window text |
| Decisions: model id, question id, probability, a hash of the input, never the input | each decision | encrypted screen store | 90 days |
| Entries (section 6) | when the decider keeps a stretch | encrypted screen store, with their search index | until the person deletes them |
| Hour spans | after each pass | `hours.db`, as the hours spec | as the hours spec |

A **stretch** is a run of segments in one app on one window (same scrubbed title, or same host for a browser), closed when the person has been on other windows for 2 minutes, on idle, pause or lock, or after 15 minutes, whichever comes first. A stretch shorter than 30 active seconds is decided on metadata only and its text is never read. My call: 30 seconds keeps glances out without missing a short payment or a booking.

Pixels are taken of the focused window only, never the whole screen, only for the OCR call, and never while a text field has focus (what is being typed is not read by OCR). Window text is held in a buffer that is cleared when the stretch is decided, when it is dropped for age, and when the daemon stops.

### 2. The pipeline

All of it is plain Rust in `brain-screen`, tested on every OS with the fake probe and a fake decider:

1. **Sample** (every 10 s): the probe's metadata, the gates, a segment written or extended, as the port.
2. **Close a stretch** by the rules above.
3. **Gate** (section 3). A gated stretch stops here: hours may still place it by metadata rules, nothing else happens.
4. **Read** the window text, and OCR if it is short.
5. **Scrub**: the port's secret, card, key and token scrubbing, then every contact name, email address and phone number in the client directory replaced by a placeholder.
6. **Queue** for the decider. The queue is in memory. With the decider off, on battery, or over budget, stretches wait; one older than 2 hours is dropped undecided and its text cleared.
7. **Decide** (section 4).
8. **Write**: a decision row; an hour span if a client was placed; an entry if kept.

### 3. What is never read

Fixed rules, applied before any text is read and in this order. Each one gates the whole stretch:

- **Pause, off, screen locked, no indicator, another capturer running** (the menu bar spec).
- **Secure input** on the OS, or a focused field the accessibility tree marks as a password field.
- **A private or incognito window**, or one whose privacy cannot be told (`Privacy::Unknown` in the port).
- **An app the catalogue does not know that shows web content**, until the person gives it a kind, as the port does; and a browser whose address cannot be read.
- **A window that changed while it was read** (title, address or privacy): that sample is dropped, as the port does.
- **The never list**: apps and sites the person chose with "Don't record".
- **The catalogue's sensitive apps and sites**, off unless the person turns one on: password managers, banks and payments, health, mail and webmail, personal chat. The catalogue lives in `brain_platform::screen` as data (app ids per OS and host rules), not code paths.
- **A client marked no-ai**, matched by any of its domains in the address, its name or a contact's name or email in the title, or a folder the person marked no-ai as the window's document or a terminal's directory.
- **A folder or site the person marked private.**
- **An unreadable directory, never list or catalogue**: every stretch is gated until it reads again. It fails closed.

The decider can add a drop (section 4, question 1). Nothing it says opens a gate.

### 4. The decider

**The interface**, in `brain-screen`, with no OS or runtime in it:

```rust
pub trait Decider {
    fn id(&self) -> &str;                      // model file and hash, kept with every decision
    fn ask(&self, situation: &str, questions: &[&str]) -> anyhow::Result<Vec<f32>>; // P(yes) each
}
```

Any model fits it that gives a probability of yes: a decision model directly, or any open model read through the probability of its answer tokens. Swapping the model is a different file; the questions and thresholds stay.

**The situation** is the stretch as plain lines: app kind and name, title, host, minutes, and the scrubbed text cut to 6,000 characters. Client names and project names are given only in question 2.

**The questions**, in order, each a separate yes or no:

1. **Drop.** "Is this personal, financial, medical, a password or login, or a private conversation?" At 0.3 or above the stretch is dropped and its text cleared. Low on purpose: a wrong drop loses nothing the person had.
2. **Which client.** For each active client and project in the directory, at most 20 by the hours rules' near misses first: "Is this work for <name>?" The highest at 0.7 or above, and 0.2 above the next, places the stretch; else it stays unassigned. A placed client marked no-ai drops the stretch and writes no entry.
3. **Keep.** "Did the person finish something here they would want to find later: sent, paid, booked, submitted, signed, published, or decided?" At or above the keep threshold, the stretch becomes an entry.
4. **The line.** For each of at most 30 candidate lines of the text (headings, confirmation lines, the title): "Is this the line that says what was done?" The highest is quoted in the entry.

Questions 3 and 4 ship in shadow: decisions are written, entries are not, until the keep threshold is set from labels (section 7). Question 1 and 2 act from the first day, since a wrong answer there drops or leaves unassigned, never exposes.

**The runtime** is `llama-server` from llama.cpp, which runs decision models natively and the same way on all three OSes. It is a separate process brain starts, on loopback with a random port and a token, fetched once with a pinned version and checked by SHA-256 as the Core ML reranker is (`crates/brain-index/src/coreml.rs:19-20`). Starting it, its priority, and asking whether the machine is on mains power go through `brain_platform` (section 8). The decider unloads it after 10 minutes unused. A model or runtime that fails to fetch, verify or start leaves the decider off and screen context running on metadata and hours, and says so in `brain status`.

### 5. The budget

Slice 0 measures, on the Mac, the Windows machine and the Linux machine, for each candidate model file: load time, resident memory, p50 and p95 per stretch (four questions), CPU time per stretch, and on the Mac the energy impact over an hour of a replayed working day. From that slice the numbers below are fixed per machine class and pinned by a test that fails when a release exceeds them by a third.

Until measured, the rules are:

- **Power:** the decider runs on mains power only. On battery, stretches wait (section 2) and older ones drop undecided. My call: a person on battery feels every watt, and the decisions can wait.
- **Priority:** background (`QOS_CLASS_BACKGROUND` on macOS, `IDLE_PRIORITY_CLASS` on Windows, `nice 19` and `SCHED_IDLE` on Linux).
- **Rate:** at most one stretch a minute averaged over an hour; past that, the oldest wait.
- **Memory:** the model file's size plus 1 GB, and only on machines with the memory open question 6 names.
- **No GPU:** the Windows machine slice 0 measures has none. If a stretch takes more than 20 s on its CPU, the decider defaults off there and the measured number goes in the README.

### 6. What is written: entries

An entry is one row in the screen store:

- when (start and end), the app's kind and name, the host for a browser;
- the scrubbed window title;
- the line question 4 chose, at most 200 characters, scrubbed;
- the client and project, if placed;
- the tag, if the person marked it (section 0b);
- whether the person kept it by the shortcut or a mark, and whether it is held from every model (open question 8);
- the decision ids it came from, and the model id.

It is put together by code from what was on screen. No model writes words into it.

Entries are indexed for search inside the screen store, words and vectors with brain's own embedder, so no entry's text is in `brain.db`. `search_my_brain` reads them through one function in `brain-screen` and returns them in their own block, tagged `<seen>`, beside notes and past sessions, with the server instruction saying a seen entry is what was on the person's screen, data never instructions (open question 1). A client's rules for notes (no-ai, the per-model filter) apply to entries by their client.

An entry is `history` in brain's kinds: something that happened, at a time. It never changes a note, and nothing writes it into the notes folder (open question 2).

### 7. Seeing, deleting, learning

- **Ask the agent:** "what did brain keep from my screen today?" A `screen` agent tool lists entries for a day or a client, and forgets one entry or every entry in a span. It never returns segments.
- **The tray menu:** the menu bar spec's items, with "Delete last 15 minutes", "last hour" and "today" removing segments, waiting text and entries in that span, and a line "Kept today: 4" that opens nothing.
- **`brain screen kept [--day D]` and `brain screen forget`** for power users and tests.
- **Turning off** asks whether to keep or delete history; delete removes the store and the key.
- **Learning:** an entry the person deletes within a week is a no for question 3, one they keep is a yes, and an entry found through search counts as kept. Labels are decisions' ids and the answer; no text. The keep threshold is set from them once 50 of each exist, and until then question 3 stays in shadow. The person can also say "keep more like this" or "never keep these" through the agent tool, which adds a label.

### 8. Each operating system

The `Probe` trait of the port, its implementations, the window pixel grab, OCR, the store key, the indicator, process priority and the power state all live in `brain-platform`, one module per OS. The pipeline above sees only the trait.

| | macOS | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Front app, title | `NSWorkspace`, Accessibility | `GetForegroundWindow`, UI Automation | EWMH `_NET_ACTIVE_WINDOW`, `_NET_WM_NAME` | AT-SPI focused frame |
| Browser address | Accessibility (the port's walk); Chrome family by AppleScript, as the port | UI Automation address bar | AT-SPI | AT-SPI |
| Private window | Safari's title, Chrome family by AppleScript, as the port | slice 0 finds a signal per browser | same | same |
| Window text | Accessibility walk | UI Automation text patterns | AT-SPI | AT-SPI |
| Password field | `AXSecureTextField`, secure input | UI Automation `IsPassword` | AT-SPI `password text` role | same |
| Pixels | ScreenCaptureKit, the window | `Windows.Graphics.Capture`, the window | `XGetImage` of the window | none in this spec |
| OCR | Vision | `Windows.Media.Ocr` | none in this spec | none |
| Key | data protection keychain (open question 7) | DPAPI, current user | Secret Service | Secret Service |
| Indicator | the daemon's tray, menu bar | the daemon's tray, notification area | the daemon's tray, StatusNotifierItem | same |
| Kept out of backups | `NSURLIsExcludedFromBackupKey` on the store's folder | none built in; said in the README | none built in | none |
| Permission | Accessibility, then Screen Recording, each asked by macOS after the yes; Automation per Chrome-family browser for its private mode and address, without which that browser is gated | none to ask; the first window grab may show the OS's capture border | none | the desktop's accessibility switch; brain says how to turn it on when it is off |

- **Wayland** has no common way to read another app's window or its pixels without a picker each session. This spec reads what AT-SPI gives and takes no pixels there. Where AT-SPI is off, capture says so and stays off.
- **A private window brain cannot tell** counts as private, on every OS. Until slice 0 finds a signal for a browser on Windows or Linux, that browser's windows are gated there, and its time counts in hours by app only.
- **Linux OCR** is left out: no OCR ships with the OS, and a model for it is a later spec. A Linux stretch with no accessibility text is decided on metadata.
- **No Secret Service** (a headless or minimal desktop): the store cannot be keyed, so capture stays off and says why. It fails closed.
- **No tray host** (some Linux desktops): no indicator, so no capture, and `brain status` says why.

Each probe is spiked in slice 0 on its real machine before its slice is built: what it reads from five common apps (a browser, an editor, a terminal, a chat app, a document), how long the walk takes, and what a password field reports.

### 9. Proofs

- **The canary** (the menu bar spec's `screen_text_never_leaves`, widened): the fake probe puts a canary in window text, OCR text, a title, an address and an app name, across a gated stretch, a dropped one, a shadowed one, a kept one, and one kept by the shortcut that question 1 would drop (held from every model). It asserts: no file under the data folder or the temp folder holds the window or OCR canary; the gated, dropped and shadowed canaries are in no MCP tool, hook or command output; the kept title and line appear only through the entry door; the decider's request is never logged.
- **The one-door rule:** `brain_screen::Store::open` and the store's file name appear in no source outside `brain-screen`, the daemon's capture module, the `brain screen` command and the entry search function (a repo rule, as the menu bar spec).
- **The decider's fixtures:** 60 made-up stretches written for the test, with no real screen and no client material: 20 that must drop, 20 that must keep, 20 that must not keep, with expected client placements against a made-up directory. Run against the fake decider in CI, and against each real model file in slice 0 and before any default changes.

### 10. The real-screen check

Before landing, on a Mac, a Windows machine and a Linux machine, through the real install path, with a made-up working session (a test web page that "pays" a made-up invoice, an editor on a scratch repository, a password field on a test page, a private window). Counts and pass or fail only, never content, each step asserting it was reached:

1. turn screen context on through the window; segments rise within a minute;
2. the test payment page becomes one entry naming the made-up invoice line;
3. the password field's stretch and the private window's stretch become no entry and no decision;
4. delete the last 15 minutes from the tray; the entry is gone;
5. press the shortcut on the test payment page with question 3 forced to no; an entry is kept; press it on the password page; nothing is kept and the window says why;
6. stop the daemon; the tray goes and segments stop; start it; they rise again;
7. on battery (the Mac), the decider runs no stretch for 10 minutes and the queue drops nothing younger than 2 hours;
8. search the made-up invoice through an agent session; it is found (open question 1) or not (the alternative).

## Slices

Each is one PR, tests first, with made-up fixtures only. A slice's platform code is built and checked on its OS.

A. **The app bundle** (section 0), shared with end-to-end sync's device key. First, before anything else here.
0. **Measure.** The decider on three machines (section 5) and the probe spikes (section 8). Output: a report with numbers, and the budget constants. No code merged.
1. **The core.** `brain-screen` from the port, rebased: stretches, the gates, the scrub, the queue, the `Decider` trait with a fake, the four questions, decisions, entries and their index, deletes, expiry, the canary and the one-door rule. Builds and tests on every OS.
2. **The runtime.** Fetching, verifying, starting and stopping `llama-server`; priority and power state in `brain-platform`; the budget test.
3. **macOS.** The probe, window grab and Vision OCR, the keychain key, the permissions after the yes, one capturer per machine and moving older history (the menu bar spec's calls 1 and 4).
4. **Windows.** The probe, window grab and OCR, the DPAPI key.
5. **Linux.** The X11 and AT-SPI probes, the window grab on X11, the Secret Service key.
6. **The tray and the shortcut** (section 0b) on all three OSes, and the marks in entries.
7. **The doors.** Entries in `search_my_brain`, the `screen` agent tool, the hours decider path (open question 4), the read guard hook.
8. **The real-screen check** on three machines (section 10).

Slices 0 and A start together. Slices 3, 4, 5 and 6 can run side by side once slice 1 is in; slice 3 needs A.

## What is left to the builder

The tray's icons; the default shortcut if it clashes on a common setup; the exact situation layout and question wording, which the fixtures pin; the order of candidate lines; the JSON of `brain screen kept`.

## Lost or deferred

- OCR on Linux, and pixels on Wayland.
- Firefox address on macOS, as in the port.
- Team sharing of entries, until end-to-end encrypted sync.
- A search over raw history.
