# Dropped asks: brain delivers addressed posts, and raises the ones nobody was shown

Status: spec, not built. 7 December 2026. Written against `origin/main` at `d90f9c4` (0.8.0). One cold review, its findings folded in.

## Why

Sessions on one machine hand each other work through rooms. A post that opens "For <name>" is an ask for the session reading as <name>. Two things went wrong in real use:

1. **Wrong room.** An ask was posted into a room its addressee does not read. brain took it without a word, and the addressee never saw it.
2. **Never reached, never raised.** The ask sat for a day. The asking session's successors carried "waiting on it" forward, and nothing surfaced that it had never reached anyone.

A rule a session has to remember is not reliable, so both are fixed inside brain.

## Vision

Noticing when an ask slips should be near automatic: a feedback path brain runs itself, which agents may also use, and which depends on no agent remembering it.

- **3, no commands.** Every piece runs inside brain on its normal path: `room_post` and `brain room post` deliver or refuse, and the daemon raises. No agent tags, remembers or calls anything. `report_slip` is optional; nothing depends on it.
- **2, never in the way.** Delivery adds, per addressee, one hash and up to three stats per room per candidate name: about 600 stats for one addressee across 200 rooms, milliseconds. The slip check runs on a thread of the daemon's own, never in a hook, a post or a search. Slips are few by measurement (below), so it surfaces only what is useful.
- **5, local first.** Copies, reader times and slips stay in the vault and brain's data folder. Nothing leaves the machine.
- **6, room text is data.** A slip quotes an ask's title, fenced like any post, and has no power to act.
- **4, work first.** Proven end to end by replaying the case above (Proof).
- **7, every miss becomes a case.** Every slip is stored and can be folded into a private cases file, as `report_miss` does.

## Measured on real rooms (before)

On one person's rooms, about 200 rooms and 8,200 posts, a quarter of them opening "For":

- Resolving "For X" by room name (`lane-<x>`) is wrong both ways: it would copy over a thousand posts out of a shared inbox that their addressee reads, and refuse dozens of "For every lane" broadcasts. So addresses resolve by who reads where.
- Over 7 days, about 1,800 addressed posts to a known reader. Closing an ask on a reply in the ask's room or the addressee's would raise tens of slips a day, since busy readers answer elsewhere; closing on any post by the addressee still raises about 200 a week. Closing an ask once **brain has shown it to its addressee** leaves about 80 a week: 65 posted where the addressee does not read, which delivery fixes, and 13 never shown to a reader that had stopped. Chosen.
- Measured again on 12 Dec (17,296 posts, 381 slips posted, all unshown), counting a post only if it came after the ask and before the slip: an ask is also shown once **its addressee posts, in any room, a post addressed to the asker** ("For <asker>", read as addresses are). That clears 207 of the 381. Answers by room instead do worse: a post by the addressee in the asker's `lane-<name>` room clears 144 and spells room names from author names; one in a room the asker reads and the addressee does not clears 187, 30 of them in a shared inbox, mostly unrelated posts. The weakness, measured: of 10 cleared at random, 6 answer the ask and 4 are the addressee writing to the asker about something else. A post addressed back shows the two were in touch after the ask, not that this ask was read.

## Done means

### 1. Addresses (one function, `asks::addressees`)

Read from the body's first non-empty line, never from a tag:

- It opens `For ` (any case). The address runs to the first `:`, `. ` or ` from ` (the sender), or the line's end. What a bracket holds, closed or left open, names nobody.
- It is split on `,`, `&` and ` and `, so every name in a list is addressed: "For ana, bo and carol:" is for all three (chief of staff, 8 Dec). A part that is no reader's name is not an address, as below. With no `:` the words after a comma are candidates too, accepted since a refusal names who it is about (chief of staff, 8 Dec). Each part is normalised by `asks::name`: lowercased; a trailing `[...]`, a trailing hex run of 6 or more, and a trailing `(...)` (closed or left open) dropped; a leading `the ` and a trailing ` lane` dropped; trailing punctuation trimmed. `asks::name` also normalises authors, so `ana [f0807d]` is `ana`.
- A name is an **addressee** when a reader by that name exists (below). A name nobody reads (`every lane`, a typo, a lane room with no reader) is not an address and the post is taken as today. A lane room alone is never evidence. The person's own name (`config.me`, which the terminal and unnamed sessions read under) is never an addressee: the person is not a session that can be gone, and asks for them travel through `due` (chief of staff, 8 Dec).

### 2. Readers

Reader files are keyed by `sha256(room \0 reader)` on the exact reader string (room.rs:274), so names cannot be listed. The candidates for a name are the name itself and every raw author string in the rooms whose `asks::name` equals it (session suffixes such as `[f0807d]` are common). A candidate reads a room when its `room-readers/<key>.lock` exists: every `read_new` makes it (room.rs:312), from 0.8.0 on. A name with any `.read` stamp reads only the rooms it has stamps in; locks stand in only for a name that kept none.

**Last read.** `read_new` gains `now: Timestamp` and writes `room-readers/<key>.read` holding `now` as RFC 3339 on every call, so a replay on a fixed clock writes the clock's time. `room watch` reads through `read_new` on every wake and every 60 s safety re-read (room_watch.rs:247), so an open watch stays live however long its lane is parked: the one presence signal. A reader's last read is the newest `.read` across its rooms.

- A reader with no `.read` anywhere (on 0.8.0 until its process restarts) is **unknown**: never refused, the slip is its safety net.
- On Windows a dead watch is learned only at its next write (live-rooms spec), so it can keep a reader live. Said in the docs.

### 3. Delivery or refusal (`room::post`, which gains the data folder; serves `brain room post` and `room_post`)

All addressees are resolved before anything is written. Per addressee:

- **Reads this room**: its stamp there is within `LIVE` of its last read anywhere (a reader that kept no stamp: it holds a lock there). Nothing more. A room it read once and left is not one it reads, so an ask there is copied or refused like any other (chief of staff, 7 Dec).
- **Gone**: its last read is older than `LIVE` (2 hours). The whole post is refused, nothing is written, and the error names the rooms the addressee reads and when it last read: "<name> has read nothing since <time> (it reads <rooms>); nobody would see this."
- **Reads elsewhere, live or unknown**: after the original is written, a copy goes into its **home**, the room it read most recently (by `.read`, else its `.lock`'s modified time). Same author, title and body; frontmatter `copy_of: <id>` and `posted_in: <room>`. A home whose folder is gone gets no copy (a removed room stays removed). That includes a home never posted in, since a watch makes no folder and brain cannot tell never made from removed: the ask becomes a slip at 2 hours (chief of staff, 7 Dec; a lane's first post in its room makes the folder).

Order: refuse, else write the original, then the copies. A copy that fails leaves the original posted and the reply says which copy failed, never an error, so a retry never posts twice. The reply names each room copied to.

Search skips copies: the index leaves out room posts with `copy_of`, so a copy never doubles its original in results.

### 4. Slips (daemon)

A thread of the daemon's, started every 10 minutes (as `recheck` is, daemon.rs:744), never two at once. It reads posts by the time in their file names, the last 7 days only.

- **Ask**: a post, not a copy, with at least one addressee. Its copies are found by `copy_of`. A name that is the author's own owes no slip: a handoff to your successor is delivered as any ask is, and never raised, since the successor reads under the same name (chief of staff, 8 Dec).
- **Shown**: the addressee's seen set, under any candidate name, holds the ask in its room or a copy in the copy's room. Recorded in the copy's own frontmatter, so a later change of home never reopens an ask. A read that shows a session an ask addressed to its name, `room_read` and `brain room read` included when they name their reader (never guessed; chief of staff, 8 Dec), keeps that in `activity.db`'s `shown`, and so does a tick that finds it in a seen set; once there it is never worked out again, so a copy deleted, moved or locked later raises nothing. Every tick looks at every ask in the window, due or not. A seen set that cannot be read counts as shown for that tick only. A read whose row cannot be written, or one by an older brain, is left to the tick's look, so a copy changed before that tick can still raise a slip (chief of staff, 8 Dec). An ask is shown too once its addressee posts after it, in any room, a post addressed to the asker (the person counting as an addressee here), never a copy or a slip; kept in `shown` the same way, so the answer deleted later raises nothing (chief of staff and gemini, 12 Dec; the measured weakness is above).
- **Slip**: an ask not shown to an addressee `SLIP_AFTER` (2 hours) after it was posted.
- **Shadow slip**: an ask shown but with no post from the addressee in any room, never a copy or a slip, 12 hours after it. Recorded, never posted, so the next step starts from live numbers.
- **No backfill**: the first tick stores `slips_since` (now) in `activity.db`'s `meta`; asks posted before it are never raised. At most 10 slips are posted a tick; the rest wait for the next.

Each slip is raised once:

1. recorded in `activity.db`, table `slips` (migration `0005_slips.sql`): `id, at, source (daemon | an agent door), kind (unshown | unanswered | reported), ask, room, asker, owes, asked_at, title, what, posting, posted`, unique on `(ask, owes, kind)`;
2. posted, for kind `unshown` only, to the slips room as author `brain`, frontmatter `slip_of: <ask id>`: "Slip: <asker> asked <owes> in <room> at <asked_at>, and <owes> has not been shown it. <title>. Post: <rel>";
3. `posted` set.

The room is kept in `posting` before step 2, and cleared when the write fails. A tick posts a row with `posted` empty only if that room holds no post with its `slip_of`, and holds the row back while that room cannot be read, so a crash between 2 and 3 never posts twice.

**Slips room.** Config `[rooms] slips`. Unset, a slip goes to the asker's home, the room the asker reads most recently, so it lands where the asker hears it. A person with one inbox room for slips sets it. A 0.8.0 process that saves config drops keys it does not know (config.rs:318), so it is set after the update.

### 5. Agents may report slips

`report_slip` (MCP, beside `report_miss`) and `brain slips report` record kind `reported`: `room`, `post` (id or path), `owes`, `what`. The door is the agent's (`Door`, brain-report lib.rs:205), stored as text; slips are never in the usage report, so the usage endpoint needs no change. A report never stops the daemon raising its own `unshown` slip for the same ask. `brain slips` lists all slips newest first, shadow ones marked (`--json`).

### 6. Cases

`brain slips cases --into <file>` appends each slip not in the file, as the ask's frontmatter and first line, its copies, the later posts in its rooms (frontmatter and first line) and the reader times brain saw. The cases file stays private and outside the repository, as `docs/release.md` says. `scripts/slips-replay.py --cases <file>` replays it through the built binary.

The public test, `tests/it/slips.rs`, replays one hand-written fixture of the case: two asks posted two minutes apart into a room their addressee does not read, half an hour after its last read.

### 7. Docs and wiring

README names `brain slips` and `report_slip` as planned for the next release; mcp.rs module doc and the tools/list test; `docs/usage.md` and `docs/traces.md` say what `slips` holds and that it stays on the machine; ARCHITECTURE notes delivery and the slip thread. The migration makes 0.8.0 processes refuse `activity.db` until restarted, pausing their counts, gaps and `report_miss`, as every migration does.

## Proof

`scripts/slips-replay.py` builds a scratch brain (own `HOME`, never the live data folder), lays down the fixture, the addressee's last read 30 minutes before the first ask, and replays the posts in order on a fixed clock through the built binary. Pass, every one:

- both asks are copied into the room the addressee reads (inside `LIVE`);
- with the last read set 3 hours before instead, both are refused, and the error names the room it reads;
- two `unshown` slips reach the slips room within 2 hours and one tick of each ask, and a second tick posts nothing new;
- a reader silent 5 hours with an open watch is not refused;
- "For <reader>" in a room that reader reads is neither copied nor refused; "For every lane" is taken as today.

Over a real week of rooms, run read-only against a copy, the script prints copied, refused and slip counts. Bar before release: unshown slips under 20 for the week, each one an ask that was never shown; refused posts listed by title.

## Not goals

- No reminder to the addressee beyond the copy; the slip goes to the slips room.
- No reading of handoff files a session writes elsewhere: a "waiting on X" began as a post for X, which raises a slip at 2 hours, and the writer may call `report_slip`.
- No guess at what an ask is beyond "For <name>".

## Calls

1. `LIVE` = 2 hours, and an open watch counts as live through its 60 s re-read.
2. `SLIP_AFTER` = 2 hours, closed by being shown, which an answer addressed to the asker also shows; a post not addressed to the asker closes nothing; unanswered past 12 hours is a shadow slip.
3. Slips room: config, unset means the asker's home.
4. The public fixture is hand-written; real posts stay out of the repository.
5. One gone addressee refuses the whole post.
6. A name nobody reads is not an address.
7. Release as a minor, 0.9.0.
