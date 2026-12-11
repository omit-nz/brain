-- Owner runs: one row a run, and one `over_day` row for a room's first refusal of a day. Times are
-- `YYYY-MM-DDTHH:MM:SSZ`, so text order is time order. `pgid` and `leader_start` name the run's
-- process group, so a run killed with brain can be stopped by the next one. `kept_bytes` is the
-- size of the copy `kept` names, counted as the run kept it, so `due` never walks a copy.
CREATE TABLE runs (
    id INTEGER PRIMARY KEY,
    room TEXT NOT NULL,
    started TEXT NOT NULL,
    ended TEXT,
    exit INTEGER,
    how TEXT NOT NULL CHECK (how IN ('running', 'done', 'failed', 'timed_out', 'blocked', 'unseen', 'over_day')),
    listed TEXT NOT NULL,
    kept TEXT,
    kept_bytes INTEGER,
    pgid INTEGER,
    leader_start TEXT
);
CREATE INDEX runs_by_room ON runs(room, started);

-- The last commit known clean in each owner's copy, by the copy's path: kept here and not beside
-- the copy, where a run that is killed could leave its own.
CREATE TABLE copies (
    copy TEXT PRIMARY KEY,
    checked TEXT NOT NULL
);
