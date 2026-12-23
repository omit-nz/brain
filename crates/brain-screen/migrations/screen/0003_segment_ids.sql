-- A segment's id is never given again once its row is deleted, so the spans a delete takes out
-- by the ids of its rows are never those of a segment written after it.
CREATE TABLE screen_segments_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bundle_id TEXT NOT NULL,
    title TEXT NOT NULL,
    url TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    private INTEGER NOT NULL,
    stretch_id INTEGER,
    marked INTEGER NOT NULL DEFAULT 0,
    moved_uid TEXT,
    moved_kind TEXT
);
INSERT INTO screen_segments_new (id, bundle_id, title, url, started_at, ended_at, private,
    stretch_id, marked, moved_uid, moved_kind)
SELECT id, bundle_id, title, url, started_at, ended_at, private, stretch_id, marked, moved_uid,
    moved_kind
FROM screen_segments;
DROP TABLE screen_segments;
ALTER TABLE screen_segments_new RENAME TO screen_segments;
CREATE INDEX screen_segments_started ON screen_segments(started_at);
CREATE INDEX screen_segments_stretch ON screen_segments(stretch_id);
