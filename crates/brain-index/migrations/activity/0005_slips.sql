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
CREATE TABLE shown (
    ask TEXT NOT NULL,
    owes TEXT NOT NULL,
    asked_at TEXT NOT NULL,
    PRIMARY KEY (ask, owes)
);
