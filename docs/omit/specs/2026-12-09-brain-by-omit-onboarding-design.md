# What brain needs for a remote onboarding: readable call sources, video messages, dated captures

Status: designed, not built. 9 December 2026. Written against brain `origin/main` `d298a509`, the call transcripts spec (walked 9 Dec) and the sources spec (branch `worktree-brain-sources-spec`, approved 7 Dec, not built). Two cold reviews folded. This repository is public, so it holds only what brain itself does. How omit onboards a client (the intake, the visit, the call page under a client's own name, how long omit keeps call text) is omit's service and is specified in omit's own repository; the two are walked together.

## Question for the chief

**May a person's AI read their calls?** The walked transcripts spec writes every call note, from every source, to the held folder that no model and no search reads ("Held stays held"). For a person whose guests agreed to a write up "with AI" and who wants to ask their AI about their calls, that defeats the point. Recommended: when a source is added, its declaration says whether its calls may be read; brain writes that source's call notes to `<vault>/meetings` when yes and to the held folder when no, and to the held folder whenever any person on the call has an `ai` decline. Default no. An existing call source stays no, so nothing already held moves.

This bends two approved rules, not one: the transcripts spec's "Held stays held", and the sources spec's client data rule (Ruling 4), which drops a personal source's words at arrival and leaves a model reading a personal source's text under the person's own terms to later work. A yes here is that later work for call records only: a call source is declared personal, and a readable one keeps its call words in `<vault>/meetings` all the same. So the sources spec gains this amendment, and the two are walked together. The other way keeps every call held, and a person's calls reach their AI only when they open a note by hand.

**My calls, to check:**

- **A video source runs on brain's ordinary source clock.** A video tool with no event to wait for is read every 15 minutes by a program with no model and no tokens, which asks only for videos newer than its cursor. That is the sources contract as approved; the rule against watchers that burn tokens while nothing happens is kept, since this one burns none. The other way is to read a video only when its link is seen going out in a source brain already reads (mail or messages). That is a true event, but no such source is built yet, and it misses a video sent any other way.
- **Captures may carry a past date.** `capture` stamps today (`crates/brain/src/capture.rs:72`), so a note written today from a year old mail outranks a newer note. `capture` gains an optional past date, the date of the newest item the note rests on, refused when it is in the future; brain's rule that a source's time is kept, never redated, then holds for notes an AI distils from older material.
- **The Loom source lives in brain's repository**, beside the sources contract's example programs, in Rust like the rest of brain: it holds nothing of omit's or of any client's, and anyone using brain with Loom can use it.

## Vision

A person onboarded to brain brings their old notes, their tools, their calls and the videos they record, and their AI answers from all of it. The onboarding itself is someone else's service (omit's, for a client of brain by omit); these are the pieces brain must have for it, and none is for one person only.

The numbers are the principles of `VISION.md`.

- **Joins what they already use (1).** The person keeps their video tool. brain reads what that tool already wrote.
- **Never in the way (2).** No step after a call or a video.
- **No commands for the person (3).** Each source is added through `source_add` and brain's window. Bent twice, both by the person's AI with the person watching: the learning-loop import has no agent tool, and a source's sign-in is a command the AI runs, because brain has no window that stores a credential. Those two are the gaps to close.
- **Local first (5).** Notes land on the person's computer. Nothing reaches a model except the person's own AI, and a call only from a source they said may be read.
- **Consent first (6).** A source is added only on a yes in brain's window. A call with any person's `ai` decline is held.
- **Recall (7).** Readable calls and videos become notes in search; the search test set gains a call case and a video case. Dated captures keep newer notes ahead of older facts.
- **Say only what a release does (8).** Designed, not built.
- **Model agnostic (9).** Transcripts come from the call platform and the video tool, never a model.

## What is true today

- **brain on a computer.** `brain.pkg` installs for one user on an Apple silicon Mac with no admin password, and Installer refuses any other Mac (`pkg/distribution.xml:6`); `brain setup` or `/brain:setup` in Claude Code makes a notes folder and starts the daemon at login (`crates/brain/src/setup.rs:68`, `crates/brain-platform/src/service.rs:41-86`).
- **Coming from learning-loop.** `brain import learning-loop` copies a learning-loop vault and the AI tool's auto-memory into brain's folder, only reading the source, and keeps a ledger so a second import updates only what changed and never overwrites an edited copy (`crates/brain/src/import/mod.rs:1-5`, `docs/commands.md:22`). Its normal path is that command; no window or agent tool offers it.
- **Past sessions.** brain reads the person's own Claude Code sessions into a store on their computer for 90 days by default; `brain transcripts skip` leaves a project folder out and drops what it gave (`docs/sessions.md:5-7`).
- **Usage.** brain's daily usage report is counts only and carries no identity; gaps and misses stay in `activity.db` on the person's computer and no report reads them (`docs/usage.md:1-25`).
- **No way in.** brain opens no port and has no listener (research answer 8).
- **Calls.** `brain meet` holds a call note back from the readable `<vault>/meetings` on `--no-ai`, on `[meetings] ai` off, or on a yes to "is anyone on this call a client" (`crates/brain/src/meetings.rs:30,41-58`).
- **Sources.** Designed and approved, not built: a program on a clock prints one JSON line per record and ends with a cursor; it holds its own credentials in the Keychain; `source_add` opens a window that shows its command; a source may be declared as carrying a client's personal information, and then brain drops its titles, gists and links on arrival; brain never stores a source's error text, and names a source in the brief after three failed runs with how it ended (sources spec, Rulings 1 and 4). The transcripts spec adds a `call` field (`on`, `title`, `minutes`, `with`, `consent`, `caveat`, `lines`) that brain writes, once per record and never over an edit, as a note in the held folder.
- **Consent in brain.** Declines are kept per person and scope, `record` and `ai` (`crates/brain-index/src/people/consent.rs:47-144`). The transcripts spec applies `record` declines to call notes; nothing applies `ai` declines yet.
- **Loom.** No open API and no webhooks ("Loom does not offer an open API at this time", Atlassian support). Transcripts exist on every plan; caption files download on Business plans and up. Atlassian's Loom tools (`read_loom`) fetch video lists, metadata and transcripts for a workspace linked to an Atlassian Cloud site, under the person's own sign-in.

## Done means

1. A call record from a source declared readable becomes a note in `<vault>/meetings` that search and the person's AI find; from a source that is not, or with any person's `ai` decline, it goes to the held folder and search does not find it.
2. A video the person records in Loom becomes a note within one source run of its transcript existing, with a link back to the video.
3. A note captured with a past date carries that date, and a newer note on the same subject still ranks ahead of it.
4. The search test set has a call case and a video case, both answered.

## Non-goals

- Anything omit runs or hosts: the call page, its brands, its endpoint and how long it keeps call text; the onboarding service and its skill. Those are omit's spec.
- Recording or keeping video or audio, or a Loom replacement. Only words are kept.
- A window that stores a source's credential, and an agent tool for the learning-loop import. Named here as gaps, each its own work.
- Windows and Intel Macs.

## Anti-goals

- Pulling a video tool's private web pages to get transcripts. Only the tool's published way in.
- A branch in the call writer on a source's name.

## The readable flag

`source_add` gains `readable` (default false), shown in the window as "may your AI read these calls" with yes or no. `source_readable` turns it off at any time with no window, since it only narrows; turning it on takes removing the source and adding it again, as undeclaring personal does.

The call writer reads the flag at write time. Readable and no person on the call with an `ai` decline: `<vault>/meetings`. Otherwise: the held folder. A call already written stays where it is when the flag changes; the person moves it by hand if they want it held.

For a readable personal source, Ruling 4's drop at arrival does not apply to the `call` field's lines and title; it still applies to every other item that source sends.

## Videos

### What comes in

A video is one speaker, the person, often about one of their own clients. brain keeps its words, title, link and time, never the video or its frames. It is a `call` record, with one optional field added:

```json
{"id": "<video id>", "rev": 1, "at": "<recorded time>",
 "call": {"on": "Loom", "title": "<the video's title>", "minutes": 6,
          "link": "https://www.loom.com/share/<id>",
          "consent": "recorded by the person",
          "lines": [{"ms": 0, "who": "<the person's own name>", "text": "..."}]}}
```

`call.link` is optional, `https` only, and written to the note's frontmatter so the person can watch the video again; it is the one addition this spec asks of the `call` field. Everything else is the walked writer: the heading is the title, the note is written once per record and never over an edit, and a source that stops leaves its notes.

### The Loom source

A source program run by brain like any other. It reads the person's Atlassian token from the Keychain, asks Atlassian's Loom tools for videos the person created that are newer than its cursor, fetches each one's transcript, and prints one record per video whose transcript is ready. A video still being transcribed is left for the next run and holds nothing back. It reads only videos the person made.

It has a second entry, `sign-in`, which the person's AI runs with them: it opens the browser at Atlassian's sign-in, the person approves read access, and the token goes to the Keychain. When the token stops working, a run exits with its own code for that; after three failed runs brain's brief names the source and the code, and the person's AI, asked about it, runs `sign-in` again with them.

### First, a spike

Before the source is built, one throwaway program on a test Loom workspace linked to a test Atlassian site: sign in, list videos newer than a time, fetch one transcript, print a record. It answers which plans allow it, whether the token refreshes without a window and for how long, how soon a new video's transcript is ready, and whether listing can be limited to the creator. If Atlassian's tools cannot do it on a plan, videos wait on that plan and Done 2 is dropped from the first release with that reason; there is no scraping fallback.

## Dated captures

`capture` takes an optional `said` date. A date after today is refused with a reason. A capture without one is as today. The date is the note's said date for search's time rules, exactly as an imported note's own date is, and the index never redates it.

## Order of work

1. Dated captures: a small release on its own, since omit's onboarding needs it first.
2. Sources slice 1 (its own plan, waiting on its walk and the hours client directory).
3. The `call` slice with this spec's amendments: the readable flag with `ai` declines, the Ruling 4 amendment, and `call.link`.
4. The Loom spike, then the Loom source.

## Tests that prove it

- A `call` record from a readable source goes to `<vault>/meetings` and search finds it; from a source that is not readable, or with any person's `ai` decline, it goes to the held folder and search does not find it.
- A readable personal source keeps a call's lines and title; the same source's other items still lose their words at arrival.
- `source_readable` off sends the next call to the held folder and moves no note already written.
- A record with `call.link` writes it to the note's frontmatter; a link that is not `https` is refused as the sources contract refuses one.
- The Loom source against a fake Atlassian endpoint prints only videos past its cursor, skips one with no transcript yet, prints none the person did not create, never prints the token, and exits with its own code on a refused token.
- `capture` with a past `said` writes the note with that date; a future date is refused; a newer note on the same words ranks ahead of it.
- The search test set's call and video cases are answered.

## Known limits

- Loom offers no event; a new video waits for the next source run.
- A video names no other person, so a guest's `ai` decline does not reach a video the person made about them; the video is the person's own record.
- A readable call's words reach the person's AI vendor when the person asks about it, under their own account.
- Apple silicon only until brain's Windows phase.
