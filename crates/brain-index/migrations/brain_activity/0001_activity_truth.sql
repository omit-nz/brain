-- What brain did, counted per day, and the questions no note answered. Unlike the index it is not
-- rebuilt from the vault.

CREATE TABLE activity_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- One row per day, kind and door ('' when a count has no door). Kinds and doors are names from
-- brain-report; nothing here holds note or question text.
CREATE TABLE activity_counts (
    day TEXT NOT NULL,
    kind TEXT NOT NULL,
    door TEXT NOT NULL DEFAULT '',
    n INTEGER NOT NULL,
    PRIMARY KEY (day, kind, door)
);

-- What was asked and found wanting. The question text stays on this machine: no report reads
-- this table.
CREATE TABLE gaps (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    door TEXT NOT NULL,
    query TEXT NOT NULL,
    area TEXT,
    filled_at TEXT
);

CREATE INDEX gaps_open ON gaps(at) WHERE filled_at IS NULL;

-- A question has one open gap, however it is cased or spaced and whichever door asks it.
CREATE UNIQUE INDEX gaps_one_open ON gaps(lower(trim(query))) WHERE filled_at IS NULL;

-- The usage ledger: each closed day's report as signed, written before it is sent and resent
-- byte for byte. outcome is pending, sent, refused: <status> or failed: <status or error kind>.
CREATE TABLE activity_sends (
    day TEXT PRIMARY KEY,
    at TEXT NOT NULL,
    body BLOB NOT NULL,
    signature TEXT NOT NULL,
    outcome TEXT NOT NULL
);

-- What a session told brain it missed, buried or showed wrong, each to become a search test case.
-- It holds text a session wrote, which may quote a note: it stays on this machine, and no report
-- reads it.
CREATE TABLE misses (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    door TEXT NOT NULL,
    kind TEXT NOT NULL,
    query TEXT NOT NULL,
    expected TEXT NOT NULL,
    truth TEXT NOT NULL,
    source TEXT NOT NULL,
    shown TEXT
);

-- Asks that slipped: a room post for a reader that reader was never shown (unshown), was shown
-- but never answered (unanswered, kept only, never posted), or that a session reported. Each is
-- raised once for its ask, its owner and its kind. Titles are a session's words: they stay on
-- this machine, and no report reads them.
CREATE TABLE slips (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    ask TEXT NOT NULL,
    room TEXT NOT NULL,
    asker TEXT NOT NULL,
    owes TEXT NOT NULL,
    asked_at TEXT NOT NULL,
    title TEXT NOT NULL,
    rel TEXT NOT NULL,
    what TEXT,
    posting TEXT,
    posted TEXT,
    UNIQUE (ask, owes, kind)
);

-- An ask a read showed to a name it owes, or a tick found in that name's seen set: never worked
-- out again, and dropped once the ask is too old to raise.
CREATE TABLE room_shown (
    ask TEXT NOT NULL,
    owes TEXT NOT NULL,
    asked_at TEXT NOT NULL,
    PRIMARY KEY (ask, owes)
);
