# brain-sync

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-note`, `brain-platform`, `brain-seal`, `brain-wire`.

## Process

`brain-sync`: the client of team sync, above `brain-index`, `brain-note`, `brain-platform`, `brain-seal` and `brain-wire`. `sync.db`, beside the index, holds what cannot be read again from anywhere else: each log's high-water head and applied cursor, the control entries, which folder of which vault a log is (the vault's id and the path in it, so a vault that moves changes nothing), a row for each synced file with its plaintext merge base (written false from the intent until the file is on disk, behind once a newer text of the log was left out here), the last word of the log on each file that could not be written yet, the person's yes to a wipe, who an owner let into a folder, the wipe in progress and the refusals that stop a log. It is a new file, so a release before it never opens it, and it is opened through `brain_index::db::open` with its own migrations namespace. A sync thread waits only through `Waiter` and reaches the network only through `Transport` and `Pushes`, so a test injects each. The interfaces are frozen. Of their bodies, `State`, `log`, `team`, `folder`, `merge`, `pass`, `join`, the byte form of `Keys` and its load, the finding of this computer's id in a team or folder and some of the test fakes are written; the rest are not. A pull keeps only what a computer the log lists has signed for, and reads a long log in batches, so its caller pulls again while `Pulled::more` says so.

A pass (`pass::SyncPass`) reads the team log, then each folder of the vault it was made for: `folder::apply` writes a pull, `folder::local_changes` finds what to send. One file never holds the others: what the log says of a file that cannot be written, moved or archived now is kept in `waiting` with its text, the cursor goes on, every later pass tries it again, and nothing here is sent over it. A new intent is recorded before a file is touched and a row is marked written after, so a death at any point loses no edit and sends nothing. A write that is refused puts the row back as it was, so it is done again from the same base. A file behind the log sends its rename and nothing over the newer text: an edit goes as a new file under a number, and only then is the row forgotten; a delete is not sent, and the row of a file gone from here keeps the name until the log says more of it, and is no more than that name: another text put there is another file, and it counts for no note of the folder. A folder that was emptied of its notes (`folder::local::emptied`) is away, so nothing is written into it or sent for it, and each pass says so. `folder::excluded` is the one rule of what never goes out, is never written and is never merged. A text also goes out only where the index has read that very text and holds it back from no one (`folder::Judge`, handed in by the caller, is given the hash of the bytes to be sent), and where no filter holds the very text that would be sent, which is also never merged. The judge is asked again right before the commit that would carry a change (`log::push`): a put it no longer clears waits for a later pass, and a move it no longer clears ends the push as a conflict, so the folder is read afresh. A note renamed and then edited before its move was sent goes as a delete and a new note, since a rename is known by its text alone. A text the index has not read is `Why::NotRead`, its rename is no delete, and the pass ends `Unsent` so that it is tried again. A file is written with the time of this computer, never the sender's, because the index tells a changed file by its size and time. A folder belongs to one log: none is put on, in or around the folder of another, there or away. All of them are of one vault, since two vaults may lie in one another and where the other one is may not be known. A failure is said once until a pass goes through.

Limits: a copy of the vault taken up in its place with `brain init`, an older one too, is the same vault, as everywhere in brain, so its older texts and missing files go to the team as edits and deletes.

`threads` is what runs the passes and reads the relay's socket, each on a thread of its own, so a save never waits for the relay. The caller provides what a pass is (`Passes`) and how the socket is opened (`Link`). A save is left to settle before it is read, a failed pass is tried once more after a minute, and a socket that is down is opened again, the wait doubling up to five minutes. The relay names the logs it pushes, so past 1024 of them the pass is a full one. The daemon starts them. `end` tells both to end and waits for neither; `ended` says that no pass runs any more. A pass sends nothing once it is told to end, once `sync.db` says sync is off or is gone, or once another folder than the one it was made for is at the vault's path, asked before every request, a commit among them. A folder whose `.brain` cannot be read or names another vault (`brain_index::vaults::mark_problem`) is another folder too, which is all that says so where the system gives no identity. A vault that is away is not another folder, and no `.brain` is no reason. It asks the same between a folder's pull and its apply, so it writes nothing it has just brought, and again before it reads the folder's files.

`brain` builds on it only with `--features team-sync`, which no release of brain builds; team sync is planned.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for the crates above it; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-sync`

CI lints the workspace and tests `brain` with `--features team-sync`.
