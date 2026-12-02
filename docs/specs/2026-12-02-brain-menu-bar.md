# brain's menu bar: screen context and calls move out of desk

Status: designed, all six calls decided (2 December 2026, as recommended), build started. 2 December 2026. Written against brain `origin/main` at 0.5.1 (`1bcbbdb`), omit-monorepo `origin/main` at `f9ec3043e`, and the own store spec (`docs/specs/2026-11-30-own-store.md` on the `own-store` worktree branch, not merged). One cold review folded (`docs/reviews/2026-12-02-brain-menu-bar-spec-review-1.md`): no blockers, nine important and five minor findings, all taken; none changed a call.

Robin, 2 December 2026: "we should really replace [desk's menu bar screen context] with the brain asap".

This spec moves capture of Robin's screen, and his 33,606 or more existing screen segments, into brain. That is a privacy change touching his real data, so the standing go does not cover the switch (slice 4): it runs on his go.

## Robin's calls

Decided 2 December 2026: all six as recommended (the first option of each). The other options are kept so the reasoning stays readable. Do not reopen these.

1. **desk's existing screen history:** move it into brain, where the 90 day expiry and the delete buttons keep working on it ((DECIDED, recommended)); or keep desk's file where it is; or delete it at the switch.
2. **Parity first:** port desk's capture as it works today, and build the better capture of the brain design (Firefox, events, episodes) in its own spec afterwards ((DECIDED, recommended)); or build the better capture before desk is switched off.
3. **Encrypt the screen store from the first slice,** with a key in the Keychain that only programs signed by omit's team can read ((DECIDED, recommended)); or owner-only file modes alone, as brain's other stores have.
4. **Clients and the no-AI list:** copy desk's client list, with its no-AI marks and domains, into brain once at the switch, then keep it by hand in brain until omit's CRM can send it ((DECIDED, recommended)); or leave brain with no client list, which loses client hours and leaves the no-AI list behind in desk.
5. **Searching screen history:** none on day one, so nothing that reads screen text has a door yet, and a search window only the person can open gets its own spec ((DECIDED, recommended)); or build that window before desk is switched off.
6. **Client hours as a command:** `brain screen hours` prints client names and minutes, never screen text, and an agent's shell can run it like any command ((DECIDED, recommended)); or client hours shown only in the menu, which still cannot stop a shell that runs what the menu runs.

## Done means

| # | |
|---|---|
| 1 | Every control in desk's screen menu has a home in brain's menu bar item, with desk's 90 day expiry and client hours. |
| 2 | A call is started and stopped from the menu bar, with the same consent and the same client question as `brain meet` in a terminal. |
| 3 | No screen text, title, URL or app name reaches a model: no MCP tool, hook, CLI output or usage count carries it, and a session's tool call that names the store is refused. With call 3, the store opens only through `brain`. A rerunnable end-to-end test proves it with a canary. |
| 4 | One Mac never runs two capturers: brain captures nothing while desk's app runs with screen context on, checked before every sample. |
| 5 | desk's screen history is moved, kept or deleted as Robin calls it (call 1), and desk can be quit with nothing on screen or calls going through it. |
| 6 | Screen capture runs only while brain's menu bar item is there to show it. |

## What desk does today

**The menu** (`apps/desk/src-tauri/src/tray.rs:50-88`, omit-monorepo):

- Recording: "Screen context is recording", Pause for an hour, Pause until tomorrow, Delete last 15 minutes, Delete last hour, Delete today, Open desk, Turn off screen context, Quit desk.
- Paused: "Screen context is paused", Resume, the three deletes, Open desk, Turn off, Quit.
- Off: "Screen context is off", Open desk, Quit desk.

**Behind it** (`apps/desk/src-tauri/src/screen_task.rs`):

- A day runs from 04:00 local to 04:00 local (`:17`, `:26-30`). "Until tomorrow" is the next 04:00 (`:33-35`). Delete today is from that day's 04:00 to now (`:48-56`).
- History older than 90 days is pruned now and every hour (`:18-19`, `:172-191`). A prune that has to wait for a checkpoint says so (`Purge::Pending`, `:188`).
- Capture runs only inside the desk app, on its own thread (`:105-141`).
- Turning it on the first time asks for the first missing of Accessibility and Screen Recording (`:306-333`). Turning off keeps the file. Delete all removes the folder (`:389-397`).
- Each segment is credited to a company by its domain, from the CRM match index desk caches from core (`:73-92`).

**Client hours:** screen seconds per company with an active engagement (`crates/desk-activity/src/client_hours.rs:18-37`, via `apps/desk/src-tauri/src/commands/screen.rs:304-312`). An unreadable index is an error, never zero hours.

**The no-AI filter** (`crates/desk-exclude/src/lib.rs`), applied when desk-mail served screen text to an agent:

- a mail app or webmail window is excluded (`:239-254`);
- a personal chat is excluded unless that chat was opted in (`:278-287`);
- a LinkedIn profile or company on the never list is excluded (`:289-300`);
- a no-AI client is matched by the segment's company, any of its domains in the URL or a link, or its name or a contact's name or email in the title or text (`:302-318`); one text row naming the client excludes the whole segment (`:267-277`);
- a no-AI list that never synced, or is mid-sync, is not a list (`NoAi::NotSynced`, `NoAi::Syncing`, `:159-185`).

The no-AI list comes from core's CRM, cached by desk (`read_index`, `:173-185`). desk-mail is gone from the agent config (desk retirement spec, "Removing desk-mail"), so today nothing serves screen text to an agent except a shell reading the file.

**On this Mac, 2 December 12:05:** desk is running and capturing. `screen.db` is 316 MB and mode `0644`, readable by every account on the Mac. The desk retirement spec counted 33,606 segments from 26 October to 29 November. The store guard of desk retirement slice 15 is not in the omit plugin on `origin/main`.

**brain today:**

- The daemon is a bare signed binary run by launchd (`crates/brain-platform/src/service.rs:39-99`). There is no app bundle and no menu bar item.
- `brain meet` asks "Is anyone on this call an omit client?" in the terminal; a yes, `--no-ai`, or `[meetings] ai` off holds the call in brain's data folder, which nothing indexes (`crates/brain/src/meetings.rs:30-60`).
- `brain-meet` then needs a terminal: it says the consent line, asks "Has everyone on the call agreed to being recorded?", asks for names, records, and stops on Enter, deletes on `d` then Enter, keeps the audio on Ctrl-C or a closed window (`plugins/meet/Sources/MeetCore/Record.swift:50-157`, `plugins/meet/Sources/brain-meet/Terminal.swift:38-65`). Everything it says and asks goes through the `Terminal` protocol (`Record.swift:8-17`).
- Microphone and system audio permission belong to the terminal that ran it (`plugins/meet/Sources/MeetCore/Check.swift:88`).
- `brain-meet` is built and signed by `scripts/install-meet.sh` and is not in a release.

## What the brain designs already decided

- Screen capture moves out of desk into brain under Apache-2.0, the one exception to copying nothing, and desk stops once brain captures, so one Mac never runs two capturers (`2026-11-24-omit-brain-design.md:276`, on omit-monorepo's `worktree-brain-amendment-spec`).
- It runs in the daemon. The person turns it on, it shows a visible indicator while it runs, and a person can pause it, switch it off per app or site, and delete any span. Raw captures never leave the machine and are owner-only and encrypted at rest (`:324-348`).
- Meetings get a small menu bar icon over the daemon that starts, stops and shows recording state. It likely needs a small `.app`, because macOS asks for microphone and system audio permission on behalf of a signed app (`2026-11-27-omit-brain-later.md:38-50`).
- desk's no-AI filter is lost in the move unless something carries it (`2026-11-27-omit-brain-later.md:18`).
- The own store spec puts screen context out of its scope (`2026-11-30-own-store.md:309`). This spec writes nothing into the vault, so it builds beside it.

## Rulings this spec holds to

- Screen history and chats stay away from AI until omit is on a commercial Claude plan (Robin, 29 November). Call transcripts are the exception, with client calls held. brain's search of screen is for the person, not their AI.
- desk's no-AI client filter is not lost.
- brain writes nothing into notes it did not create.
- The end user is asked one plain yes or no and the daemon does the rest; commands are for power users and tests.

## Goals, non-goals, anti-goals

**Goals:** desk's screen menu, expiry and client hours in brain; calls from the menu bar; a switch from desk with one capturer at a time; screen kept from AI by construction, proven by a test anyone can rerun.

**Non-goals:** the better capture of the brain design (call 2); episodes, `search_my_screen` and screen reflexes; a screen search window (call 5); noticing that a call started; per-person consent wording for other countries; brain's texts; anything else desk does (mail, CRM, factory), which the desk retirement spec rehomes.

**Anti-goals:** a switch, setting or config key that lets screen text reach a model (an agent with a shell can edit `config.toml`); capture running with nothing on screen to show it; two capturers on one Mac; a recording started without the person's yes to consent.

## The menu bar item

A small signed app, `brain.app`, with no Dock icon and no window of its own except the call panel below. It is a front door: every action runs a `brain` command, and all logic stays in the Rust binaries.

**The icon** shows one of four states, each different at a glance: off; screen recording; screen paused; call recording. A call recording overrides the others.

**The menu,** screen recording:

```
Screen context is recording
Pause for an hour
Pause until tomorrow
--
Delete last 15 minutes
Delete last hour
Delete today
--
Don't record <frontmost app>
Don't record <site>                 (only when a browser was in front)
Not recorded                      > list, click one to record it again
--
Client hours this week            > "Acme  3 h 20 min", one line a client
--
Record a call...
--
Turn off screen context...
Quit brain menu (stops screen context)
```

- **Paused:** the first line reads "Screen context is paused until 15:40" or "until tomorrow", then Resume, then the rest as above.
- **Off:** "Screen context is off", "Turn on screen context...", Client hours, Record a call..., Quit.
- **Recording a call:** "Recording a call, 12:04", a line per side when it has been silent for 15 seconds ("Them: silent, MacBook Pro Speakers"), "Stop and write up", "Stop and delete...". Screen items stay below.
- **Writing up:** "Writing up the call..." until it is saved, then "Open the last call".
- **A recording never written up:** "1 recording not written up" with "Write it up" and "Delete it...".

**Where each desk control goes:**

| desk | brain |
|---|---|
| Screen context is recording, paused, off | the first line and the icon |
| Pause for an hour, until tomorrow, Resume | the same items; tomorrow is the next 04:00 local |
| Delete last 15 minutes, last hour, today | the same items; today starts at 04:00 local |
| Open desk | no window on day one (call 5). App and site choices move into the menu ("Don't record", "Not recorded"). |
| Turn off screen context | "Turn off screen context...", which asks: keep history, or delete all of it |
| Quit desk | "Quit brain menu", which stops screen capture until the menu is back (below) |
| 90 day expiry | the daemon, hourly, whatever the menu does |
| client hours (desk's app) | "Client hours this week", and `brain screen hours` (call 6) |

**Turning it on** is one plain question, per the no-commands ruling: "Let brain keep a private record of what's on your screen, so you can find it later? Nothing from it goes to any AI. You can pause or delete any of it from here." Yes turns it on and asks macOS for the first missing permission, as desk does. Off is the default.

**No indicator, no capture.** Before every sample the daemon checks that a running process is `brain.app`: bundle id `nz.omit.brain.menu`, with a code signature that meets the same team requirement `brain update` checks (`docs/release.md:29`). It asks macOS, by pid, not a file any process could take. With none running, nothing is sampled or written. Quitting the menu, or the menu crashing, stops capture until it is back. My call: it is what the design's visible indicator means, and it is what desk did, since desk's capture lived in its app. A debug build lets a test name the process it accepts instead, as `BRAIN_OPEN` does.

**Start at login.** `brain start` installs a second launch agent for the menu app beside the daemon's, and `brain stop` removes both. My call: `service.rs` today has one `LABEL` (`crates/brain-platform/src/service.rs:10`), so its install and removal take the label as a parameter. No new mechanism.

## Screen capture in the daemon

**What moves.** desk's `crates/desk-screen` comes across as it is (call 2): the probe seam and its fake, the capture loop, the privacy gates (secure input, password and finance apps off by default, password fields never read, private windows gated, off domains, the race check), the secret scrubbing with its fixtures, the AX handling for Chromium and Electron apps, and the store with its schema. Its tests come first, as the codebase rules ask: behaviour carries over as tests.

- The macOS probe (Accessibility, Vision, ScreenCaptureKit) goes into `brain-platform`, since platform code lives in one crate (`crates/brain-repo-rules/tests/source.rs:382`). The `Probe` trait and the plain types a reading is made of (app, window, URL, text rows, the gate signals) go there with it, as `brain_platform::screen`, since crates depend only downwards (`LAYERS`, `source.rs:9-17`) and the implementation must see its trait. The walk and catalogue code the probe uses (`walk.rs`, `catalogue.rs` in desk) go with them, since the trait's types and the macOS module depend on them; they are pure code, not platform calls. The store, capture loop, gates and scrubbing stay above.
- The store, capture loop, gates, scrubbing and the fake probe go into a new `brain-screen` crate. It sits in `LAYERS` above `brain-index`, whose `db::open` it uses, and below `brain`. It builds and tests on every platform with the fake probe.
- desk's `desk-db` migration helper is not brought across; the store migrates the way brain's other stores do, through `db::open` (`crates/brain-index/src/db.rs:21`).
- On Linux and Windows, `brain screen` says it is macOS only, as `brain start` does.

**Where it lives.** `screen/` in brain's data folder, mode `0700`, its files `0600`. Never in the vault, and never indexed. If call 3 is yes, the store is encrypted with SQLCipher under a key brain makes once and keeps in the login Keychain, readable without a prompt only by programs signed by omit's team.

- **The build.** rusqlite's `bundled-sqlcipher-vendored-openssl` replaces `bundled` for the whole workspace, on every platform. Plain `bundled-sqlcipher` panics on Windows without `OPENSSL_DIR` (libsqlite3-sys 0.39.1, `build.rs:214-217`) and needs a system OpenSSL on Linux. Vendoring gives one SQLite on every platform with no `cfg`. A SQLCipher build still opens brain's plain databases, and FTS5 stays on. My call. Slice 1a measures the CI build time it adds, and comes back to Robin if a job grows by more than a third.
- **The opener.** `db::open` takes an optional key, given only for the screen store, so one opener stays the one place a connection opens (`one_connection_opener`, `crates/brain-repo-rules/tests/source.rs:305-311`).
- **The key** is read through `brain-platform`, and on Linux and Windows there is no screen store to key.

**The commands** the menu runs. Each writes the store itself, in one transaction, as `brain transcripts` does; the daemon holds `writer.lock` for the index, not for this store.

| Command | Does |
|---|---|
| `brain screen on` / `off [--delete]` | the switch; `--delete` removes every screen file |
| `brain screen pause [--minutes N \| --tomorrow]`, `resume` | |
| `brain screen forget 15m \| hour \| today` | deletes that span |
| `brain screen never app <bundle id> \| site <domain>`, `again ...` | the "Don't record" and "Not recorded" lists |
| `brain screen state` | on, off or paused and until when, whether desk is capturing, whether the menu is up; no app, site or text |
| `brain screen hours [--week]` | client names and minutes (call 6) |
| `brain clients` | the client list (below) |

No command prints screen text, a title, a URL or an app name. The never list (bundle ids and domains the person excluded, never captured content) is one plain file, `never.json` in the screen folder, which the capture loop and the menu both read directly; no command prints it, and the read guard covers the folder (Robin's chief, 2 December). "Don't record <frontmost app>" names the app in the menu from the app's own view of the front window, not from the store.

**Pause and delete hold at once.** The capture loop checks the switch, the pause and that its open segment still exists inside the transaction of every write, so nothing is written after a pause or delete commits, whatever the loop was doing. It also checks before it samples, to save the work. This replaces desk's in-process wake channel (`screen_task.rs:368-387`), which a separate process cannot reach.

**Deleting removes the bytes.** A delete or prune that cannot reach the file yet is finished at the next checkpoint and said in `brain status`, as desk's `Purge::Pending` does.

**Expiry.** 90 days, checked now and every hour by the daemon, whether or not the menu is up. My call: desk's number, as the brief asks. The brain design's 30 days for raw captures goes with episodes, which are not built.

## Clients, client hours and the no-AI list

brain gets its own client list in the screen store: a name, its domains, whether it is active, and whether it is kept from AI. Capture credits a segment to a client by domain, as desk does.

- **For Robin** (call 4): at the switch, brain reads desk's cached match index once, read-only, from desk's `crm.sqlite` (a second file beside `screen/`; `crates/desk-exclude/src/lib.rs:173-185`), and copies each company with domains, keeping core's company ids so imported history keeps its credits. After that the list is kept with `brain clients add | mark | remove`. A client marked no-AI in core later must be marked here by hand, until omit's CRM can send to brain through a connector (`2026-11-27-omit-brain-later.md`, "Connectors").
- **Client hours** are minutes a client this week (Monday 04:00 local to now) in the menu, and for any span with `brain screen hours`. An unreadable store or list is an error, never zero.
- **The no-AI filter is not lost.** No door returns screen text to a model, so nothing applies the filter yet. What could be lost is its data and its rules, and both are kept: the no-AI marks, the never list and the chat opt-ins move with the client list and desk's history, and the rules above are the contract for any later door. A later spec that opens one carries `crates/desk-exclude/tests/filter.rs` and `no_ai_set.rs` across first, and withholds everything while the list is missing, as desk's `NotSynced` does.

## How screen stays away from AI

1. **No door exists.** No MCP tool, hook, reflex, brief, usage count or `search_my_brain` result reads the screen store. A repo rule in `brain-repo-rules` fails the build when the screen store's opener (`brain_screen::Store::open`) or its file name appears in any source file outside `brain-screen`, the daemon's capture module and the `brain screen` and `brain clients` command modules. Like the `Connection::open` rule (`source.rs:305-311`), it is a text match over the sources.
2. **No switch exists.** There is no config key, flag or command that opens one. Opening a door is a release, with its own spec and the no-AI filter. Robin's ruling holds until that release.
   - **What an agent's shell can still do:** run any `brain screen` or `brain clients` command the menu runs. That includes turning capture on, deleting history, recording an app again and unmarking a client, since a shell can run what the menu runs. None of these sends screen text anywhere, because no door exists.
   - **What the person sees:** capture shows in the icon. Each command that widens what is captured or loosens a mark (`on`, `again`, `clients mark` toward AI, `clients remove`) is recorded with its time, and the menu shows the latest for a day ("Turned on by a command at 14:02"). So a change the person did not make is visible to them.
   - **What waits:** a person-only door for these is the door a later AI-opening spec must build first, since only then does a loosened mark leak.
3. **No command prints its text** (above). The menu shows states, client names and minutes, and the front app's name from macOS, never anything read from the store.
4. **A read guard.** `brain hook pre-tool`, a new `PreToolUse` hook in brain's plugin for `Bash`, `Read`, `Grep`, `Glob`, `Edit`, `Write` and `NotebookEdit`, refuses with Claude Code's deny decision any call whose path or command names brain's screen folder, desk's screen folder, or brain's held meetings folder. The three are fixed strings and stay in the guard after desk is gone, since naming a folder that no longer exists costs nothing. It is a sixth event in `plugin/hooks.json` (the repo's `the_plugin_is_a_thin_door` rule and `connect` test change with it), and `hook::main` takes `pre-tool` beside `post-write`, outside the reflex points (`crates/brain/src/hook.rs:36-46`). It still exits 0, as every brain hook does. It does string checks only, with no file or database read, so it answers well inside the 250 ms budget; if it ever runs over, it says nothing and the call goes through, so its test pins a timing. My call to cover held meetings as well: they are client calls, kept from AI by Robin's ruling, and an agent's shell can read them today. Like desk's planned guard, it stops casual reads and is not a sandbox: a path built at run time gets past it.
5. **The wall** is call 3. An agent's shell runs as the same user, so file modes do not stop it, and the guard is not a sandbox. An encrypted store whose key only team-signed programs can read can be opened only through `brain`, and `brain` has no command that prints the text.
6. **The proof.** `screen_text_never_leaves` seeds the store through the fake probe with a canary string in a title, a URL, an app name and the text, then runs every MCP tool, every hook point, the `brain` subcommands and a usage report, and asserts the canary is in none of their output.
   - It walks the MCP server's tool list and the CLI's command list. Each CLI command is classified in the test: run against the test's own data folder, or left out with the reason (`update`, `start`, `stop`, `connect`, `daemon` and `meet` touch the network, launchd, a terminal or the microphone, and read no screen store). A command in neither list fails the test, so a new one is classified before it ships.
   - It then runs the read guard on a `Read`, a `Bash cat`, a `Bash sqlite3` and a `Grep` naming the store and asserts each is denied.
   - With call 3, it also opens the store file with plain SQLite and asserts the canary's bytes are not in the file.
   - It reruns with `cargo nextest run screen_text_never_leaves`.

## Calls from the menu bar

**What stays as it is.** The consent line, the question "Has everyone on the call agreed to being recorded?", the names, the client question and where the note goes. `brain meet` in a terminal keeps working.

**Record a call...** opens a small panel:

- "Is anyone on this call a client?" Yes or No, with neither chosen until the person chooses. Yes holds the call, as `--no-ai` does today.
- "Say this to them:" and the consent line.
- "Who else is on the call?", optional.
- "Everyone agreed, record" and "Cancel". Only the first starts a recording, and only once the client question is answered.

**How it runs.** The app starts `brain meet --from-menu --client yes|no`.

- The Rust side takes the client answer from the flag instead of asking on a terminal, so `notes_dir` (`crates/brain/src/meetings.rs:42-60`) decides where the note goes, as today. `--client` is accepted only with `--from-menu`. The Rust side strips `--client` and its answer, as it strips `--no-ai` today (`meetings.rs:46`), and passes `--from-menu` through to `brain-meet`, which picks its door by it.
- `brain-meet` gets a second `Terminal`, a line protocol over its standard input and output: each `say`, `ask` and `status` is a JSON line out, each answer and key a line in. The app answers `ask` from the panel and sends `stop` or `discard` from the menu. `record` runs unchanged, so consent is asked before capture starts exactly as in a terminal.
- If the app quits or crashes mid-call, the pipe closes, which is `keep`, as a closed terminal is today: the audio stays and the menu offers to write it up next time.
- The app, as the process that started it, is what macOS asks for microphone and system audio permission, once. This holds only if the app is the process macOS charges: a launchd daemon that spawns the recorder is charged itself, even when the program sits inside the app's bundle, and only a start through LaunchServices (`open -a brain.app`, or `NSWorkspace`) charges the app. Measured on macOS 27.0.1 with a throwaway launch agent and app, from `tccd`'s own log (`docs/omit/specs/2026-12-03-brain-permissions-onboarding.md`, "Spike result", on `spec/brain-permissions-onboarding`). So the daemon never spawns the recorder: it starts `brain.app` through LaunchServices and the app records. "Check call recording..." in the menu runs `brain meet check` through the same protocol, so the first permission prompts come before a real call.

**Stop and delete** asks first: "Delete this recording? Nothing is kept." My call: a menu item is easier to hit by mistake than `d` then Enter.

**An agent and this door.** An agent's shell could run `brain meet --from-menu` and answer the protocol, as it can type into a terminal today with Rex. This door is no weaker than the terminal and no stronger: consent is the person's word, as now.

## The switch from desk

1. brain ships the screen capture and the menu. Screen context stays off.
2. Robin chooses "Turn on screen context..." in brain's menu. brain sees desk capturing (rule below) and says: "desk is recording your screen. Turn it off in desk's menu, keeping its history, and brain takes over." It does not start.
3. Robin turns it off in desk. brain sees that and starts. Per call 1:
   - **move:** brain copies desk's history, app and site choices, never list and chat opt-ins into its store in one transaction, from a read-only open of desk's `screen/screen.db`, and checks the row counts match. Then the menu offers "Delete desk's copy (316 MB)", which deletes desk's `screen` folder only on that click. Moved history keeps its times, so the 90 day expiry removes it on schedule, the oldest from about 24 January 2027;
   - **keep:** brain sets desk's folder to `0700` and its files to `0600`, and leaves it there. desk's expiry no longer runs on it;
   - **delete:** the menu asks once, then deletes desk's `screen` folder.
4. The client list is copied from desk's `crm.sqlite` (call 4).
5. From then on the daemon checks before every sample whether desk is capturing. If it is, nothing is sampled or written, and the menu says "desk is recording too. Turn it off in desk."

**When desk counts as capturing.** desk captures only inside its app (`screen_task.rs:105-141`), so:

- desk's app not running (`nz.omit.desk` not among the running apps, asked by pid as for the menu) means not capturing;
- desk running with its `enabled` setting on (`crates/desk-screen/src/store.rs:147-151`) means capturing;
- desk running and its setting unreadable, for any reason (a busy or missing `-shm`, a schema brain does not know, no file) means capturing. It fails closed.

The process check is cheap and runs every sample; the setting is read at most once a minute while desk runs. `brain screen state` reports the result. A start of desk between two samples is caught at the next one, at most ten seconds later.
6. Robin quits desk once the desk retirement spec has rehomed the rest. This spec leaves nothing on screen or calls going through desk.

This makes desk retirement call C (stop desk's capture at once, or keep it until brain captures) unnecessary: desk keeps capturing until the moment brain takes over, so there is no gap.

## Packaging

- `brain.app` is a Swift package beside `plugins/meet`, targeting the macOS 26 that `brain-meet` already needs (`plugins/meet/Package.swift:7`).
- Until the release slice, it is built and signed by an install script, as `brain-meet` is by `scripts/install-meet.sh`, so Robin can use it before anyone else.
- The release slice signs and notarises `brain.app` and `brain-meet` in `macos-sign`, packs them in the macOS archive and `brain.pkg` (home only, no admin password), and makes `brain update` check their signatures as it checks `brain`'s (`docs/release.md:29`). Until then, the menu and calls work only where they were installed by hand.

**Spike first, inside slice 1b:** a bare `brain` run by launchd gets Accessibility and Screen Recording, and keeps them across a `brain update`, and reads its Keychain key without a prompt after one, while `security find-generic-password -w` run from a terminal is refused or prompts (so the key's partition list does not include `apple:`). If it cannot, capture moves into a helper the menu app starts, which changes the design and comes back to Robin before any more is built.

## Slices

Each is one lane and one PR, tests first, with a rerunnable end-to-end proof. No merge without Robin's go.

1. **1a. The store and its commands.** `brain-screen` with the fake probe: schema, pause, forget, never lists, expiry, deleted bytes, the client list and hours, `brain screen` and `brain clients`, encryption if call 3. The canary proof and the repo rule.
2. **1b. Capture on a Mac.** The probe in `brain-platform`, the daemon's capture loop, permissions, the menu lock rule, the two-capturer check. The spike above first.
3. **2. The read guard** in brain's plugin, with its timing test.
4. **3. The menu: screen.** `brain.app`, the icon, every screen item, turning on and off, the second launch agent, the install script.
5. **4. The switch.** desk detection, the move (or keep, or delete) per call 1, the client list copy. A dry run against a copy of desk's file in a scratch folder first, reporting counts only.
6. **5. The menu: calls.** `--from-menu` and `--client`, the line protocol `Terminal`, the panel, recording state, unfinished recordings, the check.
7. **6. Release.** Sign, notarise, pack and update-check `brain.app` and `brain-meet`.

Size: seven slices, seven PRs. Robin can switch after slice 4 using the install script; slice 6 is for everyone else.

## Live check on Robin's Mac

Through the real install path, not hand-placed files. Counts only, never content. Each step asserts it was reached:

1. turn screen context on; the segment count rises within a minute;
2. pause for an hour; the count holds over two minutes;
3. resume, then delete the last 15 minutes; the count for that span is zero;
4. quit the menu; the count holds; reopen it; it rises again;
5. start desk's capture on a scratch profile; brain pauses and says so;
6. record a 30 second call from the menu and stop and write up; a meeting note exists where `brain meetings` lists it;
7. ask a Claude session to read the store and to `sqlite3` it; both are refused.

## What is left to the builder

The icon artwork; the exact JSON of the line protocol; how often the menu refreshes its state; the wording of the panel's errors. The menu reads all state through `brain screen state`, never from a file of its own (my call: one reader, so the icon, the menu and the desk check never disagree).

## Lost or deferred

- No screen search for anyone until call 5's spec. Moved history is kept and expires, but cannot be looked through.
- Firefox and Vivaldi stay invisible, as in desk, until the better capture (call 2).
- New no-AI marks in core do not reach brain on their own (call 4).
- The menu and calls reach other people only with the release slice.
