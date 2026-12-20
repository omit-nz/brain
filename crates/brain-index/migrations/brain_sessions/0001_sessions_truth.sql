-- What brain was told about past sessions: the switch, and what was deleted or left out. None of
-- it can be rebuilt; the words of the sessions themselves live in the cache.
CREATE TABLE session_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- What was deleted, never read again: ids, days and a folder, no words.
CREATE TABLE session_tombstones(
    kind   TEXT NOT NULL CHECK (kind IN ('record', 'session', 'days')),
    value  TEXT NOT NULL, -- an id, or the first day
    last   TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL DEFAULT '',
    made   INTEGER NOT NULL,
    PRIMARY KEY(kind, value, last, folder)
);

CREATE TABLE session_skips(folder TEXT PRIMARY KEY);

-- A deleted session's files, as they were when their record ids were last taken.
CREATE TABLE session_buried(file TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL);
