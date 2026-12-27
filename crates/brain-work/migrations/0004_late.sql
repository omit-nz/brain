-- A post about the nodes one look found past a date. It is owed until `posted_at` says when it was made.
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

-- Each date a node is told to have passed, once, whichever of its dates it was; a date told of ahead
-- is a row too, moved below any real date (see late.rs).
CREATE TABLE work_late(
    node TEXT NOT NULL REFERENCES work_nodes(id),
    date INTEGER NOT NULL,
    post TEXT NOT NULL REFERENCES work_late_posts(id),
    PRIMARY KEY (node, date)
) STRICT;
CREATE INDEX work_late_post ON work_late(post);
