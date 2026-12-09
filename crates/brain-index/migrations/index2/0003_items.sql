-- The words of the items a source read (title and gist), one row per item that an AI may read,
-- rebuilt from the store by `sync_items` and never by a pass over the vault. `key` is
-- "<source name>:<source id>" and `item` the store's id for the item, which the read check takes.
-- `text_hash` keys the vector the same way a note's does, and `embedded` is 0 pending, 1 done, -1
-- failed on its own.
CREATE TABLE item_words (
    key TEXT PRIMARY KEY,
    item INTEGER NOT NULL,
    words TEXT NOT NULL,
    text_hash BLOB NOT NULL,
    embedded INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX item_words_text_hash ON item_words(text_hash);

CREATE VIRTUAL TABLE item_words_fts USING fts5(
    words,
    content = 'item_words',
    content_rowid = 'rowid',
    tokenize = 'porter unicode61 remove_diacritics 1'
);
-- An item's words leave the search index when its row goes, not at the next merge.
INSERT INTO item_words_fts(item_words_fts, rank) VALUES ('secure-delete', 1);

CREATE TRIGGER item_words_ai AFTER INSERT ON item_words BEGIN
    INSERT INTO item_words_fts(rowid, words) VALUES (new.rowid, new.words);
END;

CREATE TRIGGER item_words_ad AFTER DELETE ON item_words BEGIN
    INSERT INTO item_words_fts(item_words_fts, rowid, words) VALUES ('delete', old.rowid, old.words);
END;

CREATE TRIGGER item_words_au AFTER UPDATE OF words ON item_words BEGIN
    INSERT INTO item_words_fts(item_words_fts, rowid, words) VALUES ('delete', old.rowid, old.words);
    INSERT INTO item_words_fts(rowid, words) VALUES (new.rowid, new.words);
END;
