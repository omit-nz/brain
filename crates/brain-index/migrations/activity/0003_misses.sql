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
