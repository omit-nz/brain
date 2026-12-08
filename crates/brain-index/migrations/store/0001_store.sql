-- brain's own store: what no pass can read again from the files. It is never rebuilt, so its
-- migrations only add (crates/brain-repo-rules/tests/rules.rs, store_migrations_only_add) and every
-- released schema has a fixture that upgrades with what it was told.
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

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

-- One record per note, kept when its file goes. File identity is all three of volume, file_id and
-- birth_ns or none: volume is the u64 cast to i64, file_id the u128 in 16 big-endian bytes.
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
    confirmed_for TEXT
);
-- A record missed once gives up its path, so a new file there is never refused.
CREATE UNIQUE INDEX notes_here ON notes(source, path) WHERE here = 1 AND missed = 0;
CREATE INDEX notes_file_hash ON notes(file_hash);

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
