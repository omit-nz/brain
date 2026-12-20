-- Whether the note was tagged `no-ai` when it was last read: what a gone note, which the index no
-- longer holds, is still kept from a model by. A note gone before this was never read for the
-- tag, so it holds back; a pass writes the column for every note it reads.
ALTER TABLE notes ADD COLUMN no_ai INTEGER NOT NULL DEFAULT 1;
