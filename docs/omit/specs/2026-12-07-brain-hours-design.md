# brain hours: hours per client, logged from what is on screen

Status: designed, not built. 7 December 2026. Written against brain `origin/main` at `42a9a6d` and the screen port on `origin/menu-bar-1a-store` at `d554c30` (draft PR #47). The capture this builds on is specified in `docs/specs/2026-12-02-brain-menu-bar.md` on that branch ("the menu bar spec" below).

## Questions for the chief

1. Open question: **a bridge for the first weeks.** brain's own capture needs the port, the macOS probe and the menu before it may run (the menu bar spec: "No indicator, no capture"). The capture the port comes from is running today and keeps window metadata in its own store. Recommended: slice 3 below classifies hours from a read-only open of that store's segment rows (app, title, URL, times; never its text table) until brain's capture takes over, so hours are logged from the first day they are needed. Without it, hours start when slice 5 ships.
2. Open question: **who turns the model stage on.** Recommended: it ships off; once one reviewed week of metadata-only hours is under 80 percent right, the chief says go and the person is asked the model question (below). If the person may be asked from the first day instead, slice 6 moves up and the measured week compares both.

## Rulings this spec holds to

- **Hours only lifts the screen and AI ruling of 29 November, and only this far** (chief of staff, 7 December, on the person's ask that morning): a 5-minute block whose client the metadata cannot decide may go, filtered, to a small model through the API under commercial terms, never through a consumer login. Nothing from the block is kept after it is classified. Every other door to screen history stays shut as the menu bar spec built it: no search, no MCP tool, no hook, no reflex reads screen text.
- **Metadata first.** App, window title, browser domain, the repository the person is working in. A model sees text only where metadata cannot decide, and only after the filter on the Mac.
- **No screen text is kept beyond the block it classified** (chief of staff, 7 December: this applies to the ported capture too). This changes the menu bar spec: the port stores no text table, and history moved from the old capture comes across without its text.
- **Hours are never final without the person's review of the week.**
- **Off until the person says yes,** in one plain window.

## Vision

The numbers are the principles of `VISION.md`.

- Joins what the person already uses (1): hours come from the apps, repositories and sites they already work in, and from a client list they already keep. Nothing asks them to start a timer.
- Never in the way (2): classifying runs in the daemon between samples. Nothing waits on it, and a block the daemon could not classify stays unassigned for the review.
- No commands for the person (3): the normal path is one window to turn it on, one window a week to say the hours look right, and an agent tool to fix what does not. `brain hours` exists for power users, tests and other programs.
- Make it work first (4): metadata rules first, measured on a real week, before any model stage.
- Local first, and no-ai holds (5): spans and totals stay in brain's encrypted screen store. A model sees one filtered block at a time, over the API, on a separate yes. A client marked no-ai is counted like any other client, and no text that names it reaches a model.
- Consent comes first (6): capture and the model stage are each off until the person's yes. Nothing about another person is read for hours: contact names are used only to keep text out.
- Say only what a release does (8): designed, not built.

## Done means

1. With hours on, every active minute on the Mac lands in one of: a client (and a project when one matches), personal, or unassigned, per day from 04:00 local to 04:00 local.
2. `brain hours --week` and the agent tool give minutes per client per day, with how many minutes each source decided (rules, model, the person) and whether the week is reviewed. Nothing they print carries screen text, a title or a URL.
3. Once a week the daemon asks whether last week's hours look right. A yes locks the week. A no, or a fix through the agent tool, changes spans, never screen text.
4. Each reviewed week records how many attributed minutes the person changed, so accuracy is a count, not a guess.
5. With the model stage on, no block that holds a filtered screen reaches the model, the text sent is never written to disk or a log, and each day's calls, tokens and cost are counted.
6. Spans from another source (for example an approval service's edit times) merge with screen spans per client per day as a union, so time counted by both counts once.

## Not goals

- Claude's working time as hours. A session busy in a client's repository while the person is elsewhere is not their time. The earlier terminals and Claude time design (27 October) stays parked.
- Invoices, rates, rounding and alarms on money. brain gives minutes; whatever holds the prices turns minutes into money and colours.
- A screen search, or any other reader of screen text.
- Meetings off the Mac. A call recorded on a phone is its own record.

## Anti-goals

- A config key, flag or command that sends screen text to a model. The model stage is switched on only by the person's yes in a window, kept in the encrypted store.
- A model call through a consumer login.
- Text written anywhere on the way to the model: no temp file, no log line, no request dump.
- Hours that silently fill unassigned time with a guess.

## Today

**The port (draft PR #47, idle since 2 December, no owner).** `crates/brain-screen` holds the store, the capture loop, gates and scrubbing ported from the old capture.

- **Store:** SQLCipher, opened with `brain_index::db::open_keyed` (`crates/brain-screen/src/store.rs:44-54`). The key is a parameter; nothing makes it yet, the Keychain work is task S1b.T1 of the menu bar plan (`docs/plans/2026-12-02-brain-menu-bar.md:199`).
- **Tables** (`crates/brain-screen/migrations/0001_screen.sql`): `screen_segments` (bundle id, title, url, start, end, `company_id`, private; `:3-14`), `screen_text` and `screen_links` (`:15-30`), pauses, settings, purges, `never`, `diary_opt_ins`, `clients` (`company_id`, name, active, `no_ai`; `:60-65`), `client_domains`, `client_contacts`, `changes`. No code reads or writes the client tables yet.
- **Capture:** one sample every 10 s, a segment ends on any change of app, scrubbed title, scrubbed URL or private flag, on 30 s without a sample, on 120 s idle, on pause, lock or no front app (`crates/brain-screen/src/capture.rs:15-17`, `:145-159`, `:276-281`). A gated reading (secure input, a disabled app, a private window, a browser with no readable URL or an off domain) opens a private segment with no title or URL (`capture.rs:53-60`, `:177-204`).
- **Attribution:** browser host to company id, longest domain wins (`capture.rs:29-42`). `Store::company_seconds(from, to)` sums seconds per company (`store.rs:270-280`).
- **Not there:** a macOS probe (only `FakeProbe` implements `Probe`, `crates/brain-platform/src/screen/probe.rs:61`), the Keychain key, the daemon thread, anything that reads a terminal's directory or a repository.

**brain on main.**

- The daemon runs every job from one loop with an `Instant` per job (`crates/brain/src/daemon.rs:558`, intervals `:45-59`).
- It reads Claude Code sessions every 60 s into its own store (`daemon.rs:720-721`, `crates/brain/src/sessions/mod.rs:1-3`). Each exchange keeps its `cwd`, `branch` and time (`crates/brain-index/migrations/sessions/0001_sessions.sql:6-17`), and turns the person typed are told apart from untyped and peer turns (`crates/brain/src/sessions/parse.rs:234-246`).
- One yes or no window: `brain_platform::dialog::ask` with `Ask::Confirm` (`crates/brain-platform/src/dialog.rs:19-26`, `:56`), run on its own thread as the share and trim windows are (`daemon.rs:217-220`, `crates/brain/src/memory_trim.rs:398-418`).
- No model API call exists anywhere; `reqwest` (blocking, rustls) is used only for the usage report (`crates/brain/src/usage.rs:198-219`, `Cargo.toml:51`). No Keychain helper exists.
- `kept_from_ai` decides no-ai for notes only (`crates/brain-note/src/no_ai.rs:16`). The client no-ai marks live in the port's `clients.no_ai`.

## How it works

### 1. Capture: the port, with less kept

The gatherer is the port of PR #47, finished, not a new one. Three changes to it:

- **No text table.** Window text is read only when the model stage is on and the current block is undecided (below), held in memory for that block, and dropped when the block is classified or the daemon stops. `screen_text` and `screen_links` are removed from the migration before it ships; nothing has shipped, so there is no data to move. My call: it is the smallest store that meets the ruling, and the menu bar spec gave text no reader on day one.
- **One more signal: the repository.** When a terminal or an editor is in front, the segment carries the repository the person is working in (below). The catalogue marks the person's terminal apps as `terminal`, including multiplexer apps the old catalogue left as `other`.
- **More kept out** (the filter, section 4) applies at capture: a segment that matches it is private, with no title and no URL, as a gated reading is today.

### 2. The client directory

The port's `clients`, `client_domains` and `client_contacts` tables, plus:

- `projects`: id, client id, name, active.
- `project_signs`: project id, kind (`repo` for a git remote URL or a path prefix, `url` for a host and path prefix, `word` for a word in a window title), value.

Filled once from the old capture's client list where there is one (menu bar spec, call 4), then kept with `brain clients` (power users) and the agent tool `clients` (the normal path: the person tells Claude "Acme's repo is the acme-app folder"). Contacts stay in the directory only to keep text out (section 4); they never go to a model.

### 3. Classifying: rules first

Each closed segment gets a client, a project or nothing, by the first rule that decides:

1. **Private or idle:** not counted. A gated segment is personal time.
2. **Repository:** a terminal or editor in front, and a session the person typed into within the last 10 minutes (the sessions store: person-typed exchanges, newest `at`): the session's `cwd`, resolved to its git top level and remote, matched against `repo` signs. An editor's document path (Accessibility `AXDocument`) resolves the same way. Worktrees resolve to their main repository.
3. **Web:** the page's host and path against `url` signs and client domains, longest match.
4. **Title words:** the folded window title (the old no-ai filter's folding: lowercase, accents, `&` as and, punctuation as space) contains exactly one client's name or one project's `word` sign.
5. **Otherwise undecided.**

Segments are cut into 5-minute wall-clock blocks. A block's undecided seconds stay unassigned unless the model stage takes them (section 5). My call on 10 minutes for rule 2: the person's prompts in a busy session are often minutes apart, and a longer window credits the last repository after they have moved on.

Rule 2 is a spike before it is built (slice 2): on fixtures of real session records' shapes, check that person-typed turns are told apart from turns a hook, a room watcher or another session wrote, since lanes run many sessions the person never typed into.

### 4. The filter on the Mac

Before anything reaches a model, and at capture for the first group:

- **Never captured** (private segment, no title, no URL, no text): secure input; password managers; banks, payment and accounting apps and sites (a held list in the catalogue, with the person's own additions through "Don't record"); personal chats; private browser windows; folders the person names as private, matched on a terminal's directory, an editor's document path and a file manager's window.
- **Counted, but no text to a model:** mail apps and webmail (the client can still be decided from metadata); any block in which a no-ai client is matched by the old filter's rules (company, domain, name, a contact's name or email in the title, URL or text), ported with their tests. Missing or unreadable no-ai marks hold every block, as `NotSynced` did.
- **Scrubbed from text that does go:** the port's secret, card, code, key and token scrubbing (strict for terminals and editors), then every contact name, email address and phone number in the directory replaced by a placeholder.

### 5. The model stage

Off until slice 6 and the person's yes.

- **When:** a 5-minute block is sent only if it holds at least 60 undecided active seconds, at least one window change, and passed the filter. At most one call per block, after the block closes.
- **What goes:** the directory's client ids, client names and project names (no contacts, no no-ai clients' details beyond id and name); the block's segments as app name, scrubbed title, host and seconds; filtered text up to 6,000 characters. The answer is a client id or none, and a confidence.
- **What is kept:** the client id, the confidence, tokens in and out, cost. A confidence under 0.7 leaves the block unassigned. The request body is built in memory, sent, and dropped; no logging layer sees it.
- **How:** the Anthropic Messages API with the current Haiku model, over the `reqwest` client the usage report already uses. The API key lives in the Keychain beside the store's key (the menu bar plan's S1b.T1 helper), put there with `brain hours key` (power users). No Claude Code or consumer login is ever used.
- **Cost:** at US$0.10 per million input and US$0.50 per million output tokens (Haiku 5.5's list price, to be checked against Anthropic's price page in slice 6), a block of about 4,000 tokens costs under US$0.001; every 5-minute block of a 12-hour day sent would be about US$0.06. My call: a hard cap of US$1 a day, after which blocks stay unassigned and the cap is reported.
- **The question,** in one window, asked when the chief says go: "Let brain ask an AI model which client an unclear 5 minutes of work belongs to? It reads the text of that window with private screens, bank pages and personal details taken out, through Anthropic's API under business terms. Nothing it reads is kept." Yes is stored in the encrypted store, not in `config.toml`.

### 6. Hours, review and accuracy

- **Spans:** `hour_spans` (start, end, client id, project id or none, source `rules | model | person | import`, block). A day's totals are the union of its spans per client.
- **The week:** Monday 04:00 to Monday 04:00. On Monday at the first sample after 09:00 the daemon asks: "Your hours for last week are ready: <client> 12 h 30 min, ... Unassigned 2 h 10 min. Do they look right?" with the totals in the window. Yes locks the week. No says "Ask Claude to fix them" and leaves it open. A locked week changes only through the agent tool with the person's word that it is reopened.
- **Fixing:** the agent tool `hours` reads a week (client names, minutes per day, unassigned stretches as times and app names, never titles or text) and moves a time range to another client, a project or personal. App names reach the agent here; titles and text never do. My call: an app name and a time are what a person needs to remember an unassigned stretch.
- **Accuracy:** for each locked week, minutes the person moved to another client over minutes that were attributed, and unassigned minutes over active minutes, by source. These are counts in `brain hours --week --json`.
- **Imported spans:** `brain hours import` takes spans (client id, start, end, source name) as JSON from another program. A day's total stays a union, so an edit span inside screen time adds nothing and one outside it adds its length.
- **For other programs:** `brain hours --json` prints per day and client: minutes, minutes by source, reviewed or not, and per day the model's calls, tokens and cost. Counts and client names only.

### 7. Turning it on

One window, after screen context is on: "Let brain keep track of which client you are working on, from the apps and sites in front of you, so your hours fill in themselves? You check them once a week." Off by default. My call: separate from screen context's own question, since a person can want screen history without hours.

## Slices

Each is one PR, tests first, synthetic fixtures only until slice 5's live run. Releases ask the chief.

1. **Take over #47.** Rebase it onto main, credit it in the PR, finish slice 1a of the menu bar plan without the text table: store, commands, the one-door rule and the canary proof.
2. **Directory and rules.** `projects`, `project_signs`, `brain clients`, the `clients` agent tool; the four rules on fake segments and fixture session records; the rule 2 spike first; `hour_spans`, `brain hours`, the union.
3. **The bridge** (question 1). A read-only open of the old capture's segment rows, classified by slice 2's rules into `hour_spans` with source `rules`, every hour. Never its text table.
4. **Review.** The weekly window, the `hours` agent tool, locking, accuracy counts, `brain hours import`.
5. **Capture on a Mac.** The menu bar plan's slice 1b (Keychain, probe, permission, daemon thread), the menu (its slice 3), the filter of section 4 and the repository signal, then the hours question. A live run on the person's Mac reports counts only.
6. **The model stage** (question 2). The API client, the Keychain key, the filter to text, the block rule, the cap, cost counts, the question. A fixture set of at least 50 synthetic blocks with known clients, including filtered ones that must never be sent, checked with the model call faked; one real call on a synthetic block.

A new mechanism (the model call path, the bridge reader) gets a cold review before its PR is queued.

## What is left to the builder

The catalogue entries for bank and payment apps and sites; the JSON of `brain hours`; how `hour_spans` are recomputed when the directory changes (my call: recompute unlocked weeks only); the exact prompt and answer schema of the model call; the agent tool's wording.
