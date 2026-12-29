-- The wipe and the refusal count say what state they are in, and the database holds them to it.
-- A file made by 0001 has none of this: its one wipe row is a wipe in progress, and a refusal row
-- whose `stopped` does not match its count is made to.

-- The last wipe of a log keeps its row once it is finished, so its removal never starts again; only
-- a later removal takes the row over.
ALTER TABLE wipes ADD COLUMN phase TEXT NOT NULL DEFAULT 'Running'
    CHECK (phase IN ('Running', 'Finished'));

-- A log has stopped when its refusal count is `STOP_AFTER` and not before.
CREATE TABLE refusals_held (
    log     TEXT PRIMARY KEY,
    status  INTEGER NOT NULL,
    count   INTEGER NOT NULL,
    stopped INTEGER NOT NULL CHECK (stopped IN (0, 1)),
    CHECK (stopped = (count >= 5))
) STRICT;
INSERT INTO refusals_held(log, status, count, stopped)
    SELECT log, status, count, count >= 5 FROM refusals;
DROP TABLE refusals;
ALTER TABLE refusals_held RENAME TO refusals;

-- `origin` is `Edited` once this computer has sent its own change to a file that sync created.
CREATE TABLE files_held (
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
INSERT INTO files_held(log, file, path, version, body_hash, replaces_hash, body, origin, written)
    SELECT log, file, path, version, body_hash, replaces_hash, body, origin, written FROM files;
DROP TABLE files;
ALTER TABLE files_held RENAME TO files;

-- The last entry this computer wrote and recorded, so that one it died before recording is pulled
-- like any other computer's.
ALTER TABLE logs ADD COLUMN sent INTEGER NOT NULL DEFAULT 0;
