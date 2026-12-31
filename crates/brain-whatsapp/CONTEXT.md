# brain-whatsapp

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-platform` and `brain-whatsapp-wire`.

## Process

The WhatsApp reader, a program of its own: `brain-whatsapp --data-dir <dir>`. It is a linked device, holds the session in the data directory, spools what WhatsApp delivers and talks over its stdin and stdout. It acks a message to WhatsApp only once the message is in the spool. It downloads a file only when asked, and only to a path built from parts it checked. It sends no message. A disappearing or view once message is passed on as a delete with no words, judged by the message's own marks; a marked edit is passed on as a delete of the message it edits. It exits non zero when the client stops, and says `refused` when WhatsApp turns the client away for good. It deletes the session only when WhatsApp ended it, took an unlink, or an unlink came before any account was linked; an unlink it did not take keeps the session and exits 3. A second reader on one directory exits 2. Nothing from a message reaches its log. brain's daemon runs it when it is installed beside `brain` and an account is linked or asked for, and no release installs it yet.

## Outputs

The `brain-whatsapp` program, and the protocol in `brain-whatsapp-wire`.

## Check

`scripts/test.sh -p brain-whatsapp`
