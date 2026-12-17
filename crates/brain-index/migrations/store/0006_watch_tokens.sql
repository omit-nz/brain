-- What a room watch is let in as. `room_join` mints one per command it prints and keeps only the
-- hash of the token; the caller is the one that joined (none for a caller brain could not
-- place), and the token is worth that room and that reader only. Reading slides `expires`.
CREATE TABLE watch_tokens (
    hash TEXT PRIMARY KEY,
    caller TEXT,
    room TEXT NOT NULL,
    reader TEXT NOT NULL,
    expires INTEGER NOT NULL
);
