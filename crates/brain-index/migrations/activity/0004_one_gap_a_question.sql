-- A question has one open gap, however it is cased or spaced and whichever door asks it. A repeat
-- already logged is closed as a withdrawn gap is, never counted as filled; the first one stays,
-- with the time the question was last asked.

UPDATE gaps SET at = (
    SELECT max(g.at) FROM gaps g
    WHERE g.filled_at IS NULL AND lower(trim(g.query)) = lower(trim(gaps.query))
) WHERE filled_at IS NULL;

UPDATE gaps SET filled_at = '' WHERE filled_at IS NULL AND id NOT IN (
    SELECT min(id) FROM gaps WHERE filled_at IS NULL GROUP BY lower(trim(query))
);

CREATE UNIQUE INDEX gaps_one_open ON gaps(lower(trim(query))) WHERE filled_at IS NULL;
