# Stuck work: brain notices that work the person asked for has stopped, and raises it before they ask

Status: spec, not built. 8 December 2026. Written against `origin/main` at `b9c9f4f`. One cold review, its findings folded in. Builds on three specs: dropped asks (built, `docs/omit/specs/2026-12-07-dropped-asks-design.md`), needs in brain (designed, branch `worktree-needs-in-brain-spec`) and sources (designed, branch `worktree-brain-sources-spec`). Its test set is a private count of 59 stalled pieces of work, taken on 8 December (Why, below).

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

## Vision

Robin's words, 8 December: brain's point "as a context layer is to help them stay on top of things", and stuck work is "something business owners care a lot about". On how: "swap to event driven / webhooks ... as opposed to watching which burns tokens" (12:52).

- **2, never in the way, always helpful.** brain raises nothing while work moves. It raises only when an expected event has not come. Each stall is raised once, at the top of `due`, with the one action that unsticks it. Robin's rule for when: before the person has to ask.
- **3, no commands.** The normal path is `due` and a post to whoever owns the fix. Nobody tags work or registers it. brain finds it from what the sessions and services already say.
- **Event driven, never a poll.** Every change reaches brain as an event: a file the vault watcher already sees, or a line a followed source prints as it happens. brain keeps one clock, and it fires only to notice an event that did not come: the earliest moment a piece of work would count as stopped. brain never asks a service "anything new?" on a timer.
- **5, local first.** Work items, their events and every raise stay in brain's data folder. brain makes no network call for them. The source program the person runs holds its own credentials, as in the sources spec.
- **6, text is data.** A post or a pull request title that says "done" closes nothing. Only an event of the right kind moves an item: a merge, a close, a push, a read.
- **7, every miss joins the test set.** Robin's rule: every stall found by hand and not by brain becomes a case. The count of 8 December is the first set.
- **4, work first.** Done means every item in the first set is raised when it is replayed, with nothing else raised, before any of it is polished.

## Done means

1. Replaying the events of the 8 December set (Proof) raises every case under its stated reason. When each case gets a moving event before its limit, nothing is raised.
2. On the first `brain stuck tick` after a stall's limit has passed, the stall leads `due`, shown with its reason, its owner and its one action, and followed by a count of the others. When nothing is stuck, every `due` reply is byte for byte what it is today.
3. Each stall goes once as a post to whoever owns the fix (Raising). A crash never posts it twice.
4. Stuck work adds one term to the daemon's sleep: the earliest `stuck_at`. It adds no period of its own. `next_stuck_at` is a pure function, tested by itself.
5. A followed source that goes silent past its limit is raised as a stall of its own ("no lines from github since <time>"). Silence never reads as "nothing is stuck".

## What brain tracks

### Work items

A **work item** is one open thing that someone owes. This version has three kinds, each keyed the way its own source keys it:

- **A pull request**: `pr:<owner>/<repo>#<n>`, from a followed source (below).
- **A worker**: `worker:<name>`, any reader name in rooms, normalised by `asks::name` (`asks.rs:17`). brain does not know what a lane is, so it needs no lane concept. A worker is a named session that reads rooms. A successor reads under the same name, as dropped asks already relies on.
- **A need**: `need:<key>`, from the needs-in-brain files.

Asks between sessions are not work items. Slips already raises those (`slips.rs`), and an ask ties into a piece of work only through the keys its text names.

### Ties

Items are tied only by keys that appear in text brain already reads. brain never ties them by similarity (sources spec, Ruling 3).

- **A post or a need that names a pull request** ties it. The name can be a URL, `<owner>/<repo>#<n>` or `<repo>#<n>`. A bare `#<n>` ties only when exactly one followed repo has an open pull request with that number. Otherwise it ties nothing.
- **A pull request is owned by the worker** whose post first named it. A later post naming it from another worker moves the ownership to that worker.
- **A record whose `state.replaces` names a pull request** ties the two as replaces and replaced.

A **piece of work** is a set of items joined by ties. Its **anchor** is the oldest item key in the set, and the anchor does not change when keys join. A piece of work is raised as one stall, so the iOS app is one stall: "#1100 waits on Robin's go; its owner stopped reading 4 Dec".

### Events, and which events move what

Each item keeps its last moving event and the time of it. Events reach brain three ways:

- **Room posts.** The vault watcher already sees every `.md` under `rooms/` within about half a second (`daemon.rs:863-871`). Today such an event triggers only a reindex. This spec adds one handler that reads the post's author and the keys it names.
- **Need files.** Opening, re-asserting, closing and expiring, through the same watcher.
- **Pull request records.** These come from a followed source (below).

Reader stamps sit in the data folder, not the vault (`room.rs:25, 416-421`). The watcher does not see them. brain reads a worker's stamp only when that worker's `stuck_at` comes due. A read newer than the worker's last event counts as a moving event, and its `stuck_at` moves forward.

An event moves an item only when it is of a kind that can unstick that item's state. Other events are recorded and move nothing. This stops a nightly check rerun or a bot relabel from hiding a conflicting pull request.

| reason | state | moved by | quiet limit | owner of the fix |
| --- | --- | --- | --- | --- |
| 1, owner stopped | an open pull request whose owning worker has read nothing | that worker reading again; the pull request merged or closed | `LIVE` (2 h, dropped asks) | whoever ran the worker, so the post goes to the slips room |
| 2, waits on the person, nobody asked | a pull request with `merge_by: person` that is green, mergeable and not merged, with no open need tying to it | a need naming it; a merge; a close; a push | 1 h | the person |
| 2, the ask went | a need that closed or expired while an item it ties is still open | that item's merge or close; a new need naming it | none, raised at once | the person |
| 3, marked but cannot move | a pull request carrying a label in `state.merge_label` that is conflicting, red, has `review: stale`, or has a `base` that is another open pull request's `head` | a push; the label removed; a merge; a close; the base merged | 24 h | the owning worker |
| 4, past its date | an open need whose `by` time has passed | the need closed or re-asserted | its `by` | the person |
| 5, replaced, still open | a pull request that an open or merged record `replaces` | a close or a merge | 24 h | the owning worker |
| 6, asked long ago | a need reaching its end day with no answer (Open question 3) | an answer | its end day | the person |
| source silent | a followed source | any line, a heartbeat included | 3 h | the person |

Every case in the 8 December set falls under one of these reasons. The two cases the Why section counts as "a goal date passed in a session" are raised by reason 1, because their workers stopped. A goal written in a handoff file is not read (Not goals).

The limits are named constants (`stuck::LIMITS`). The fixture reads them rather than restating them, so changing one after measuring changes the fixture with it.

### Store and clock

`activity.db` gains migration `0006_stuck.sql`, with two tables:

- `work`: `key` (primary), `kind`, `state`, `owner`, `anchor`, `last_event`, `last_event_at`, `stuck_at`.
- `stuck`: `id, at, anchor, keys, reason, owner, mover, action, posting, posted, cleared, cleared_by`. It is unique on `(anchor, reason)` while `cleared` is null.

Pull request records are items in the store, written by `items::take` (sources). `work` holds only what stuck work works out from them. It is kept across restarts. At start, the daemon reads the earliest `stuck_at` from it, so nothing is replayed.

`next_stuck_at(work)` is a pure function: the earliest `stuck_at` among open items. The daemon loop already sleeps until the earliest of its own deadlines (`daemon.rs:797-812`), and this adds that one term. When it comes due, a thread runs `stuck::tick`. The tick looks only at items whose `stuck_at` has passed: it re-reads their workers' stamps, raises what is still stopped and moves the rest forward. A hidden CLI command, `brain stuck tick`, runs the same tick on a given clock, so tests and the replay never need the daemon. Nothing asks GitHub anything.

### Raising

A piece of work raises its highest reason, in the order of the table. Its other reasons are listed in the same row. Then:

1. **`due` gains a "Stuck" section, first in the reply.** It shows the worst stall in full: the keys, why it stopped, since when, the owner of the fix, the one action, and whether the person must act. Then "and N more stuck". The order is stalls whose owner of the fix is the person first, then by age. `due` gains `skip`, as needs-in-brain designs it; whichever of the two specs lands first adds it. When both specs have landed, "Stuck" comes before "Needs you", because a stalled need is listed only under Stuck. `brain due --json` gains a `stuck` array. The session-start brief shows the top stall as its first line.
2. **One post to the owner of the fix**, through the slips posting path as a new kind `stuck`, with frontmatter `stuck_of: <stuck id>`. `posting` is set before the write and `posted` after it. A tick posts a row whose `posted` is empty only if its room holds no post with that `stuck_of`, so a crash never posts twice. The room: the owning worker's home room while that worker is live; otherwise the configured slips room (`config.rooms.slips`, `config.rs:52-59`); otherwise nothing is posted and the stall is in `due` only.

**What a raise says.** It names items by their keys and its reason only. Until hours' name filter lands, a pull request's title and link are not shown to agents (sources spec, Ruling 4 and Question 4). A key such as `robinslange/omit-monorepo#1100` is enough to act on. An item marked `no_ai` is named only as "a private item from <source>".

A stall **clears** on a moving event for its state, as the table says. The clear is recorded with the event that did it. If the same piece of work later stops for another reason, that is a new raise.

## A followed source: lines as they happen

The sources spec runs a program every 15 minutes, and each run ends with a cursor. That is a poll. This spec adds a second shape, a **followed source**. It changes the sources spec's Ruling 1 directly: the change is made in that spec in the same pull request that builds it, and this paragraph says what changes.

- **The program is started once and keeps running.** It has no time limit. It prints record lines as events arrive, a cursor line whenever it likes, and a `{"heartbeat": "<time>"}` line at least every hour, so a quiet weekend is not taken for a dead source.
- **Each line is taken on its own**, in its own store transaction, as it arrives. A cursor line stores the cursor.
- **A line with a field or key kind this brain does not know** stops the source at that line. The lines before it stay taken and the cursor stays where it was. The source is named once as needing a brain update. After the update it restarts from the cursor, so no line is lost.
- **If the program ends**, brain restarts it from its cursor after a growing wait: 1 s, doubling, at most 10 minutes. Three restarts within an hour are a failure, and the source is named in the brief and in `brain status`, as Ruling 1 does after three failed runs.
- **Adding, removing, the yes window, privacy and the record shape** stay as Ruling 1 and Ruling 2 have them.

The followed shape is built here, after sources slice 1, which gives `items::take`. It is not in slice 1.

brain still opens no port. Pushes are kept where the person already keeps them, and the followed program reads them over one open connection. For omit, that place is core's event intake (`GITHUB_PRESET`, omit-monorepo `packages/events/src/presets.ts:3`). On 8 December two things were missing. No GitHub event had reached omit's event log, and the preset maps no check, review or status events. The omit side is its own plan in omit-monorepo:

- the repos' webhooks;
- the missing event kinds;
- a stream endpoint for the program;
- the fields below.

The relay owes the fields that GitHub's webhooks do not carry. On an event, it asks GitHub's API for the state of that pull request. When a base branch moves, it does the same for each open pull request on that base. Pull requests turn conflicting when main moves, and webhooks do not say so. That is a call made on an event, never on a timer.

The record for a pull request event:

```json
{"id": "robinslange/omit-monorepo#1100", "rev": "2026-12-07T05:12:00Z", "at": "2026-12-07T05:12:00Z",
 "about": [{"pr": "robinslange/omit-monorepo#1100"}],
 "state": {"open": true, "draft": false, "mergeable": "conflicting", "checks": "green",
           "labels": ["queue"], "merge_label": "queue", "review": "required",
           "head": "worktree-ios-phase0-device-key", "base": "main",
           "merge_by": "person", "replaces": [], "last_commit": "2026-12-03T09:30:00Z"}}
```

Three new parts come with this record:

- `state` is a new optional record field: a flat map that only stuck work reads. Its keys are the ones shown above.
- `merge_by` is `person` when the repo's rules need the person's review or label to merge. It is `queue` or `anyone` otherwise.
- `replaces` holds the keys the pull request's body states it replaces, using the phrases "replaces", "replacing" and "supersedes" followed by a key. The relay parses these, not brain.

`pr` is a new `about` key kind. `pr:<owner>/<repo>#<n>` is the one spelling used throughout this spec.

## Proof

`scripts/stuck-replay.py` builds a scratch brain with its own `HOME`, never the live data folder. It lays down a hand-written public fixture, then replays the fixture's events in order on a fixed clock. After each event it runs `brain stuck tick` through the built binary. The fixture holds one case per row of the reasons table:

- a worker that stops reading while it owns an open pull request;
- a `merge_by: person` pull request that is green with no need;
- a need closed while the pull request it names is still open;
- a merge label on a conflicting pull request;
- a merge label on a pull request based on another open pull request's head;
- a need past its `by`;
- a pull request that a later record replaces;
- a need that reaches its end day unanswered;
- a followed source with no line for 4 hours.

Every case must pass:

- It is raised once, on the first tick past its limit, under its reason, with the right owner and action.
- A second replay of the same events raises nothing new.
- For every case, one moving event is added before the limit, and the replay must then raise nothing.
- For every case, one non-moving event is added instead (a check rerun, an unrelated label), and the stall must still be raised.
- `next_stuck_at` is tested alone on the same fixture.

The real set stays private and outside the repository, as `docs/release.md` says cases do. It is the 8 December count, held in its own shape: `brain stuck cases --into <file>` writes each stall with its keys, its reason and the events brain saw. `stuck-replay.py --cases <file>` replays it. The bar before release has two parts. Every case is raised under its reason. Over a replayed real week, raises come to at most 10% more than the cases, with each extra listed by its keys so that someone reads it. Every stall later found by hand joins the file (Vision 7).

## Not goals

- **Spotting asks in the person's chat.** An ask typed in a session that never became a pull request, a need or a "For" post is not seen in this version. The next version starts from a count of how often that happens (Open question 1).
- **Reading handoff files, prompts or any session's private files.** A goal date written only in a handoff is not seen (dropped asks rules the same).
- **Judging text.** No post's words decide a state. "Done" in a post moves nothing; only the event kinds in the table do.
- **A phone surface.** brain reaches no phone yet. Stalls are rows in `activity.db`, so they travel when sync does. No public line claims the phone before then (Vision 8).
- **Acting on a stall.** brain merges, labels, restarts and closes nothing.
- **Any model.**
- **brain polling any service.** A source that stops is a raised stall, not a reason to poll.

## Calls (mine, unless the person corrects them)

1. The quiet limits are those in the table, named in `stuck::LIMITS` and measured on the real set before release.
2. A piece of work is raised as one stall, keyed by its anchor and its highest reason.
3. A worker is any reader name. brain learns nothing about lanes.
4. Ties come only from stated keys. A bare `#n` ties only when it is unique among followed repos.
5. Only moving events, per state, move an item.
6. Pull request state comes from a followed source, which changes sources Ruling 1. The omit relay calls GitHub's API when an event arrives, never on a timer. This is omit-side work in its own plan.
7. Raises show keys and reasons, never item titles, until hours' filter lands.
8. A stall is posted to the owning worker's home while it is live, else to the configured slips room, else it appears in `due` only.
9. Release as a minor, after sources slice 1.

Open question 1: what counts as work the person asked for in the first version. Recommendation: open pull requests in the repos they said yes to, workers and needs, tied by stated keys. That covers every case in the 8 December set. Asks typed in chat that became nothing come in a later step, after measuring how often that happens. (Asked of Robin through the chief of staff, 8 Dec 13:04.)

Open question 2: where a stall shows. Recommendation: first in `due`, plus one post to the owner of the fix. Alternative: `due` only, which drops Raising step 2 and the `posting` and `posted` columns. (Asked 8 Dec 13:04.)

Open question 3: needs that reach their end day. The needs-in-brain spec closes such a need quietly as expired. Recommendation: the need is raised once as stuck instead. That is reason 2 when an item it names is still open, and reason 6 otherwise. It then closes as the needs spec says, or when the person answers. Because this changes the needs spec's daemon pass, the needs plan and this one must not build opposite rules. The change goes into the needs spec when either is planned. Alternative: plain expiry, which drops reason 6 and the second reason 2 row. (Asked 8 Dec 13:04 for needs whose work is still open; widened here to every need.)
