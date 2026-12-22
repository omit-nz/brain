-- Times are seconds since 1970.

-- What was in front, a segment at a time: metadata only, the title and address already scrubbed.
-- A stretch is a run of segments on one window; `marked` is set when the daemon folds in a mark.
-- AUTOINCREMENT: an id is never used twice, so a close by id never ends a row that took the id of
-- one a forget deleted.
CREATE TABLE screen_segments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bundle_id TEXT NOT NULL,
    title TEXT NOT NULL,
    url TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    private INTEGER NOT NULL,
    stretch_id INTEGER,
    marked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX screen_segments_started ON screen_segments(started_at);
CREATE INDEX screen_segments_stretch ON screen_segments(stretch_id);

CREATE TABLE screen_pauses (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    reason TEXT NOT NULL
);
CREATE TABLE screen_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
-- A delete whose bytes a reader kept in the file: the next checkpoint finishes it.
-- AUTOINCREMENT: an id is never used twice, so a row written during a checkpoint is never taken
-- for one the checkpoint finished.
CREATE TABLE screen_purges (id INTEGER PRIMARY KEY AUTOINCREMENT, requested_at INTEGER NOT NULL);

-- A request to mark the moment, which the daemon folds onto the stretch it falls in. The fold
-- writes `stretch_id`, so a forget finds the mark's stretch by it, not by time against segments
-- a forget may have taken; none until folded, none for a mark that marked nothing, and none once
-- a delete or an expiry takes the last segment of its stretch.
CREATE TABLE screen_marks (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    tag TEXT,
    stretch_id INTEGER
);

-- What the person never wants read. A client row keeps the client's names, domains and contacts
-- as written (a JSON array), so a client renamed or removed in the directory stays never read.
CREATE TABLE never (
    kind TEXT NOT NULL CHECK (kind IN ('app', 'site', 'client', 'folder')),
    key TEXT NOT NULL,
    names TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (kind, key)
);
-- A sensitive app or site of the catalogue, off by default, that the person turned on.
CREATE TABLE sensitive_on (
    kind TEXT NOT NULL CHECK (kind IN ('app', 'site')),
    key TEXT NOT NULL,
    PRIMARY KEY (kind, key)
);
-- Each row of older history already copied in, by its id there, so a rerun copies nothing.
CREATE TABLE history_moved (source_id INTEGER PRIMARY KEY);
