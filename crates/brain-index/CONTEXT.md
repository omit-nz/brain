# brain-index

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-names`, `brain-note`, `brain-platform`, `brain-report`.

## Process

@../../processes/databases.md
@../../processes/people.md
@../../processes/writer-lock.md
@../../processes/transcripts.md
@../../processes/rooms.md

`records.rs` is the write door for records that keep a version: `write` makes one batch in one transaction, refusing a change made from any version but the current one, and `undo` takes a batch back with a new batch of its inverses, unless a later batch touched one of its records. The door logs to `batches` and `changes` in `brain.db` and touches no record's own table: the crate that owns one gives it an `Applier`. `brain-work` calls it.

The index keeps in `meta` (`unread`) the path and title of a note that left search while its file could not be read, so a model's write by that name still meets it. A pass drops one once its file is read again or is gone (a moved file is gone from its path), and all of them when the index becomes another vault's.

`cc` is a build dependency that no code here uses. `aws-lc-sys` turns its `parallel` on in a whole-workspace build, and naming it here turns it on for this crate and each one above, so `-p` finds the OpenSSL already compiled. `brain-repo-rules` fails without it.

`upgrade::ready_with` folds the records of a release before `brain.db` into it. Before that first upgrade, `look::faults` reads each of them whole and writes nothing: a folder with a damaged, newer, emptied or uncounted record is refused with a named list (`look::Refused`) and left as it was, with no log made beside a file that had none. So is one whose `work.db` has no node beside a work graph set aside that holds some or cannot be read, so that work is not passed over. A record a cut write left a journal beside is rolled back in a private copy in `look-copies/`, which is gone when the look ends. Until a writer has taken such a folder, `sessions::skipped_in` and `sessions::recorded` are `Updating` by the names in it alone, so a memory sync, a provider's import, a pull of a feed and a clearing of review dates write no note, and no default is taken for the person's choice. A file it cannot reach is an error, not a fault. `upgrade::record_with` takes up the record alone, with no notes folder, for a command that must read it before the person has said which folder is theirs, and for a daemon whose notes folder is away. A new record of an earlier release is named in the `legacy` list its `ExtraFold` gives, or the look never sees it.

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-index`
