-- A row moved in from the older capture keeps the id its hours were keyed by there and the kind
-- that file gave its app, so placing it again writes the same spans.
ALTER TABLE screen_segments ADD COLUMN moved_uid TEXT;
ALTER TABLE screen_segments ADD COLUMN moved_kind TEXT;
