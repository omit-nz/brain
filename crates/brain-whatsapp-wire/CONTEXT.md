# brain-whatsapp-wire

## Inputs

The brain crates it builds on, as its `Cargo.toml` names them: `brain-platform`.

## Process

What brain and the WhatsApp reader say to each other: the events and commands, one JSON value a line on the reader's stdin and stdout, and the reader's spool. The reader numbers every event and writes it to the spool before it sends it, and drops a line only once brain has acked it, so a restart of either side replays what was not stored. Lines that are lost are announced by one `Lost` event and never renumbered. The spool is readable by its owner alone.

## Outputs

Its public API in `src/lib.rs`, for `brain-whatsapp` and `brain`; a change there is a change to each of them.

## Check

`scripts/test.sh -p brain-whatsapp-wire`
