# brain hours: hours per client, logged from what is on screen

Status: designed, not built. 7 December 2026. Written against brain `origin/main` at `42a9a6d` and the screen port on `origin/menu-bar-1a-store` at `d554c30` (draft PR #47). The capture this builds on is specified in `docs/specs/2026-12-02-brain-menu-bar.md` on that branch ("the menu bar spec" below) and planned in `docs/plans/2026-12-02-brain-menu-bar.md` there ("the menu bar plan"). One spec review folded (`.omit/reviews/spec-reviewer-1.md`, local): four blockers, twelve important, nine minor, all taken.

## Questions for the chief

1. Open question: **a bridge for the first weeks.** brain's own capture needs the port, the macOS probe, the menu and the switch before it may run (the menu bar spec: "No indicator, no capture", and its slice 4 runs on the person's go). The capture the port comes from is running today and keeps window metadata in its own file. Recommended: slice 3 classifies hours from a read-only open of that file's segment rows (app, title, URL, times; never its text table), so hours are logged from the first day they are needed. It reads the person's real screen metadata before the switch, so it needs their go, as the switch does. Without it, hours start with slice 5.
2. **Who turns the model stage on** (decided by the chief, 7 December, as recommended): it ships off, and comes on only after one reviewed week of metadata-only hours is under 80 percent right, on the chief's go and then the person's yes in a window (section 6).

## Rulings this spec holds to

- **Hours lifts the screen and AI ruling of 29 November, for hours only and only this far** (chief of staff, 7 December, on the person's ask that morning): a 5-minute block whose client the metadata cannot decide may go, filtered, to a small model through the API under commercial terms, never through a consumer login. Nothing from the block is kept after it is classified. Every other door stays as the menu bar spec built it: no MCP tool, hook, reflex or command reads the screen store, and its one-door rule and canary proof stand unchanged.
- **Metadata first.** App, window title, browser domain, the repository the person typed into. A model sees text only where metadata cannot decide, and only after the filter on the Mac.
- **No screen text is kept beyond the block it classified** (chief of staff, 7 December: this applies to the ported capture too). This amends the menu bar spec: the port stores no text table, and history moved at the switch comes across without its text (its call 1 moves segments only).
- **Hours are never final without the person's review of the week.**
- **Off until the person says yes,** in one plain window.
- **Only the person loosens a no-ai mark** (the menu bar spec's condition for any spec that opens an AI door, its "What waits"). Unmarking a client, or removing a client that is marked, happens only on the person's yes in a window. An agent may add and tighten, never loosen.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): hours come from the apps, repositories and sites they already work in, and from a client list they already keep. Nothing asks them to start a timer.
- Never in the way (2): classifying runs in the daemon's loop. Nothing waits on it, and time the daemon could not place stays unassigned for the review.
- No commands for the person (3): the normal path is one window to turn hours on, one window a week to say they look right, and an agent tool to fix what does not. `brain hours` exists for power users, tests and other programs.
- Make it work first (4): metadata rules first, measured on a real week, before any model stage.
- Local first, and no-ai holds (5): spans and totals stay on the Mac. A model sees one filtered block at a time, over the API, on a separate yes. A client marked no-ai is counted like any other client; no block that names it, and not its name, reaches a model.
- Consent comes first (6): capture, hours and the model stage are each off until the person's yes. Contact names are used only to keep text out.
- Say only what a release does (8): designed, not built.

## Done means

1. With hours on, every active minute on the Mac lands in a client (and a project when one matches) or in unassigned, per day from 04:00 local to 04:00 local. Private and idle time is not counted.
2. `brain hours --week` and the agent tool give minutes per client per day, minutes by source (rules, model, person, import), and whether the week is reviewed. Neither opens the screen store, and nothing they print carries screen text, a title, a URL or an app name.
3. Once a week the daemon asks whether last week's hours look right. A yes locks the week. A fix through the agent tool moves spans, never screen text.
4. Each locked week records how many attributed minutes the person moved, against what was first attributed, so accuracy is a count.
5. With the model stage on, no block with any filtered segment reaches the model, the text sent is never written to disk or a log, and each day's calls, tokens and cost are counted.
6. Spans imported from another source (for example an approval service's edit times) merge with screen spans so that no minute is counted twice, for one client or across clients.

## Not goals

- Claude's working time as hours. A session busy in a client's repository while the person is elsewhere is not their time. The earlier terminals and Claude time design (27 October) stays parked.
- Invoices, rates, rounding and alarms on money. brain gives minutes; whatever holds the prices turns minutes into money and colours.
- A screen search, or any other reader of screen text.
- Meetings off the Mac. A call recorded on a phone is its own record.

## Anti-goals

- A config key, flag or command that sends screen text to a model. The model stage is switched on only by the person's yes in a window.
- A model call through a consumer login.
- Text written anywhere on the way to the model: no temp file, no log line, no request dump.
- Hours that silently fill unassigned time with a guess.
- A second "client hours" number that disagrees with this one.

## Today

**The port (draft PR #47, idle since 2 December, no owner).** `crates/brain-screen` holds the store, capture loop, gates and scrubbing ported from the old capture. The branch is 32 commits behind main, and menu bar plan tasks S1a.T5 to T7 are not done.

- **Store:** SQLCipher, opened with `brain_index::db::open_keyed` (`crates/brain-screen/src/store.rs:44-54`). The key is a parameter; nothing makes it yet, the Keychain work is menu bar plan task S1b.T1 (`docs/plans/2026-12-02-brain-menu-bar.md:199`).
- **Tables** (`crates/brain-screen/migrations/0001_screen.sql`): `screen_segments` (bundle id, title, url, start, end, `company_id`, private; `:3-14`), `screen_text` and `screen_links` (`:15-30`), pauses, settings, purges, `never`, `diary_opt_ins`, `clients` (`company_id`, name, active, `no_ai`; `:60-65`), `client_domains`, `client_contacts`, `changes`. No code reads or writes the client tables yet.
- **Capture:** one sample every 10 s; a segment ends on any change of app, scrubbed title, scrubbed URL or private flag, on 30 s without a sample, on 120 s idle, on pause, lock or no front app (`crates/brain-screen/src/capture.rs:15-17`, `:145-159`, `:276-281`). A gated reading (secure input, a disabled app, a private window, a browser with no readable URL or an off domain) opens a private segment with no title or URL (`capture.rs:53-60`, `:177-204`).
- **Attribution:** browser host to company id, longest domain wins (`capture.rs:29-42`). `Store::company_seconds(from, to)` sums seconds per company (`store.rs:270-280`); the menu bar plan builds `brain screen hours` and the menu's "Client hours this week" on it (task S1a.T6).
- **Not there:** a macOS probe (only `FakeProbe` implements `Probe`, `crates/brain-platform/src/screen/probe.rs:61`), the Keychain key, the daemon thread, anything that reads a terminal's directory or a repository.
- **The one-door rule and canary proof** (menu bar plan `:186-187`): `screen_store_has_one_door` fails on `Store::open` or `screen.db` outside `brain-screen`, `screen_cmd.rs` and `screen_capture.rs`; `screen_text_never_leaves` seeds a canary in a title, URL, app name and text and checks every MCP tool, hook and command.

**brain on main.**

- The daemon runs every job from one loop with an `Instant` per job (`crates/brain/src/daemon.rs:558`, intervals `:45-59`).
- It reads Claude Code sessions every 60 s into its own store (`daemon.rs:720-721`, `crates/brain/src/sessions/mod.rs:1-3`), when sessions are switched on; the default is off (`crates/brain-index/src/sessions.rs:81-82`, `:229-231`). Each exchange keeps its `cwd`, `branch` and time (`crates/brain-index/migrations/sessions/0001_sessions.sql:6-17`), and turns the person typed are told apart from untyped and peer turns (`crates/brain/src/sessions/parse.rs:234-246`).
- One yes or no window: `brain_platform::dialog::ask` with `Ask::Confirm` (`crates/brain-platform/src/dialog.rs:19-26`, `:56`), run on its own thread as the share and trim windows are (`daemon.rs:217-220`, `crates/brain/src/memory_trim.rs:398-418`).
- No model API call exists; `reqwest` (blocking, rustls) is used only for the usage report (`crates/brain/src/usage.rs:198-219`, `Cargo.toml:51`). No Keychain helper exists.
- `kept_from_ai` decides no-ai for notes only (`crates/brain-note/src/no_ai.rs:16`).

## How it works

### 1. Two stores, one door each

- **The screen store** stays the menu bar spec's: segments, pauses, never lists, settings. Its one door (the capture module and the `brain screen` commands) is unchanged. Its `clients`, `client_domains`, `client_contacts` tables move out, and `screen_text` and `screen_links` are dropped; nothing has shipped, so there is nothing to migrate.
- **The hours store,** `hours.db` in brain's data folder, owner-only like brain's other stores, holds the client directory and the spans. It holds client names, project names, signs, contacts and times: no screen text, title, URL or app name. The `hours` and `clients` agent tools and `brain hours` and `brain clients` open only this store.
- **Classifying happens inside the screen store's door.** The capture module reads the directory from the hours store, classifies each closed segment and writes only a span (start, end, client, project, source) to the hours store. So the one-door rule and the canary proof stand as written; the canary test also asserts the canary is not in `hours.db`.
- **One number.** `brain screen hours` and the menu's "Client hours this week" read the hours store; `Store::company_seconds` and `screen_segments.company_id` go. My call: two sums would disagree from the first day.
- **Deletes.** A screen delete of a span ("Delete last 15 minutes", "last hour", "today", `off --delete`) deletes the unlocked hour spans in that span too, since the person asked for that time to be gone. The 90 day expiry leaves hours alone: they hold no screen content. My call.

### 2. Capture: the port, at parity, with less kept

The gatherer is the port of PR #47, finished, not a new one, and at parity with the old capture (menu bar call 2) with two changes:

- **No text table.** Window text is read only when the model stage is on and the open block is undecided, held in memory for that block, and dropped when the block is classified or the daemon stops.
- **Catalogue:** the person's terminal multiplexer apps (Rex among them) are catalogued as `terminal`; the old catalogue left them as `other`.

What is captured does not change; the filter of section 4 applies on the way to a model, not at capture.

### 3. The client directory

In the hours store:

- `clients` (core-style company id, name, active, no-ai), `client_domains`, `client_contacts`, as the port defined them.
- `projects`: id, client id, name, active.
- `project_signs`: project id, kind (`repo` for a git remote URL or a path prefix, `url` for a host and path prefix, `word` for a word in a window title), value.

Filled once from the old capture's client list where there is one (menu bar call 4, at the switch), then kept with the `clients` agent tool (the normal path: the person tells Claude "Acme's repo is the acme-app folder") and `brain clients` (power users). Both may add clients, signs and contacts and may mark a client no-ai. Unmarking or removing a no-ai client asks the person in a window ("Let an AI model read screens about Acme when it sorts your hours?"), and only their yes acts. Contacts never go to a model.

### 4. Classifying: rules first

**Rule order, amended 7 December 10:12 (chief of staff, on the person's word):** the person works mostly through agent sessions whose folder and window title name no client, so the records those sessions keep lead and screen titles are the weak signal. The order becomes: (1) a decision line quoting the person in a room post at that minute ("<name> HH:MM: ..."), mapped to the room or lane it names; (2) the lane's room and brief naming a client, through the `client:` line the lane posts in its room when it starts (chief of staff, 10:36); (3) the repository or worktree of the session the person typed into (the repository rule below); (4) branch and PR names; (5) the web rule; (6) window title words. A typed turn is a human-origin turn that is not a session's first turn (a launch prompt) and not a watcher or agent message. Measured by hand on 09:00 to 10:00 that day: 32 typed turns, all into sessions whose folder named no client; room decision lines placed the hour (private note). Folded into the list below and the plan (H2.T3, H2.T3b).

Segments are cut into 5-minute wall-clock blocks and at 04:00. Each piece gets a client and maybe a project, or nothing, by the first rule that decides, with the signals at the piece's end:

- **Private or idle:** not counted.
- **Line:** a terminal or editor in front, and lines quoting the person ("<name> HH:MM", their name from brain's setup) at the newest stamped minute within the last 10 minutes, in any room: the client a line's words name (exactly one client name or project `word` sign), else the client its room's newest `client: <id>` post names. When lines relayed into several rooms disagree, this rule does not decide. Line text is held for the pass only.
- **Repository:** a terminal or editor in front, sessions switched on, and a session the person typed into within the last 10 minutes (newest typed exchange): the session's `cwd`, resolved to its git top level and remote, matched against `repo` signs. Worktrees resolve to their main repository. A typed turn has human origin, is not an agent's and is not the session's launch prompt. With sessions off, this rule does not decide.
- **Branch:** that typed exchange's branch against `branch` signs, longest prefix.
- **Web:** the page's host and path against `url` signs and client domains, longest match.
- **Title words:** the folded window title (lowercase, accents folded, `&` as and, punctuation as space) contains exactly one client's name or one project's `word` sign.
- **Otherwise undecided.**

Signals arrive late (a session is read once it has been quiet for 10 minutes, a quote is posted after the minute it cites), so each pass classifies again the segments of the last 24 hours. A piece's undecided seconds stay unassigned unless the model stage takes them (section 6). My call on 10 minutes: the person's prompts in a busy session are often minutes apart, and a longer window credits the last repository after they have moved on. Lane briefs, PR names, and a lane's room deciding without a line are not read (plan, Not Built).

The repository rule is spiked before it is built (slice 2): on fixtures shaped like real session records, check that person-typed turns are told apart from turns a hook, a room watcher, an SDK caller or another session wrote, since many sessions run that the person never typed into, and measure how often two repositories were typed into within the same 10 minutes.

### 5. The filter on the Mac

A block goes to a model only if every segment in it passes. A block with any of these is never sent, and its undecided time stays unassigned:

- a private or gated segment (secure input, a private window, a disabled app or domain);
- a password manager, a bank, payment or accounting app or site (additions to the catalogue's existing finance entries), a personal chat, a mail app or webmail, so no mail subject or body goes;
- a no-ai client matched by the old filter's rules (company, domain, name, a contact's name or email in the title, URL or text), ported with their tests;
- a folder the person names as private, matched on the cwd of the session the repository rule looked at and on window titles;
- an unreadable hours store or directory: every block is held, never sent on a partial list.

Text that does go is scrubbed by the port's secret, card, code, key and token scrubbing (strict for terminals and editors), then every contact name, email address and phone number in the directory is replaced by a placeholder. No-ai clients are left out of the directory sent.

### 6. The model stage

Off until slice 6 and the person's yes.

- **When:** after a block closes, if it holds at least 60 undecided active seconds and passed the filter. A block whose windows (app, title, host) are the same as the previous classified block's takes that block's answer without a call, so a call happens only on a window change. At most one call per block.
- **What goes:** client ids, client names and project names (no contacts, no no-ai clients); the block's segments as app name, scrubbed title, host and seconds; filtered text up to 6,000 characters. The answer is a client id or none, and a confidence.
- **What is kept:** the client id, the confidence, tokens in and out, cost. A confidence under 0.7 leaves the block unassigned. The request body is built in memory, sent, and dropped; no logging layer sees it.
- **How:** the Anthropic Messages API with the current Haiku model, over the `reqwest` client the usage report already uses. The API key is kept in the Keychain beside the store's key (the menu bar plan's S1b.T1 helper), put there with `brain hours key` (power users). No Claude Code or consumer login is ever used.
- **Cost:** at the Haiku 5.5 list price reported as US$0.10 per million input and US$0.50 per million output tokens (to be checked against Anthropic's price page in slice 6), a block of about 4,000 tokens costs under US$0.001; every 5-minute block of a 12-hour day sent would be about US$0.06. My call: a hard cap of US$1 a day, after which blocks stay unassigned and the cap is reported.
- **The question,** in one window, asked when the chief says go: "Let brain ask an AI model which client an unclear 5 minutes of work belongs to? It reads that window's text with private screens, bank pages, mail and personal details taken out, through Anthropic's API under business terms. Nothing it reads is kept." The yes is kept in the hours store, not in `config.toml`, and no command sets it.

### 7. Hours, review and accuracy

- **Spans:** `hour_spans` (start, end, client id, project id or none, source `rules | model | person | import`, the client first attributed, and a key: the segment uid, the block, or the import's own id). Writing a span with a key already there replaces it, so a rerun of the bridge, an import or a retried call never counts twice.
- **Overlaps:** a day's minutes per client are the union of that client's spans. Where spans of different clients overlap, an imported span wins its time over a screen span (it records a proven act, such as an approved edit), and a person's fix wins over both. So Done 6 holds: no minute counts twice.
- **Recompute:** when the directory changes, unlocked `rules` spans are classified again. `model`, `person` and `import` spans are never recomputed, and the client first attributed is never rewritten.
- **The week:** Monday 04:00 to Monday 04:00. At the daemon's first loop turn after 09:00 local on Monday it asks: "Your hours for last week are ready: <client> 12 h 30 min, ... Unassigned 2 h 10 min. Do they look right?" with the totals in the window. Yes locks the week. No says "Ask Claude to fix them", and the window comes back at 09:00 each day until the week is locked. A locked week changes only through the agent tool after the person's yes in a window to reopen it.
- **Fixing:** the agent tool `hours` reads a week (client names, minutes per day, unassigned stretches as start and end times with the kind of app, such as terminal or browser) and moves a time range to another client, a project, or out of the count. No title, URL or app name reaches the agent.
- **Accuracy:** for each locked week, minutes whose client differs from the client first attributed, over attributed minutes, and unassigned minutes over active minutes, by source. These are counts in `brain hours --week --json`.
- **Imported spans:** `brain hours import` takes spans (client id, start, end, source name, id) as JSON from another program.
- **For other programs:** `brain hours --json` prints per day and client: minutes, minutes by source, reviewed or not, and per day the model's calls, tokens and cost. Counts and client names only.

### 8. Turning it on

One window, after screen context is on: "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week." Off by default. My call: separate from screen context's own question, since a person can want screen history without hours. Turning hours on does not switch sessions on; when they are off, the window says terminal work is then placed only from the person's decisions in rooms.

## Slices

Each is one PR, tests first, synthetic fixtures only until a live run. Releases ask the chief. A new mechanism (the bridge reader, the model call path) gets a cold review before its PR is queued.

1. **Take over #47.** Rebase onto main, credit it in the PR, finish menu bar slice 1a with the changes above: no text table, client tables out, `company_seconds` out, the one-door rule and canary proof (with the hours store added to the canary check).
2. **Hours store, directory and rules.** `hours.db`, `projects`, `project_signs`, `brain clients`, the `clients` agent tool with the person-only loosening window, the rules on fake segments, fixture session records and room posts (the repository rule spiked first), `hour_spans` with keys and overlaps, `brain hours`.
3. **The bridge** (question 1). Every hour, a read-only open of the old capture's segment rows (never its text table), classified in memory by slice 2's rules into `hour_spans`, source `rules`, key the old segment's uid. Titles and URLs never leave memory. A missing, locked or unknown-schema file writes nothing that hour and shows as a gap in `brain hours`, never as zero. The bridge stops at the switch (slice 5): it covers time up to the switch, brain's capture covers time after. Its live run reads counts only.
4. **Review.** The weekly window, the `hours` agent tool, locking and reopening, accuracy counts, `brain hours import`.
5. **Capture on a Mac and the switch.** Menu bar slices 1b, 3 and 4 (Keychain, probe, permission, daemon thread, the menu, the switch from the old capture), with section 2's catalogue change, classification inside the capture module, and the hours question. A live run on the person's Mac reports counts only.
6. **The model stage** (question 2, decided). The API client, the Keychain key, the filter, the block and window-change rules, the cap, cost counts, the question. A fixture set of at least 50 synthetic blocks with known clients, including filtered blocks that must never be sent, checked with the model call faked; one real call on a synthetic block.

Menu bar slices 2 (the read guard), 5 (calls) and 6 (release) stay with the menu bar plan.

## What is left to the builder

The catalogue entries for finance apps and sites; the JSON of `brain hours`, which Done 2, the accuracy counts and other programs all read, so it is pinned by one test; the exact prompt and answer schema of the model call, which stores only the four kept fields; the agent tools' wording.
