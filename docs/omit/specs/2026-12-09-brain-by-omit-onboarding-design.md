# brain by omit: onboarding a client, with their calls and video messages coming in

Status: designed, not built. 9 December 2026, one cold review folded; the whole onboarding added the same day (learning-loop move, other tools). Written against brain `origin/main` `d298a509`, the call transcripts spec (omit's private repository, walked 9 Dec, at `26c83a934`) and the sources spec (branch `worktree-brain-sources-spec`, approved 7 Dec, not built). This repository is public: client names, addresses, the call app's code references, contract wording and prices are in a private note. "Client one" is the first client onboarded; "a coach" is what client one does for a living.

## Questions for the chief

Each has a recommended answer, and the design below assumes it.

1. **May the coach's AI read their calls?** The walked transcripts spec writes every call note, from every source, to the held folder that no model and no search reads ("Held stays held"). For a coach whose guests agreed to a write up "with AI" and who wants to ask their AI about their calls, that defeats the point. Recommended: when a source is added, its declaration says whether its calls may be read; brain writes that source's call notes to `<vault>/meetings` when yes and to the held folder when no, and to the held folder whenever any person on the call has an `ai` decline. Default no. omit's own call source stays no, so nothing of omit's own client calls moves. The other way keeps every call held and the coach's calls reach their AI only when they open a note by hand.
2. **How long the call app keeps a client's call text.** Recommended: until the client's brain has taken it, then deleted from the live table; D1's point in time restore still holds it for 30 days after that, and omit never restores a client's calls. A call not taken in 90 days is deleted and the client's brain is told a call on that date was not delivered. omit's own calls keep the 9 Dec ruling (kept until deleted). So the terms can say: omit keeps a client's call text only until it reaches the client's computer, and its database backups age out within 30 days. The other way, keeping a client's calls as omit keeps its own, means omit holds a coach's client calls, which are health information.
3. **Which of the coach's other tools come in, and in what order.** The onboarding owns connecting the coach's other tools. Client one's known tools, from their own account of where their time goes: a check-in form on their website with photos filed by hand into a cloud drive, a nutrition tracker's CSV exports, the video tool, mail and calendar, a training program store, an email marketing tool, and omit's coaching app built for them (the private note names each). Recommended order, by the coach's own ranking of their time: the check-in form's answers first, then the nutrition tracker's exports, then mail and calendar. Each is a source under the sources contract, so none comes in before sources slice 1 ships; photos and other images stay out, since brain keeps words. The other way is the order omit finds easiest, which puts mail first.

**My call, to check: Loom runs on brain's ordinary source clock.** Loom has no event to wait for. The video source runs every 15 minutes, as a program with no model and no tokens, and asks Loom only for videos newer than its cursor. That is the sources contract as approved; the rule against watchers that burn tokens while nothing happens is kept, since this one burns none. The other way is to read a video only when its link is seen going out in a source brain already reads (mail or messages). That is a true event, but no such source is built yet, and it misses a video sent any other way.

## Facts needed from client one

Client one is on a Mac (the request, 9 Dec). Asked in the next mail, held until they answer the current one, because each changes the build:

- **Which AI tool:** Claude Code, Claude Desktop, or both. Both work on a Mac today.
- **Which Loom plan, and is its workspace linked to an Atlassian site?** The only official way for a program to read a Loom transcript is Atlassian's Loom tools, which need that link.
- **Where the feedback videos go:** an email, a message, a reply in an app, a shared folder.
- **Which tools they use day to day** that question 3 does not already list, and which mail and calendar.

Whether the Mac has Apple silicon is checked on session 1, not asked: brain installs, starts at login and connects to an AI tool on Apple silicon only. An Intel Mac would wait for its own release target.

## Vision

From the request of 9 December (its words are in the private note): brain is part of the client's offer. Context pieces such as omit's call page must be easy to put under a client's own name and web address, so every call the client has with their own clients lands in the client's brain with no step from anyone. Client one gives feedback in recorded videos, so those must come in too. Client one is the first person onboarded to brain by omit, and it has to go right.

On their call, client one said they want brain and the omit process plugin, and asked whether their recorded check-in videos could become a coaching AI of their own.

The numbers are the principles of `VISION.md`.

- **Joins what they already use (1).** The coach keeps their video tool and their clients. brain reads what that tool already wrote. The call page is the one new thing, and it carries their name.
- **Never in the way (2).** No step before or after a call or a video, for the coach or their clients, beyond one consent screen for a guest.
- **No commands for the person (3).** The coach types no command. Bent twice, both by omit with the coach watching: on session 1 omit runs the learning-loop import, which is still a command; on session 2 omit runs two set-up programs on the coach's computer with them watching (one stores the call page's token, one opens Loom's sign-in), because the sources contract leaves credentials to the source program and brain has no window that stores one. A window for this is the gap to close.
- **Local first (5).** Notes land on the coach's computer. omit holds call text only until the coach's brain has it (question 2). Nothing reaches a model except the coach's own AI, under the coach's own account, and only for sources the coach said yes to (question 1).
- **Consent first (6).** A call is written up only after every guest says yes, and one no keeps nothing. One rule everywhere, the strictest, so it holds where every party must agree and nothing branches by country.
- **Recall (7).** Calls and videos the coach's AI may read become notes in search; the search test set gains a case for each.
- **Say only what a release does (8).** Designed, not built.
- **Model agnostic (9).** Transcripts come from the call platform and the video tool, never a model of omit's.

## What is true today

- **brain on a computer.** `brain.pkg` installs for one user on an Apple silicon Mac with no admin password; `brain setup` or `/brain:setup` in Claude Code makes a notes folder and starts the daemon at login (`pkg/distribution.xml:2-7`, `crates/brain/src/setup.rs:68`, `crates/brain-platform/src/service.rs:41-86`). Linux has an install script and no login start. Windows has a release archive and no installer, login start or AI connection (`scripts/install.sh:10,17-21`, `docs/features.md:24`). Claude Desktop's bundle is macOS only (`mcpb/manifest.json:24-26`).
- **A notes folder.** brain makes `~/brain` when the person has none, and refuses a folder of notes it did not make (`setup.rs:419-441,490-530`).
- **Coming from learning-loop.** `brain import learning-loop` copies a learning-loop vault and the AI tool's auto-memory into brain's folder. It only reads the source, keeps notes private unless declared otherwise or shared under learning-loop's own visibility rules, and keeps a ledger so a second import updates only what changed and never overwrites an edited copy (`crates/brain/src/import/mod.rs:1-5`, `docs/commands.md:22`). Its normal path is that command; no window or agent tool offers it.
- **Calls.** `brain meet` records a call on the Mac and holds its note back from the readable `<vault>/meetings` on `--no-ai`, on `[meetings] ai` off, or on a yes to "is anyone on this call a client" (`crates/brain/src/meetings.rs:30,41-58`). It runs on macOS 26, Apple silicon, from a checkout only (`scripts/install-meet.sh:3`).
- **Sources.** Designed and approved, not built. A program brain runs on a clock prints one JSON line per record and ends with a cursor; the program holds its own credentials; the window that adds it shows its command; brain opens no port and makes no call of its own (sources spec, lines 23, 50, 90-108). The transcripts spec adds a `call` field (`on`, `title`, `minutes`, `with`, `consent`, `caveat`, `lines`) that brain writes, once per record and never over an edit, as a note in the held folder.
- **Consent in brain.** Declines are kept per person and scope, `record` and `ai` (`crates/brain-index/src/people/consent.rs:47-144`). The transcripts spec applies `record` declines to call notes; nothing applies `ai` declines yet.
- **omit's call app.** One Worker on Cloudflare RealtimeKit at omit's own address, with no brand, owner or tenant: one host id, copy naming one person, omit's colours, mark and fonts in a static stylesheet and in RealtimeKit presets, hosts checked against omit's own systems, and a room made by the first knock or host visit on any well formed id. The transcripts spec turns on transcription, copies each call's text into a `calls` table by a cron every 15 minutes, and serves it at `/source` behind one token, which it calls right only while there is one host: "a second host needs rooms to have an owner first". Code references are in the private note.
- **Client addresses.** omit already serves two of client one's addresses through Cloudflare for SaaS: the client's DNS points the name at omit's fallback origin, and a Worker route on that hostname picks the Worker. It was done by hand.
- **Cloudflare D1** keeps point in time restore (Time Travel) for 30 days on every database; it cannot be turned off.
- **Loom.** No open API and no webhooks ("Loom does not offer an open API at this time", Atlassian support). Transcripts exist on every plan; caption files download on Business plans and up. Atlassian's Loom tools (`read_loom`) fetch video lists, metadata and transcripts for a workspace linked to an Atlassian Cloud site, under the person's own sign-in.
- **The offer.** A client of brain by omit gets brain installed and kept up by omit, seeded with omit's practice notes, and notes omit writes about their business. omit's upkeep sessions for a client are designed to run where omit's own brain does not read them (private note).

## Done means

1. A coach on an Apple silicon Mac who used learning-loop goes, in one set-up call on today's release and typing no command, to their AI answering from all their old notes through brain, with learning-loop off and its vault untouched.
2. The coach's clients join calls at the coach's own web address and see the coach's name, colours, mark and consent words; omit appears only where the legal register says a processor must be named.
3. A call there ends, and within the call app's 15 minute copy and one source run after its transcript is ready, a call note is on the coach's computer, with no step from anyone; where the coach said their AI may read calls, their AI finds it.
4. A guest's no, or the coach pressing "Don't keep this call", keeps nothing of that call anywhere omit runs.
5. After the coach's brain takes a call, the call app's live table holds none of its words, and no backup older than 30 days does.
6. A video the coach records in Loom becomes a note within one source run of its transcript existing.
7. The search test set has a call case and a video case, both answered.
8. A second client's brand, address and source are added with one script and a settings row, and no code changes; a test runs two brands side by side and neither sees the other's rooms, calls or hosts.

## Non-goals

- The coaching AI client one asked about. It is the knowledge service (`2026-12-06-knowledge-service-design.md`): the coach publishes a folder and their app answers from it. Once videos and calls are notes, they can be part of that folder. Its own walk.
- Windows and Intel Macs. Client one is on a Mac; an Intel one would wait for that release target.
- Pointing brain at notes the coach keeps elsewhere in place. learning-loop notes are copied in by the import; any other notes folder waits for brain's later release that reads notes where they are.
- Delivering the omit process plugin and its licence. That is the plugin distribution work; session 1 only runs its install.
- Recording or keeping video or audio, or a Loom replacement. Only words are kept.
- Summaries, action items or notes written by a model on omit's side.
- Anything the coach's own clients install or sign in to.

## Anti-goals

- A fork of the call app, a branch in code, or a file per client. A client is a row of settings.
- omit reading a client's call text, or holding it after the client has it.
- Pulling a video tool's private web pages to get transcripts. Only the tool's published way in.
- A promise in the coach's terms that the tooling does not keep.

## Words

| Word | Means |
|---|---|
| coach | the client: the person whose brain it is |
| guest | someone on a call with the coach, usually one of the coach's own clients |
| brand | one client's settings in the call app: name, address, hosts, colours, mark, consent words, privacy link |
| call page | the call app as one brand shows it, at that brand's address |
| video | a recorded message the coach makes in their video tool |

## The onboarding

Two sessions with the coach. The first needs only today's release; the second waits for the call page and sources to be built.

### Before the first session

omit has the facts above, the coach's signed terms on the version that covers brain, AI and health information, and their brand's colours, mark and address (from omit's brand pack for the client where there is one).

### Session 1: brain (day 0), about 45 minutes on a shared screen

1. **Check the Mac.** About This Mac says Apple silicon (M1 or later) and macOS version. On an Intel Mac the session stops here and omit says when that target ships.
2. **Install brain.** The coach installs `brain.pkg` and says yes to brain's set-up in their AI tool. brain makes a fresh notes folder and starts at login.
3. **Bring the learning-loop notes across.** omit runs brain's learning-loop import with the coach watching: it copies the learning-loop vault and the AI tool's auto-memory into the new folder, keeps every note private unless learning-loop's own visibility rules say otherwise, and only reads the old vault. A second run copies only what changed and never overwrites a copy the coach edited, so it can be run again later if the old vault keeps changing.
4. **Check before switching.** The coach asks their AI two things they know are in their old notes; both answers name a copied note. Only then is learning-loop's plugin turned off in their AI tool and its background watcher stopped, so two systems never inject context into the same session. The old vault folder is left exactly where it was, untouched, as the way back.
5. **The omit process plugin and omit's practice notes** are added, as the offer says. How the plugin reaches a client's machine, and the licence it comes under, belong to the plugin distribution work; this session only runs its install step.
6. **One thing to try:** ask their AI about something in their notes, then brain's tutorial on their own notes.

Steps 3 and 4 bend principle 3 the same way session 2 does: omit runs the import, because its normal path is still a command.

**Day 1:** their AI answers from their own notes, old and new, and names the note it used. learning-loop is off and nothing is waiting on them.

### Before the second session

omit makes the brand (its row, address, presets) by script and asks the coach's DNS host for two records. The call page goes live only after the legal register has checked its consent words and the coach's privacy notice to their own clients.

### Session 2: calls and videos, about 20 minutes

1. The coach opens their host invite link and registers a passkey on their call page.
2. omit runs the call page's set-up program on the coach's computer: it stores the brand's source token in the keychain without showing it. brain's window then asks to add the call page as a source, says whether its calls may be read by the coach's AI (question 1), and the coach says yes.
3. omit runs the Loom source's sign-in: the browser opens Atlassian's sign-in, the coach approves read access, and the token goes to the keychain. brain's window asks to add Loom; yes.
4. The coach makes a call link with "New call link" and pastes it where they book clients.

**Day 7:** the week's calls and videos are notes, each with who was on it and when. Asked "what did I tell my client about X", their AI finds the call or the video. brain's brief and `due` raise anything left open.

**Day 30:** omit's month check with the coach, from what omit can see: brain's daily usage counts (never note text, names or paths) and the misses their AI reported. omit writes the upkeep notes the offer promises from the coach's own answers. Together they pick the next source.

### What omit can see

Usage counts. The brand's settings. Rows waiting in its own database, by count, which no page shows. omit has no standing access to the coach's computer or notes.

## The call page: one app, many brands

### Brands are rows

A `brands` table: `id`, `name` (the business), `hostname`, the five step colour ramp the presets and stylesheet already use, `mark` (SVG, at most 64 KB), a font from those the app ships, `privacy_url`, `consent` (the consent screen's words, as the legal register approved them for this brand), `keep` (`until_taken` or `until_deleted`, question 2), and the hash of its source token. A brand with no token writes nothing up, as an unset token does today; setting it is that brand's release.

omit's own call page is the first row, holding today's walked words, colours and mark, so it shows the same bytes before and after. Nothing in code names omit: the mark, colours, page titles, host name, meeting title and copy all come from the row the request's hostname finds. The stylesheet's colour block becomes a small stylesheet served per brand from the row. An address with no row answers 404 and makes nothing.

`rooms` gain `brand`. The host's "New call link" makes the room on the host's brand. A knock on an id with no room makes it on the brand of the address it came in on, as a knock makes a room today. A room is reachable only at its own brand's address.

### Hosts are per brand

A `hosts` table: `brand`, `id`, `display_name`, `email`, passkey, where "a guest is waiting" goes. Hosts sign in with a passkey kept by the call app, using the shared auth package's passkey module with the brand's hostname as its relying party, so a client's host never has an account in omit's own systems. omit's host moves to this table the same way, and the call app's check against omit's systems is removed.

A host is added only by a one-time invite link the brand script prints, valid 7 days; the passkey is registered through it. There is no other way to become a host.

A host sees and admits guests only in their own brand's rooms; a brand may have several. The guest copy names the host who made the room. The waiting notice goes to each host's own target: omit's host keeps today's phone push; a client's host gets an email, which needs the call app to send mail through the shared auth package's email module.

### Presets

RealtimeKit's look comes from presets. Each brand has its own host and guest presets, made by the brand script from the row's colours. The meeting title is the brand's name.

### Consent words

Each brand's row carries its consent screen words. For a client brand the legal register writes them from the walked screen with the brand's name, saying who keeps the notes (the coach), who runs the call and turns it into text for them (Cloudflare), that a no keeps nothing, and the brand's privacy link. They are checked, and so is the coach's privacy notice to their own clients, before a client's call page goes live: the text is health information, the coach is the agency that holds it, and omit and Cloudflare act for the coach.

### A new address, by script

One script: given a brand row, it creates the custom hostname on omit's zone through Cloudflare's API, adds the Worker route for that hostname, creates the presets, prints the two DNS records for the client's DNS host and the host invite link, and marks the brand live only once the address answers with a valid certificate. It also serves the next client.

## Calls into the coach's brain, not omit's

```
call ends -> Cloudflare writes the transcript
call app cron (15 min) -> copies it into calls, tagged with the room's brand
coach's brain (source clock) -> runs the call page source -> GET <brand address>/source with its cursor
call app -> deletes what the cursor proves was taken (keep = until_taken); prints that brand's calls after it
brain -> writes a call note for each call it has not seen
```

### The source endpoint, per brand

`/source` answers on every brand's address. It finds the brand by its token, refuses a token on any other brand's address, and prints only that brand's calls. `calls` gains `brand`; each brand row records the highest `seq` it has printed to that brand.

### Taken means deleted

This changes the transcripts spec's `/source`, which only reads, for brands with `until_taken`. The sources contract says brain keeps a cursor only when it takes a run and sends it back next time. So a request with `after=N` proves the coach's brain has every call up to `N`. The call app then deletes that brand's rows up to the smaller of `N` and the highest `seq` it has printed to that brand, so a token can never delete a call brain was never sent. A row not taken within 90 days is deleted by the cron and replaced by a record with no words saying a call on that date was not delivered. D1's own restore copy ages out 30 days later. omit's own brand keeps `until_deleted`, and its `/source` stays read only.

### Where the note goes

By question 1: the source's declaration says whether its calls may be read. Yes: `<vault>/meetings`, where search and the coach's AI find it. No, or any person on the call with an `ai` decline: the held folder. The writer has no branch on the source's name.

### Where the words live, and who can see them

| Where | What | How long | Who can see it |
|---|---|---|---|
| Cloudflare RealtimeKit | the audio while the call runs; the transcript file | audio not kept by the call app; transcript 7 days, cannot be deleted sooner | Cloudflare, as the call's processor |
| the call app's database | the transcript as one line | until the coach's brain takes it, at most 90 days; restore copy 30 days more | no person; omit's code only |
| the coach's computer | the call note | until the coach deletes it | the coach, and their AI when the source is readable |
| the coach's AI vendor | what a search returns, when the coach asks | the vendor's terms with the coach | the coach's account |

A guest who said no appears nowhere in that table: the call is dropped, as the transcripts spec says.

## Videos

### What comes in

A video is one speaker, the coach, usually about one of their clients. brain keeps its words, title, link and time, never the video or its frames. It is a `call` record, with one optional field added:

```json
{"id": "<video id>", "rev": 1, "at": "<recorded time>",
 "call": {"on": "Loom", "title": "<the video's title>", "minutes": 6,
          "link": "https://www.loom.com/share/<id>",
          "consent": "recorded by the person",
          "lines": [{"ms": 0, "who": "<the person's own name>", "text": "..."}]}}
```

`call.link` is optional, `https` only, and written to the note's frontmatter so the coach can watch the video again; it is the one addition this spec asks of the `call` field. Everything else is the walked writer: the heading is the title, the note is written once per record and never over an edit, and a source that stops leaves its notes.

### How it gets in

A Loom source program, run by brain like any source. It reads the coach's Atlassian token from the keychain, asks Atlassian's Loom tools for videos the coach created that are newer than its cursor, fetches each one's transcript, and prints one record per video whose transcript is ready. A video still being transcribed is left for the next run and holds nothing back. It reads only videos the coach made.

The program has a second entry, `sign-in`, run once by omit on the set-up call: it opens the browser at Atlassian's sign-in and stores the token. When the token stops working, the source run fails with that reason, and brain's brief raises it to the coach as one line; omit runs `sign-in` again with them.

### First, a spike

Before the source is built, one throwaway program on a test Loom workspace linked to a test Atlassian site: sign in, list videos newer than a time, fetch one transcript, print a record. It answers which plans allow it, whether the token refreshes without a window and for how long, how soon a new video's transcript is ready, and whether listing can be limited to the creator. If Atlassian's tools cannot do it on client one's plan, videos wait and Done 6 is dropped from the first release with that reason; there is no scraping fallback.

## Generic, and per client

| Generic, built once | Per client, as data |
|---|---|
| brands, hosts, per brand rooms and calls in the call app | the brand row |
| the brand script: hostname, route, presets, DNS lines, host invite | the client's address and their DNS host's two records |
| `/source` per brand, taken means deleted | the brand's source token, in the client's keychain |
| a readable flag on a source's declaration; `ai` declines in the call writer | the client's yes for their call page source |
| `call.link`, the Loom source program and its sign-in | the client's Atlassian token |
| the two session checklists | the client's facts |

Nothing in code names a client. A rule in the call app's tests fails if any client slug from omit's client list appears in its source.

## Order of work

1. The facts from client one, and the legal register's check of client one's terms for brain, AI and health information.
2. Session 1 on today's release: brain, the learning-loop import, the omit plugin. It needs nothing below, so it can happen as soon as the coach has a time.
3. The call app: brands, hosts with invites, per brand rooms, omit's page as the first row with no visible change. Then the brand script.
4. The transcripts spec as walked, with `brand` on calls and taken means deleted.
5. brain: sources slice 1 (its own plan, waiting on its walk and the hours client directory), then the `call` slice with this spec's amendments: the readable flag with `ai` declines, and `call.link`.
6. The Loom spike, then the Loom source.
7. Client one's brand and address, consent words checked; session 2.

Steps 3, 4 and 6 can run beside 5. Session 2 is the first time client one sees anything after day 0.

## Tests that prove it

- Session 1, rehearsed before the real one on a scratch Mac account with its own home and a synthetic learning-loop vault and auto-memory: the import copies every note, a planted private note stays private, the old vault's bytes are unchanged afterwards, two known questions are answered from copied notes, and with learning-loop's plugin off no session gets its context injected.
- Two brands side by side: each address shows its own name, colours, mark, consent words and privacy link; a room made on one is 404 on the other; a host of one cannot list, admit or drop the other's guests; one brand's token gets 401 on the other's address and never prints its calls.
- An address with no brand row answers 404 and makes no room or meeting.
- omit's own page serves the same copy and colours before and after brands land.
- A host invite works once and not after 7 days; without one no passkey registers.
- A guest's no on a client's room drops the call; nothing of it is copied.
- With `until_taken`: `after=N` leaves no row of that brand at or below `N` that was printed; an `after` above the highest printed `seq` deletes nothing past it; a call not taken in 90 days is gone and a record with no words says so. `until_deleted` deletes nothing and writes nothing on a read.
- brain: a `call` record from a readable source goes to `<vault>/meetings` and search finds it; from a source that is not readable, or with any person's `ai` decline, it goes to the held folder and search does not find it.
- A record with `call.link` writes it to the note's frontmatter; a link that is not `https` is refused as the sources contract refuses one.
- The Loom source against a fake Atlassian endpoint prints only videos past its cursor, skips one with no transcript yet, prints none the coach did not create, and never prints the token.
- The client slug rule fails the call app's tests when a slug appears in its source.
- The search test set's call and video cases are answered.

## Known limits

- Loom offers no event; a new video waits for the next source run.
- A video names no other person, so a client's `ai` decline does not reach a video the coach made about them; the video is the coach's own record.
- One guest's no means nobody's words in that call are kept.
- Cloudflare holds a call's transcript for 7 days whatever omit does, and names no region; D1's restore copy holds deleted rows 30 days.
- Session 1 needs an Apple silicon Mac until brain's Windows phase.
- A Mac off for more than 90 days loses calls, and is told which dates.
- No real NZ voice has been tested for transcription quality.
