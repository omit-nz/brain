-- Each date a node is told it is soon to reach, once. A table of its own, so a row here never stands
-- for one in work_late and the date is still told of as late once it passes. One post can tell of
-- both, so the posts are work_late_posts. This step only adds.
CREATE TABLE work_soon(
    node TEXT NOT NULL REFERENCES work_nodes(id),
    date INTEGER NOT NULL,
    post TEXT NOT NULL REFERENCES work_late_posts(id),
    PRIMARY KEY (node, date)
) STRICT;
CREATE INDEX work_soon_post ON work_soon(post);
