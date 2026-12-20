-- Whether the note was tagged `no-ai` when it was last read: what a gone note, which the index no
-- longer holds, is still kept from a model by.
ALTER TABLE notes ADD COLUMN no_ai INTEGER NOT NULL DEFAULT 0;
