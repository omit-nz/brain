-- A folder is its vault's id and its path in that vault, so a vault that moves changes nothing;
-- no released brain ever wrote a row of the table this replaces, so none is carried.
DROP TABLE folders;
CREATE TABLE folders (
    log   TEXT PRIMARY KEY,
    vault TEXT NOT NULL CHECK (vault <> ''),
    path  TEXT NOT NULL
) STRICT;
