PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO meta VALUES('schema_version','4');
INSERT INTO meta VALUES('items.key','C0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FFEEC0FF');
CREATE TABLE vaults (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    fs_identity TEXT,
    save_folder TEXT NOT NULL,
    shared_folder TEXT,
    made INTEGER NOT NULL CHECK (made IN (0, 1))
);
CREATE TABLE sources (
    id INTEGER PRIMARY KEY,
    vault TEXT NOT NULL REFERENCES vaults(id),
    kind TEXT NOT NULL CHECK (kind IN ('home', 'folder', 'memory', 'rooms', 'served')),
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    served_at TEXT,
    served_by TEXT,
    UNIQUE (vault, name)
);
CREATE TABLE notes (
    id TEXT PRIMARY KEY,
    source INTEGER NOT NULL REFERENCES sources(id),
    path TEXT NOT NULL,
    path_hashed INTEGER NOT NULL DEFAULT 0,
    volume INTEGER,
    file_id BLOB,
    birth_ns INTEGER,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    file_hash BLOB NOT NULL,
    words_hash BLOB NOT NULL,
    here INTEGER NOT NULL CHECK (here IN (0, 1)),
    missed INTEGER NOT NULL DEFAULT 0,
    gone_at TEXT,
    purge_owed_at TEXT,
    made_hash BLOB,
    kept TEXT CHECK (kept IN ('kept', 'skipped')),
    status TEXT CHECK (status IN ('open', 'done')),
    status_at TEXT,
    owner TEXT,
    confirmed TEXT,
    confirmed_hash BLOB,
    review TEXT,
    line_owner TEXT,
    line_confirmed TEXT,
    line_review TEXT,
    line_status TEXT,
    first_seen TEXT NOT NULL,
    changed TEXT,
    changed_file_ns INTEGER,
    said TEXT,
    said_from TEXT,
    confirmed_for TEXT,
    shown_under TEXT
);
CREATE TABLE ids (id TEXT PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id));
CREATE TABLE history (
    id INTEGER PRIMARY KEY,
    note TEXT NOT NULL REFERENCES notes(id),
    at TEXT NOT NULL,
    what TEXT NOT NULL CHECK (what IN ('new', 'changed', 'moved', 'gone', 'returned', 'told')),
    old_path TEXT,
    new_path TEXT,
    file_hash BLOB,
    size INTEGER,
    file_ns INTEGER,
    who TEXT NOT NULL CHECK (who IN ('pass', 'command', 'sync'))
);
CREATE TABLE confirmed_words (
    note TEXT PRIMARY KEY REFERENCES notes(id),
    title TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE supersessions (
    id INTEGER PRIMARY KEY,
    from_note TEXT NOT NULL REFERENCES notes(id),
    to_note TEXT NOT NULL REFERENCES notes(id),
    kind TEXT NOT NULL CHECK (kind IN ('corrects', 'supersedes', 'copy_of')),
    by TEXT NOT NULL CHECK (by IN ('command', 'proposal')),
    state TEXT NOT NULL CHECK (state IN ('proposed', 'accepted', 'refused')),
    at TEXT NOT NULL,
    UNIQUE (from_note, to_note, kind)
);
CREATE UNIQUE INDEX notes_here ON notes(source, path) WHERE here = 1 AND missed = 0;
CREATE INDEX notes_file_hash ON notes(file_hash);
-- A vault with its home source, and three notes: one confirmed with its words, one with an owner
-- and a review day, one gone whose traces were purged, so its path is a hash.
INSERT INTO vaults VALUES('01938a2e-7c4f-7a51-9d3e-6b2f0c8e4a17','/Users/someone/notes','apfs:6c1f0e2a','inbox',NULL,0);
INSERT INTO sources VALUES(1,'01938a2e-7c4f-7a51-9d3e-6b2f0c8e4a17','home','home','/Users/someone/notes',NULL,NULL);
INSERT INTO notes VALUES('01938a2f-0d11-7b02-8e45-1f3c2a9b6d40',1,'decisions/pricing.md',0,1795327490,X'0000000000000000000000000004a1f3',1764201600123456789,412,1764547200987654321,X'5be0c6b8b6f4a0f1e0d4b2c9a7e3f1d5c8b6a4e2f0d8c6b4a2e0f8d6c4b2a0e8',X'a3f1c5e7d9b1a3c5e7f9d1b3a5c7e9f1d3b5a7c9e1f3d5b7a9c1e3f5d7b9a1c3',1,0,NULL,NULL,NULL,'kept',NULL,NULL,NULL,'2026-11-20',X'a3f1c5e7d9b1a3c5e7f9d1b3a5c7e9f1d3b5a7c9e1f3d5b7a9c1e3f5d7b9a1c3',NULL,NULL,'confirmed: 2026-11-20',NULL,NULL,'2026-11-01T09:12:44Z','2026-11-20T08:00:02Z',1764547200987654321,'2026-11-01','frontmatter','2026-11-20','decisions');
INSERT INTO notes VALUES('01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d',1,'clients/harbour.md',0,1795327490,X'0000000000000000000000000004a1f9',1764288000000000000,1033,1764633600000000000,X'9e7d5c3b1a0f8e6d4c2b0a9f7e5d3c1b0a8f6e4d2c0b9a7f5e3d1c0b8a6f4e2d',X'c2e4a6f8b0d2c4e6a8f0b2d4c6e8a0f2b4d6c8e0a2f4b6d8c0e2a4f6b8d0c2e4',1,0,NULL,NULL,NULL,NULL,'open','2026-11-15T10:30:00Z','sam',NULL,NULL,'2026-12-15','owner: sam',NULL,'review: 2026-12-15','status: open','2026-11-02T14:05:10Z',NULL,NULL,'2026-11-02','file',NULL,NULL);
INSERT INTO notes VALUES('01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b',1,'7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',1,NULL,NULL,NULL,88,1762000000000000000,X'1d3f5b7d9f1b3d5f7b9d1f3b5d7f9b1d3f5b7d9f1b3d5f7b9d1f3b5d7f9b1d3f',X'2e4a6c8e0a2c4e6a8c0e2a4c6e8a0c2e4a6c8e0a2c4e6a8c0e2a4c6e8a0c2e4a',0,0,'2026-11-10T07:00:00Z',NULL,NULL,'skipped',NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,'2026-10-28T11:00:00Z',NULL,NULL,NULL,NULL,NULL,NULL);
INSERT INTO ids VALUES('7c1d9e2a-4b3f-4e5a-8c6d-0f1e2a3b4c5d','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40');
INSERT INTO ids VALUES('8d2e0f3b-5c4a-4f6b-9d7e-1a2b3c4d5e6f','01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d');
INSERT INTO history VALUES(1,'01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','2026-11-01T09:12:44Z','new',NULL,'decisions/pricing.md',X'5be0c6b8b6f4a0f1e0d4b2c9a7e3f1d5c8b6a4e2f0d8c6b4a2e0f8d6c4b2a0e8',412,1764547200987654321,'pass');
INSERT INTO history VALUES(2,'01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','2026-11-20T08:00:02Z','told',NULL,NULL,NULL,NULL,NULL,'command');
INSERT INTO history VALUES(3,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','2026-11-09T07:00:00Z','moved','4b8e2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b','7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',NULL,88,1762000000000000000,'pass');
INSERT INTO history VALUES(4,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','2026-11-10T07:00:00Z','gone','7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',NULL,NULL,NULL,NULL,'pass');
INSERT INTO confirmed_words VALUES('01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','Pricing','We charge a fixed fee per project, half up front.');
INSERT INTO supersessions VALUES(1,'01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','corrects','command','accepted','2026-11-21T09:00:00Z');
INSERT INTO supersessions VALUES(2,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','supersedes','proposal','proposed','2026-11-22T09:00:00Z');
INSERT INTO supersessions VALUES(3,'01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d','01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','copy_of','proposal','refused','2026-11-23T09:00:00Z');
CREATE TABLE people (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('self', 'person')),
    made_by TEXT NOT NULL CHECK (made_by IN ('source', 'user', 'proposal')),
    created_at TEXT NOT NULL
);
CREATE TABLE person_names (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    name TEXT NOT NULL,
    folded TEXT NOT NULL,
    origin TEXT NOT NULL
);
CREATE INDEX person_names_by_folded ON person_names(folded);
CREATE TABLE person_facts (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    scope TEXT NOT NULL,
    source TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('declined', 'granted')),
    at TEXT NOT NULL CHECK (length(at) = 20),
    evidence_key TEXT NOT NULL DEFAULT ''
);
CREATE INDEX person_facts_by_person ON person_facts(person, scope, source, at);
INSERT INTO people VALUES('01938a30-1111-7a51-9d3e-6b2f0c8e4a17','Ana Example','person','source','2026-11-24T10:00:00Z');
INSERT INTO person_names VALUES('01938a30-1111-7a51-9d3e-6b2f0c8e4a17:anaexample','01938a30-1111-7a51-9d3e-6b2f0c8e4a17','Ana Example','anaexample','source');
INSERT INTO person_facts VALUES('01938a30-2222-7a51-9d3e-6b2f0c8e4a17','01938a30-1111-7a51-9d3e-6b2f0c8e4a17','record','meet','declined','2026-11-24T10:00:00Z','abcdefghijklmnopqrst');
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
CREATE TABLE item_purges (
    source TEXT PRIMARY KEY,
    prefix INTEGER NOT NULL
);
CREATE INDEX item_keys_by_value ON item_keys(kind, value);
CREATE INDEX item_keys_by_item ON item_keys(item);
-- A source that has run once and been taken.
INSERT INTO feeds VALUES(1,'releases','["/Users/someone/bin/releases","--repo","example/app"]',15,0,'2026-12-07T09:00:00Z','2026-12-07T09:15:00Z','2026-12-07T09:15:02Z','2026-12-07T09:15:02Z',NULL,0,NULL,0,0);
COMMIT;
