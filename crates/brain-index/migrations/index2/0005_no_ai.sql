-- Whether the note is tagged `no-ai`, so no reader that answers a model is shown it. A pass under
-- the rules that write it reads every note again.
ALTER TABLE notes ADD COLUMN no_ai INTEGER NOT NULL DEFAULT 0;
