-- What was said in past Claude Code sessions, and a copy of what keeps it from being read. The
-- words are read again from session files still on disk; once a file is gone, so are its words.

-- One question and the answer to it, keyed by the question's record.
CREATE TABLE session_exchanges(
    id      INTEGER PRIMARY KEY,
    uuid    TEXT NOT NULL UNIQUE,
    session TEXT NOT NULL,
    cwd     TEXT,
    branch  TEXT,
    at      INTEGER NOT NULL, -- milliseconds since 1970
    until   INTEGER NOT NULL, -- when its last words were said
    agent   INTEGER NOT NULL,
    text    TEXT NOT NULL,
    title   TEXT, -- the typed question, as a session's title shows it
    -- Whether the person typed the question that opens an exchange: not an agent's, not a prompt
    -- nobody typed, not the prompt a session was started with.
    typed   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX session_exchanges_session ON session_exchanges(session);
CREATE INDEX session_exchanges_at ON session_exchanges(at);

-- Every record an exchange was seen to hold, `held` for those of the text kept.
CREATE TABLE session_records(
    exchange INTEGER NOT NULL REFERENCES session_exchanges(id) ON DELETE CASCADE,
    record   TEXT NOT NULL,
    held     INTEGER NOT NULL,
    PRIMARY KEY(exchange, record)
);

-- Every session an exchange was seen under: a fork copies records into another.
CREATE TABLE session_seen(
    exchange INTEGER NOT NULL REFERENCES session_exchanges(id) ON DELETE CASCADE,
    session  TEXT NOT NULL,
    PRIMARY KEY(exchange, session)
);
CREATE INDEX session_seen_session ON session_seen(session);

-- The names a session was given, by the model or the person.
CREATE TABLE session_titles(session TEXT PRIMARY KEY, title TEXT NOT NULL, rank INTEGER NOT NULL);

CREATE VIRTUAL TABLE session_exchanges_fts USING fts5(
    text, content='session_exchanges', content_rowid='id',
    tokenize='porter unicode61 remove_diacritics 1'
);
-- A deleted word leaves the index's own pages too.
INSERT INTO session_exchanges_fts(session_exchanges_fts, rank) VALUES('secure-delete', 1);

CREATE TRIGGER session_exchanges_added AFTER INSERT ON session_exchanges BEGIN
    INSERT INTO session_exchanges_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER session_exchanges_removed AFTER DELETE ON session_exchanges BEGIN
    INSERT INTO session_exchanges_fts(session_exchanges_fts, rowid, text)
    VALUES ('delete', old.id, old.text);
END;
CREATE TRIGGER session_exchanges_rewritten AFTER UPDATE OF text ON session_exchanges
WHEN old.text IS NOT new.text BEGIN
    INSERT INTO session_exchanges_fts(session_exchanges_fts, rowid, text)
    VALUES ('delete', old.id, old.text);
    INSERT INTO session_exchanges_fts(rowid, text) VALUES (new.id, new.text);
END;

-- Session files read whole: as they were, and how many of their turns were left out.
CREATE TABLE session_reads(
    file     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    withheld INTEGER NOT NULL
);

-- A copy of what brain.db holds against reading: the switch and the pause, what was deleted, the
-- folders left out, and the people who said no. A lost brain.db is brought back with these, and
-- they count as whole only once `fence_mirror_complete` is '1'.
CREATE TABLE fence_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE fence_session_tombstones(
    kind   TEXT NOT NULL CHECK (kind IN ('record', 'session', 'days')),
    value  TEXT NOT NULL, -- an id, or the first day
    last   TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL DEFAULT '',
    made   INTEGER NOT NULL,
    PRIMARY KEY(kind, value, last, folder)
);

CREATE TABLE fence_session_skips(folder TEXT PRIMARY KEY);

CREATE TABLE fence_session_buried(
    file TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL
);

CREATE TABLE fence_declined_people (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('self', 'person')),
    made_by TEXT NOT NULL CHECK (made_by IN ('source', 'user', 'proposal')),
    created_at TEXT NOT NULL
);
CREATE TABLE fence_declined_person_names (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES fence_declined_people(id),
    name TEXT NOT NULL,
    folded TEXT NOT NULL,
    origin TEXT NOT NULL
);
CREATE TABLE fence_declined_person_facts (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES fence_declined_people(id),
    scope TEXT NOT NULL,
    source TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('declined', 'granted')),
    at TEXT NOT NULL CHECK (length(at) = 20),
    evidence_key TEXT NOT NULL DEFAULT ''
);
