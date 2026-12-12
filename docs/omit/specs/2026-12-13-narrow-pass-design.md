# The narrow pass: a save is searchable without reading the whole vault

Status: spec, not built. 13 December 2026. Written against `origin/main` at `e7f2b121`, assuming the shorter watcher hold of pull request 171 (50 ms, and `daemon::pass` holding 1 s after a miss) is in; it has since merged. Plan: `docs/omit/plans/2026-12-13-narrow-pass.md`.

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

### What it loads and probes

`claim` has six steps. A narrow pass can succeed only through steps 1, 5 and 6 over the records at the file's own path, because any match through steps 2, 3 or 4 with a record elsewhere is a move. So it loads the first kind and only asks whether the second kind exists.

For each path `p`, in the order the walk would give them, it loads this source's records with `here = 1` at `p`, the missed one included. Then, for a file that must be read:

| probe | when | a hit means |
|---|---|---|
| a record not loaded for `p` with this file hash, and either the file is 64 bytes or more, or the record's path is `p` or its hash | the hash is not the loaded record's own | needs all (step 3, or step 1 reviving a gone record) |
| a record not loaded for `p` with this file identity | the hash is not the loaded record's own | needs all (step 4) |
| a record holding the file's frontmatter id, in `notes` or `ids`, of any source | no present record at `p` | needs all (step 2, or step 6 refusing the id) |

The hash and identity probes look only at this source, and compare `birth_ns` with `IS`, since it is null on some systems. The frontmatter probe looks at every source.

The probes are `EXISTS` queries on `notes_file_hash`, the primary keys and two new indexes, `notes(source, here, path COLLATE NOCASE)` and `notes(source, file_id) WHERE file_id IS NOT NULL`. A file under 64 bytes is probed by its path (and the path's hash) on the first of these, never by file hash, which would walk every empty note. The load compares the path exactly after the lookup. The index ignores case for the folder query below, since a disk that ignores case may report a removed folder in another spelling (ASCII only; any other letter waits for the routine pass). Nothing about other records is loaded, so a note with a thousand identical template twins costs one lookup.

The other reads that take whole tables today become lookups for the paths' records: the index's rows (`main.notes`, read twice), the set of every id held (the last probe replaces it) and the `main.skipped` delete with its scan for `embedded = -1`.

### What it refuses

**Needs all**, with no note written, when a probe hits or any of these hold:

1. The last full pass of this process did not succeed, or the vault id, the shared folder, the save folder or the rules version differ from what it saw, or the index's rules version is not current. (A full pass clears this mark at its start and sets it at its end.)
2. A record is missed: a loaded record is here and no file claims it.
3. A record moves, returns or is revived: `moves` is not empty.
4. A file is skipped for any reason (unreadable, too large, a link, a secret, a room copy), or `unsearched` or `unworded` is not empty.
5. A purge would be owed (`owe` would run).
6. Two files among the paths have one file identity (a hard link, or one file under two spellings on a disk that ignores case).
7. A file with no record at its path has no file identity. On a disk without them, a change of case could not be told from a new note.
8. A record at the path and the file there are not known to be one file: either has no file identity, or the identities differ and the old one still exists under some name, or cannot be asked about. Also a replaced file that no longer holds the frontmatter id its index row has (a copy of the old file elsewhere would take the record by it). On macOS the question is one stat of `/.vol/<device>/<inode>`, on a volume checked to be the vault's, and only `ENOENT` says gone; on Windows, an open by file id, where only error 87 says gone and only once the file at the path opens by its own id (a driver without the call answers 87 to everything); tried on NTFS. Linux has no such lookup, so there a replaced file is always needs all.
9. A record loaded for a path is spelled there in another case. The load ignores case already, and a full pass at once spares up to 10 minutes of the note being found twice.

All of these are decided before any write transaction opens (today `owe` is decided inside one).

So a narrow pass never sets `missed`, never calls a note gone, never owes a purge, never deletes `confirmed_words` except as `keep_words` does for any changed note (a `confirmed:` date inside a restored gap), never deletes a note's index row and never scrubs. Everything destructive stays in the full pass.

It writes no `meta`: the full pass stamps the rules version when none of the records it saw was kept unread, and a narrow pass has not seen them all. It also skips the bulk `shown_under` update (guarded by 1), `mend`, the `gone` query and `forget`. It deletes `main.skipped` rows only for its own paths. An error from a narrow pass is treated as **needs all**.

### Where it can differ from a full pass

A narrow pass cannot see a file it was not told about. On a disk that ignores case, an event for a spelling the file no longer has reads the file all the same, and the record takes the old spelling until a full pass moves it.

The one case that would not heal: `a.md` is renamed to `c.md`, a new `a.md` is written, and a batch holds `a.md` without `c.md` (the debouncer keeps one queue per path, so a tick can fall between them). Today's full pass on that batch walks the whole vault, sees `c.md`, and moves the record to it. A narrow pass that only looked at `a.md` would keep the history and confirmed words on the new file for good. Guard 8 refuses it: the old file still exists. An atomic save replaces the file too, and its old file is gone, so it stays narrow (on Linux it does not, see below).

### Which events are narrow

`matters` becomes a function from a batch of events to *nothing*, *these paths* or *all*. Per path, as the file is when the batch is handled:

| path | result |
|---|---|
| inside a hidden folder | nothing |
| `.md` that the walk would yield and is a regular file, with no link among its folders | that path |
| `.md` behind a linked folder | nothing (the walk never goes there) |
| `.md` that is gone, is a folder or is itself a link | all |
| not `.md`, event is not a create, rename or removal | nothing |
| not `.md`, a regular file (a temporary file, an attachment) | nothing |
| not `.md`, a folder | all |
| not `.md`, gone | all if a record with `here = 1` sits under `path/` (a range query on the new index, ignoring case), else nothing |

An error, a rescan flag, a path outside the vault, or more than 200 paths is *all*. A batch with any *all* is all.

Today an attachment or a temporary file starts a full pass. Under this table it starts none.

### The daemon

- A narrow pass does not move `next`, `took_before`, `tidied` or `owed`, and an event it serves does not clear `routine`. It clears `heard`, so the next full pass can still tell that the watcher missed something. A narrow pass that says needs all, fails or coincides with a timed pass leaves `heard` set and clears `routine` before the full pass runs, as an event does today. The routine full pass comes when it would have, however often notes are saved. Without this a person who keeps typing would never get one.
- `share` requests, the watch reopening, a return from away, start-up, a failed pass, the timed pass after a miss (`RETRY`) and `brain reindex` are full passes, as today. A save elsewhere while a miss is pending still goes narrow: it neither confirms the miss nor waits for its hold.
- A narrow pass does not go through `daemon::pass` and does not touch its `missed`. Passing through would clear a pending miss, and the next full pass would confirm it with no hold. A full pass it asks for goes through `pass` as always.
- The narrow pass prints the same `pass N:` line and sets `changed` and `embedding` as an event-led pass does.

## What gets slower or later

- A change the watcher never reported was found by the next save's pass. Now it waits for the routine pass, at most 10 minutes. The reopen of a deaf watch is unchanged.
- On Linux, an editor that saves by writing a new file and renaming it over the note takes the full pass on every save, since there is no way to ask whether the old file still exists. Editors that write in place stay narrow.
- A save during a routine full pass still waits for it. The routine pass is at most about 2% of the time (50 times a pass's cost between passes), so it shows above p98, not at p95.
- Renaming a note takes the full pass, so an app that makes `Untitled.md` and renames it pays for one full pass after the first save, and typing queues behind it.
- A save during an embedding round waits for the round. Today each round also runs three statements over every note (`embed.rs`: the reset of `embedded`, the choice of what to embed and the pending count), which made a round 626 ms (median) at 312k and a save made just after another take 645 ms (p95 900). So they are part of this change: the reset runs only when the model or recipe changes, and the other two use a partial index on the index database.
- A new note that is a byte-for-byte copy of another (64 bytes or more), a rename, a move and a delete take the full pass. They are as slow as today.
- A followed assistant memory that changed still runs a full pass, as today, and a save during it waits.
- A save that needs the full pass just after a miss waits for its 1 s hold, as with 171.

## The target

Same method and table as above: a release build, a scratch copy with its own home, one note saved, 20 trials, load under the limit. Both a **new** note and an **edit** of an existing one are measured, plus a new empty note and a save made just after another (a new note alone would miss a slow record lookup).

| notes | target, p95 |
|---|---|
| 31k | under 120 ms |
| 156k | under 120 ms |
| 312k | under 120 ms |

The 50 ms hold and its 12 ms tick leave about 55 ms for the watcher, the pass and the commit. At 1k, where a full pass is small, a save took 86 ms median with 171. If 31k passes and 312k does not, the pull request says so with the sample.

### The spike

A throwaway narrow path (the loading, the probes and `claim`, without guards 1 and 4 to 9) with #171, release build, a scratch copy, embeddings off, 20 saves of each kind, median / p95 in ms. Load was uneven (1 minute average 7 to 44 on 15 cores).

| notes | new note | edit | new empty note |
|---|---|---|---|
| 31k | 70 / 82 | 79 / 89 | 69 / 240 |
| 156k | 72 / 82 | 74 / 88 | 71 / 1,809 |
| 312k | 68 / 85 | 73 / 85 | 72 / 5,918 |

So the target is reachable. The long tail on empty notes is about as long as a routine full pass at that size, and timed passes ran during these runs, so those are taken to be saves that waited for one (not shown trial by trial). The first routine pass comes 60 s after start at any size. One earlier 156k run ended with a save not indexed within 180 s or the daemon gone; its log was lost, and the rerun passed. It is unexplained.

## The migration

Two indexes, added to the store's migrations (which only add). No table or row changes. As with any store migration, an older release refuses the folder afterwards. It ships no earlier than the storage consolidation's first release, in whatever naming that leaves.

## Tests

"Red on old" means the test fails on the code before this change. The refusal tests have no old path to fail, so each is shown red by taking its guard out.

1. **A save leaves other notes' rows alone.** Delete another note's row from the index, save a note, wait for it, and the deleted row is still gone. Red on old (the mend puts it back).
2. **Differential.** Generated edits to a small vault (write, edit, copy, rename, case-only rename, delete, delete then restore, swap, private folder, frontmatter id copied between files). For each, one copy of the store gets `Paths` over the changed files (falling to `All` when told) and another gets `All`. Notes, ids, history, confirmed words, purge owed and index rows are equal, new ids and times aside. Batches are also split in two, as a debouncer can.
3. **Each refusal** (each probe, and guards 1 to 9; guard 8 has the rename-then-recreate split batch as its case, which fails without it): the case returns *needs all* and no note row changes. Red by removing that guard.
4. **A miss is never made or confirmed narrowly.** A note gone from disk whose event never arrives stays `missed = 0` through any number of saves of other notes. Red on old.
5. **Events.** Unit tests of the table, one row each, including an atomic save (temporary file and target) giving only the target.
6. **The routine pass still comes** under a save every 200 ms with a 2 s backstop (a row deleted from the index returns). Guards the rule that a narrow pass moves no timer. Red by moving it.
7. `a_note_put_back_just_after_a_miss_is_not_called_gone`, `a_note_saved_in_two_steps_ends_up_whole` and the burst test stay green unchanged.

8. **No scan.** `EXPLAIN QUERY PLAN` over every statement the narrow path runs shows no scan of a notes table. Red by dropping an index.
9. **A narrow pass stamps no rules and keeps a pending miss.** With a note kept unread under old rules, and with a miss pending, a narrow save changes neither. Red by letting it write `meta`, or by routing it through `pass`.

Before the plan, check on macOS, Linux and Windows which paths and kinds an atomic save, a rename and a folder move report, and feed test 5 from what they show.

### Tests that move with this change

Four tests lean on fixed waits or on an event arriving, and this change alters what they watch:

- `Daemon::settled()` sleeps 3 s. Instead: save a sentinel note and wait for it, so earlier events are drained.
- `a_purge_that_was_done_asks_for_nothing_again` sleeps 3 s and passes if nothing ran at all. Instead: wait for two more routine passes (a debug variable that prints them), then assert the count of failed embeds.
- `the_watcher_does_not_walk_a_linked_folder` sleeps 3 s twice. Instead: the sentinel, then assert the linked file is not indexed.
- `a_folder_of_notes_moved_in_is_indexed` depends on one event arriving, which a loaded machine can lose. The folder-gives-*all* rule gets a unit test; the end-to-end test keeps its event.

## Not goals

- No narrow path for renames, moves or deletes. They are rarer than saves and they are where identity and purging live.
- No change to search, ranking, what is embedded or the walk.
- No in-memory copy of the records. Other processes write the store, and a cache would have to learn of it.

## Argued and not taken

Two adversarial reads before any code. What they found is above, except:

- **A hand-written guard in place of `claim`.** It would be a second set of identity rules to keep in step with the first.
- **Refusing a new file whose path differs only in case from a record's.** A case-only rename followed by an atomic rewrite, both unseen, ends the same under a full pass: a new note, and the old one missed.

## Open questions

1. The gate is p95 with embeddings off; the figure with them on is measured and reported beside it.
2. Do renames need a narrow path too, for apps that rename a new note at once?
3. Two new indexes are a store migration. Is that acceptable in the release after the storage consolidation?
4. A change the watcher misses is found within 10 minutes and no longer at the next save. Acceptable, or should the full pass's ceiling come down?
