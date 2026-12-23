-- A question has one open gap for each that asked it, so each is looked for again as its own
-- asker and no one's is held or filled by another's. A row with no asker is the person's.
DROP INDEX gaps_one_open;
CREATE UNIQUE INDEX gaps_one_open ON gaps(
    lower(trim(query)), ifnull(by_tier, 'owner'), ifnull(by_provider, ''), ifnull(by_person, '')
) WHERE filled_at IS NULL;
