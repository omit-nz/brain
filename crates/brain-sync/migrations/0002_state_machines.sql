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
