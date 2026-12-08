# brain

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-hours`, `brain-index`, `brain-note`, `brain-platform`, `brain-reflex`, `brain-report`.

## Process

An extension is a program a person installs at `plugins/<name>/brain-<name>` in brain's data folder, which `brain <name>` runs in brain's place (`crates/brain/src/extension.rs`). It is given `BRAIN_NOTES` (where finished notes go, which is brain's choice and decides who may read them), `BRAIN_WORK` (its own folder) and `BRAIN_ME`. It runs as the person, so this is not a sandbox. It lives in the data folder because an update replaces the whole install folder. brain's own commands always win.

Set up means `config.toml` exists. Before it does, `brain mcp` writes nothing, and looks for the config again at each call; the only writes a hook makes are `setup.json`, which holds the offer of setup, its lock, and the owner-only data folder they sit in. Every write to the config is a read, change and save under `config.lock`, and `brain setup` writes it last, after the notes folder and the index. The guided first run (`tutorial`) says what to ask next from the index and the stores; `setup.json` keeps the step reached, written only when its lock is free. Note text there is the indexed one, fenced, never read from the file again.

`brain memory follow` makes the memory import repeat: the daemon looks at the followed folder every minute (`import::sync`). The folder is `[memory] projects`, read from `follow` too, the name releases up to 0.2.11 follow with nothing withheld; the new name is what keeps one still running from copying what this brain chose to. `import.lock` is held from the ledger's read to its last save by every command that writes it. A copy whose bytes are no longer what brain wrote is never archived. One whose source is gone is archived when its ledger entry names the followed folder and two looks in a row found nothing there; every archive goes through one gate (`archive_due`), and any number may be due, because an archive is undone. A project the pass did not read, as one behind a link, has nothing gone. Where a project's memory folder links to another's, its copies and records move to that name, older records included; where both names have a copy, the old name's is due at once, and an archived copy counts as the new name's. The ledger holds one record a source for copies in the vault or removed by the person. An archived copy's record leaves it for `follow-archive.json` (`import::archived`), saved before the file moves, so nothing that rewrites the ledger can lose one. Each pass first reconciles the two with the files, which finishes a pass cut short and is the only place a record is dropped; it saves the ledger before the records. A returned source moves its file back; a returned and changed one is copied afresh under the same id. `daemon::forget` keeps the traces of ids the records name. A person's "still true" (`capture::confirm`) rewrites one note through the same writer, so a followed copy stays followed, and sets its time a microsecond earlier so the index reads it again. A copy made before copies said when their memory was changed gets that one line (`date_copies`): only one the ledger accepts, of an unchanged source, through the writer that clears review dates, so the records take the new bytes before any note does.

Rooms are folders of posts in the vault (`room`), read by any process with no lock beyond each reader's own (`room-readers/<hash>.lock`), and each read stamps the reader's `.read` with its time. A read or watch that shows a session an ask for its name also writes it to `activity.db`'s `shown`, under that store's write lock; a store that cannot be written is said on stderr and never fails the read. `room::post` resolves a post's addressees (`asks`) before it writes anything: one gone past `asks::LIVE` refuses it, one reading elsewhere gets a copy (`copy_of`) in its home room, which the index skips. The daemon raises slips on a thread of its own every ten minutes (`slips::tick`, one at a time under `slips.lock`): it records each in `activity.db` under a unique key before it posts it, keeps the room it is posting to, and posts one only when that room holds no post with its `slip_of`, so a crash between the two never posts twice.

@../../processes/databases.md
@../../processes/people.md
@../../processes/writer-lock.md
@../../processes/memory-trim.md
@../../processes/transcripts.md

## Outputs

The `brain` binary: the CLI, the daemon and the MCP server a person's sessions reach.

## Check

`scripts/test.sh -p brain`
