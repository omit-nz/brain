-- What a person's scheduled agent handed in. Strangers wrote the items: each is kept as handed
-- over, and nothing reads them yet. They are not notes. A time brain compares or says itself is in
-- microseconds since 1970, UTC.

CREATE TABLE source_items(
    source   TEXT NOT NULL,
    -- The item's own id in the app it came from.
    ref      TEXT NOT NULL,
    link     TEXT,
    who      TEXT,
    -- As handed over, offset and all.
    said_at  TEXT NOT NULL,
    text     TEXT NOT NULL,
    added_us INTEGER NOT NULL,
    PRIMARY KEY(source, ref)
);
CREATE INDEX source_items_added ON source_items(added_us);

-- One row a source: up to when it was read, which only moves forward, and when it last handed
-- over.
CREATE TABLE source_runs(
    source      TEXT PRIMARY KEY,
    read_to_us  INTEGER,
    last_run_us INTEGER NOT NULL
);
