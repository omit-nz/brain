# memory index: brain keeps Claude Code's memory index under its load limit

Status: designed, not built. 6 December 2026. Written against `origin/main` at `9541ec7`.

## Why

Claude Code loads the first 200 lines or 25KB of a project's `MEMORY.md`, whichever comes first, and drops the rest (code.claude.com/docs/en/memory, read 6 December). After a session writes past the limit it is told to rewrite the index, which relies on a busy session doing it well. On one real index of 203 lines, 184 pointed at feedback memories, the newest rules had stopped loading, and nobody had noticed until a person split it by hand into files beside it.

## Vision

Serves never in the way (2: it runs in the daemon, adds nothing to a hook or a session, and speaks once), no commands (3: one window asks, then the daemon does it) and consent (6: nothing is touched before a yes, and every rewrite has a copy first). Bends local first (5: brain rewrites a file it did not create): only after that yes, only `MEMORY.md` and files beside it named `_index_<kind>.md`, never a memory itself.

## Done means

1. With a yes, every `MEMORY.md` in the followed projects folder that passes 180 lines or 22,528 bytes is brought to at most 150 lines and 18,432 bytes by the daemon's next pass, or as close as the rules below allow, which brain then says once.
2. Every line of the index before is in the index after or in an `_index_<kind>.md` beside it, byte for byte.
3. Each file brain may change is copied into brain's data folder before the first write of a pass.
4. Without a yes nothing in the projects folder is written.
5. On a copy of the 203 line index of 6 December and its memories, one pass leaves an index under 200 lines from which every entry is reachable in one hop.

## Not goals

- No grouping by topic. Hand-made area files are left as they are. A wrong group hides a rule under a wrong label, and nothing measures a grouping yet.
- No model call, no merging, rewording or dropping of entries, no edit to a memory.
- Not `CLAUDE.md`, and no folder outside the followed projects folder. A custom `autoMemoryDirectory` is not found.

## Which lines move

An entry is a line starting `- [` whose first link names a Markdown file in the same folder, with the indented lines under it. It may move when that file exists, its name does not start with `_`, its kind is `feedback`, `project` or `reference` (its `type`, at the top or under `metadata`, else the start of its file name), and it is not pinned.

Entries move oldest first, whatever their kind, until both targets are met. An entry's age is its memory's `modified`, else the memory file's own time. Each goes to the end of `_index_<kind>.md`.

A kind whose file the index does not link to yet gets one pointer line, put above the first entry, saying what the file holds and to search it before related work. A kind with no pointer and one entry to move is left: the swap saves nothing.

Everything else stays: headings, prose, pointers, `user` entries, links brain cannot read. An entry under a heading moves without it.

**Pinned.** brain keeps the file names it has moved. One that is in `MEMORY.md` again was put back or written again, and never moves again, however its line is worded.

## Not losing anything

In order: copy `MEMORY.md` and each area file that will change into `memory-index/` in brain's data folder, owner only; write the area files, appending only blocks they do not already hold; write `MEMORY.md` last. Each write happens only if the file still holds what was read, else the pass stops and the next one starts again. A pass cut short leaves a line in two places, never in none, and the next pass completes it. Before any write the planned files are checked to hold every line that was read.

A linked project, memory folder, index or area file, and a file that is not UTF-8, are left alone.

## Consent

Off until a yes. When memory is followed, a project's index is over the limit and nobody has answered, the daemon opens one window:

> Claude Code only reads the start of a project's memory index, and one of yours is nearly full. May brain keep your memory indexes sorted? It moves older lines into files beside the index and keeps a copy first.

Buttons: Not now, Keep them sorted. A no, a close or no answer is asked again after 30 days. `brain memory index on`, `off` and `undo` exist for power users, tests and computers with no window (windows are macOS only). `undo` puts back at the end of each index the entries brain moved and that are still where it put them, takes out the pointers it added whose files are then empty of entries, and turns sorting off. It does not restore a copy over the file, which would lose what was written since.

The answer and the moved names are in `memory-index.json` in the data folder, not in `config.toml`: the last release cannot see it, and so changes no index.

## Reflex

This is a duty of the daemon, not a `brain-reflex` reflex: those decide at a hook what to show a session, ship in shadow and write no file. Each pass that moves something is recorded in `traces.db` as the memory follow passes are, with the file names moved and no text.

## Sources and copies

brain copies neither `MEMORY.md` nor files starting `_` into notes, so a move changes no note. The copies in `memory-index/` are not searched or sent anywhere; they can hold whatever the index held. The newest 20 for each project are kept.

## Limits

- Between the last read and the rename a save by a session can be lost. The window is the one every brain write has.
- Whether a session searches an area file before the work a moved rule covers is not enforced.
- Pins only grow. When they alone keep an index over the limit, brain says so and a person decides.

## How we know it works

- Tests: the plan on a fixture for each rule above; every line kept, with CRLF; a second pass changes nothing; a cut-short pass completes; a pinned entry stays; a changed file stops the pass; no write without a yes; undo.
- Proof: one pass over a scratch copy of the 6 December index and memories, counted before and after.
- Before release: read the list of entries the proof moved and mark those that must stay loaded. Then headless sessions, five runs each, on tasks that each need a moved rule, beside the same with the rule loaded. The release does not ship the move if more than 10 are marked, or a moved rule is followed in under 7 of 10 of the runs where its loaded control follows it.
