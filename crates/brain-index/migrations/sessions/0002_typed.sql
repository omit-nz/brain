-- Whether the person typed the question that opens an exchange: not an agent's, not a prompt
-- nobody typed, not the prompt a session was started with.
ALTER TABLE exchanges ADD COLUMN typed INTEGER NOT NULL DEFAULT 0;

-- Every session file still there is read again, so what is already stored gains the flag.
DELETE FROM reads;
