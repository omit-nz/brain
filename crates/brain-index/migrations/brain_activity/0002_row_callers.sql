-- Who asked: each gap, miss and slip records the caller it was written for, so a caller reads only
-- rows no stricter than itself and a recheck of a gap searches as the caller that asked it. `by_tier`
-- is a tier word, `owner` with no provider for the person at a terminal, or `unknown` for a caller
-- brain could not place. A row from before this step has none, and is the person's alone.
ALTER TABLE gaps ADD COLUMN by_tier TEXT;
ALTER TABLE gaps ADD COLUMN by_provider TEXT;
ALTER TABLE gaps ADD COLUMN by_person TEXT;
ALTER TABLE misses ADD COLUMN by_tier TEXT;
ALTER TABLE misses ADD COLUMN by_provider TEXT;
ALTER TABLE misses ADD COLUMN by_person TEXT;
ALTER TABLE slips ADD COLUMN by_tier TEXT;
ALTER TABLE slips ADD COLUMN by_provider TEXT;
ALTER TABLE slips ADD COLUMN by_person TEXT;
