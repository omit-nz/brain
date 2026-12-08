# Stuck work: brain notices that work the person asked for has stopped, and raises it before they ask

Status: spec, not built. 8 December 2026. Written against `origin/main` at `b9c9f4f`. Builds on three specs: dropped asks (built, `docs/omit/specs/2026-12-07-dropped-asks-design.md`), needs in brain (designed, branch `worktree-needs-in-brain-spec`) and sources (designed, branch `worktree-brain-sources-spec`). Its test set is a private count of 59 stalled pieces of work, taken on 8 December (Why, below).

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
- **Event driven, never a poll.** Every change reaches brain as an event: a file the vault watcher already sees, or a line a held source prints as it happens. brain keeps one clock, and it fires only to notice an event that did not come: the earliest moment a piece of work would count as stopped. brain never asks a service "anything new?" on a timer.
- **5, local first.** Work items, their events and every raise stay in brain's data folder. brain makes no network call for them. The source program the person runs holds its own credentials, as in the sources spec.
- **6, text is data.** A post or a pull request title that says "done" closes nothing. Only an event of the right kind moves an item: a merge, a close, a push, a read.
- **7, every miss joins the test set.** Robin's rule: every stall found by hand and not by brain becomes a case. The count of 8 December is the first set.
- **4, work first.** Done means every item in the first set is raised when it is replayed, with nothing else raised, before any of it is polished.

## Done means

1. Replaying the events of the 8 December set (Proof) raises every case under its stated reason. While a piece of work moves, nothing is raised.
2. A stall reaches the top of `due` within one minute of its quiet limit passing. It shows in full with its reason, its owner and its one action, followed by the count of the others. With nothing stuck, every `due` reply is byte for byte what it is today.
3. The same stall goes once as a post to whoever owns the fix, through the slips posting path that already exists.
4. The daemon wakes for stuck work only on an event, or at the earliest quiet limit among open items. An idle hour with no events and no limit due costs no wake-up.
5. A source that stops sending events is raised itself once its own quiet limit passes ("no GitHub events since <time>"). Silence never reads as "nothing is stuck".

## What brain tracks

### Work items

A **work item** is one thing that is open and owed: a pull request, a session's lane, a need, or an ask between sessions (dropped asks, already built). Its key is the one its source gives: `github:<owner>/<repo>#<n>`, `lane:<name>`, `need:<key>`, `ask:<post id>`.

Items are **tied** only by keys stated in text brain already reads, never by similarity (the sources spec's Ruling 3):

- a room post or a need that names `#1100`, `<repo>#50` or a pull request URL ties to that pull request, with the repo resolved from the post's room or the session's folder when the text gives only `#<n>`;
- a lane is tied to the pull requests its posts and its handoff prompt name;
- a pull request whose body says it replaces `#948` ties both as replaces and replaced.

A **piece of work** is a set of items joined by ties. It is open while any of its items is open. It is the thing raised, so the iOS app is one stall ("#1100 waits on Robin's go; its lane stopped 4 Dec"), not three.

### Events

Each item keeps its last event and when it happened. The events are:

- **Room posts and reader stamps.** These come from the vault watcher, which already sees every `.md` under `rooms/` within about half a second (`daemon.rs:863-871`). Today such an event triggers only a reindex. This spec adds one handler for stuck work.
- **Needs.** Open, re-assert, close and expire, from the needs-in-brain files (the same watcher).
- **Pull request events.** Opened, pushed, label added or removed, check finished, review, merged, closed. These come from a **held source** (below).

### State and quiet limit

From its last events, each item has a **state** and a **next mover**. Each state has a **quiet limit**: how long it may sit with no event before it counts as stopped.

| state | next mover | quiet limit |
| --- | --- | --- |
| a lane with work left (its last post is not a finish) | the lane | `LIVE` (2 hours, dropped asks) since its last read anywhere, and no successor has posted |
| a pull request green, mergeable, not merged, and its repo's merge needs the person | the person | 1 hour, and no open need ties to it |
| a pull request carrying a merge label that cannot merge (conflict, red, stale approval, base unmerged) | its owner | 24 hours |
| a pull request with no commit and no tied lane | nobody | 24 hours |
| a need, open | the person | its `by` time, then 7 days past `by` (reason 6) |
| a need closed or expired while a tied item is still open | the person | none: raised at once |
| a goal date in a lane's handoff (`by <day> <time>`) | the lane | the date |
| an item tied as replaced while still open | its owner | 24 hours |
| a held source | the source | 24 hours since its last line |

These numbers are calls (below), and the replay measures them before release.

### The clock

Each open item stores `stuck_at`, its last event plus its quiet limit. The daemon loop already sleeps until the earliest of its own deadlines (`daemon.rs:797-812`). This spec adds one term to that minimum: the earliest `stuck_at` among open items. At that moment, the daemon checks only the items whose `stuck_at` has passed. Any event on an item moves its `stuck_at` forward, or clears the item. No pass walks every item, and nothing asks GitHub anything.

### Raising

A stall is raised once per piece of work and reason. It is recorded in `activity.db`, table `stuck` (migration `0006_stuck.sql`): `id, at, work (the item keys), reason, owner, mover, action, raised, cleared`, unique on `(work, reason)` while not cleared. Then:

1. **`due` gains a "Stuck" section** at the top. It shows the worst stall in full (what, why it stopped, since when, who owns the fix, the one action, and whether the person must act), then "and N more stuck". Order: stalls whose mover is the person first, then by age. `skip` moves down the list, as needs-in-brain designs it for needs. With nothing stuck, the section is absent and the reply is unchanged, so the `assert_eq!` tests in `tests/it/due.rs` pass as written. The session-start brief shows the same top line.
2. **One post to the owner.** It goes to the owner's home room, or to the slips room when the owner is gone or nobody owns the fix. It uses the slips path (`slips.rs`, room choice at `slips.rs:286-292`) as a new kind `stuck`, with `posting` and `posted` so a crash never posts twice.

A stall **clears** when any event moves its work: a push, a merge, a close, the lane's successor posting, or a need answered. Clearing is recorded with the event that did it. A later stall of the same work for another reason is a new raise.

## How pull request events reach brain: a held source

The sources spec runs a source program every 15 minutes and expects the run to end with a cursor. That is a poll. This spec amends Ruling 1 with a second shape:

- **Held.** The program is started once and stays running. It prints record lines as events arrive, with a cursor line whenever it likes. brain takes each line as it comes, through the same `items::take`. If the program ends, brain restarts it from its last cursor after a growing wait (1 s, doubling, at most 10 minutes). When it starts, it may print what it missed since the cursor. Everything else in the contract holds: the record shape, revisions, keys, privacy and the yes to add it.

brain still opens no port (sources Not goals). Pushes are held wherever the person already keeps them, and the held program follows them over one open connection. For omit, that place is core: its event intake already maps GitHub webhooks (`packages/events` in omit-monorepo, `GITHUB_MAPPING`). On 8 December no GitHub event had reached omit's event log, so the repos' webhooks and a stream endpoint for the program are omit-side work. That work goes in its own plan in omit-monorepo. Another person's relay can be anything that holds the events and keeps a connection open.

The program prints one record per pull request event:

```json
{"id": "pr:robinslange/omit-monorepo#1100", "rev": "2026-12-07T05:12:00Z", "at": "2026-12-07T05:12:00Z",
 "title": "feat(ios): Face ID decides approvals", "link": "https://github.com/...",
 "about": [{"pr": "robinslange/omit-monorepo#1100"}],
 "state": {"open": true, "draft": false, "mergeable": "conflicting", "checks": "green",
           "labels": ["queue"], "review": "required", "base": "main", "last_commit": "2026-12-03T09:30:00Z"}}
```

`state` is one new optional record field, a flat map that only stuck work reads. A key it does not know is kept and ignored. `pr` is a new `about` key kind. Under the sources rule, a key kind brain does not know holds the whole run, so `pr` ships in the same release that reads it.

## Proof

`scripts/stuck-replay.py` builds a scratch brain (its own `HOME`, never the live data folder). It lays down a hand-written public fixture, then replays its events in order on a fixed clock through the built binary. The fixture holds one case per reason:

- a lane that stops with a tied pull request open, and no successor (reason 1);
- a green pull request whose merge needs the person, with no need (reason 2);
- a need closed while its pull request is still open (reason 2);
- a merge label on a conflicting pull request, and on one stacked on an unmerged base (reason 3);
- a need past its `by` time, and a lane goal date passed (reason 4);
- a pull request replaced by a later one (reason 5);
- a need open seven days past `by` (reason 6);
- a held source that goes silent for 25 hours.

Every case must pass. Each is raised once, within one minute of its limit, under its reason, with the right owner and action. A second replay of the same events raises nothing new. Then, for every case, one moving event (a push, a merge, a successor's post) is added before the limit, and the replay must raise nothing. While items move, the daemon is woken only by events and by the earliest `stuck_at` (counted in the test).

The real set stays private and outside the repository, as `docs/release.md` says for cases. That is the 8 December count, one case per line, in the shape `brain slips cases` uses. `stuck-replay.py --cases <file>` replays it. Bar before release: every case raised under its reason, and at most 10% more raises than cases over a replayed real week, each extra listed by title so it is read. Every stall later found by hand joins the file (Vision 7).

## Not goals

- **Spotting asks in the person's chat.** An ask typed in a session that never became a lane, a pull request, a need or a "For" post is not seen in this version. The next version starts from a count of how often that happens. Open question 1.
- **A phone surface.** brain reaches no phone yet. Stalls are rows in `activity.db` and lines in `due`, so they travel when sync does. No public line claims the phone before then (Vision 8).
- **Acting on a stall.** brain says what is stuck, who owns the fix and the one action. It merges, labels, restarts and closes nothing.
- **Any model.** Every state, limit and reason is a rule over events and is tested deterministically.
- **Polling GitHub, or any service.** A held source that cannot connect is a raised stall, not a reason to poll.
- **Rewriting the needs list.** Needs stay the needs-in-brain design. This spec only changes what happens when a need expires (Open question 3).

## Calls (mine, unless the person corrects them)

1. The quiet limits in the table: `LIVE` for lanes, 1 hour for "waits on the person and nobody asked", 24 hours for pull requests and sources, the need's own `by` time. Each is measured on the real set before release.
2. A piece of work is raised as one stall, not one per item.
3. Ties come only from stated keys: `#n`, URLs, lane names, need keys, "replaces". A bare `#n` resolves to the repo of the room's or session's folder. A `#n` brain cannot resolve ties nothing.
4. Pull request events arrive through a held source, which amends the sources spec. brain opens no port, and the relay is omit-side work in its own plan.
5. Raises reuse the slips posting path and room choice, as a new kind `stuck`. `due` gains the section; the brief gets the top line.
6. Release as a minor, after sources slice 1, since it needs `items::take` and the held shape.

Open question 1: what counts as work the person asked for in the first version. Recommendation: every open pull request in the repos they said yes to, every lane and every need, tied by stated keys. That covers every case in the 8 December set. Asks typed in chat that became nothing come in a later step, after measuring how often that happens. (Asked of Robin through the chief of staff, 8 Dec 13:04.)

Open question 2: where a stall shows. Recommendation: at the top of `due`, plus one post to whoever owns the fix. Alternative: `due` only. (Asked 8 Dec 13:04.)

Open question 3: needs that expire. The needs-in-brain spec closes a need as expired after its end day. Recommendation: when a need's end day passes and an item tied to it is still open, the need is not quietly closed. It is raised as stuck (reason 2) until its work closes or the person closes it. Alternative: plain expiry. (Asked 8 Dec 13:04.)
