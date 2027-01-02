-- What the work graph of brain 0.14 keeps and the steps before do not, so that a graph it wrote can
-- be taken whole.
ALTER TABLE work_nodes ADD COLUMN guess_minutes INTEGER CHECK (guess_minutes > 0);
ALTER TABLE work_nodes ADD COLUMN work_kind TEXT NOT NULL DEFAULT '';
-- The room a blocked node's owner is told in what became of its blocker, and the id of the vault
-- that room is in; '' when none was kept.
ALTER TABLE work_nodes ADD COLUMN follow_up_room TEXT NOT NULL DEFAULT ''
    CHECK (state = 'blocked' OR follow_up_room = '');
ALTER TABLE work_nodes ADD COLUMN follow_up_vault TEXT NOT NULL DEFAULT ''
    CHECK (state = 'blocked' OR follow_up_vault = '');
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

-- A post about the nodes one look found past a date, owed until `posted_at` says when it was made.
CREATE TABLE work_late_posts(
    -- The id the post is made with.
    id        TEXT PRIMARY KEY,
    room      TEXT NOT NULL,
    -- The id of the vault the room is in.
    vault     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    posted_at INTEGER
) STRICT;
CREATE INDEX work_late_posts_owed ON work_late_posts(id) WHERE posted_at IS NULL;

-- Each date a node is told to have passed, once, whichever of its dates it was.
CREATE TABLE work_late(
    node TEXT NOT NULL REFERENCES work_nodes(id),
    date INTEGER NOT NULL,
    post TEXT NOT NULL REFERENCES work_late_posts(id),
    PRIMARY KEY (node, date)
) STRICT;
CREATE INDEX work_late_post ON work_late(post);
