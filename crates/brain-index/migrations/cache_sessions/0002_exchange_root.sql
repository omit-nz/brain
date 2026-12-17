-- The folder of sessions an exchange's file was read under, which a floor can name. Rows from
-- before it have none and take the floor of the default folders; every file is read again, so
-- what is still on disk gains its own.
ALTER TABLE session_exchanges ADD COLUMN root TEXT;

DELETE FROM session_reads;
