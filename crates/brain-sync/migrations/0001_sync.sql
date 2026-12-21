-- sync.db: what team sync cannot read again from anywhere else. A log, a file and a device are
-- 32 lowercase hex; a hash is its 32 bytes.

-- Where each log stands: the highest head ever seen (a head that goes back or changes at a seen
-- sequence is a fork) and the sequence applied to disk, which moves only forward.
CREATE TABLE logs (
    log       TEXT PRIMARY KEY,
    high_seq  INTEGER,
    high_hash BLOB,
    cursor    INTEGER NOT NULL DEFAULT 0,
    CHECK ((high_seq IS NULL) = (high_hash IS NULL))
) STRICT;

-- The control entries of every log, as the relay served them.
CREATE TABLE control (
    log   TEXT NOT NULL,
    seq   INTEGER NOT NULL,
    entry BLOB NOT NULL,
    PRIMARY KEY (log, seq)
) STRICT, WITHOUT ROWID;

-- Which folder on this computer a log is.
CREATE TABLE folders (
    log  TEXT PRIMARY KEY,
    path TEXT NOT NULL CHECK (path <> '')
) STRICT;

-- One row a file of a log. `body_hash` is what is being written and `replaces_hash` what the file
-- held when the intent was recorded (none when there was no file). `body` is the plaintext merge
-- base. `written` is 0 from the intent until the file is on disk, and an unwritten row is never
-- read as a delete. A written row goes back to 0 only for a later version (`intend`) or before its
-- file is moved away (`unsettle`). `origin` is `Received` only where sync itself created the file,
-- `Edited` once this computer has sent its own change to one.
CREATE TABLE files (
    log           TEXT NOT NULL,
    file          TEXT NOT NULL,
    path          TEXT NOT NULL CHECK (path <> ''),
    version       INTEGER NOT NULL,
    body_hash     BLOB NOT NULL CHECK (length(body_hash) = 32),
    replaces_hash BLOB CHECK (replaces_hash IS NULL OR length(replaces_hash) = 32),
    body          BLOB,
    origin        TEXT NOT NULL CHECK (origin IN ('Local', 'Received', 'Edited')),
    written       INTEGER NOT NULL CHECK (written IN (0, 1)),
    PRIMARY KEY (log, file)
) STRICT, WITHOUT ROWID;

-- The mark of a file brain's own hook or capture wrote: one a path, replaced by a later write. The
-- pass labels a file with this path and hash `Agent`, and any other `Unrecorded`; the row is
-- deleted once the pass that labelled the file has pushed it.
CREATE TABLE agent_writes (
    path TEXT PRIMARY KEY,
    hash BLOB NOT NULL CHECK (length(hash) = 32)
) STRICT, WITHOUT ROWID;

-- When the person first said yes, in a window that says removal deletes the copies received.
CREATE TABLE consent (
    log         TEXT PRIMARY KEY,
    accepted_ms INTEGER NOT NULL
) STRICT;

-- The last wipe of a log: the removal it is for, its counts, and the paths it deleted until the
-- receipt is taken. `phase` is `Running` until then and `Finished` after. A finished row stays, so
-- its removal never starts again; only a later removal takes the row over.
CREATE TABLE wipes (
    log         TEXT PRIMARY KEY,
    removal_seq INTEGER NOT NULL,
    phase       TEXT NOT NULL CHECK (phase IN ('Running', 'Finished')),
    deleted     INTEGER NOT NULL DEFAULT 0,
    "left"      INTEGER NOT NULL DEFAULT 0,
    waiting     INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE wiped_paths (
    log  TEXT NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (log, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT;

-- The last refusal a log got, how many times in a row, and whether it has stopped, which it has
-- when the count is `STOP_AFTER` and not before.
CREATE TABLE refusals (
    log     TEXT PRIMARY KEY,
    status  INTEGER NOT NULL,
    count   INTEGER NOT NULL,
    stopped INTEGER NOT NULL CHECK (stopped IN (0, 1)),
    CHECK (stopped = (count >= 5))
) STRICT;
