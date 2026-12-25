-- The room the person's file named at the last look, one row at most. Another one, or one after
-- none, is told in one post what is late already.
CREATE TABLE work_late_room(
    one  INTEGER PRIMARY KEY CHECK (one = 1),
    room TEXT NOT NULL
) STRICT;

-- A post about nodes past a date. It is owed until `posted_at` says when it was made.
CREATE TABLE work_late_posts(
    -- The id the post is made with.
    id        TEXT PRIMARY KEY,
    room      TEXT NOT NULL,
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
