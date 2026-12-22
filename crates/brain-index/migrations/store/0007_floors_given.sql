-- Whether brain wrote and accepted the floor itself, as it does for a folder it copies into. The
-- person's own word takes its place with 0, and only a floor brain gave is one it may tighten.
ALTER TABLE floors_accepted ADD COLUMN given INTEGER NOT NULL DEFAULT 0 CHECK (given IN (0, 1));
