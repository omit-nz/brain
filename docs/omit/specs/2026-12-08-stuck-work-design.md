# Stuck work: brain notices that work the person asked for has stopped, and raises it before they ask

Status: approved, not built. Robin's walk of 8 December 13:25, then questions 3 to 5 taken at their recommendations (chief of staff, 8 Dec 13:57). 8 December 2026. Written against `origin/main` at `b9c9f4f`. One cold review folded in, then Robin's walk of 8 December (chunk 1 approved with comments) folded in. Builds on three specs: dropped asks (built, `docs/omit/specs/2026-12-07-dropped-asks-design.md`), needs in brain (designed, branch `worktree-needs-in-brain-spec`) and sources (designed, branch `worktree-brain-sources-spec`). Its first test set is a private count of 59 stalled pieces of work, taken on 8 December (Why, below).

## Why

On 8 December at 12:58, Robin found that the omit iOS app had never reached his phone. Its pull request had been open since 3 December. It conflicted with main and was waiting on a go that nobody had asked him for. His words:

> "this is kind of a failure in brain to not raise pieces of work i've asked for that've gotten stuck. that feels like something business owners care a lot about, and the brain's point as a context layer is to help them stay on top of things... we're clearly missing things. as they say, if there's one ant, there's rarely only one ant"

The count taken that afternoon found the rest of the ants. Across three repositories, 59 open pull requests had no commit in over 24 hours. 31 of them were on no needs-list line and had no running session. brain's `due` that day listed 5 open notes and none of the 59. The stalls had a few shapes, and every shape had real cases:

1. **The owner stopped.** A session stopped with work left, and nobody was due to restart it. Its prompt sat in a folder that looked exactly like live work (seven Taurus and brain pull requests, one client contract).
2. **It waited on the person, and nobody asked.** Here the next step was the person's: a go, a label, a read. No ask was ever written (the iOS app, 4 to 8 December). Or an ask was written, then closed while its work stayed open (three Taurus fixes whose merge line left the list on 6 December).
3. **It was marked to move, but could not.** A pull request carried the label that sends it to merge, but it conflicted, failed a check, had lost its approval or sat on an unmerged base. The only word of it was a comment on the pull request (eight cases, the oldest from 29 November).
4. **A date passed.** A need was overdue, or a session's goal had a date that went by, and the work stayed open (a client contract read, a screen due "by Mon 7 Dec 12:00").
5. **It was replaced, and stayed open.** A later piece of work said it replaced this one (four cases).
6. **The person was asked, long ago.** A need had been open for seven days, the step it waited on had landed five days earlier, and it still sat among 73 others.

brain already holds most of the evidence. Rooms hold the sessions' handoffs. Reader stamps say who stopped reading, and when. Needs, once built, hold what was asked of the person. What brain lacks is the state of the work outside the machine (pull requests, here), and a rule that joins these pieces and says "this stopped".

The cases came from software, but none of the shapes is about software. A quote waiting on a client's signature, an order waiting on a supplier, a contractor who went quiet, a booking past its date: each is an open thing with someone due to act next, by some time, and an event that did not come. brain is built for that general shape. A pull request is one source's item, and nothing in brain knows what one is.

## Vision

Robin's words, 8 December: brain's point "as a context layer is to help them stay on top of things", and stuck work is "something business owners care a lot about". On how: "swap to event driven / webhooks ... as opposed to watching which burns tokens" (12:52). From the walk: no part of it may be specific to software, the person reaches it only through chat, and nobody remembers a command.

- **1, joins what they use.** Any source the person already uses can feed it: a code host, a CRM, a booking system, mail. brain holds one generic item shape and no source's vocabulary.
- **2, never in the way, always helpful.** brain raises nothing while work moves. It raises only when an expected event has not come, measured against how long that kind of wait usually takes. Each stall is raised once, in the chat the person is already in, with the one action that unsticks it. Robin's rule for when: before the person has to ask.
- **3, no commands.** The person sees stalls in chat (the session-start brief, `due`, one line in the live session) and answers in chat. Nobody tags work, registers it or runs anything. Commands exist only for tests.
- **Event driven, never a poll.** Every change reaches brain as an event: a file the vault watcher sees, a session turn brain already reads, or a line a source pushes as it happens. brain keeps one clock, and it fires only to notice an event that did not come. brain never asks a service "anything new?" on a timer, and a source never needs to ask its service either.
- **4, work first.** Done means every case in the test set is raised when replayed, with nothing else raised, before any of it is polished.
- **5, local first.** Items, events, raises and cases stay in brain's data folder. The cases that feed fixes leave the machine only as scrubbed fixtures, on the person's yes.
- **6, consent; text is data.** A post or an item title that says "done" closes nothing. Only an event of the right kind moves an item. brain acts on nothing, sends nothing and closes nothing without the person's yes.
- **7, every miss is a case.** Every stall found by hand and not by brain, and every raise that was wrong, becomes a case, whoever finds it: the person or any of their sessions. The cases feed the rules, the limits and the fixes.

## Done means

The bar is a harness, not a handful of checks. Proof below lists it in full; these are its gates.

1. **The rule matrix.** Every row of the rules table passes all twelve variants in Proof (raised on time, moved before the limit, a non-moving event, the limit exactly, a restart, a crash mid-post, and the rest), on public fixtures from at least three domains that are not software.
2. **Properties.** Random event streams, at least 10,000 per run, hold the invariants in Proof. A failing seed is kept as a fixed case.
3. **Mutation.** Each rule's condition, its moving events and its limit are mutated out one at a time, and at least one test goes red for each.
4. **The real set.** Every case in the 8 December set is raised under its reason. Over a replayed real week, raises come to at most 10% more than the cases, with each extra listed by its keys.
5. **The crowd set.** Every case reported through the feedback loop replays to its expected verdict, and the loop itself is tested end to end (Proof, the feedback loop).
6. **Chat.** A headless rehearsal, several runs over a scratch brain, shows the session-start line, the `due` section and the live-session line appear when a stall is due and stay away when nothing is stuck, and that a session reports a missed stall unasked.
7. **Quiet when nothing is stuck.** Every `due` reply and brief is byte for byte what it is today.
8. **One clock.** Stuck work adds one term to the daemon's sleep, the earliest `stuck_at`, and no period of its own. `next_stuck_at` is a pure function.

## What brain tracks

### Items and the one rule

An **item** is one open thing that someone owes. Every item, whatever its source, has the same fields:

| field | meaning |
| --- | --- |
| `key` | `<source>:<id>`, as the source keys it |
| `open` | whether it is still owed |
| `owner` | who carries it: a session name, `person`, or a party the source names |
| `next` | who must act for it to move: `owner`, `person`, `anyone` or a named party |
| `by` | a time it is due, when there is one |
| `progress` | the time of its last real step, as the source sees it |
| `replaces` | keys this item says it replaces |
| `names` | the spellings by which text may refer to it |
| `why` | a short detail the source gives, shown in a raise and never used to decide anything |

brain's own items fill these fields the same way: a **session** (any reader name in rooms, normalised by `asks::name`, `asks.rs:17`), a **need** (from the needs-in-brain files) and an **ask** (found in session transcripts, below). A source's items come as records (A source that pushes, below).

Stuck is one rule. **An open item is stuck when the event it waits for has not come by the time it is expected.** What it waits for, and how long, is data, never a code path: a table of rules, each row a condition on the fields and ties above, the events that move it, how its limit is set, and whom the raise goes to.

| reason | condition | moved by | limit | raised to |
| --- | --- | --- | --- | --- |
| owner stopped | `owner` is a session that has read nothing | the session reading again; `progress`; close | learned, floor 2 h | whoever ran the session |
| waits on the person, nobody asked | `next: person`, no open need ties to it | a need naming it; `progress`; close | learned, floor 1 h | the person |
| the ask went | a need closed or expired while an item it ties is open | close; a new need naming it | none, raised at once | the person |
| set to move, did not | `next: anyone`, nothing moved | `progress`; `next` changing; close | learned, floor 6 h | the owner |
| past its date | `by` has passed | close; a new `by` | `by` | `next` |
| replaced, still open | another item `replaces` it | close | learned, floor 24 h | the owner |
| asked long ago | a need at its end day, unanswered (Settled 3) | an answer | its end day | the person |
| source silent | a source has pushed no line | any line, a heartbeat included | 3 h | the person |

The 8 December shapes map onto these rows with no row of their own. A pull request labelled for merge that conflicts is "set to move, did not": its source says `next: anyone` and gives `why: conflicts with main`. A goal date in a session is "past its date" on that session's item. A client contract waiting on a signature, or an order waiting on a supplier, falls into the same rows.

Adding a reason means adding a row and its cases, not a branch in the code. A source supplies fields only and can never add a row, because a source's text is data.

### Learned limits

A fixed limit is wrong for most people. Two hours of quiet is a stall for one session and a normal lunch for another. So each row's limit is learned from what brain sees. For each row and source, brain keeps how long the expected event took to come when it did come. The limit is the 90th percentile of the last 50 such waits, held between the row's floor and a ceiling of 7 days. Until 20 waits have been seen, it is the floor. A raise says both numbers: "usually moves within 3 h; this one has been still for 26 h".

Feedback moves the limits too (Proof, the feedback loop). A raise reported as too early adds its wait to the waits seen. A stall reported as missed sets a ceiling: for that row and source, the limit may not be longer than the wait at which the miss was found. The percentile, the floor and the 50 are measured on the real set before release (Call 1).

### Ties

Items are tied only by names that appear in text brain already reads, never by similarity (sources spec, Ruling 3). A source says how its items are named in each record's `names`. A post, a need or a session turn that contains one of those names ties to the item. A name that more than one open item claims ties to nothing. brain parses no source's naming scheme.

- **A session that names an item** owns it, if it is the first to do so or names it after its owner has stopped. A later session naming it moves ownership.
- **A `replaces` key** ties the two as replaces and replaced.

A **piece of work** is a set of items joined by ties. Its **anchor** is the oldest key in the set, and the anchor does not change when keys join. A piece of work is raised as one stall, so the iOS app is one stall: "omit-monorepo#1100 waits on Robin; its owner stopped reading 4 Dec".

### Events, and which events move what

Events reach brain four ways, none of them a poll:

- **Room posts**, through the vault watcher, which sees every `.md` under `rooms/` within about half a second (`daemon.rs:863-871`). This spec adds one handler that reads the post's author and the names it contains.
- **Need files**, through the same watcher: opened, re-asserted, closed, expired.
- **Session turns**, as the transcripts pass already reads them (`crates/brain/src/sessions/mod.rs`).
- **Source records**, pushed (below).

Reader stamps sit in the data folder, not the vault (`room.rs:25, 416-421`), and are read only when a session's `stuck_at` comes due. A read newer than its last event moves it.

An event moves an item only if it is of a kind the item's row lists. Other events are recorded and move nothing. A new record moves an item only when `open`, `next`, `owner`, `by` or `progress` changed, so an automatic recheck or a relabel by a bot, which change none of them, cannot hide a stall. The source decides what counts as progress, and brain does not.

### Asks found in sessions

The work a person asks for most often starts as words in a session. brain already reads past sessions into `transcripts.db`, with the person's yes. This spec adds a pass over the person's own turns as they are read.

- **Mechanical rules find asks.** A turn is an ask when it asks for something to be done or delivered, in the person's words, by rules over the text: a request form ("can you", "please", "I need", "make sure") with an object, a deadline phrase, or a follow-up ("did X land?"). The rules are data, like the reasons table, and are measured on the real transcripts (counts only) before the plan.
- **Each found ask is scored by the rules that hit it.** At or above a confidence line, brain saves it as an item: `ask:<session>/<turn>`, owned by that session, `next: owner`, and `by` when the turn gives a date. Below the line, brain does not save it. It asks the person once, in chat: "Tracking this one: '<first words>'. Yes?" A yes saves it; a no is a case that tunes the rules.
- **An ask closes** when an item it ties to closes, when its session posts a name tying it to a closed item, or when the person says so in chat. Text such as "done" in a turn never closes it.
- **The line is set from data.** Every yes and no from the person, and every case from the feedback loop, is a labelled ask. The line is set so that at most 1 in 20 auto-saved asks is later called wrong. Until 50 labels exist, every ask goes through the question.

This is what makes the iOS app's first day visible. The ask was in a session on 3 December, well before any need or label existed.

### Store and clock

`activity.db` gains migration `0006_stuck.sql`:

- `work`: `key` (primary), `source`, the item fields, `anchor`, `last_event`, `last_event_at`, `stuck_at`.
- `waits`: `rule, source, waited, at`, the waits the limits are learned from.
- `stuck`: `id, at, anchor, keys, reason, raised_to, action, limit, waited, posting, posted, shown, cleared, cleared_by`, unique on `(anchor, reason)` while `cleared` is null.
- `cases`: `id, at, from, kind, anchor, keys, events, expected, verdict, fixed_by`.

`next_stuck_at(work)` is the earliest `stuck_at` among open items. The daemon loop already sleeps until the earliest of its deadlines (`daemon.rs:797-812`), and this adds that term. When it comes due, `stuck::tick` looks only at items whose `stuck_at` has passed, re-reads their sessions' stamps, raises what is still stopped and moves the rest forward. A hidden command, `brain stuck tick`, runs the same tick on a given clock for tests and replays.

### Raising, in chat

A piece of work raises its highest reason, in the table's order, and lists the others in the same entry. The person sees it in chat and nowhere else:

1. **The session-start brief** leads with the top stall the person must act on, in one line, then "and N more stuck".
2. **`due` gains a "Stuck" section, first.** The worst stall in full (keys, reason, since when, the usual wait, who must act, the one action), then the rest, the person's own first, then by age. `brain due --json` gains a `stuck` array. When needs-in-brain lands as well, "Stuck" comes before "Needs you", because a stalled need is listed only under Stuck.
3. **A live session hears it once.** A stall raised to the person while a session of theirs is open reaches that session on its next turn as one line, through the hook path the brief already uses. It is never repeated there, and `shown` records it.
4. **A stall raised to a session or its runner** goes as one post through the slips posting path, kind `stuck`, frontmatter `stuck_of: <id>`. `posting` is set before the write and `posted` after it. A tick posts a row with `posted` empty only if the room holds no post with that `stuck_of`, so a crash never posts twice. The room is the owning session's home room while it is live, otherwise the configured slips room (`config.rs:52-59`), otherwise the stall is in chat only.

The person answers in chat. "Not stuck", "leave it", "it's done" and "I'll do it" go through the agent to the feedback loop (below), never through a command.

**What a raise says.** Keys, names and the reason. Until hours' name filter lands, an item's title is not shown to agents (sources spec, Ruling 4). `why` is shown, as data. An item marked `no_ai` is named only as "a private item from <source>".

A stall **clears** on a moving event for its row, recorded with the event that did it. If the same piece of work later stops for another reason, that is a new raise.

## A source that pushes: lines as they happen

The sources spec runs a program every 15 minutes, and each run ends with a cursor. That is a poll. This spec adds a pushed source. It changes the sources spec's Ruling 1, in that spec, in the same pull request that builds it.

- **The program is started once and keeps running.** It prints record lines as events arrive, a cursor whenever it likes, and `{"heartbeat": "<time>"}` at least every hour, so a quiet weekend is not taken for a dead source.
- **Each line is taken on its own**, in its own store transaction, as it arrives.
- **A field or kind this brain does not know** stops the source at that line, with the lines before it kept and the cursor where it was. The source is named once as needing an update, and restarts from the cursor after it.
- **If the program ends**, brain restarts it from its cursor after a growing wait: 1 s, doubling, at most 10 minutes. Three restarts within an hour are a failure, named in the brief.
- **Adding, removing, the yes, privacy and the record shape** stay as Rulings 1 and 2 have them.

**Each record carries the whole state, so nobody asks for it.** A record holds every item field from the table, as the source knows it at that event. brain never looks anything up, and the source never needs to call its service back. Whatever the service pushes is enough, because the one rule needs only that an expected event did not come, not why. If the service pushes a reason (a failed check, a lost approval), it goes in `why`. If it does not, the stall is raised all the same, and its `why` is empty.

```json
{"id": "omit-monorepo#1100", "rev": "2026-12-07T05:12:00Z", "at": "2026-12-07T05:12:00Z",
 "names": ["robinslange/omit-monorepo#1100", "omit-monorepo#1100"],
 "item": {"open": true, "owner": null, "next": "person", "by": null,
          "progress": "2026-12-03T09:30:00Z", "replaces": [], "why": "waits on approval"}}
```

`item` is a new optional record field and `names` a new optional list. Both are generic: a CRM deal, a booking or a support ticket fills the same fields.

brain still opens no port. The pushed program reads one open connection from wherever the person already keeps pushes. For omit's code host, that is core's event intake (`GITHUB_PRESET`, omit-monorepo `packages/events/src/presets.ts:3`). On 8 December no event from it had reached omit's event log, and it mapped no check or review events. Mapping a webhook payload onto `item`, with no call back to the service, is its own plan in omit-monorepo.

## Proof

### The harness

`scripts/stuck-replay.py` builds a scratch brain with its own `HOME`, never the live data folder, lays down a fixture and replays its events on a fixed clock, running `brain stuck tick` through the built binary after each one.

**Public fixtures, from several domains.** One per row of the reasons table, and each row again in at least three domains that are not software: a client quote waiting on a signature, a supplier order, a contractor booking, a hire. The fixtures read the rule table and `stuck::LIMITS` and never restate them.

**Twelve variants per row.** Each must pass:

1. Raised once, on the first tick past its limit, under its reason, raised to the right party, with the right action.
2. Not raised one second before the limit.
3. A moving event before the limit: nothing raised.
4. A non-moving event instead (a rerun, an unrelated change): still raised.
5. The same events replayed twice: nothing new raised.
6. Events out of order, within their `rev`s: the same verdict.
7. A daemon restart between the last event and the limit: raised on time, from the store.
8. A crash between `posting` and `posted`: posted exactly once.
9. A moving event after the raise: cleared, with the event recorded.
10. A second reason on the same piece of work: one stall, both reasons listed.
11. A `no_ai` item: raised, named only as a private item.
12. A name claimed by two open items: tied to neither.

**Properties.** Random event streams over random items, 10,000 or more a run, must hold:

- never two open stalls for one anchor and reason;
- `next_stuck_at` equals the earliest `stuck_at` found by brute force;
- every stall raised has a passed limit and no moving event after its last one;
- a moving event for a raised row always clears it;
- replaying any prefix and then the rest gives the same stalls as one replay;
- a learned limit stays between its floor and its ceiling.

A failing seed becomes a fixed case.

**Mutation.** Each row's condition, its moving events and its limit are removed or loosened one at a time, and at least one test must go red. A mutation that survives is a missing test.

**Asks.** A public set of written turns, including some that are not software, each labelled ask or not ask, replayed through the rules. The precision and recall at the confidence line are reported beside the gate. The real figures come from the person's transcripts, counts only.

**Chat.** A headless rehearsal, several runs over a scratch brain in a single process per run, covers the brief line, the `due` section, the live-session line and its once-only rule, a session reporting a stall it found unasked, and "not stuck" said in chat reaching the feedback loop.

### The real set

The 8 December count stays private and outside the repository, as `docs/release.md` says cases do. It is held in the `cases` table's shape. Every case is raised under its reason. Over a replayed real week, raises come to at most 10% more than the cases, with each extra listed by its keys so that someone reads it.

### The feedback loop: every session is a tester

Robin runs close to 100 sessions at a time. Each of them meets stalled work in the course of its own job, and each sees what brain raised. That is the test set growing every hour, if brain listens.

- **Reports come through a tool that already exists.** `report_miss` gains two kinds: `stuck_missed` (work found stopped that brain did not raise) and `stuck_wrong` (a raise that was wrong, early or aimed at the wrong party). The call is named in the instruction sentence that already fires when a session reads `due`, because a separate line got 0 of 8 unasked calls and the trigger sentence got 5 of 5. The sentence is rehearsed, and its cost is paid within the 2048-character limit.
- **A report becomes a case at once.** brain stores the keys, the events it held for them and the verdict it gave, never the text. It replays the case against the current rules straight away. Reports from many sessions on the same anchor are one case with a count, so a hundred sessions finding the same stall weigh more than one.
- **A case that brain now gets right closes itself.** One that still fails stays open.
- **Open cases feed a fix pipeline.** When open cases exist, brain scrubs them into public fixtures (keys renamed, times shifted, sources generalised) and puts one line in the person's brief: "N stuck-work cases wait for a fix run. Start one?" On a yes, a run starts. It adds the fixtures as failing tests, changes a rule row, a limit floor or an ask rule, and opens a pull request that waits for the person's review like every factory pull request. Nothing reaches the repository without that yes.
- **The loop is tested end to end.** A fixture session reports a miss, the case is stored with no text, replayed and found open, scrubbed with no original key left in it, and offered in the brief. A second report on the same anchor raises the count and adds no case.

The pipeline needs the factory to take brain runs, which it does not today (self-queue refuses on brain). That is omit-side work, in its own plan, and the scrubbing and the brief line do not wait on it.

## Slices in this minor

Everything earlier held as "not goals" is built, as slices under the same minor version. Each slice is its own plan and its own release.

1. **Core.** Items, the rule table, learned limits, ties, the clock, raising in chat, the harness. Brain's own items: sessions and needs.
2. **Pushed sources.** The pushed source shape, `item` and `names`, and omit's code-host mapping (omit-side plan).
3. **Asks from sessions.** The transcript pass, the ask rules, the auto-save line and the chat question.
4. **The feedback loop.** `report_miss` kinds, cases, scrubbing, the brief line and the fix run.
5. **Goal dates in handoffs and prompts.** Reading the dates a session's own handoff states. This changes the dropped asks ruling that private session files are not read, so it carries the change into that spec.
6. **Acting on a stall, with a yes.** brain offers the action in chat and, on the person's yes, does it: restarts a stopped session, posts the nudge, asks the source to close a replaced item. Nothing is done without the yes (Vision 6).
7. **The phone.** Stalls are rows in `activity.db`, so they reach the phone when sync does. No public line claims the phone before then (Vision 8).

Two former not-goals I have not made slices, because each meets an earlier ruling of Robin's (Settled 4 and 5).

## Calls (mine, unless the person corrects them)

1. Each row's limit is learned: the 90th percentile of the last 50 waits, between the row's floor and 7 days, the floor until 20 waits. The numbers are measured on the real set before release.
2. A piece of work is raised as one stall, keyed by its anchor and its highest reason.
3. brain knows no source's vocabulary. Items have one generic shape, and sources map onto it.
4. Ties come only from names a source states or text contains, and an ambiguous name ties nothing.
5. Only moving events move an item, and a source says what is progress.
6. A source's record carries the whole state of its item, so neither brain nor the source calls the service back.
7. Raises show keys, names, the reason and `why`, never titles, until hours' filter lands.
8. The person sees stalls only in chat: the brief, `due` and one line in a live session. Sessions get posts.
9. Asks are found in the person's own session turns by mechanical rules. A confident ask is saved; an unsure one is asked about in chat first; the line is set from the person's answers.
10. Misses and wrong raises come from any session through `report_miss`, become cases at once, and feed a fix run that starts on the person's yes.
11. Release as a minor, after sources slice 1, with each slice above as its own release inside it.

Settled 1, answered on the walk: work asked for is what the person asked for in their sessions, found by mechanical rules, saved when confident and asked about when not, plus the items their sources push and their needs.

Settled 2, answered on the walk: in chat, since chat is the only way the person reaches brain.

Settled 3, taken at its recommendation (8 Dec 13:57): needs that reach their end day. The needs-in-brain spec closes such a need quietly as expired. Recommendation: the need is raised once as stuck instead, as "the ask went" when an item it names is still open and "asked long ago" otherwise. It then closes as the needs spec says, or when the person answers. Because this changes the needs spec's daemon pass, the change goes into the needs spec when either is planned. Alternative: plain expiry, which drops those two rows' need cases. (Asked 8 Dec 13:04.)

Settled 4, taken at its recommendation (8 Dec 13:57): a model reading stalls and asks. The former not-goal "any model" is held. Session transcripts are chats, and chats stay out of AI until the commercial plan, with WhatsApp the only lift so far (4 Dec). Recommendation: mechanical rules only in this minor. A model-read slice waits on your lift for session transcripts.

Settled 5, taken at its recommendation (8 Dec 13:57): polling. The former not-goal "brain polling any service" contradicts your 12:52 rule. Recommendation: it stays out, and a source that goes silent is a raised stall.
