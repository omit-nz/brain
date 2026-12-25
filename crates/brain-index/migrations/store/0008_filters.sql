-- The filters that matched the note when it was last read, by name: what a gone note, which the
-- index no longer holds, is still kept back by. A note gone before this was never read under them,
-- so every filter holds it; a pass writes the column for every note it reads, and empties it for one
-- whose file it sees and does not read.
ALTER TABLE notes ADD COLUMN filters TEXT;
