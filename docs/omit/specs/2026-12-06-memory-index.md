# memory trim: brain keeps Claude Code's memory index under its load limit

Status: built, not released. 6 December 2026. Written against `origin/main` at `9541ec7`. One cold review, its findings folded in; the folded text was not reviewed again.

## Why

Claude Code loads the first 200 lines or 25KB of a project's `MEMORY.md`, whichever comes first, and drops the rest (code.claude.com/docs/en/memory, read 6 December). Version 2.1.337 counts the 25KB as 25,000 characters, and from 160 lines or 20,000 it tells a session writing the index to compact it to 140 or 17,500 by merging or dropping entries. That relies on a busy session doing it well. On one real index of 203 lines, 184 pointed at feedback memories, the newest rules had stopped loading, and nobody had noticed until a person split it by hand into files beside it.

## Vision

Serves never in the way (2: it runs in the daemon and adds nothing to a hook or a session), no commands (3: one window asks, then the daemon does it) and consent (6: nothing is touched before a yes, and every rewrite has a copy first). Bends local first (5: brain rewrites a file it did not create): only after that yes, only `MEMORY.md`, never a memory and never a file someone else wrote beside it.

## Done means

1. With a yes, every `MEMORY.md` in the followed projects folder that passes 155 lines or 19,000 bytes is brought to at most 135 lines and 16,500 bytes by the daemon's next pass. Where the rules below put those out of reach, it is brought only as far as the next step they allow (below). An index left over 155 lines or 19,000 bytes is named in the daemon's log.

   Two thresholds of Claude Code 2.1.337 set every number: from 160 lines or 20,000 it asks a session to compact the index, and it loads 200 lines or 25,000. The trigger is 5 lines or 1,000 bytes under the reminder, and the target 25 lines or 3,500 bytes under it.
2. Every line moved is in a file beside the index, byte for byte.
3. Every file brain rewrites or removes has a copy in brain's data folder first.
4. Without a yes nothing in the projects folder is written.
5. On a copy of the 203 line index of 6 December and its memories, one pass meets item 1's targets and every entry is in the index or one linked file away.

## Not goals

- No grouping by topic. A wrong group hides a rule under a wrong label, and nothing measures a grouping yet.
- No model call, no merging or rewording of entries, no edit to a memory.
- No write to an area file brain did not make, `CLAUDE.md`, or any folder outside the followed projects folder. A custom `autoMemoryDirectory` is not found.

## brain's files

brain writes three files of its own in a memory folder: `_brain_feedback.md`, `_brain_project.md` and `_brain_reference.md`. Each begins with a fixed first line saying brain made it. A file of one of these names without that line is someone else's: that kind stays in the index. Hand-made files such as `_index_project.md` are never touched.

## Which lines move

An entry is a line starting `- [`, outside a code fence or an HTML comment, whose first link names a Markdown file in the same folder, with the indented lines under it. A fence closes only on its own mark, at least as long, with nothing after it; backticks with another backtick later on the line open none. A comment is open after a `<!--` with no `-->` after it, in code within a line too, so what follows stays. An entry may move when:

- that file exists and is a memory as the import names one: its name does not start with `_`;
- it is not a link and can be read: otherwise it counts as there and its line stays;
- the index lists it once: moved from one of two lines, the other would read as the newer one and the moved line would be dropped;
- its kind is `feedback`, `project` or `reference`: its `type`, at the top or under `metadata` as the memory import reads it, and only when there is no `type`, the start of its file name up to `_` or `-`;
- the memory does not say `pinned: true`, at the top or under `metadata`;
- no indented line under it is itself an entry, and its lines leave no code fence or HTML comment open.

Entries move oldest first, whatever their kind, and only as many as meet the first of these steps that moving can meet, so a rule is not moved out for a step it cannot reach: the target, 135 lines and 16,500 bytes; the trigger, 155 and 19,000; under the reminder, 159 and 19,999; what loads, 200 and 25,000. The last step is for what is past loading and cannot get within it: whichever of lines or bytes that is comes as low as moving every entry that may would bring it, while the other stays loading. Where no number of entries meets any step, none moves. An index brought to 159 lines has no room: the next line a session adds puts it at 160, and the pass after that trims it. Age is the memory's own day (`import::memory::modified`), never the file's time. Entries with none move after all that have one. Ties go in index order. Each goes to the end of brain's file for its kind.

The index gets one fixed pointer line for each of brain's files that holds an entry, above its first entry, saying what the file holds and to search it before related work. The targets count it.

Everything else stays: headings, prose, other pointers, `user` entries, links brain cannot read. An entry under a heading moves without it.

**Keeping a line loaded.** `pinned: true` in the memory. A session can write it when asked; removing it undoes it.

## Keeping brain's files true

Each pass first drops from brain's files any entry whose memory file is gone, and any whose memory the index lists again: the line in the index is the newer one. A session that rewrites a moved memory therefore leaves one line, and its new day keeps it loaded. A pointer to a file with no entries left is taken out and the file removed. There is no separate record of what was moved.

## Writing

In order: copy each file the pass will change into `memory-trim/` in brain's data folder; write brain's files; write `MEMORY.md` last. A write is skipped, and the pass stopped for that project, when the file no longer holds what was read; the new bytes are flushed to disk before that last look. A pass cut short leaves an entry in two places, and the next pass resolves it by the rule above. Before any write the plan is checked by count: every line read is in the planned files, but for the entries dropped by the rule above and brain's own header and pointer lines.

Left alone, whole project: a linked project, memory folder, index or brain file; one that is not UTF-8; one that looks like it holds a key or password, so no copy ever holds one.

Copies are owner only. One is taken only when the bytes differ from the newest copy; the first and the newest 19 of each file are kept. They are not searched or sent. A file brain rewrites keeps its permissions.

Nothing else removes a copy. A line or file edited or removed at its source, a project renamed or removed, `off`, `undo`, `brain memory unfollow` and every purge of traces leave the copies, those of lines since removed included: they stay until the `memory-trim` folder in the data folder is deleted. A file that returns under the same name adds to its copies, and a renamed project starts its own. brain reads a copy only to tell whether the next one differs, so one a person edits stays as edited.

## Consent

Off until a yes. When memory is followed, a pass would move a line out of a project's index and the question is due, the daemon opens one window, titled brain:

> Claude Code only loads the start of a project's memory index, and one of yours is near or past that point. May brain keep your indexes under it? Older lines move into files beside the index, which a session reads only when it looks. brain keeps a copy first.

Buttons: Not now, Move older lines. Not now, a close, no answer or a daemon restart while it is open: asked again after 30 days. A window that cannot open is tried again when the daemon next starts; where there are no windows the daemon tries none and logs nothing. No window opens while a share window is open. A yes holds for the followed folder it was given for.

`brain memory trim on|off|undo` is for power users, tests and computers with no window (windows are macOS only). A typed `off` is never asked again. `undo` appends each entry in brain's files to the end of its index unless the index lists that memory, then removes brain's pointers and files, index first, with copies first, and sets off. A file of brain's name that no longer begins with brain's first line is not taken back: it stays, so does its pointer, and `undo` names it. A yes that arrives after `off` or `undo` is ignored.

The answer is in `memory-trim.json` in the data folder, not `config.toml`: the last release does not read it and so changes no index. A file that cannot be read means off. The daemon's pass, the commands and the window's answer take `memory-trim.lock`. `brain memory run` moves nothing.

## Other readers

A session start that shows an index named with `--index` shows it as it now is, under the folder's path, so brain's pointer resolves against that path. brain copies neither `MEMORY.md` nor files starting `_` into notes, so no note changes.

## Reflex

This is a duty of the daemon, not a `brain-reflex` reflex: those decide at a hook what to show a session, ship in shadow and write no file. A pass that changes something is recorded in `traces.db` as counts for each project, with no line or file name.

## Changes elsewhere

`ARCHITECTURE.md`, `docs/traces.md`, and at release the README with a limit.

## Limits

- Between the last read and the rename, a save by a session can be lost, as in every brain write.
- Whether a session searches a file before the work a moved rule covers is not enforced.
- An index that headings, prose, pinned and unmovable lines alone keep over the trigger stays over, and only the daemon's log says so, once a yes is given.

## How we know it works

- Tests: one for each rule above, on the plan alone and through the daemon: every line kept, with CRLF and a file with no final newline; a second pass changes nothing; a cut-short pass resolves; a pinned, linked, unreadable, set aside or twice listed memory stays; targets and a trigger out of reach; a deleted and a rewritten memory; a changed file stops the pass; someone else's file of brain's name; no write without a yes; each window outcome; undo.
- Proof: one pass over a scratch copy of the 6 December index and memories, kept outside this repo, counted before and after.
- The last release beside `memory-trim.json`: a recorded run showing it changes no index.
- Before release: the list the proof moved is read and rules that must stay loaded get `pinned: true` on the copy. Then five tasks that each need a moved rule, five headless runs each, beside the same with the rule loaded. The move ships only if the loaded runs follow their rule at least 20 times of 25 and the moved runs at least 7 for every 10 of those.
