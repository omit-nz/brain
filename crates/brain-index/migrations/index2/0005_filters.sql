-- The names of the filters that matched the note when it was read, as a JSON list, so a view
-- opened for a model leaves out what they hold. None are kept for a row from before: it was never
-- read under them, so every filter holds it until a pass does. A pass under the rules that write
-- this reads every note again.
ALTER TABLE notes ADD COLUMN filters TEXT;
