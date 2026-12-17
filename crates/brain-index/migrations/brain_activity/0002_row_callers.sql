-- Who asked, for each row a door answers from: the tier word, and the provider and person of a
-- connected tool. A row from before this has none, and is read by the person at a terminal alone.
ALTER TABLE gaps ADD COLUMN by_tier TEXT;
ALTER TABLE gaps ADD COLUMN by_provider TEXT;
ALTER TABLE gaps ADD COLUMN by_person TEXT;
ALTER TABLE misses ADD COLUMN by_tier TEXT;
ALTER TABLE misses ADD COLUMN by_provider TEXT;
ALTER TABLE misses ADD COLUMN by_person TEXT;
ALTER TABLE slips ADD COLUMN by_tier TEXT;
ALTER TABLE slips ADD COLUMN by_provider TEXT;
ALTER TABLE slips ADD COLUMN by_person TEXT;
