-- Owners: a room whose posts start a named reader's run in a folder the person said yes to.
-- `name_key` is the reader's name as a post's addressee is matched, so two rooms never start the
-- same reader. `start` and `env` are JSON; `declared` is `YYYY-MM-DDTHH:MM:SSZ`.
CREATE TABLE owners (
    room TEXT PRIMARY KEY,
    reader TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE,
    folder TEXT NOT NULL,
    repo TEXT NOT NULL,
    start TEXT NOT NULL,
    env TEXT NOT NULL,
    declared TEXT NOT NULL
);
