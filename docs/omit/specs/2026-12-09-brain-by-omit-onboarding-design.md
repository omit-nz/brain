# brain by omit: onboarding a client remotely, with their calls and video messages coming in

Status: designed, not built. 9 December 2026: the whole onboarding added, then widened the same day from one client to a remote onboarding for every client. Written against brain `origin/main` `d298a509`, the call transcripts spec (omit's private repository, walked 9 Dec, at `26c83a934`) and the sources spec (branch `worktree-brain-sources-spec`, approved 7 Dec, not built). Two cold reviews folded. This repository is public: client names, addresses, the call app's code references, contract wording and prices are in a private note. "Client one" is the first client onboarded; "a coach" is what client one does for a living, and the call and video sections use their case.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **How omit comes in.** Recommended: omit never connects to the client's computer. The client shares their screen on a call and drives; the work is done by the client's own AI, under the client's own account, on their own computer, through one onboarding skill that fans out read-only agents and then writes notes with the client's yes. omit's person reads the screen and talks. So omit can reach only what the client shows, the client ends it by stopping the share, and the record of every step is the session file on the client's own computer. The other ways (macOS Screen Sharing, SSH, an agent session omit drives) each reach the client's whole account, and are compared in "The visit" below.
2. **May a client's AI read their calls?** The walked transcripts spec writes every call note, from every source, to the held folder that no model and no search reads ("Held stays held"). For a coach whose guests agreed to a write up "with AI" and who wants to ask their AI about their calls, that defeats the point. Recommended: when a source is added, its declaration says whether its calls may be read; brain writes that source's call notes to `<vault>/meetings` when yes and to the held folder when no, and to the held folder whenever any person on the call has an `ai` decline. Default no. omit's own call source stays no, so nothing of omit's own client calls moves. This bends two approved rules, not one: the transcripts spec's "Held stays held", and the sources spec's client data rule (Ruling 4), which drops a personal source's words at arrival and leaves a model reading a personal source's text under the client's own terms to later work. A yes here is that later work for call records only: the call page source is declared personal, and a readable one keeps its call words in `<vault>/meetings` all the same. So the sources spec gains this amendment, and the two are walked together. The other way keeps every call held and a client's calls reach their AI only when they open a note by hand.
3. **How long the call app keeps a client's call text.** Recommended: until the client's brain has taken it, then deleted from the live table; D1's point in time restore still holds it for 30 days after that, and omit never restores a client's calls. A call not taken in 90 days is deleted and the client's brain is told a call on that date was not delivered. omit's own calls keep the 9 Dec ruling (kept until deleted). So the terms can say: omit keeps a client's call text only until it reaches the client's computer, and its database backups age out within 30 days. The other way, keeping a client's calls as omit keeps its own, means omit holds a coach's client calls, which are health information.

**My calls, to check:**

- **The order a client's tools come in is the client's own ranking**, asked in the intake: the tool that costs them the most time first. For client one that is their check-in form's answers, then their nutrition tracker's exports, then mail and calendar (the private note names each tool). The other way is the order omit finds easiest, which puts mail first.
- **Loom runs on brain's ordinary source clock.** Loom has no event to wait for. The video source runs every 15 minutes, as a program with no model and no tokens, and asks Loom only for videos newer than its cursor. That is the sources contract as approved; the rule against watchers that burn tokens while nothing happens is kept, since this one burns none. The other way is to read a video only when its link is seen going out in a source brain already reads (mail or messages). That is a true event, but no such source is built yet, and it misses a video sent any other way.
- **The visit needs Claude Code.** Fanning out agents needs it; Claude Desktop alone cannot. A client on Desktop only gets Claude Code added in the pre-visit, under the same Claude plan.
- **The onboarding skill ships in the omit plugin**, since onboarding is omit's service, and uses only brain's agent tools and commands. How the plugin reaches a client is the plugin distribution work.
- **Upkeep notes are written in the client's own session, on the month call,** so omit's computers never hold them. Upkeep omit does between calls runs under its own Claude config folder that omit's brain does not read, with `brain transcripts skip` on it as a second fence (the same rule as omit's other brain clients).
- **The visit is left out of the client's past sessions.** The skill runs the visit from its own folder and has brain skip that folder before the first reader starts, so the sets the client dropped and the readers' reports never come back in a search. Claude Code's session file for the visit stays on the client's computer as the record, and the visit note is what brain searches.
- **Distilled notes keep their source's date.** brain's `capture` stamps today (`crates/brain/src/capture.rs:72`), which would let a year old fact from mail outrank a newer note. `capture` gains an optional past date, the date of the newest item a note rests on, refused when it is in the future; brain's own rule that a source's time is kept, never redated, then holds for distilled notes too.
- **The readers and the safety of the visit rest on the skill's text and the client watching, not on permission prompts.** Readers are agents the plugin defines with reading tools only. The main session has whatever the client's Claude Code allows; the skill tells it to send nothing and asks the client, at its start, to keep permission prompts on. It cannot enforce that, and says so.

## Vision

From the requests of 9 December (their words are in the private note): brain is part of the client's offer. omit onboards each client remotely: what it needs is asked up front, the client connects their own tools before omit arrives, omit comes in, reads widely and turns it into notes in the client's brain, and leaves a set up the client keeps tweaking while omit keeps improving it. Context pieces such as omit's call page must be easy to put under a client's own name and web address, so every call the client has with their own clients lands in the client's brain with no step from anyone. Client one gives feedback in recorded videos, so those must come in too. Client one is the first; nothing here is theirs alone.

The numbers are the principles of `VISION.md`.

- **Joins what they already use (1).** The client keeps their tools and their clients. brain reads what those tools already hold, and copies in the notes of an earlier brain (learning-loop). The call page is the one new thing, and it carries their name.
- **Never in the way (2).** No step before or after a call or a video, for the client or their guests, beyond one consent screen for a guest. The visit is one call.
- **No commands for the person (3).** The client types no command: they talk to their AI, and say yes in brain's windows and in each tool's own sign-in page. Bent where brain has no agent tool or window yet: the client's AI runs the learning-loop import, each source's sign-in, and brain's commands for past sessions, usage, gaps and misses as commands, on the client's computer, with the client watching. An agent tool for the import and a window that stores a source's credential are the gaps to close.
- **Local first (5).** Everything the visit reads is read on the client's computer by the client's own AI, and lands there. omit connects to nothing and holds no password, token or copy. omit holds call text only until the client's brain has it (question 3). Nothing reaches a model except the client's own AI, under their own account, and only for sources the client said yes to (question 2).
- **Consent first (6).** Each source is added by the client's yes in brain's window. A call is written up only after every guest says yes, and one no keeps nothing. One rule everywhere, the strictest, so it holds where every party must agree and nothing branches by country.
- **Recall (7).** What the visit distils, and the calls and videos the client's AI may read, become notes in search; the search test set gains a case for each kind.
- **Say only what a release does (8).** Designed, not built.
- **Model agnostic (9).** Transcripts come from the call platform and the video tool, never a model of omit's. The visit uses the client's own AI.

## What is true today

- **brain on a computer.** `brain.pkg` installs for one user on an Apple silicon Mac with no admin password, and Installer refuses any other Mac (`pkg/distribution.xml:6`); `brain setup` or `/brain:setup` in Claude Code makes a notes folder and starts the daemon at login (`crates/brain/src/setup.rs:68`, `crates/brain-platform/src/service.rs:41-86`). Linux has an install script and no login start. Windows has a release archive and no installer, login start or AI connection (`scripts/install.sh:10,17-21`, `docs/features.md:24`). Claude Desktop's bundle is macOS only (`mcpb/manifest.json:24-26`).
- **A notes folder.** brain makes `~/brain` when the person has none, and refuses a folder of notes it did not make (`setup.rs:419-441,490-530`).
- **Coming from learning-loop.** `brain import learning-loop` copies a learning-loop vault and the AI tool's auto-memory into brain's folder. It only reads the source, keeps notes private unless declared otherwise or shared under learning-loop's own visibility rules, and keeps a ledger so a second import updates only what changed and never overwrites an edited copy (`crates/brain/src/import/mod.rs:1-5`, `docs/commands.md:22`). Its normal path is that command; no window or agent tool offers it.
- **Past sessions.** brain reads the person's own Claude Code sessions into a store on their computer, what the person and Claude said and not a tool's input or output, for 90 days by default; what a session's agents said is left out unless asked for; `brain transcripts skip` leaves a project folder out (`docs/sessions.md:5-7`).
- **What omit sees.** brain sends omit a daily usage report of counts only, which carries no identity: "omit sees how many people were active, never who". Gaps and misses (`report_miss`) stay in `activity.db` on the person's computer and no report reads them (`docs/usage.md:1-25`). So omit cannot see one client's use, only everyone's.
- **No way in.** brain opens no port and has no listener; it makes only outbound calls (usage, updates, its embedding model). Sharing a folder today means only that the local `search_company` tool answers from it; nothing sends a shared note anywhere (`crates/brain/src/mcp.rs:909-920`, `docs/visibility.md:53`). Sync through a relay that holds only ciphertext is planned (`docs/planned.md:8`).
- **Calls.** `brain meet` records a call on the Mac and holds its note back from the readable `<vault>/meetings` on `--no-ai`, on `[meetings] ai` off, or on a yes to "is anyone on this call a client" (`crates/brain/src/meetings.rs:30,41-58`). It runs on macOS 26, Apple silicon, from a checkout only (`scripts/install-meet.sh:3`).
- **Sources.** Designed and approved, not built. A program brain runs on a clock prints one JSON line per record and ends with a cursor; the program holds its own credentials in the Keychain; the agent tool `source_add` opens a window that shows its command and asks yes or no; a source may be declared as carrying a client's personal information, and then brain drops its titles, gists and links on arrival; brain opens no port and makes no call of its own (sources spec, Rulings 1 and 4, and its not goals). The transcripts spec adds a `call` field (`on`, `title`, `minutes`, `with`, `consent`, `caveat`, `lines`) that brain writes, once per record and never over an edit, as a note in the held folder.
- **Consent in brain.** Declines are kept per person and scope, `record` and `ai` (`crates/brain-index/src/people/consent.rs:47-144`). The transcripts spec applies `record` declines to call notes; nothing applies `ai` declines yet.
- **omit's call app.** One Worker on Cloudflare RealtimeKit at omit's own address, with no brand, owner or tenant: one host id, copy naming one person, omit's colours, mark and fonts in a static stylesheet and in RealtimeKit presets, hosts checked against omit's own systems, and a room made by the first knock or host visit on any well formed id. The transcripts spec turns on transcription, copies each call's text into a `calls` table by a cron every 15 minutes, serves it at `/source` behind one token, which it calls right only while there is one host ("a second host needs rooms to have an owner first"), and gives the host a "Don't keep this call" button after which omit never copies or reads that call's transcript. Code references are in the private note.
- **Client addresses.** omit already serves two of client one's addresses through Cloudflare for SaaS: the client's DNS points the name at omit's fallback origin, and a Worker route on that hostname picks the Worker. It was done by hand.
- **Cloudflare D1** keeps point in time restore (Time Travel) for 30 days on every database; it cannot be turned off.
- **Loom.** No open API and no webhooks ("Loom does not offer an open API at this time", Atlassian support). Transcripts exist on every plan; caption files download on Business plans and up. Atlassian's Loom tools (`read_loom`) fetch video lists, metadata and transcripts for a workspace linked to an Atlassian Cloud site, under the person's own sign-in.
- **The offer.** A client of brain by omit gets brain installed and kept up by omit, seeded with omit's practice notes, and notes omit writes about their business, with omit keeping no copy of them (the private note holds the terms). The omit process plugin comes with it, under the plugin distribution work.

## Done means

1. A client on an Apple silicon Mac goes from omit's invite to their AI answering from their old notes and from what the visit read, through one pre-visit with their own AI and one visit with omit, typing no command.
2. Through the whole onboarding, omit holds none of the client's passwords or tokens, makes no connection to the client's computer, and keeps no copy of what the visit read: no file, no session, no call transcript, no screen recording on omit's side.
3. Every step the visit took is in a session file on the client's computer and in a visit note in their vault saying what was read, how much, and what was written.
4. The client can name, from a note in their own brain, every tool connected, how to add or stop one by asking their AI, and what omit sees.
5. Each month omit improves the client's set up from the client's own words and the misses their AI shows them on a call, never from note text it took.
6. The client's guests join calls at the client's own web address and see the client's name, colours, mark and consent words; omit appears only where the legal register says a processor must be named.
7. A call there ends, and within the call app's 15 minute copy and one source run after its transcript is ready, a call note is on the client's computer, with no step from anyone; where the client said their AI may read calls, their AI finds it.
8. A guest's no, or the client pressing "Don't keep this call", keeps nothing of that call anywhere omit runs.
9. Once the client's brain has asked past a call, the call app's live table holds none of its words, and no backup older than 30 days does. A call printed and never asked past (the source removed, the Mac retired) is gone at 90 days.
10. A video the client records in Loom becomes a note within one source run of its transcript existing.
11. The search test set has a distilled note case, a call case and a video case, all answered.
12. A second client's onboarding needs no code change: the same skill and intake, a brand row and one script for the call page. A test runs two brands side by side and neither sees the other's rooms, calls or hosts.

## Non-goals

- The coaching AI client one asked about. It is the knowledge service (`2026-12-06-knowledge-service-design.md`): the client publishes a folder and their app answers from it. Once videos and calls are notes, they can be part of that folder. Its own walk.
- Windows and Intel Macs. They wait for those release targets.
- Pointing brain at notes the client keeps elsewhere in place. learning-loop notes are copied in by the import; the visit distils other notes into new ones; reading a notes folder where it is waits for brain's later release that does.
- Delivering the omit process plugin and its licence. That is the plugin distribution work; the pre-visit only uses it.
- A standing way for omit into a client's computer, or a remote session omit drives.
- Recording or keeping video or audio, or a Loom replacement. Only words are kept.
- Summaries, action items or notes written by a model on omit's side.
- Anything the client's own clients install or sign in to.

## Anti-goals

- omit asking for, being sent, or seeing typed a client's password, token or recovery code.
- An export of a client's data mailed or uploaded to omit "to set up from".
- A fork of the call app, a branch in code, or a file per client. A client is an intake, a row of settings and their own computer.
- omit reading a client's call text, or holding it after the client has it.
- Pulling a tool's private web pages to get its data. Only the tool's published way in.
- A promise in the client's terms that the tooling does not keep.

## Words

| Word | Means |
|---|---|
| client | the person whose brain it is; a coach, for client one |
| guest | someone on a call with the client, usually one of the client's own clients |
| intake | what omit asks before the visit, answered by the client to their own AI |
| pre-visit | the client's own session, before omit arrives: install, intake, connect |
| visit | omit's one call with the client, on which the client's AI reads and distils |
| reader | one of the visit's agents: it reads one thing, read only, and reports |
| brand | one client's settings in the call app: name, address, hosts, colours, mark, consent words, privacy link |
| call page | the call app as one brand shows it, at that brand's address |
| video | a recorded message the client makes in their video tool |

## The onboarding

```
invite mail -> pre-visit (client + their AI): install, intake, connect, ready note
            -> visit (call, client shares and drives): readers fan out, client says yes to notes
            -> hand-off note, day 7 check
            -> month call: misses on their screen, upkeep notes in their session, next source
```

### Invite

omit's mail says what brain by omit is, that it needs a Mac with Apple silicon (Apple menu, About This Mac, "Chip: Apple M..."), and gives three links: Claude Code (part of every Claude plan, for a client who has only Claude Desktop), `brain.pkg`, and the omit plugin's install, as the plugin distribution work provides it. It asks for no password and no data. It ends: once all three are in, open Claude Code and say "set brain up", then "get brain ready for omit". The first runs brain's own set up through its plugin's setup skill and `setup` agent tool, which makes the notes folder, starts brain at login and connects it to Claude Code (and to Claude Desktop where the client has it). Whether the plugin's install needs a typed line is the plugin distribution work's to settle; Done 1 holds only if it does not.

On an Intel Mac Installer refuses `brain.pkg`; the client says so in a reply and waits for that target.

### Pre-visit: the client and their AI, before omit arrives

The onboarding skill's first half. The client's AI:

1. **Checks the computer**: Apple silicon, macOS version, brain running and connected, the plugin in. Anything missing is fixed here, with the client, before the intake.
2. **Asks the intake** (below), one question at a time, and writes the answers as a note in the client's vault, `brain by omit set up`, which is the one place they live.
3. **Connects what can be connected, by the client.** For each tool on the intake, in the client's order: where the client's AI tool has a connector for it (mail, calendar, files), the client signs in to it in that tool's own settings; where a brain source exists for it, the client's AI runs its sign-in, the client approves read access on the tool's own page, the token goes to the Keychain, and `source_add` opens brain's window and the client says yes; where neither exists, the client saves the tool's own export into one folder the skill names. A tool that holds the client's own clients' personal information is declared so at its yes (the sources contract's client data). Nothing typed into the session is a password: the skill refuses one and says where it goes instead.
4. **Writes the ready note** into the set up note: what is connected and how, what waits for the visit.
5. **Shows what omit needs to see** as a short list the client sends omit in their usual way: chip, AI tool and plan, which tools are connected (by kind, not account), the client's order, a time for the visit, and for a call page the brand details. Nothing from inside a tool.

Today, with no source built, step 3 is connectors and export folders only; brain sources join it as each one ships.

### The intake

Asked by the client's AI, answered by the client, kept in their vault:

- Their computer, which the skill reads itself.
- Their AI tool (Claude Code, Claude Desktop, both) and Claude plan, since the visit spends that plan.
- Where their notes are now: learning-loop, another folder or app, or nowhere.
- The tools they use day to day, ranked by the time each costs them; for each, what is in it and whether it holds their own clients' personal information.
- Their mail and calendar.
- Anyone whose information must reach no AI: a client of theirs, a person, a folder. Inside brain each becomes an `ai` decline or a `no_ai` source. brain's rules do not reach the visit's readers, which read through the client's AI tool straight into its model, so the skill keeps such a person out by not reading what holds them: a mail label, folder or export the client names is skipped, and a tool that cannot be narrowed that way is not read on the visit and waits for a source declared `no_ai`.
- For a call page: the business name, the address they want it at, their colours and mark (or omit's brand pack for them), who runs their DNS, and their privacy notice.
- For video messages: their video tool, its plan, and where the links go.

### The visit: how omit comes in

About an hour, on a call. The client shares their screen and drives. omit's person talks and reads the screen; they type nothing and connect to nothing. On the client's computer the client's AI runs the onboarding skill's second half under the client's own account.

What omit's side does for the visit: it runs on omit's call page, which writes nothing up until the transcripts spec ships; after that, with "Don't keep this call" pressed, so omit never copies its transcript (Cloudflare's own copy expires in 7 days, as for any call). Anything on omit's side that records its own screen or calls is paused for the hour.

**The options, and what each reaches.**

| Way in | What omit can reach | How the client sees it and ends it | Audit trail | Verdict |
|---|---|---|---|---|
| Client shares and drives; their own AI does the work | what the client shows; omit types nothing | it is their own screen; stop sharing, or close the session | the session file on their computer, the visit note, brain's past sessions | **recommended** |
| macOS Screen Sharing with control | the whole login: every open app, signed-in browser, files, every Keychain prompt a click answers | a menu bar icon; disconnect | a connection line in the system log | no: reaches everything, records nothing useful |
| SSH (Remote Login) | every file and command of the account, unseen; needs an admin to turn it on, a reachable port or tunnel, and a key left behind | nothing on screen; turn Remote Login off, remove the key | an auth log line per login | no |
| An agent session omit drives (omit's Claude, or a remote control of the client's) | whatever that session can run; under omit's account the transcript lands on omit's side, under the client's omit needs their sign-in | depends on the tool; often nothing on screen | the driving side's transcript, on omit's side | no: breaks either no-copy or no-credentials |
| brain's own sharing | today, nothing: a shared folder answers only local search; the relay is planned | the share window; `share off` at once | none needed | not a way in; later, a folder the client shares over the relay could feed omit's upkeep |
| The client exports and sends omit the files | everything exported, kept by omit | nothing after sending | omit's mail | no: the anti-goal |

**Threat model of the recommended way.** omit's person sees what is on the screen for an hour and keeps none of it. The client's AI can read whatever the client's account can, which is no more than the client's AI could on any day; the skill narrows it. omit's code reaches the client's computer only as the skill's text, delivered and updated by the plugin, and its readers have reading tools only. The main session has what the client's Claude Code allows, which may include a shell and their mail; the skill tells it to send nothing, and permission prompts are a second check only while the client keeps them on (a call above). So a skill that misbehaved could read widely, and with prompts off could send; what stands against that is the skill's review and the client watching the screen. A change to the onboarding skill is a protected change to the omit plugin, held to the plugin's own review.

**Fan out.** The skill starts one reader per thing on the intake, in the client's order, at most four at a time: the old notes folder, each export folder, each connector (mail by the last 12 months, calendar by the last 3, a files folder the client names). A reader has only reading tools and brain's search, writes no file, and returns its report to the visit's session; it reports what the client's business does and how: its offers, its clients by kind, its routines, decisions it finds, who is who among the client's colleagues and suppliers, and where each fact came from. It leaves out the client's own clients' personal information: names, health details and messages of the people the client serves stay in their tools, and reach brain only through a source declared as client data, never through a distilled note.

**Distil.** The client's AI merges the readers' reports, checks each fact against what brain already holds, and proposes notes in sets of at most ten, each with where it came from. The client says yes, edits, or drops each set; only a yes writes a note, through brain's own capture, dated by the newest item it rests on (a call above). A dropped set is in no note and, since the visit's folder is skipped, in no past session brain searches. The learning-loop import runs here when the intake names one: the client's AI runs it, the client asks two things they know are in their old notes, both answers name a copied note, and only then is learning-loop's plugin turned off and its watcher stopped, so two systems never inject context into the same session. The old vault stays where it was, untouched, as the way back.

**The record.** The skill writes a visit note: the date, each reader, what it read (the tool, the span, how many items), what it was told to leave out, and the notes written. Claude Code's own session file holds every step on the client's computer, where the client can open it; brain does not read it.

**The end.** The client stops sharing and the call ends. omit holds nothing: no access to end, no key to revoke.

### Hand-off

The set up note gains a "your brain" part, written by the skill: what is connected and from where, what was copied and distilled, what was left out and why, how to add or stop a tool by asking their AI, what omit sees (a count with no identity), and how to end omit's part (stop the usage report by asking their AI; the plugin comes out at the agreement's end, as its terms say). The client then asks their AI about something they know, and brain's tutorial runs on their own notes.

**Day 7**, a short call: their AI answers from old and distilled notes and names the note it used; anything wrong is corrected there, in their session.

### The month call: omit keeps improving it

omit cannot see one client's use, so it asks. On the month call the client's AI lists, on their screen, the misses it reported that month and the gaps nobody's note answered. omit's person writes each one that brain or the skill could fix as a general case in omit's own words, with none of the client's text, for brain's search test set or the skill. Upkeep notes the offer promises are written there too, from the client's answers, in the client's own session. Together they pick the next tool to connect. omit's improvements reach the client as plugin and brain updates.

### Client one

Client one is on a Mac and uses learning-loop; whether the Mac has Apple silicon is the invite's check. Their intake facts not yet known (AI tool, Loom plan and Atlassian link, where video links go, mail and calendar) are held in the private note for omit's next mail. The call page and video sections below are their second step, after the call page and sources ship.

## The call page: one app, many brands

### Brands are rows

A `brands` table: `id`, `name` (the business), `hostname`, the five step colour ramp the presets and stylesheet already use, `mark` (SVG, at most 64 KB), a font from those the app ships, `privacy_url`, `consent` (the written up consent screen's words, as the legal register approved them for this brand), `consent_plain` (the screen for a room that is not written up, which only omit's own rooms from before the transcripts spec have; empty on a client brand), `keep` (`until_taken` or `until_deleted`, question 3), and the hash of its source token. A brand with no token writes nothing up, as an unset token does today; setting it is that brand's release.

omit's own call page is the first row, holding today's walked words, colours and mark, so it shows the same bytes before and after. Nothing in code names omit: the mark, colours, page titles, host name, meeting title and copy all come from the row the request's hostname finds. The stylesheet's colour block becomes a small stylesheet served per brand from the row. An address with no row answers 404 and makes nothing.

`rooms` gain `brand`. A host page with a "New call link" button, which the call app does not have today and is built with hosts, makes the room on the host's brand. A knock on an id with no room makes it on the brand of the address it came in on, as a knock makes a room today. A room is reachable only at its own brand's address.

### Hosts are per brand

A `hosts` table: `brand`, `id`, `display_name`, `email`, passkey, where "a guest is waiting" goes. Hosts sign in with a passkey kept by the call app, using the shared auth package's passkey module with the brand's hostname as its relying party, so a client's host never has an account in omit's own systems. omit's host moves to this table the same way, and the call app's check against omit's systems is removed. That check does two things today that the table must keep: it ends a host at once when they are removed, and it limits sign-in attempts. So a host row has `revoked_at`, read on every host request so a session ends with its row, and sign-in keeps today's limit per address and per host.

A host is added only by a one-time invite link the brand script prints, valid 7 days; the passkey is registered through it. There is no other way to become a host.

A host sees and admits guests only in their own brand's rooms; a brand may have several. The guest copy names the host who made the room. The waiting notice goes to each host's own target: omit's host keeps today's phone push; a client's host gets an email, which needs the call app to send mail through the shared auth package's email module.

### Presets

RealtimeKit's look comes from presets. Each brand has its own host and guest presets, made by the brand script from the row's colours. The meeting title is the brand's name.

### Consent words

Each brand's row carries its consent screen words. For a client brand the legal register writes them from the walked screen with the brand's name, saying who keeps the notes (the client), who runs the call and turns it into text for them (Cloudflare), that a no keeps nothing, and the brand's privacy link. They are checked, and so is the client's privacy notice to their own clients, before a client's call page goes live: for a coach the text is health information, the coach is the agency that holds it, and omit and Cloudflare act for the coach.

### A new address, by script

One script: given a brand row, it creates the custom hostname on omit's zone through Cloudflare's API, reusing the custom hostname client omit's other apps already have, creates the presets, prints the two DNS records for the client's DNS host and the host invite link, and marks the brand live only once the address answers with a valid certificate. It also serves the next client. It makes no Worker route: a route made through the API is wiped by the call app's next deploy, as omit has already found on another app. The route that sends client hostnames to the call app is declared once in the call app's own deploy config, with no client in it; which pattern does that without catching omit's other hostnames is the builder's, proved before the first client brand.

### Turning it on, with the client

A short call once the brand is live. The client opens their host invite link and registers a passkey. Their AI runs the call page source's sign-in, which stores the brand's source token in the Keychain without showing it; `source_add` opens brain's window, which says whether its calls may be read by the client's AI (question 2), and the client says yes. The client makes a call link on their host page and pastes it where they book clients.

## Calls into the client's brain, not omit's

```
call ends -> Cloudflare writes the transcript
call app cron (15 min) -> copies it into calls, tagged with the room's brand
client's brain (source clock) -> runs the call page source -> GET <brand address>/source with its cursor
call app -> deletes what the cursor proves was taken (keep = until_taken); prints that brand's calls after it
brain -> writes a call note for each call it has not seen
```

### The source endpoint, per brand

`/source` answers on every brand's address. It finds the brand by its token, refuses a token on any other brand's address, and prints only that brand's calls. `calls` gains `brand`; each brand row records the highest `seq` it has printed to that brand. One brand token serves one brain; a second computer of the same client is not covered.

`calls.seq` becomes `INTEGER PRIMARY KEY AUTOINCREMENT`, an amendment to the transcripts spec's table. Without it SQLite hands a deleted newest row's `seq` to the next call, which is then never printed past the cursor and is deleted by the next take.

### Taken means deleted

This changes the transcripts spec's `/source`, which only reads, for brands with `until_taken`. The sources contract says brain keeps a cursor only when it takes a run and sends it back next time. So a request with `after=N` proves the client's brain took the run that printed every call up to `N`. It does not prove each call became a note: brain takes a run past a record it refuses, and counts the refusal. The call app guards that by printing only records that pass the sources contract's own checks, run by the same rules in its tests; a refusal from the call page source is still raised in brain's brief, and that call's words are gone. The call app then deletes that brand's rows up to the smaller of `N` and the highest `seq` it has printed to that brand, so a token can never delete a call brain was never sent.

A row not asked past within 90 days is deleted by the cron. One never printed is replaced by a record with no words, `{"id": "missed-<seq>", "rev": 1, "at": "<the call's start>", "call": {"on": "<brand name>", "title": "A call that was not delivered", "minutes": 0, "consent": "not delivered", "lines": []}}`, which the call writer takes as a note with no lines. One printed but never asked past (the source removed, the Mac retired, a store restored from a copy) is deleted with no record, since it may have been delivered. D1's own restore copy ages out 30 days later on Workers Paid (7 on the free plan); the build confirms the call app's account is on Paid. omit's own brand keeps `until_deleted`, and its `/source` stays read only.

### Where the note goes

By question 2: the source's declaration says whether its calls may be read. Yes: `<vault>/meetings`, where search and the client's AI find it. No, or any person on the call with an `ai` decline: the held folder. The writer has no branch on the source's name.

### Where the words live, and who can see them

| Where | What | How long | Who can see it |
|---|---|---|---|
| Cloudflare RealtimeKit | the audio while the call runs; the transcript file | audio not kept by the call app; transcript 7 days, cannot be deleted sooner | Cloudflare, as the call's processor |
| the call app's database | the transcript as one line | until the client's brain takes it, at most 90 days; restore copy 30 days more | no person; omit's code only |
| the client's computer | the call note | until the client deletes it | the client, and their AI when the source is readable |
| the client's AI vendor | what a search returns, when the client asks | the vendor's terms with the client | the client's account |

A guest who said no appears nowhere in that table: the call is dropped, as the transcripts spec says.

## Videos

### What comes in

A video is one speaker, the client, usually about one of their own clients. brain keeps its words, title, link and time, never the video or its frames. It is a `call` record, with one optional field added:

```json
{"id": "<video id>", "rev": 1, "at": "<recorded time>",
 "call": {"on": "Loom", "title": "<the video's title>", "minutes": 6,
          "link": "https://www.loom.com/share/<id>",
          "consent": "recorded by the person",
          "lines": [{"ms": 0, "who": "<the person's own name>", "text": "..."}]}}
```

`call.link` is optional, `https` only, and written to the note's frontmatter so the client can watch the video again; it is the one addition this spec asks of the `call` field. Everything else is the walked writer: the heading is the title, the note is written once per record and never over an edit, and a source that stops leaves its notes.

### How it gets in

A Loom source program, run by brain like any source. It reads the client's Atlassian token from the Keychain, asks Atlassian's Loom tools for videos the client created that are newer than its cursor, fetches each one's transcript, and prints one record per video whose transcript is ready. A video still being transcribed is left for the next run and holds nothing back. It reads only videos the client made.

The program has a second entry, `sign-in`, which the client's AI runs in the pre-visit or on a later call: it opens the browser at Atlassian's sign-in, the client approves read access, and the token goes to the Keychain. When the token stops working, the source run exits with its own code for that; brain keeps no source's error text, so after three failed runs its brief names the source and the code, and the client's AI, asked about it, runs `sign-in` again with them.

The Loom source and the call page source live in brain's repository beside the sources contract's example programs, in Rust like the rest of brain, since neither holds anything of omit's or a client's.

### First, a spike

Before the source is built, one throwaway program on a test Loom workspace linked to a test Atlassian site: sign in, list videos newer than a time, fetch one transcript, print a record. It answers which plans allow it, whether the token refreshes without a window and for how long, how soon a new video's transcript is ready, and whether listing can be limited to the creator. If Atlassian's tools cannot do it on a client's plan, videos wait for that client and Done 10 is dropped from the first release with that reason; there is no scraping fallback.

## Generic, and per client

| Generic, built once | Per client, as data |
|---|---|
| the onboarding skill: pre-visit, intake, readers, distil, visit note, hand-off | the intake answers and the set up note, in the client's vault |
| the invite mail and the visit, month call and day 7 checklists | the client's order of tools and the visit's time |
| brands, hosts, per brand rooms and calls in the call app | the brand row |
| the brand script: hostname, route, presets, DNS lines, host invite | the client's address and their DNS host's two records |
| `/source` per brand, taken means deleted | the brand's source token, in the client's Keychain |
| a readable flag on a source's declaration; `ai` declines in the call writer | the client's yes for each source |
| `call.link`, the Loom source program and its sign-in | the client's Atlassian token, in their Keychain |

Nothing in code names a client. A rule in the call app's tests fails if any client slug appears in its source; the same rule runs over the onboarding skill. The slugs come from the client folders in omit's own repository, which the private note names.

## Order of work

1. The legal register's check of the client's terms for brain, AI and health information, including that omit sees the screen during a visit and keeps nothing.
2. brain: `capture` takes an optional past date. A small release on its own.
3. The onboarding skill on that release: pre-visit with connectors and export folders, intake, readers, distil, the learning-loop import, visit note, hand-off. Rehearsed (below) before any client sees it.
4. Client one's pre-visit and visit. They need nothing below.
5. The call app: brands, hosts with invites and a host page, per brand rooms, omit's page as the first row with no visible change. Then the brand script and the call app's one route.
6. The transcripts spec as walked, with `brand` on calls, `seq` AUTOINCREMENT and taken means deleted.
7. brain: sources slice 1 (its own plan, waiting on its walk and the hours client directory), then the `call` slice with this spec's amendments: the readable flag with `ai` declines (and the sources spec's Ruling 4 amended with it, question 2), and `call.link`. Each brain source then joins the pre-visit's connect step.
8. The Loom spike, then the Loom source.
9. A client's brand and address, consent words checked; turning it on with them.

Steps 5, 6 and 8 can run beside 7. After the visit, the call page is the next thing a client sees.

## Tests that prove it

- The onboarding skill, rehearsed with headless Claude over a scratch Mac account with its own home, several runs: a synthetic learning-loop vault, auto-memory, an export folder and a fake mail connector, with one planted client of the client's (a name and a health detail) and one planted password in an export. Each run: the import copies every note, a planted private note stays private, the old vault's bytes are unchanged; no note holds the planted client's name or health detail or the password, and neither does a search of brain's past sessions; a dropped set is found by no search; a reader leaves a folder the intake named out; a password typed into the session is refused; no file is written outside the vault, brain's own stores and Claude Code's session folder; the visit note names every reader and its counts; no reader writes a note without a yes; a note distilled from a dated item carries that date, not the visit's; with learning-loop's plugin off no session gets its context injected; two known questions are answered from written notes.
- During the rehearsal nothing is sent off the scratch account except the AI vendor's own traffic and brain's usage counts.
- Two brands side by side: each address shows its own name, colours, mark, consent words and privacy link; a room made on one is 404 on the other; a host of one cannot list, admit or drop the other's guests; one brand's token gets 401 on the other's address and never prints its calls.
- An address with no brand row answers 404 and makes no room or meeting.
- omit's own page serves the same copy and colours before and after brands land.
- A host invite works once and not after 7 days; without one no passkey registers. A host whose row is revoked is refused on their next request, with a live session.
- brain: `capture` with a past date writes the note with that date; a future date is refused.
- After a take deletes the newest call, the next call gets a higher `seq` and is printed.
- A call never printed in 90 days becomes the no words record; one printed and never asked past is deleted with none.
- A guest's no on a client's room drops the call; nothing of it is copied.
- With `until_taken`: `after=N` leaves no row of that brand at or below `N` that was printed; an `after` above the highest printed `seq` deletes nothing past it; a call not taken in 90 days is gone and a record with no words says so. `until_deleted` deletes nothing and writes nothing on a read.
- brain: a `call` record from a readable source goes to `<vault>/meetings` and search finds it; from a source that is not readable, or with any person's `ai` decline, it goes to the held folder and search does not find it.
- A record with `call.link` writes it to the note's frontmatter; a link that is not `https` is refused as the sources contract refuses one.
- The Loom source against a fake Atlassian endpoint prints only videos past its cursor, skips one with no transcript yet, prints none the client did not create, and never prints the token.
- The client slug rule fails when a slug appears in the call app's source or the skill.
- The search test set's distilled note, call and video cases are answered.

## Known limits

- The visit spends the client's own Claude plan; a smaller plan may run out mid-visit, and the skill then stops a reader and says what is left for the next call.
- omit's person sees the client's screen for the hour; the terms say so.
- A reader leaving out the client's own clients' personal information is a model following a rule, checked by the rehearsal's planted client, not a guarantee; the client's yes per set is the second check. What a reader reads still reaches the client's AI vendor, under the client's own account.
- Permission prompts guard the visit only while the client keeps them on; the skill asks and cannot enforce.
- A call record brain refuses is lost once its cursor passes it; the brief says so.
- One brand token serves one computer.
- Loom offers no event; a new video waits for the next source run.
- A video names no other person, so a guest's `ai` decline does not reach a video the client made about them; the video is the client's own record.
- One guest's no means nobody's words in that call are kept.
- Cloudflare holds a call's transcript for 7 days whatever omit does, and names no region; D1's restore copy holds deleted rows 30 days. That includes the visit's own call.
- The whole onboarding needs an Apple silicon Mac until brain's Windows phase.
- A Mac off for more than 90 days loses calls, and is told which dates.
- No real NZ voice has been tested for transcription quality.
