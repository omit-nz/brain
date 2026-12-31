# brain-chats

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-platform` and `brain-whatsapp-wire`.

## Process

Chats linked into brain. `messages.db` in the data folder is the lasting copy of what was said and holds which chats the person picked. The reader's events are stored in order, once, with the cursor in the same transaction, so brain acks only what it stored. An edit or a delete leaves the earlier words in neither the database nor its log; what a reader in the way or a full disk kept goes at a later batch or the next open. Two ids of one person become one chat, picked if either was. `supervise` runs the reader for the daemon while an account is linked or asked for, and says `no-reader` in the state when none is installed. With no account, it stores what a reader's spool still holds and removes it, once no reader holds it and before it starts another. `Store::search` matches words in the picked chats as notes are matched, keeps no index on disk, and gives a few short snippets. Nothing asks for an account yet; `search_chats` in `brain` searches them, through `Store::open_to_read`, which never writes a schema, scrubs or vacuums.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for `brain`.

## Check

`scripts/test.sh -p brain-chats`
