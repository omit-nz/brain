-- What 0007 made true of every record stays true. A note that is here may owe a purge, for leaving
-- sharing or for coming back before its purge ran, so nothing is asked of `purge_owed_at`.
ALTER TABLE notes ADD CONSTRAINT notes_gone_has_a_time CHECK (
    (here = 1 AND gone_at IS NULL) OR (here = 0 AND gone_at IS NOT NULL AND missed = 0)
);
