-- The screen store: segments as the port kept them, without its device, company and uid columns,
-- with the stretch a segment is in and whether it was marked. Times are seconds since 1970.
CREATE TABLE screen_segments (
    id INTEGER PRIMARY KEY,
    bundle_id TEXT,
    title TEXT,
    url TEXT,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    private INTEGER NOT NULL,
    stretch_id INTEGER,
    marked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX screen_segments_started ON screen_segments(started_at);

-- Each row of the older capture's file already moved in, by its id there, so a second move
-- copies nothing. No delete touches it.
CREATE TABLE history_moved (source_id TEXT PRIMARY KEY);
