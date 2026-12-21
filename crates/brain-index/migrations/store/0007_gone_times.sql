-- A record has a time it went exactly while it is gone. Earlier releases left that time on a note
-- that came back, and nothing kept a gone record from having none. One without is given now: it
-- is named, and its path kept, for as long as one that went today. A purge owed stays as it is.
UPDATE notes SET gone_at = NULL WHERE here = 1 AND gone_at IS NOT NULL;
UPDATE notes SET gone_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE here = 0 AND gone_at IS NULL;
UPDATE notes SET missed = 0 WHERE here = 0 AND missed <> 0;
