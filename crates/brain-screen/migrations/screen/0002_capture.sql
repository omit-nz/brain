-- A count of the changes a sample's write must see: a pause, a resume, on or off, and a delete.
-- The capture reads it before the probe and again inside its write, so a command made while a
-- sample reads holds over that sample.
CREATE TABLE screen_changes (n INTEGER NOT NULL);
INSERT INTO screen_changes (n) VALUES (0);
CREATE TRIGGER screen_pause_made AFTER INSERT ON screen_pauses
BEGIN UPDATE screen_changes SET n = n + 1; END;
CREATE TRIGGER screen_pause_changed AFTER UPDATE ON screen_pauses
BEGIN UPDATE screen_changes SET n = n + 1; END;
CREATE TRIGGER screen_setting_made AFTER INSERT ON screen_settings
BEGIN UPDATE screen_changes SET n = n + 1; END;
CREATE TRIGGER screen_setting_changed AFTER UPDATE ON screen_settings
BEGIN UPDATE screen_changes SET n = n + 1; END;
CREATE TRIGGER screen_segment_deleted AFTER DELETE ON screen_segments
BEGIN UPDATE screen_changes SET n = n + 1; END;
-- A delete over a span with no segment yet deletes no row, so the purge it records is what counts.
CREATE TRIGGER screen_purge_made AFTER INSERT ON screen_purges
BEGIN UPDATE screen_changes SET n = n + 1; END;

-- What the daemon made of a mark: on a stretch, or on a gated window, which marks nothing. The
-- tray is told of a gated mark once.
ALTER TABLE screen_marks ADD COLUMN outcome TEXT CHECK (outcome IN ('marked', 'gated'));
ALTER TABLE screen_marks ADD COLUMN told INTEGER NOT NULL DEFAULT 0;
