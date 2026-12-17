-- What the last pass's walk for floor files saw of each folder, by its place under the vault as
-- the disk spells it, so a read can tell which folders to walk again. Every pass writes it anew.
-- A folder with no stamp is walked at every read.
CREATE TABLE floor_walk (
    vault TEXT NOT NULL,
    folder TEXT NOT NULL,
    stamp TEXT,
    holds INTEGER NOT NULL CHECK (holds IN (0, 1)),
    PRIMARY KEY (vault, folder)
);
