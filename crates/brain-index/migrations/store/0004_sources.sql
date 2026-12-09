-- Sources: programs the person added, and the items, keys and measures their runs printed. Ids
-- are never reused, so a run started for a removed source never lands on a source added later.
CREATE TABLE feeds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    -- A JSON array of strings.
    command TEXT NOT NULL,
    every_mins INTEGER NOT NULL,
    personal INTEGER NOT NULL DEFAULT 0,
    added_at TEXT NOT NULL,
    cursor TEXT,
    -- Set when a run starts, and decides when the source is due; `last_run` only on a taken run.
    last_tried TEXT,
    last_run TEXT,
    last_end TEXT,
    failed_runs INTEGER NOT NULL DEFAULT 0,
    -- The brain version that held the source, NULL when not held.
    held_newer TEXT,
    held_restored INTEGER NOT NULL DEFAULT 0,
    flooded INTEGER NOT NULL DEFAULT 0
);
-- `content` is the keyed hash of the record, kept beside `rev` as its fingerprint.
CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    feed INTEGER NOT NULL REFERENCES feeds(id),
    source_id TEXT NOT NULL,
    rev TEXT NOT NULL,
    content BLOB NOT NULL,
    at TEXT,
    title TEXT,
    gist TEXT,
    link TEXT,
    no_ai INTEGER NOT NULL,
    gone INTEGER NOT NULL DEFAULT 0,
    first_read TEXT NOT NULL,
    last_revised TEXT NOT NULL,
    UNIQUE (feed, source_id)
);
CREATE TABLE item_keys (
    item INTEGER NOT NULL REFERENCES items(id),
    kind TEXT NOT NULL CHECK (kind IN ('company', 'note', 'app', 'release', 'flag', 'person')),
    value TEXT NOT NULL
);
CREATE INDEX item_keys_by_value ON item_keys(kind, value);
CREATE INDEX item_keys_by_item ON item_keys(item);
CREATE TABLE item_measures (
    id INTEGER PRIMARY KEY,
    feed INTEGER NOT NULL REFERENCES feeds(id),
    item INTEGER NOT NULL REFERENCES items(id),
    name TEXT NOT NULL,
    dims TEXT NOT NULL,
    -- In its canonical form, so one window is one row.
    window TEXT NOT NULL,
    window_start TEXT NOT NULL,
    window_end TEXT NOT NULL,
    value REAL NOT NULL,
    unit TEXT NOT NULL,
    rev TEXT NOT NULL,
    UNIQUE (feed, name, dims, window, window_end)
);
-- Trace sources owed a purge: `prefix = 1` rows are `item:<name>:` prefixes for the miss purge,
-- `prefix = 0` rows exact trace sources.
CREATE TABLE item_purges (
    source TEXT PRIMARY KEY,
    prefix INTEGER NOT NULL
);
-- Made once: item content hashes are keyed with it, so a guessed record cannot be matched by its
-- hash.
INSERT INTO meta(key, value) VALUES ('items.key', hex(randomblob(32)));
