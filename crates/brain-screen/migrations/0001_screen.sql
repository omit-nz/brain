CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE screen_segments (
    id INTEGER PRIMARY KEY,
    uid TEXT NOT NULL UNIQUE,
    device TEXT NOT NULL,
    bundle_id TEXT,
    title TEXT,
    url TEXT,
    started_at INTEGER,
    ended_at INTEGER,
    company_id TEXT NULL,
    private INTEGER
);
CREATE TABLE screen_text (
    id INTEGER PRIMARY KEY,
    uid TEXT NOT NULL UNIQUE,
    device TEXT NOT NULL,
    segment_id INTEGER REFERENCES screen_segments ON DELETE CASCADE,
    captured_at INTEGER,
    text TEXT,
    title TEXT,
    source TEXT CHECK (source IN ('ax', 'ocr')),
    hash TEXT
);
CREATE TABLE screen_links (
    text_id INTEGER REFERENCES screen_text ON DELETE CASCADE,
    kind TEXT CHECK (kind IN ('profile', 'company')),
    url TEXT
);
CREATE TABLE screen_pauses (
    id INTEGER PRIMARY KEY,
    started_at INTEGER,
    ended_at INTEGER NULL,
    reason TEXT
);
CREATE TABLE screen_settings (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE screen_purges (id INTEGER PRIMARY KEY, requested_at INTEGER);
CREATE INDEX screen_text_segment ON screen_text(segment_id);
CREATE INDEX screen_text_captured ON screen_text(captured_at);
CREATE INDEX screen_links_text ON screen_links(text_id);
CREATE INDEX screen_segments_started ON screen_segments(started_at);
CREATE INDEX screen_segments_bundle ON screen_segments(bundle_id);

-- desk-exclude's own tables, kept for the no-AI filter's data (the never list of people and
-- profiles, and the chats and people opted in).
CREATE TABLE diary_opt_ins (
    kind TEXT CHECK (kind IN ('person', 'chat')),
    key TEXT,
    at INTEGER,
    PRIMARY KEY (kind, key)
);
CREATE TABLE never (
    kind TEXT CHECK (kind IN ('profile', 'company', 'person')),
    key TEXT,
    at INTEGER,
    PRIMARY KEY (kind, key)
);

CREATE TABLE clients (
    company_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    active INTEGER NOT NULL,
    no_ai INTEGER NOT NULL
);
CREATE TABLE client_domains (
    company_id TEXT NOT NULL REFERENCES clients ON DELETE CASCADE,
    domain TEXT NOT NULL,
    PRIMARY KEY (company_id, domain)
);
CREATE TABLE client_contacts (
    company_id TEXT NOT NULL REFERENCES clients ON DELETE CASCADE,
    name TEXT,
    email TEXT
);
CREATE TABLE changes (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, at INTEGER NOT NULL);
