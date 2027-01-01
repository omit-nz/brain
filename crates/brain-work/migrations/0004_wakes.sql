-- The room `work block` named: where a blocked node's owner is told what became of its blocker.
-- '' on a node blocked before this step.
ALTER TABLE work_nodes ADD COLUMN follow_up_room TEXT NOT NULL DEFAULT ''
    CHECK (state = 'blocked' OR follow_up_room = '');
-- The id of the vault that room is in, '' when it was not known.
ALTER TABLE work_nodes ADD COLUMN follow_up_vault TEXT NOT NULL DEFAULT ''
    CHECK (state = 'blocked' OR follow_up_vault = '');
-- What each look for a blocker that was dropped or is late reads, so nodes not blocked cost it
-- nothing.
CREATE INDEX work_nodes_blocked ON work_nodes(blocker_ref) WHERE state = 'blocked';

-- A post owed to the owner of `node` about its blocker. It is owed until `posted_at` says when it
-- was made, and kept after, so none is owed twice.
CREATE TABLE work_wakes(
    -- The id the post is made with.
    id        TEXT PRIMARY KEY,
    node      TEXT NOT NULL REFERENCES work_nodes(id),
    blocker   TEXT NOT NULL REFERENCES work_nodes(id),
    kind      TEXT NOT NULL CHECK (kind IN ('done', 'dropped', 'late')),
    room      TEXT NOT NULL,
    vault     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    -- When the blocker was dropped, or its date that passed.
    passed    INTEGER,
    -- The batch that set the node free, whose undo takes the wake back.
    batch     TEXT,
    posted_at INTEGER,
    CHECK ((kind = 'done') = (passed IS NULL)),
    CHECK ((kind = 'done') = (batch IS NOT NULL))
) STRICT;
CREATE INDEX work_wakes_owed ON work_wakes(id) WHERE posted_at IS NULL;
CREATE INDEX work_wakes_batch ON work_wakes(batch);
-- One for each drop, and one for each date that passes. A NULL is like no other, so `done` is
-- not held to it.
CREATE UNIQUE INDEX work_wakes_once ON work_wakes(node, blocker, kind, passed);
