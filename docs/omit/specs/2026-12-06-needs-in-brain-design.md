# needs in brain: what needs Robin is a brain note that closes itself or expires

Status: design, not built. 6 December 2026. Written against `origin/main` at `42a9a6d`. Spec only: nothing is built until Robin walks it.

## Why

Robin's needs list lives in `~/.omit/needs/needs.json`, written by `omit needs add` and shown by `omit needs watch` in a Rex pane. On 6 December it held 72 items. Robin: "the current needs list is very outdated ... i don't find myself using it often."

What the file showed that night, counted from `needs.json` before the cull:

- 0 of 72 items had a `doneWhen`. The omit tool already takes `--done-when "shell line"` and has `omit needs sweep`, which runs every check and closes on exit 0 (`plugins/omit/lib/commands/needs.mjs`). Nothing made a writer give a check, so the sweep had nothing to run.
- 64 had a `by` time and 8 had none. A `by` time marks an item late but never closes it.
- 59 were written by the chief of staff, 49 carried a `run` line to paste. Most were walks, calls and yes or no questions: things only a person's answer can settle, and the answer was recorded nowhere the list looked.
- A haiku "needs keeper" passed every 30 minutes from 13:41 to 19:41 and closed nothing. A model over items that carry no check cannot tell what is true. The fault is in the write, not the reader.
- The chief of staff keeps a second list of what is pending in brain's room `chief-pending` (`chief-state.mjs need|done`, 695 posts), so one fact lives in two stores.
- The chief culled 49 stale items by hand that night (snapshot `~/.claude-bot/reports/2026-12-06-needs-snapshot-before-cull.json`). Cleaning by hand is what fails to repeat.

The surface is the other fault. The Rex pane is a place Robin does not look. He asks Claude things all day, and brain's `due` tool is already what a session calls when he asks what needs his attention.

## Vision

Serves never in the way (2: a daemon pass does the closing and expiring, nothing waits on a hook, and a session is shown one need, not the list), no commands (3: the normal path is an agent tool; Robin types nothing), a recall regression is a top bug (7: needs add a section to `due` only when one is open, so every existing `due` reply is byte for byte what it was), and make it work then right then fast (4: deterministic checks first, the model step only after the real list shows how many needs they leave). Local first (5): brain writes only files it made, in a folder of its own, and a file check reads whether a path exists and never its contents. Consent (6): nothing leaves the machine, and a close is said and undone, never silent. Bends nothing in the Vision.

## Done means

1. A need cannot be written without an end. Every need has an end day (`review`): the `by` day when given, else 7 days out, never more than 30 days out. `need` refuses a call that asks for more. There is no way to write a need that never expires.
2. On a Mac with brain set up, a session that asks "what needs me?" calls `due` and gets the top open need in full, then how many more. Within one daemon pass of a need's `file` check passing or its end day passing, `due` no longer lists it, in either section.
3. Every close is named: who closed it, by which check or which answer, and the day. `need` with `reopen` undoes any close, and an expired need reopens with a new end.
4. The open items of `needs.json` (27 on 6 December, 7 with a `doneWhen`) are imported once, keyed by their key, so a second run changes nothing. Afterwards `omit needs add|done|list|sweep|watch` call brain, `needs.json` is no longer written, the Rex needs pane is retired, and the chief's Robin-facing entries in `chief-pending` go through `need`.
5. On a copy of the 6 December `needs.json`, the import leaves no need without an end, and the daemon pass, run on a clock set to 8 December, closes as expired every need whose end day is before 8 December and whose `file` check has not passed.

## What a need is

A Markdown file brain makes in `needs/` in the vault, beside `rooms/` and `0-inbox/`. The file name is the key. Its frontmatter:

```
id: <uuid v7>
title: GST from 1 Dec: two calls on old documents
owner: <me>
asked_by: chief of staff
said: 2026-12-04
review: 2026-12-11
by: 2026-12-10 18:00
check: owner gh pr view 1198 --json mergedAt
visibility: private
status: open
```

The file name is the key (`cfo-gst-two-calls.md`), stated once. `review` is the end day: the need expires when that day has passed (`review < today`). `by` is optional, when Robin should have done it, and ranks it. The body is the detail, and the `run` line when there is one, as the first fenced line. The writer of the file is brain, so principle 5 holds: it edits only files it made.

Why a file in the vault and not a new kind. `Kind` is `knowledge | rule | history` with a CHECK in `index2` (`brain-note/src/note.rs:12-48`, `0001_index.sql:16`); a fourth kind is a migration and a change to the pinned tool list for no reader's benefit. `status` (`open | done`) is already parsed from the file's frontmatter and held in the record with `status_at` (`note.rs:183-186`, `reindex.rs:846-879`), and nothing reads it yet.

A close rewrites the `status` line of the need's own file, and the record follows on the next reindex, the only way `store.notes.status` is written today. The own-store `close` that would set status without touching a file is unbuilt and still an open call (`docs/specs/2026-11-30-own-store.md:188`); its pre-store paragraph allows exactly this file write for a file brain made. When that `close` ships, a need moves to it. When the file and the record differ, the file wins, since the record is rebuilt from it.

The old "Due for review" section never lists a need: `Index::due` gains `AND path NOT LIKE 'needs/%'` (`brain-index/src/lib.rs:294-298`). This changes no existing reply, as no note sits under `needs/` before this ships. Needs have their own section, below.

Needs are found by search like room posts, kept out of the recent lists as `rooms/` is: the exclusion at `lib.rs:360` gains `needs/%`. They are private, never shared, never synced to a colleague.

## The checks

A check is one line, one of four kinds. brain runs two itself; the writer's side runs the other two.

| check | closes when | run by |
| --- | --- | --- |
| none (the end day) | `review < today`; every need has one | the daemon |
| `file <path>` | the path exists | the daemon |
| `answer` | any session records Robin's answer through `need` | that session |
| `owner <shell line>` | the owner's own sweep says so: the line is stored, never run by brain | the writer's sweep |

A `file` path has `~` expanded and `..` collapsed, then symlinks resolved, and it must still lie under home or the vault; anything else is refused when the need is written. Only whether it exists is read, never its contents.

The end day: the `by` day when given, else 7 days from the call, and no more than 30 days from the call in any case. This is the one place those numbers are stated.

PR state (merged, head moved) and any `gh` question are `owner` checks. brain makes no network call for them: its only network use is updates and the usage report (`crates/brain/Cargo.toml:33`), and a PR check is the writer's business. What brain adds is the rule the omit sweep lacks: an `owner` need that its sweep has not re-asserted by its end day expires. So a sweep that stops running does not leave a list true by accident; it leaves a list that empties.

`answer`: when a session settles a need Robin just answered ("yes, walked, go"), it calls `need` with `done` and the answer as the note. The instruction text that brain sends every session gets one line saying so, next to the line about `due`, and `brain/INSTRUCTIONS` is pinned in `tests/it/mcp.rs:18` and `src/mcp.rs:79`, so both change together. This is the one place the design leans on a session's behaviour, so the plan rehearses it (headless, several runs, one process per scenario) before it ships, in two shapes: Robin answers a need in the chat that listed it, and Robin answers in a fresh session that reached the need only through `due`. Each must close the need in at least 9 of 10 runs, or the line is reworded and run again. A need no session closes still expires, so the miss costs a stale line for at most its end day, not a false list for good.

## The tool

One new MCP tool, `need`, so the pinned list of fifteen becomes sixteen (the tool-list test, and the README's "fifteen tools" at line 83 with the cli test that reads it, change with it):

- open or re-assert: `key`, `title`, optional `by`, `check`, `detail`, `run`, `from`. Re-asserting a key keeps its first `said` and moves its end.
- close: `key`, `done: true`, `note` (the answer or the reason). Closing a need that is not open is refused.
- undo: `key`, `reopen: true`.

All three answer in plain words and say what changed. Before setup, `need` returns the setup offer like every other tool (`mcp.rs:720-722`). The CLI `brain need` exists for the omit plugin and tests, not for Robin (Vision 3). Writes take the same `import::LOCK` a capture takes (`capture.rs:194`).

`due` gains an optional `skip` beside `within_days` (`DueArgs`, `mcp.rs:623-626`). When open needs exist, the reply begins with a "Needs you" section: the top need and the count of the rest, before "Due for review". With none open the reply is unchanged, so every `due` test in `crates/brain/tests/it/mcp.rs` and `due.rs` keeps passing as written. The session-start brief that already reads `due` (`brief.rs:47-66`) shows the same top need. The word "open" already means a heading in `open.rs`; the section is named "Needs you" so the two do not meet.

## One ask at a time

Open needs are ordered by `by`, earliest first, a need with no `by` after all that have one, then by `said`. The first is shown in full: title, detail, the `run` line, who asked and when. The rest are one count: "and 6 more; ask for them". Robin can say "next" and the session calls `due` with `skip: 1`, then 2. The order is a plain sort, not a score, so it can be explained and tested; a ranking judgement waits for the real list.

## The daemon pass

A new `NEEDS_EVERY` of 60 seconds, in the loop beside `follow_memory`, copying the existing pattern (`daemon.rs:52-59, 682-684`). For each open need: if its `file` check passes or `review < today`, rewrite the `status` line of its file to `done` with the closer ("check: file" or "expired") and the day, as the tool's close does. It reads no model, makes no network call, and adds nothing to a hook. The pass takes `import::LOCK` as a capture does and waits for it up to a few seconds; if it still cannot, it leaves the need for the next turn and says so in the daemon log, so a held lock delays a close and never loses one (`follow_memory`'s `try_acquire` at `daemon.rs:350-352` would skip silently, so this pass does not copy it there).

## The model step (a call for Robin, below)

What the deterministic pass cannot settle is a need with an `answer` check that nobody answered, or an `owner` check whose writer has gone. Robin asked for a haiku reflex. brain has no model call today: `REGISTRY` in `brain-reflex` is empty (`brain-reflex/src/lib.rs:136`), and no crate names a vendor. A model that closes needs means an AI vendor reads need text, which VISION 5 allows only where the person said yes and never for no-ai content.

The recommendation is to ship the deterministic design first and add the reflex only if the real list needs it. After a week, count what the pass leaves open past its end plus what sessions closed by `answer`; if the share still stuck is large, the reflex judges those only, in the daemon, behind its own yes, from evidence it cites in the close note, and every close is a normal close that `reopen` undoes. The needs keeper failed because of what it was given, so give it nothing it cannot decide.

## Retiring the old stores

- `needs.json`: one import, then `omit needs add|done|list|sweep|watch` become thin calls to `need`. The sweep keeps running `owner` checks and calls `need` to close or re-assert. The file stops being written and is archived, not deleted.
- The Rex needs pane (`omit-run needs watch`): retired. No pane is open on the Mac now (35 blocks, none named needs).
- `chief-pending`: the entries that ask something of Robin go through `need`. The chief's own watches (`[watch-prs]`, read by `chief-sweep.sh:64`) are the chief's working state, not asks, and stay (a call below).
- The import takes the open items (27 on 6 December). An item with `doneWhen` imports as an `owner` check; one with `by` and nothing else keeps that `by` as its end; one with neither ends 7 days after the import. Nothing closed is imported. It is keyed by the item's key: a key already in `needs/`, open or closed, is left as it is, so a second run changes nothing and never reopens what was closed.

The omit side is a separate plan in `omit-monorepo` (the plugin paths are protected): this spec covers brain's half and names the contract.

## Not goals

- No phone surface. brain reaches no phone today (README lines 20-27 list sync as planned). Needs are notes, so they travel when sync does, and no public line claims it before then (Vision 8).
- No model in v1 (above).
- No ranking beyond the sort.
- No edit to any note brain did not make, and no network call for a check.
- No change to `Kind`, `index2` or any existing `due` reply.

## Tests the plan carries

Each ships red first, then green.

- A `by` beyond 30 days is refused; no `by` ends 7 days out; an `owner` need with no `by` ends 7 days out too.
- Re-asserting keeps `said` and moves the end; closing a closed need is refused; `need` before setup returns the setup offer.
- A `file` check closes on the pass after the file appears; a path that leaves home and the vault by `..` or a symlink is refused.
- A need with `review` yesterday is closed as expired by the pass, named so; one with `review` today is not; `reopen` restores it with a new end.
- A pass that cannot take the lock closes the need on a later turn and logs the wait.
- An expired or closed need is in neither the "Needs you" section nor "Due for review", and `due`'s counts exclude `needs/`.
- `due` with no needs is byte for byte the old reply (the existing tests, unchanged); with needs, the top one leads, the rest are counted, and `skip` moves down the order.
- The pinned instruction text, the sixteen-tool list and the README line move together.
- Ordering: earlier `by` first, no-`by` last, ties by `said`.
- Needs never appear in a colleague's search or a share (`--shared-only` finds none), and never in the recent lists.
- The import of a copy of the 6 December `needs.json`: every item has an end and no closed item comes across; a second run changes nothing, and a closed need stays closed.
- The two rehearsals above, each 9 of 10 headless runs.

## Calls for Robin, recommendation first

1. Reflex timing. Recommend: deterministic first, the reflex only after a week of real counts, behind its own yes. Alternative: build the reflex now beside the checks.
2. Default end. Recommend 7 days for a need with no `by`, never more than 30, then the owner re-asserts. Alternative: 14 and 60.
3. The chief's own pending list. Recommend: only asks of Robin move to needs; the chief's watches stay in `chief-pending`. Alternative: everything moves and the room retires.
