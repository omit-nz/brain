# brain-chats

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-index`, `brain-platform` and `brain-whatsapp-wire`.

## Process

Chats linked into brain. `messages.db` in the data folder is the lasting copy of what was said and holds which chats the person picked. The reader's events are stored in order, once, with the cursor in the same transaction, so brain acks only what it stored. An edit or a delete leaves the earlier words in neither the database nor its log. Two ids of one person become one chat, picked if either was. `supervise` runs the reader while an account is linked or asked for. Nothing calls it yet, and nothing searches the chats.

@../../processes/databases.md

## Outputs

Its public API in `src/lib.rs`, for `brain` to use.

## Check

`scripts/test.sh -p brain-chats`
