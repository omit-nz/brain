-- The last word of the log on each file that this computer could not write, move or archive yet, with
-- its text, so that the cursor goes on past it and every later pass tries it again. An unwritten row
-- of `files` holds the cursor unless its file is in here. `body` is none where the log only moved or
-- deleted the file.
CREATE TABLE waiting (
    log     TEXT NOT NULL,
    file    TEXT NOT NULL,
    seq     INTEGER NOT NULL,
    at_ms   INTEGER NOT NULL,
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    path    TEXT NOT NULL,
    body    BLOB,
    PRIMARY KEY (log, file)
) STRICT, WITHOUT ROWID;

-- The log has a newer text of this file that this computer left out.
ALTER TABLE files ADD COLUMN behind INTEGER NOT NULL DEFAULT 0 CHECK (behind IN (0, 1));
