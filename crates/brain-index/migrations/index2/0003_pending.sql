-- The notes waiting to be embedded, so a round reads them and nothing else.
CREATE INDEX notes_pending ON notes(id) WHERE embedded = 0;
