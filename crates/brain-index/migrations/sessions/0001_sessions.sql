-- What was said in past Claude Code sessions. Not a cache: tombstones, skips and the switch
-- cannot be rebuilt from anything, and an exchange outlives the session file it came from.
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- One question and the answer to it, keyed by the question's record.
CREATE TABLE exchanges(
    id      INTEGER PRIMARY KEY,
    uuid    TEXT NOT NULL UNIQUE,
    session TEXT NOT NULL,
    cwd     TEXT,
    branch  TEXT,
    at      INTEGER NOT NULL, -- milliseconds since 1970
    until   INTEGER NOT NULL, -- when its last words were said
    agent   INTEGER NOT NULL,
    text    TEXT NOT NULL,
    title   TEXT -- the typed question, as a session's title shows it
);
CREATE INDEX exchanges_session ON exchanges(session);
CREATE INDEX exchanges_at ON exchanges(at);

-- Every record an exchange was seen to hold, `held` for those of the text kept.
CREATE TABLE records(
    exchange INTEGER NOT NULL REFERENCES exchanges(id) ON DELETE CASCADE,
    record   TEXT NOT NULL,
    held     INTEGER NOT NULL,
    PRIMARY KEY(exchange, record)
);

-- Every session an exchange was seen under: a fork copies records into another.
CREATE TABLE seen(
    exchange INTEGER NOT NULL REFERENCES exchanges(id) ON DELETE CASCADE,
    session  TEXT NOT NULL,
    PRIMARY KEY(exchange, session)
);
CREATE INDEX seen_session ON seen(session);

-- The names a session was given, by the model or the person.
CREATE TABLE titles(session TEXT PRIMARY KEY, title TEXT NOT NULL, rank INTEGER NOT NULL);

CREATE VIRTUAL TABLE exchanges_fts USING fts5(
    text, content='exchanges', content_rowid='id',
    tokenize='porter unicode61 remove_diacritics 1'
);
-- A deleted word leaves the index's own pages too.
INSERT INTO exchanges_fts(exchanges_fts, rank) VALUES('secure-delete', 1);

CREATE TRIGGER exchanges_added AFTER INSERT ON exchanges BEGIN
    INSERT INTO exchanges_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER exchanges_removed AFTER DELETE ON exchanges BEGIN
    INSERT INTO exchanges_fts(exchanges_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
CREATE TRIGGER exchanges_rewritten AFTER UPDATE OF text ON exchanges
WHEN old.text IS NOT new.text BEGIN
    INSERT INTO exchanges_fts(exchanges_fts, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO exchanges_fts(rowid, text) VALUES (new.id, new.text);
END;

-- Session files read whole: as they were, and how many of their turns were left out.
CREATE TABLE reads(
    file     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    withheld INTEGER NOT NULL
);

-- What was deleted, never read again: ids, days and a folder, no words.
CREATE TABLE tombstones(
    kind   TEXT NOT NULL CHECK (kind IN ('record', 'session', 'days')),
    value  TEXT NOT NULL, -- an id, or the first day
    last   TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL DEFAULT '',
    made   INTEGER NOT NULL,
    PRIMARY KEY(kind, value, last, folder)
);

CREATE TABLE skips(folder TEXT PRIMARY KEY);

-- A deleted session's files, as they were when their record ids were last taken.
CREATE TABLE buried(file TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL);
