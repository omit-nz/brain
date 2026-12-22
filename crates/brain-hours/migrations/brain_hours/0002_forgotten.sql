-- Time the person took back, milliseconds since 1970: a capture read again places nothing in it.
CREATE TABLE forgotten(start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL);
CREATE INDEX forgotten_end ON forgotten(end_ms);
