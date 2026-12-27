People are in the record (`brain_index::people`): who said no to being recorded.
`may_record` is the one way a decision reads what a person said yes to, it only reads, and anything it cannot read is no.
The call recorder, which cannot link brain, asks through `brain people may-record` and `brain people note-decline`: one JSON object on stdin, taken in `main` before anything loads a model, on a store opened as it is (`Store::open_current`, never made or migrated, a short wait for a lock).
Exit 0 allows, 1 denies, and any other exit is no answer, which the recorder treats as no.
`note-decline` writes the record outside the daemon, in one short immediate transaction.
