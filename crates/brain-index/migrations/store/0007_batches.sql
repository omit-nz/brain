-- The log of the write door (src/records.rs): a batch is one write, by one writer, and an undo is a
-- batch of its own, so nothing here is ever deleted. `seq` is the order batches were written in,
-- which neither the clock nor the id can be trusted for. `writer` is an agent's session or a
-- bridge's name, and empty where there is none; `at` is milliseconds since 1970.
CREATE TABLE batches (
    id TEXT NOT NULL PRIMARY KEY,
    seq INTEGER NOT NULL UNIQUE,
    writer_kind TEXT NOT NULL
        CHECK (writer_kind IN ('person', 'agent', 'bridge', 'import', 'daemon')),
    writer TEXT NOT NULL,
    at INTEGER NOT NULL,
    label TEXT NOT NULL,
    -- Nothing writes it yet.
    request TEXT,
    undoes TEXT REFERENCES batches(id) CHECK (undoes <> id)
) STRICT;
-- A batch is undone once.
CREATE UNIQUE INDEX batches_undoes ON batches(undoes) WHERE undoes IS NOT NULL;
-- Each record as a batch found it and left it, by `id` in write order.
CREATE TABLE changes (
    id INTEGER PRIMARY KEY,
    batch TEXT NOT NULL REFERENCES batches(id),
    record_kind TEXT NOT NULL,
    record TEXT NOT NULL,
    verb TEXT NOT NULL,
    -- The version it was made from, none for a create: the log alone knows that of a record gone.
    version INTEGER,
    before TEXT,
    after TEXT
) STRICT;
CREATE INDEX changes_by_batch ON changes(batch);
CREATE INDEX changes_by_record ON changes(record_kind, record);
