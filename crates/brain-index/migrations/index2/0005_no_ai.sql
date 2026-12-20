-- Whether the note is tagged `no-ai`, so no reader that answers a model is shown it. A pass under
-- the rules that write it reads every note again. A row from before was never read for the tag,
-- so it holds back until that pass reads it: every insert names the column.
ALTER TABLE notes ADD COLUMN no_ai INTEGER NOT NULL DEFAULT 1;
