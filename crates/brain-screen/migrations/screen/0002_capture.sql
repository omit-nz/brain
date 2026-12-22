-- A count of the changes a sample's write must see: a pause, a resume, on or off, a never or
-- sensitive change, and a delete, which bumps it itself. The capture reads it before the probe
-- and again inside its write, so a command made while a sample reads holds over that sample.
CREATE TABLE screen_version (n INTEGER NOT NULL);
INSERT INTO screen_version (n) VALUES (0);
CREATE TRIGGER screen_pause_made AFTER INSERT ON screen_pauses
BEGIN UPDATE screen_version SET n = n + 1; END;
CREATE TRIGGER screen_pause_changed AFTER UPDATE ON screen_pauses
BEGIN UPDATE screen_version SET n = n + 1; END;
CREATE TRIGGER screen_turned AFTER INSERT ON screen_settings WHEN NEW.key = 'enabled'
BEGIN UPDATE screen_version SET n = n + 1; END;
CREATE TRIGGER screen_turned_again AFTER UPDATE ON screen_settings WHEN NEW.key = 'enabled'
BEGIN UPDATE screen_version SET n = n + 1; END;
-- What must not be read grows: a never row, or a sensitive entry turned back off.
CREATE TRIGGER screen_never_made AFTER INSERT ON never
BEGIN UPDATE screen_version SET n = n + 1; END;
CREATE TRIGGER screen_never_changed AFTER UPDATE ON never
BEGIN UPDATE screen_version SET n = n + 1; END;
CREATE TRIGGER screen_sensitive_off AFTER DELETE ON sensitive_on
BEGIN UPDATE screen_version SET n = n + 1; END;

-- What the daemon made of a mark: on a stretch, or on a gated window, which marks nothing.
ALTER TABLE screen_marks ADD COLUMN outcome TEXT CHECK (outcome IN ('marked', 'gated'));
