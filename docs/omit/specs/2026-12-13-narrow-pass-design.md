# The narrow pass: a save is searchable without reading the whole vault

Status: spec, not built. 13 December 2026. Written against `origin/main` at `e7f2b121`, assuming the shorter watcher hold of pull request 171 (50 ms, and `daemon::pass` holding 1 s after a miss) is in.

## Why

Every save the watcher hears costs a pass over the whole vault. The target is a saved note's words searchable within 120 ms, at a large real vault's size and at five and ten times it. Measured before pull request 171, release build, a scratch copy, embeddings off, one new note saved, median (p95):

| notes | before | with 171 (50 ms hold) |
|---|---|---|
| 31k | 824 ms (849) | 425 ms (491), busier machine |
| 156k | 2.16 s (2.68) | 2.10 s, not comparable (load) |
| 312k | 6.81 s (9.42) | 9.45 s, not comparable (load) |

At 156k the daemon was sampled during 20 saves: nearly all busy time is `Index::reindex`, of which the walk is 44%, the identity claim 14%, the stat of every file 8%, reading the index's pairs 7%, the mend 5% and loading the records 3%. Dropping only the walk and the stat leaves about half, so every step that reads all notes has to go from a save's path.

## Vision

Serves 2 (never in the way: a save is searchable at once, at any vault size). Keeps 6 (nothing deleted without a person's yes: the narrow pass cannot delete or purge anything) and 7 (search answers what it did: the narrow pass must produce the same rows as a full pass or decline). Keeps 5: no file is changed. Nothing for the person to do.

## The design

One pass, two scopes. `reindex` takes what to look at:

- **All**: today's pass, unchanged.
- **Paths**: the `.md` files the events named. It reads those, loads only the records that could be theirs, runs the same `claim`, and writes only inserts and updates. If the answer would be anything else, it writes no note and says **needs all**, and the daemon runs the full pass in the same turn.

The second scope is not a second set of rules. It is the same code over less input, plus one refusal made from values the pass already computes.

### What it loads

For each path `p`, the records `claim`'s six steps can reach, from this source:

| step | records loaded | index |
|---|---|---|
| 1, 5 | every record with `here = 1` at `p`, the missed one included | new: `notes(source, path) WHERE here = 1` |
| 1, 3 | every record with the file's hash (for a file under 64 bytes, only step 1 can use it, so only records at `p`) | `notes_file_hash` |
| 2, 6 | the record holding the file's frontmatter id, as `id` or in `ids`, only when no present record sits at `p` (step 2 passes over such a file, so a note sharing its id with a copy still saves narrowly) | primary keys |
| 4 | every record with the file's identity | new: `notes(file_id)` |

With each record, its `ids` (new index: `ids(note)`). The loading mirrors `claim`. A change to `claim` that reaches further must load further, and the differential test below is what catches it.

### What it refuses

**Needs all**, with no note written, when any of these hold. All are values the pass computes today.

1. The last full pass of this process did not succeed, or the vault id, the shared folder or the rules version differ from what it saw. (A full pass clears this mark at its start and sets it at its end.)
2. A record is missed: a loaded record is here and no file claims it.
3. A record moves, returns or is revived: `moves` is not empty.
4. A file is skipped for any reason (unreadable, too large, a link, a secret, a room copy), or `unsearched` or `unworded` is not empty.
5. A purge would be owed (`owe` would run).
6. Two files among the paths have one file identity (a hard link, or one file under two spellings on a disk that ignores case).

So a narrow pass never sets `missed`, never calls a note gone, never owes a purge, never deletes `confirmed_words`, never deletes an index row and never scrubs. Everything destructive stays in the full pass, behind `daemon::pass` and its 1 s hold.

It also skips what only the full pass needs: the bulk `shown_under` update (guarded by 1), `mend`, the `gone` query and `forget`. It deletes `main.skipped` rows only for its own paths. An error from a narrow pass is treated as **needs all**.

### Where it can differ from a full pass

A narrow pass cannot see a file it was not told about. One case matters: `a.md` is renamed to `c.md` and a new `a.md` is written, and the pass handles `a.md` before it hears of `c.md`. The record stays with the new `a.md`, and `c.md` becomes a new note. A full pass would have moved the record to `c.md`. Nothing is deleted or purged, and history and confirmed words sit on the wrong one of the two until the person tells brain again. The watcher reports a rename at once, so its event is in the same batch or an earlier one as the later write, and either gives *all*. It takes a lost or late event. Today the next pass of any kind sees both files.

### Which events are narrow

`matters` becomes a function from a batch of events to *nothing*, *these paths* or *all*. Per path, as the file is when the batch is handled:

| path | result |
|---|---|
| inside a hidden folder | nothing |
| `.md` that the walk would yield and is a regular file | that path |
| `.md` that is gone, is a folder or is a link | all |
| not `.md`, event is not a create, rename or removal | nothing |
| not `.md`, a regular file (a temporary file, an attachment) | nothing |
| not `.md`, a folder | all |
| not `.md`, gone | all if a record with `here = 1` sits under `path/` (a range query on the new index), else nothing |

An error, a rescan flag, a path outside the vault, or more than 200 paths is *all*. A batch with any *all* is all.

Today an attachment or a temporary file starts a full pass. Under this table it starts none.

### The daemon

- A narrow pass does not move `next`, `took_before`, `tidied` or `owed`. The routine full pass comes when it would have, however often notes are saved. Without this a person who keeps typing would never get one.
- `share` requests, the watch reopening, a return from away, start-up, a failed pass, a pending miss (`RETRY`) and `brain reindex` are full passes, as today.
- The narrow pass prints the same `pass N:` line and sets `changed` and `embedding` as an event-led pass does.

## What gets slower or later

- A change the watcher never reported was found by the next save's pass. Now it waits for the routine pass, at most 10 minutes. The reopen of a deaf watch is unchanged.
- A save during a routine full pass still waits for it. The routine pass is at most about 2% of the time (50 times a pass's cost between passes), so it shows above p98, not at p95.
- A save during an embedding round waits for the round, and each round scans every note twice (`embed.rs`: the reset of `embedded` and the pending count). The numbers above have embeddings off. The plan measures with them on and reports it. Fixing it is not this change.
- A new note that is a byte-for-byte copy of another (64 bytes or more), a rename, a move and a delete take the full pass. They are as slow as today.
- A followed assistant memory that changed still runs a full pass, as today, and a save during it waits.
- A save just after a miss waits for the full pass's 1 s hold, as with 171.

## The target

Same method and table as above: a release build, a scratch copy with its own home, one note saved, 20 trials, load under the limit. Both a **new** note and an **edit** of an existing one are measured (a new note alone would miss a slow record lookup).

| notes | target, p95 |
|---|---|
| 31k | under 120 ms |
| 156k | under 120 ms |
| 312k | under 120 ms |

The 50 ms hold and its 12 ms tick leave about 55 ms for the watcher, the pass and the commit. At 1k, where a full pass is small, a save took 86 ms median with 171, so this is plausible and not yet shown. If 31k passes and 312k does not, the pull request says so with the sample.

## The migration

Three indexes, added to the store's migrations (which only add). No table or row changes. As with any store migration, an older release refuses the folder afterwards. It ships no earlier than the storage consolidation's first release, in whatever naming that leaves.

## Tests

"Red on old" means the test fails on the code before this change. The refusal tests have no old path to fail, so each is shown red by taking its guard out.

1. **A save leaves other notes' rows alone.** Delete another note's row from the index, save a note, wait for it, and the deleted row is still gone. Red on old (the mend puts it back).
2. **Differential.** Generated edits to a small vault (write, edit, copy, rename, case-only rename, delete, delete then restore, swap, private folder, frontmatter id copied between files). For each, one copy of the store gets `Paths` over the changed files (falling to `All` when told) and another gets `All`. Notes, ids, history, confirmed words, purge owed and index rows are equal, new ids and times aside. Batches are also split in two, as a debouncer can; the one split named in "Where it can differ" has its own test that pins what happens.
3. **Each refusal** (1 to 6): the case returns *needs all* and no note row changes. Red by removing that guard.
4. **A miss is never made or confirmed narrowly.** A note gone from disk whose event never arrives stays `missed = 0` through any number of saves of other notes. Red on old.
5. **Events.** Unit tests of the table, one row each, including an atomic save (temporary file and target) giving only the target.
6. **The routine pass still comes** under a save every 200 ms with a 2 s backstop (a row deleted from the index returns). Guards the rule that a narrow pass moves no timer. Red by moving it.
7. `a_note_put_back_just_after_a_miss_is_not_called_gone`, `a_note_saved_in_two_steps_ends_up_whole` and the burst test stay green unchanged.

Before the plan, check on macOS, Linux and Windows which paths and kinds an atomic save, a rename and a folder move report, and feed test 5 from what they show.

### Tests that move with this change

Four tests lean on fixed waits or on an event arriving, and this change alters what they watch:

- `Daemon::settled()` sleeps 3 s. Instead: save a sentinel note and wait for it, so earlier events are drained.
- `a_purge_that_was_done_asks_for_nothing_again` sleeps 3 s and passes if nothing ran at all. Instead: wait for two more routine passes (a debug variable that prints them), then assert the count of failed embeds.
- `the_watcher_does_not_walk_a_linked_folder` sleeps 3 s twice. Instead: the sentinel, then assert the linked file is not indexed.
- `a_folder_of_notes_moved_in_is_indexed` depends on one event arriving, which a loaded machine can lose. The folder-gives-*all* rule gets a unit test; the end-to-end test keeps its event.

## Not goals

- No narrow path for renames, moves or deletes. They are rarer than saves and they are where identity and purging live.
- No change to search, ranking, embedding or the walk.
- No in-memory copy of the records. Other processes write the store, and a cache would have to learn of it.

## Open questions

1. The gate here is p95. The target was stated as 120 ms with no percentile.
2. Three new indexes are a store migration. Is that acceptable in the release after the storage consolidation?
3. A change the watcher misses is found within 10 minutes and no longer at the next save. Acceptable, or should the full pass's ceiling come down?
