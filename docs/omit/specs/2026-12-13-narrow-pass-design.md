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

Serves 2 (never in the way: a save is searchable at once, at any vault size) and 4 (a save no longer waits on a pass over every note, which is the jump from in the way to out of it). Keeps 6 (nothing deleted without a person's yes: the narrow pass cannot delete or purge anything) and 7 (search answers what it did: the narrow pass must produce the same rows as a full pass or decline; it bends 7 only in the two split cases named under "Where it can differ", which a later full pass does not heal). Keeps 5: no file is changed. Nothing for the person to do.

## The design

One pass, two scopes. `reindex` takes what to look at:

- **All**: today's pass, unchanged.
- **Paths**: the `.md` files the events named. It reads those, loads only the records at their paths, runs the same `claim`, and writes only inserts and updates it can prove a full pass would make. Anything unproven writes no note and says **needs all**, and the daemon runs the full pass in the same turn.

The second scope is not a second set of identity rules. It is the same code over less input, and one condition for writing.

### When a save goes narrow

The pass is narrow only for what it can prove. Its premise: this process's last full pass succeeded, under the same vault, shared folder, save folder and rules version, and the index's rules version is current. (A full pass clears this mark at its start and sets it at its end. The vault is found by reading, with `vaults::by_folder`; anything but the saved id is unproven.)

Then every named file must be proven to be one of two things.

**The note already here.** All of:

- exactly one record that is here and not missed sits at this path, found ignoring ASCII case, and it spells the path as the file does;
- the file and the record both have a file identity, and either they are the same or the record's old identity is proven to be no file's any more;
- the note's index row is there, the file's frontmatter id is the one the row holds (none matching none), and an id it carries is the record's own, not an alias;
- the file has one name (no second hard link);
- its bytes are the record's own, or no other record holds those bytes or that identity.

**A new note.** All of:

- no record is here at this path, in any spelling;
- the file has a file identity and one name;
- no record holds its identity, its bytes or its frontmatter id.

And, for the whole batch: no two named files share an identity, and the pass's whole effect is to insert or update those notes' rows. A skip (unreadable, too large, a link, a secret, a room copy), a move, a return, a miss or a purge owed is the full pass.

Whatever cannot be established is not proven: no file identity (some disks), another volume, an error nobody expected, a replaced file on Linux. None of these needs a rule of its own.

"Proven to be no file's any more" is, on macOS, one stat of `/.vol/<device>/<inode>` on a volume checked to be the vault's, where only `ENOENT` says so; on Windows, an open by file id, where only error 87 says so and only once the file at the path opens by its own id (a driver without the call answers 87 to everything; tried on NTFS). Linux has no such lookup.

All of it is decided before any write transaction opens (today `owe` is decided inside one).

### How it is checked

`claim` has six steps, and a narrow pass can succeed only through steps 1, 5 and 6 over the records at the file's own path: a match through steps 2, 3 or 4 with a record elsewhere is a move. So it loads this source's records with `here = 1` at each path `p`, in the order the walk would give the paths, and only asks whether a record elsewhere could claim the file. The load ignores ASCII case, so a record in another spelling is seen and is unproven. A file the full pass would not read (same size and time, rules current, index row there) is not read and nothing is written for it.

| probe | for | a hit means |
|---|---|---|
| a record not loaded for `p` with this file hash, and either the file is 64 bytes or more, or the record's path is `p` or its hash | both cases; skipped for the note already here when its bytes are its own | needs all (step 3, or step 1 reviving a gone record) |
| a record not loaded for `p` with this file identity | both cases; the same exemption | needs all (step 4) |
| a record holding the file's frontmatter id, in `notes` or `ids`, of any source | a new note | needs all (step 2, or step 6 refusing the id) |

The hash and identity probes look only at this source, at gone records too, and compare `birth_ns` with `IS`, since it is null on some systems. The frontmatter probe looks at every source.

The probes are `EXISTS` queries on `notes_file_hash`, the primary keys and two indexes already on main (`notes_here_path` on `notes(source, here, path COLLATE NOCASE)` and `notes_file` on `notes(source, file_id) WHERE file_id IS NOT NULL`, `migrations/store/0004_narrow_indexes.sql`). A file under 64 bytes is probed by its path (and the path's hash), never by file hash, which would walk every empty note. The index ignores case also for the folder query below, since a disk that ignores case may report a removed folder in another spelling (ASCII only; any other letter waits for the routine pass). Nothing about other records is loaded, aliases included, so a note with a thousand identical template twins costs one lookup.

The other reads that take whole tables today become lookups for the paths' records: the index's rows (`main.notes`, read twice), the set of every id held (the last probe replaces it) and the `main.skipped` delete with its scan for `embedded = -1`.

So a narrow pass never sets `missed`, never calls a note gone, never owes a purge, never deletes `confirmed_words` except as `keep_words` does for any changed note (a `confirmed:` date inside a restored gap), never deletes a note's index row and never scrubs. Everything destructive stays in the full pass.

It writes no `meta`: the full pass stamps the rules version when none of the records it saw was kept unread, and a narrow pass has not seen them all. It also skips the bulk `shown_under` update (covered by the premise), `mend`, the `gone` query and `forget`. It deletes `main.skipped` rows only for its own paths. An error from a narrow pass is treated as **needs all**.

### Where it can differ from a full pass

A narrow pass cannot see a file it was not told about. On a disk that ignores case, an event for a spelling the file no longer has reads the file all the same, and the record takes the old spelling until a full pass moves it.

The debouncer keeps one queue per path, so a tick can fall between two events of one action, and a batch holds `a.md` without `c.md`. Where the named file can show that another file matters, the rule declines: `a.md` renamed to `c.md` and a new `a.md` written (the old identity still has a file), `cp a.md c.md` and `a.md` rewritten without its id, `ln a.md c.md` and a write (two names). An atomic save replaces the file too, and its old file is gone, so it stays narrow (on Linux it does not, see below).

What no named file can show is what an unnamed file carries in its frontmatter. Two cases are left, each needing a copy made and handled in a later batch than the file it was copied from, within one tick: a backup carrying a note's own id while the note itself has none (the id line removed in the same moment), where a full pass would move the history to the backup and the narrow pass keeps it on the note; and two new files with one new id, where the one named first takes it though a full pass gives it to the first in walk order. Neither heals. Closing the second would send every new note with an id to the full pass, and brain's own captures and room posts write one.

The routine full pass can see the first case and says so, in the log and in `brain status`: a note's id is carried by another file and not by the note's own (read from the index rows). The same state follows a person copying a note and then removing the id line from the original, so the line states what is there, with both paths, and changes nothing. It cannot see the second case: afterwards one note holds the id as its own and another file carries it too, which is what any ordinary copy looks like.

### Which events are narrow

`matters` becomes a function from a batch of events to *nothing*, *these paths* or *all*. Per path, as the file is when the batch is handled:

| path | result |
|---|---|
| any part of the path starts with `.` (a hidden folder or a hidden file, an editor's lock file included) | nothing |
| `.md` that the walk would yield and is a regular file, with no link among its folders | that path |
| `.md` behind a linked folder | nothing (the walk never goes there) |
| `.md` the walk would not yield (a `_` folder, the archive) | nothing |
| `.md` that is gone, is a folder or is itself a link | all |
| not `.md`, event is not a create, rename or removal | nothing |
| not `.md`, a link | all (the walk records any link) |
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
- On a disk without file identity (some network and removable disks) every save takes the full pass, as today.
- An editor that keeps the old file as a backup takes the full pass, since the old file still exists.
- A save during a routine full pass still waits for it. The routine pass is at most about 2% of the time (50 times a pass's cost between passes), so it shows above p98, not at p95.
- Renaming a note takes the full pass, so an app that makes `Untitled.md` and renames it pays for one full pass after the first save, and typing queues behind it.
- A save during an embedding round waits for the round. Today each round also runs three statements over every note (`embed.rs`: the reset of `embedded`, the choice of what to embed and the pending count), which made a round 626 ms (median) at 312k and a save made just after another take 645 ms (p95 900). The reset now runs only when the model or recipe changes and the other two use the `notes_pending` partial index: that part is already on main.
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

A throwaway narrow path (the loading, the probes and `claim`, without the premise or the proof) with #171, release build, a scratch copy, embeddings off, 20 saves of each kind, median / p95 in ms. Load was uneven (1 minute average 7 to 44 on 15 cores).

| notes | new note | edit | new empty note |
|---|---|---|---|
| 31k | 70 / 82 | 79 / 89 | 69 / 240 |
| 156k | 72 / 82 | 74 / 88 | 71 / 1,809 |
| 312k | 68 / 85 | 73 / 85 | 72 / 5,918 |

So the target is reachable. The long tail on empty notes is about as long as a routine full pass at that size, and timed passes ran during these runs, so those are taken to be saves that waited for one (not shown trial by trial). The first routine pass comes 60 s after start at any size. One earlier 156k run ended with a save not indexed within 180 s or the daemon gone; its log was lost, and the rerun passed. It is unexplained.

## The migration

The two indexes and the embedding round's partial index are already on main, in no tagged release yet (v0.10.0 predates them), so this work adds no migration and ships with the release that first carries them. Store migrations only add, and an older brain that opens a store with them refuses it afterwards.

## Tests

"Red on old" means the test fails on the code before this change. The refusal tests have no old path to fail, so each is shown red by taking its condition out.

1. **A save leaves other notes' rows alone.** Delete another note's row from the index, save a note, wait for it, and the deleted row is still gone. Red on old (the mend puts it back).
2. **Differential.** Generated edits to a small vault (write, edit, atomic save, copy, rename, rename then a new file at the old path, hard link then write, case-only rename, delete, delete then restore, swap, private folder, frontmatter id copied between files). For each, one copy of the store gets `Paths` over the changed files (falling to `All` when told) and another gets `All`. Notes, ids, history, confirmed words, purge owed and index rows are equal, new ids and times aside. Batches are also split in two, as a debouncer can.
3. **Each unproven case** returns *needs all* and changes no note row: each probe, each premise condition, a missed record at the path, another spelling, no file identity, an old file that still exists, a changed, dropped or alias id, a second name, two named files with one identity, a skip and a purge owed. Each is shown red by removing its condition. The split batches (rename then recreate, copy then rewrite, hard link then write) are cases of this and of test 2.
4. **A miss is never made or confirmed narrowly.** A note gone from disk whose event never arrives stays `missed = 0` through any number of saves of other notes. Red on old.
5. **Events.** Unit tests of the table, one row each, including an atomic save (temporary file and target) giving only the target.
6. **The routine pass still comes** under a save every 200 ms with a 2 s backstop (a row deleted from the index returns). Guards the rule that a narrow pass moves no timer. Red by moving it.
7. `a_note_put_back_just_after_a_miss_is_not_called_gone`, `a_note_saved_in_two_steps_ends_up_whole` and the burst test stay green unchanged.

8. **No scan.** `EXPLAIN QUERY PLAN` over every statement the narrow path runs shows no scan of a notes table. Red by dropping an index.
9. **A narrow pass keeps a pending miss.** With a miss pending, a narrow save does not clear it. Red by routing it through `pass`. Old rules are a premise case of test 3, which is why there is no separate test of the rules stamp.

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
- **A list of refusals.** The first version had nine, and each read found one more way in. The rule above asks for proof instead, so a new odd case is unproven rather than unlisted.
- **Sending every new note with an id to the full pass.** See "Where it can differ".

## Answered

1. The gate is p95 with embeddings off; the figure with them on is measured and reported beside it.
2. Renames stay full. Measure first.
3. The two indexes ship in a release after the storage consolidation's first.

## Open question

Cut at build time: the macOS and Windows old-file proofs, the id-copy warning line and the 200-path cap are open to cut if a spike at the real size shows the plain path is fast enough (the first spike read 70 and 82 ms without them). A rename then takes the full pass on every system, as on Linux today.

A change the watcher misses is found within 10 minutes and no longer at the next save. Acceptable, or should the full pass's ceiling come down?
