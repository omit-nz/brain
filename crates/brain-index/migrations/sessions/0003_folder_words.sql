-- The words of the folder a session worked in, searched with what was said there. NULL until
-- worked out; '' for a folder that names no work (home, the temp folder, a repo's main checkout).
ALTER TABLE exchanges ADD COLUMN folder TEXT;
CREATE INDEX exchanges_unfilled ON exchanges(id) WHERE folder IS NULL;

DROP TRIGGER exchanges_added;
DROP TRIGGER exchanges_removed;
DROP TRIGGER exchanges_rewritten;
DROP TABLE exchanges_fts;

CREATE VIRTUAL TABLE exchanges_fts USING fts5(
    text, folder, content='exchanges', content_rowid='id',
    tokenize='porter unicode61 remove_diacritics 1'
);
INSERT INTO exchanges_fts(exchanges_fts, rank) VALUES('secure-delete', 1);
INSERT INTO exchanges_fts(exchanges_fts) VALUES('rebuild');

CREATE TRIGGER exchanges_added AFTER INSERT ON exchanges BEGIN
    INSERT INTO exchanges_fts(rowid, text, folder) VALUES (new.id, new.text, new.folder);
END;
CREATE TRIGGER exchanges_removed AFTER DELETE ON exchanges BEGIN
    INSERT INTO exchanges_fts(exchanges_fts, rowid, text, folder)
    VALUES ('delete', old.id, old.text, old.folder);
END;
CREATE TRIGGER exchanges_rewritten AFTER UPDATE OF text, folder ON exchanges
WHEN old.text IS NOT new.text OR old.folder IS NOT new.folder BEGIN
    INSERT INTO exchanges_fts(exchanges_fts, rowid, text, folder)
    VALUES ('delete', old.id, old.text, old.folder);
    INSERT INTO exchanges_fts(rowid, text, folder) VALUES (new.id, new.text, new.folder);
END;
