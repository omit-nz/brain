-- Who may read a folder, and who is asking. A floor a person accepts is kept here by the id its
-- file holds, with every folder it has been seen at, so a moved, copied or deleted folder keeps
-- it; what the vault holds is only what a pass last saw. Callers are the tools a person
-- connected, minted at a terminal. A stamp raises one note or path to the tier that wrote it.
CREATE TABLE floors_accepted (
    id TEXT PRIMARY KEY,
    tier TEXT NOT NULL CHECK (tier IN ('consumer', 'commercial', 'owner')),
    providers TEXT,
    people TEXT
);
CREATE TABLE floor_paths (
    vault TEXT NOT NULL,
    id TEXT NOT NULL REFERENCES floors_accepted(id),
    folder TEXT NOT NULL,
    PRIMARY KEY (vault, id, folder)
);
CREATE TABLE floor_seen (
    vault TEXT NOT NULL,
    folder TEXT NOT NULL,
    hash BLOB NOT NULL,
    id TEXT,
    tier TEXT,
    providers TEXT,
    people TEXT,
    PRIMARY KEY (vault, folder)
);
CREATE TABLE callers (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    tool TEXT NOT NULL,
    tier TEXT NOT NULL CHECK (tier IN ('consumer', 'commercial', 'owner')),
    person TEXT,
    config_dir TEXT,
    sessions_root TEXT,
    created TEXT NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1))
);
CREATE TABLE stamps (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('note', 'path')),
    tier TEXT NOT NULL CHECK (tier IN ('consumer', 'commercial', 'owner'))
);
