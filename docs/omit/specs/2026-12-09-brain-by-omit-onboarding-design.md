# brain by omit: onboarding a client, with their calls and video messages coming in

Status: designed, not built. 9 December 2026. Written against brain `origin/main` `d298a509`, the meet transcripts spec (omit-monorepo, 8 Dec, walked 9 Dec) and the sources spec (branch `worktree-brain-sources-spec`, approved 7 Dec, not built). Client names, addresses and the request's own words are in a private note, not here: this repository is public. "Client one" is the first client onboarded; "a coach" is what client one does for a living.

## Questions for Robin

Each has a recommended answer, and the design below assumes it.

1. **Three facts from client one,** asked on the next contact, because each one changes the build:
   - **Which computer:** a Mac with Apple silicon, an Intel Mac, or Windows? brain installs, starts at login and connects to an AI tool on Apple silicon Macs only. Inferred: a Mac, from an Apple only app client one works in (the private note says which). On Windows, day 1 waits for brain's Windows phase, which is its own spec.
   - **Which Loom plan, and is its workspace linked to an Atlassian site?** The only official way to read a Loom transcript from a program is Atlassian's Loom tools, which need that link.
   - **Where do the feedback videos go?** Pasted into an email, a message, a check-in reply in an app, or a link in a shared folder? That decides whether a video can be noticed when it is sent.
2. **How long the call app keeps a client's call text.** Recommended: only until the client's brain has taken it, then deleted; a call not taken in 90 days is deleted and the client's brain is told one call from that date was not delivered. omit's own calls keep the 9 Dec ruling (kept until deleted). The other way, keeping a client's calls as omit keeps its own, means omit holds a copy of a coach's client calls, which are health information, and cannot say it keeps no copy.
3. **Loom has no event to wait for.** Recommended: the video source runs on brain's ordinary source clock (every 15 minutes, a program, no model and no tokens), asking Loom only for videos newer than its cursor. The other way: read a video only when its link is seen going out in a source brain already reads (mail or messages). That is a true event, but no such source is built yet, and it misses a video sent anywhere else.

## Vision

Robin, 9 December, after client one's call (paraphrased; his words are in the private note): brain is part of the client's offer. Context pieces such as omit's call page must be easy to put under a client's own name and web address, so every call the client has with their own clients lands in the client's brain with no step from anyone. Client one gives feedback in recorded videos, so those must come in too. Client one is the first person onboarded to brain by omit, and it has to go right.

Client one said on the call that they want brain and the omit process plugin, and asked whether their recorded check-in videos could become a coaching AI of their own.

The numbers are the principles of `VISION.md`.

- **Joins what they already use (1).** The coach keeps their own video tool and their own clients. brain reads what that tool already wrote. Their call page is the one new thing, and it carries their name.
- **Never in the way (2).** No step before or after a call or a video for the coach or their clients beyond one consent screen for a guest.
- **No commands (3).** Every step on the coach's computer is a yes in a window or a sentence to their AI. omit does the set-up with them on a call.
- **Local first (5).** The notes land on the coach's computer. omit holds a call's text only until the coach's brain has it (question 2). Nothing reaches a model except the coach's own AI, under the coach's own account.
- **Consent first (6).** A call is written up only after every guest says yes, and a no keeps nothing. One rule everywhere, the strictest: it holds for guests in places where every party must agree, so nothing branches by country.
- **Recall (7).** Calls and videos enter the coach's search as notes; the search test set gains cases for them.
- **Say only what a release does (8).** Designed, not built.
- **Model agnostic (9).** Nothing here needs one vendor's model. Transcripts come from the call platform and the video tool.

## What is true today

- **brain on a computer.** `brain.pkg` installs for one user on an Apple silicon Mac with no admin password; `brain setup` (or `/brain:setup` in Claude Code) makes a notes folder and starts the daemon at login (`pkg/distribution.xml:2-7`, `crates/brain/src/setup.rs:68`, `crates/brain-platform/src/service.rs:41-86`). Linux has an install script and no login start. Windows has a release archive and no installer, no login start and no AI connection (`scripts/install.sh:10,17-21`, `docs/features.md:24`). Claude Desktop's bundle is macOS only (`mcpb/manifest.json:24-26`).
- **A notes folder.** brain makes `~/brain` when the person has none, and refuses a folder of notes it did not make: "pointing brain at notes you already keep comes in a later release" (`setup.rs:419-441,490-530`).
- **Calls.** `brain meet` records a call on the Mac and writes a note, into the readable `<vault>/meetings` when `[meetings] ai` is on and into a held folder no model or search reads when it is off (`crates/brain/src/meetings.rs:24-60`, `config.rs:153-166`). It runs on macOS 26, Apple silicon, from a checkout only (`scripts/install-meet.sh:3`).
- **Sources.** Designed and approved, not built: a program brain runs on a clock prints one JSON line per record and ends with a cursor. brain opens no port and makes no call of its own; the program holds its own credentials (sources spec, lines 50, 90-104). The meet transcripts spec adds one field, `call`, that brain writes as a held call note.
- **Consent in brain.** Declines are kept per person and scope, `record` and `ai`, keyed by a folded name, and checked by `may_record` (`crates/brain-index/src/people/consent.rs:47-144`).
- **omit's call app.** One Worker on Cloudflare RealtimeKit at omit's own address. No brand, owner or tenant anywhere: one host id, guest copy naming one person, omit's colours, mark and fonts in CSS and in RealtimeKit presets; hosts sign in with a passkey held by omit's own core (meet, `src/pages.ts:8,27-45`, `public/meet.css:7-13,122-134`, `scripts/presets.mjs:9-26`, `src/ids.ts:5`, `src/rooms.ts:45,74-75`). It records and transcribes nothing yet; the transcripts spec turns on transcription after a call, copies the text into a `calls` table, and serves it at `/source` behind one token, "right while Robin is the only host; a second host needs rooms to have an owner first".
- **Client addresses.** omit already serves two of client one's addresses through Cloudflare for SaaS on omit's zone: the client's DNS points the name at omit's fallback origin, and a Worker route on that hostname picks the Worker. It was set up by hand in the dashboard.
- **Loom.** Loom has no open API and no webhooks ("Loom does not offer an open API at this time", Atlassian support). Transcripts exist on every plan; a caption file can be downloaded by creators on Business plans and up. Atlassian's Loom tools (`read_loom`) fetch video lists, metadata and transcripts for a workspace linked to an Atlassian Cloud site, under the person's own sign-in.
- **The offer.** A client of brain by omit gets brain installed and kept up by omit, seeded with omit's practice notes, and notes omit writes about their business (the first contract's wording). omit's upkeep sessions run under their own Claude settings folder so omit's own brain never reads them (the chief of staff's fix of 8 Dec, awaiting Robin's yes).

## Done means

1. A coach on a Mac goes from nothing to their AI answering from their own notes in one set-up call with omit, typing no command.
2. The coach's clients join calls at the coach's own web address, see the coach's name, colours and mark, and never see omit's except in the processor line of the consent text.
3. A call there ends, and within one source run of its transcript being ready a call note is in the coach's notes on their computer, with no step from anyone.
4. A guest's no, or the coach pressing "Don't keep this call", keeps nothing of that call anywhere omit runs.
5. After the coach's brain takes a call, the call app holds none of its words.
6. A video the coach records in Loom becomes a note in their notes within one source run of its transcript existing.
7. The coach's AI finds calls and videos when asked, and the search test set has a case for each.
8. A second client's brand, address and source are added with one script and a settings row, and no code changes; a test runs two brands side by side and neither sees the other's rooms, calls or hosts.

## Non-goals

- The coaching AI client one asked about. It is the knowledge service (`2026-12-06-knowledge-service-design.md`): the coach publishes a folder, their app answers from it. Once videos and calls are notes, they can be part of that folder. Its own walk.
- Windows and Intel Macs. If client one is on either, this spec waits for brain's Windows phase.
- Pointing brain at notes the coach already keeps elsewhere. brain refuses that today; the coach starts with a fresh folder.
- Recording video, keeping video or audio, or a Loom replacement. Only words are kept.
- Summaries, action items or notes written by a model on omit's side.
- Anything the coach's own clients install or sign in to.

## Anti-goals

- A fork of the call app, a branch in code, or a file per client. A client is a row of settings.
- omit holding a client's call text after the client has it, or reading it at any point.
- A page that pulls a video tool's private web pages to get at transcripts. Only the tool's own published way in.
- A promise in the coach's terms that the tooling does not keep.

## Words

| Word | Means |
|---|---|
| coach | the client: the person whose brain it is |
| guest | someone on a call with the coach, usually one of the coach's own clients |
| brand | one client's settings in the call app: name, address, host, colours, mark, privacy link |
| call page | the call app as one brand shows it, at that brand's address |
| video | a recorded message the coach makes in their video tool |

## The onboarding

### Before the set-up call

omit asks question 1's three facts, and has from the coach: their brand's colours and mark (or reads them from omit's brand pack for the client), the address they want for calls, and their signed terms on the version that covers brain, AI and health information.

omit does, with no step from the coach: makes the brand row; asks the coach's DNS host for the address (a CNAME to omit's fallback origin and a TXT record to prove it, as already done twice for client one); creates the custom hostname and route by script; makes the brand's host and guest presets.

### The set-up call (day 0), about 45 minutes, on a shared screen

1. The coach installs `brain.pkg` and says yes to brain's set-up in their AI tool. brain makes their notes folder and starts at login.
2. omit's practice notes and the omit process plugin are added, as the offer says.
3. The coach registers a passkey on their call page as its host.
4. brain asks once, in a window: add the call page as a source? Yes stores the source's token in the computer's own keychain. The coach never sees a token.
5. brain asks once: add Loom? Yes opens Atlassian's sign-in in the browser; the token goes to the keychain.
6. omit shows the coach one thing to try: ask their AI about something in their notes, then run brain's tutorial on their own notes.

### Day 1

The coach's AI answers from their notes and names the note it used. Their call page works at their address with their name on it. Nothing is waiting on them.

### Day 7

Calls from the week are notes, each with who was on it and when. Videos from the week are notes with the video's title and link. When the coach asks "what did I tell my client about X", their AI finds the call or the video. brain's daily brief and `due` raise anything left open.

### Day 30

omit's month check with the coach, from what omit can see: brain's daily usage counts (never note text, names or paths), and the misses the coach's AI reported. omit writes the upkeep notes the offer promises, from the coach's own answers on the call, in sessions omit's brain does not read. Together they pick the next source to join.

### What omit can see, at any point

Usage counts. The brand row and its settings. Whether a call is waiting to be taken (a count per brand), never its words. omit has no standing access to the coach's computer or notes.

## The call page: one app, many brands

### Brands are rows

A `brands` table in the call app's database: `id`, `name` (the business), `host_name` (shown to guests), `hostname` (the address), colours (the five-step ramp the presets and CSS already use), `mark` (an SVG, at most 64 KB), font choice from the fonts the app ships, `privacy_url`, `keep` (`until_taken` or `until_deleted`, question 2), the hash of its source token.

omit's own call page is the first row. Nothing in code names omit: today's hard-coded mark, colours, title, host name and copy all come from the row the request's hostname finds. An address with no row answers 404.

`rooms` gain `brand`, set when the room is made from the hostname it was made on, never changed. A room is only reachable at its own brand's address.

### Hosts are per brand

A `hosts` table: `brand`, `id`, `display_name`, passkey, where to send "a guest is waiting". Hosts sign in with a passkey held by the call app itself, using the shared auth package's passkey module, so a client's host never has an account in omit's own systems. omit's own host signs up again the same way; core's host check is removed. The waiting notice goes to each host's own target: omit's host keeps today's phone push, a client's host gets an email.

A host sees and admits guests only in their own brand's rooms. A brand may have more than one host; the guest copy names the host who made the room.

### Presets

RealtimeKit's look comes from presets. Each brand has its own host and guest presets, made by the brand script from the row's colours. The meeting title is the brand's name.

### Making a link

The host page gets a "New call link" button that makes a room on the brand's address and copies the link. The coach pastes it into an invite or a booking message. The call app sends no mail to guests.

### Consent copy

The written up screen from the transcripts spec, with the brand filled in:

> **Before you join**
> {name} writes this call up with AI, so {host_name} has notes of what you talked about. Cloudflare runs the call and turns what is said into text for {name}. The notes go to {host_name}'s own records. If you say no, nothing of this call is kept, and Cloudflare's text of it expires after a week unread. We keep your name so {host_name} knows who is waiting.
> [That's fine, join] [Join, but don't keep this call]

The privacy link is the brand's. omit is named only where the legal register says a processor must be. The legal register checks the words, and the coach's privacy notice to their own clients, before a client's call page goes live: the text is health information, the coach is the agency that holds it, omit and Cloudflare act for the coach.

### A new address, by script

One script in the call app: given a brand id, it creates the custom hostname on omit's zone through Cloudflare's API, adds the Worker route for that hostname, creates the presets, and prints the two DNS records the client's DNS host needs. It checks that the address answers with a valid certificate before marking the brand live. Today's hand steps for client one's other two addresses are the same steps; the script also serves the next client.

## Calls into the coach's brain, not omit's

```
call ends -> Cloudflare writes the transcript
call app cron -> copies it into calls, tagged with the room's brand
coach's brain (source clock) -> runs the call page source -> GET <brand address>/source with its cursor
call app -> prints that brand's calls after the cursor; deletes what the cursor says was taken (keep = until_taken)
brain -> writes a call note for each call it has not seen
```

### The source endpoint, per brand

`/source` answers on every brand's address. It finds the brand by the token, refuses a token on any other brand's address, and prints only that brand's calls. The calls table gains `brand`. The token is made by the brand script, stored as a hash in the brand row, and handed to the coach's keychain during set-up through brain's source window, never shown or typed.

### Taken means deleted

The sources contract already says brain keeps a cursor only when it takes the run, and sends it back next time. So a request with `after=N` from a brand's source proves the coach's brain has every call up to `N`. With `keep = until_taken`, the call app deletes that brand's rows up to `N` on that request, before printing what is new. A row not taken within 90 days is deleted and replaced by a record with no words that says a call on that date was not delivered, so the coach's brain shows the gap. omit's own brand keeps `until_deleted`.

### Where the note goes

The transcripts spec writes every call note to the held folder, read by no model and no search. That is right for omit's own calls today and wrong for a coach whose consent screen says the call is written up with AI and whose whole point is asking their AI about their calls.

So brain writes a `call` record's note where `brain meet` already writes one: into `<vault>/meetings` when `[meetings] ai` is on, into the held folder when it is off, and into the held folder whenever any person on it has an `ai` decline. The coach's set-up turns `[meetings] ai` on, as one line of the set-up window's yes. Amendment to the transcripts spec's brain half; one rule, already in brain.

### Where the words live, and who can see them

| Where | What | How long | Who can see it |
|---|---|---|---|
| Cloudflare RealtimeKit | the audio, while the call runs; the transcript file | audio not kept by the call app; transcript 7 days, cannot be deleted sooner | Cloudflare, as the call's processor |
| the call app's database | the transcript as one line | until the coach's brain takes it, at most 90 days | no person; omit's code only |
| the coach's computer | the call note | until the coach deletes it | the coach, and their AI when they ask it |
| the coach's AI vendor | what a search returns, when the coach asks | the vendor's own terms with the coach | the coach's account |
| omit | a count of calls waiting per brand | | omit |

A guest who said no appears nowhere in that table: the call is dropped, as the transcripts spec says.

## Videos

### What comes in

A video is one speaker, the coach, talking about one of their clients. brain keeps its words, title, link and time, never the video or its frames. The record uses the same `call` field, with the record's `title` and `link`, which the sources contract already has:

```json
{"id": "<video id>", "rev": "<updated time>", "at": "<recorded time>",
 "title": "<the video's title>", "link": "https://www.loom.com/share/<id>",
 "call": {"minutes": 6, "lines": [{"ms": 0, "who": "<the coach's name>", "text": "..."}],
          "consent": "recorded by the coach"}}
```

The note's heading is the title when there is one, else "Meeting"; the file name keeps the call note pattern so `brain meetings` lists it. A video edited or retitled in Loom comes again with a higher `rev` and replaces the note unless the coach has edited it. A deleted video comes as `gone`; the note stays, as the transcripts spec keeps call notes when a source stops.

### How it gets in

A Loom source program, run by brain like any source. It holds the coach's Atlassian sign-in in the keychain, asks Atlassian's Loom tools for the videos in the coach's workspace newer than its cursor, fetches each one's transcript, and prints one record per video whose transcript is ready. A video still being transcribed is left for the next run and holds nothing else back.

It reads only videos the coach made. Videos others shared with the coach are not theirs to keep.

### First, a spike

Before the source is built, one throwaway program, on a test Loom workspace linked to a test Atlassian site: sign in, list videos newer than a time, fetch one transcript, and print a record. It answers: which plans allow it, whether the token refreshes without a window, how fast a new video's transcript is ready, and whether listing is by creator. If Atlassian's tools cannot do it for client one's plan, videos wait and the spec says so; there is no scraping fallback.

## Generic, and per client

| Generic, built once | Per client, as data |
|---|---|
| brands, hosts, per brand rooms and calls in the call app | the brand row: name, host name, colours, mark, privacy link, keep |
| the brand script: hostname, route, presets, DNS lines | the client's address and their DNS host's two records |
| `/source` per brand, taken means deleted | the brand's source token, in the client's keychain |
| the call note rule (`[meetings] ai`, `ai` declines) | `[meetings] ai = true` in the client's brain |
| the Loom source program | the client's Atlassian sign-in |
| the set-up call script and its checklist | the client's answers to question 1 |

Nothing in code names a client. A repository rule fails the call app's tests if a client's name or address appears in its source.

## Questions for the cfo

brain is its own line on every retainer. These are prices to set, not things this spec decides:

1. What the brain line covers: install, upkeep notes, call page, each source. Is the call page in the brain line or its own?
2. Who pays for running the call page: RealtimeKit minutes per call and per guest, and transcription if it stops being free at a client's volume.
3. A one-off set-up fee for a new brand (address, presets, set-up call), or inside the line.
4. If client one's Loom plan cannot reach transcripts, who pays for the plan that can.
5. The coaching AI later: its own line, priced from the knowledge service's running cost.

## Order of work

1. Question 1's facts, and the legal register's check of the consent copy and client one's terms (health information, AI, processors).
2. Day 0 on today's release, if client one is on an Apple silicon Mac: brain, notes, AI, the omit plugin. Needs none of what follows.
3. The call app: brands, hosts and per brand rooms, with omit's own page as the first row and no visible change to it. Then the brand script.
4. The transcripts spec as walked (write up, calls table, `/source`), with `brand` on calls and taken means deleted.
5. brain: sources slice 1 (its own plan, waiting on its walk and the hours client directory), then the transcripts spec's `call` slice, with this spec's two amendments: the note follows `[meetings] ai` and `ai` declines; the heading takes the record's title.
6. Client one's brand row and address; set the source in their brain.
7. The Loom spike, then the Loom source.

Steps 3 and 4 can run beside 5. Step 6 is the first time client one sees anything new after day 0.

## Tests that prove it

- Two brands side by side: each address shows its own name, colours, mark, copy and privacy link; a room made on one is 404 on the other; a host of one cannot list, admit or drop guests of the other; one brand's token gets 401 on the other's address and never prints its calls.
- An address with no brand row answers 404 and creates no room or meeting.
- omit's own page renders the same bytes of copy and the same colours before and after brands land.
- A guest's no on a client's room drops the call; nothing of it is copied.
- With `until_taken`: a request with `after=N` leaves no row of that brand at or below `N`; a call not taken in 90 days is gone and a no words record says so; `until_deleted` deletes nothing.
- brain: a `call` record with `[meetings] ai` on writes to `<vault>/meetings` and is found by search; off, or with any person's `ai` decline, writes to the held folder and is not found.
- A video record with a title writes a note headed by it; a higher `rev` replaces an unedited note and leaves an edited one; `gone` keeps the note.
- The Loom source with a fake Atlassian endpoint: prints only videos past its cursor, skips a video with no transcript yet, prints no video the coach did not create, and never writes a token to its output.
- The repository rule: a client name or address in the call app's source fails the build.
- The search test set has a call case and a video case, both answered.

## Known limits

- Loom offers no event; until a source can see a video being sent, a new video waits for the next source run.
- One guest's no means nobody's words in that call are kept.
- Cloudflare holds a call's transcript for 7 days whatever omit does, and names no region.
- Day 0 needs an Apple silicon Mac until brain's Windows phase.
- A Mac off for more than 90 days loses calls, and is told which dates.
- No real NZ voice has been tested for transcription quality.
