-- A question has one open gap, however it is cased or spaced and whichever door asks it. A repeat
-- already logged is closed as a withdrawn gap is, never counted as filled; the first one stays,
-- with the time the question was last asked. The counts of the days they were logged stay.

UPDATE gaps SET at = latest.at FROM (
    SELECT lower(trim(query)) AS question, max(at) AS at FROM gaps
    WHERE filled_at IS NULL GROUP BY 1
) AS latest WHERE gaps.filled_at IS NULL AND lower(trim(gaps.query)) = latest.question;

UPDATE gaps SET filled_at = '' WHERE filled_at IS NULL AND id NOT IN (
    SELECT min(id) FROM gaps WHERE filled_at IS NULL GROUP BY lower(trim(query))
);

CREATE UNIQUE INDEX gaps_one_open ON gaps(lower(trim(query))) WHERE filled_at IS NULL;
