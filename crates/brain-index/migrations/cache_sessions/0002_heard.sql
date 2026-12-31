-- When each session last said anything, a turn left out among it, which no exchange shows.
CREATE TABLE session_heard(session TEXT PRIMARY KEY, until INTEGER NOT NULL);
CREATE TRIGGER session_heard_forgotten AFTER DELETE ON session_seen
WHEN NOT EXISTS (SELECT 1 FROM session_seen WHERE session = old.session) BEGIN
    DELETE FROM session_heard WHERE session = old.session;
END;
