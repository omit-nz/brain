-- Chats as the reader reports them. A chat found by either of its two ids is one row. A group's
-- id sits in pn_jid. picked_at is set on the chats the person chose.
CREATE TABLE chats (
  id TEXT PRIMARY KEY,
  pn_jid TEXT UNIQUE,
  lid_jid TEXT UNIQUE,
  is_group INTEGER NOT NULL,
  name TEXT,
  created_at INTEGER NOT NULL,
  picked_at INTEGER
);
CREATE TABLE members (
  chat_id TEXT NOT NULL,
  jid TEXT NOT NULL,
  name TEXT,
  PRIMARY KEY (chat_id, jid)
);
-- One row a message that arrived.
CREATE TABLE messages (
  seq INTEGER PRIMARY KEY,
  chat_id TEXT NOT NULL,
  wa_id TEXT NOT NULL,
  sender_jid TEXT NOT NULL,
  from_me INTEGER NOT NULL DEFAULT 0,
  at INTEGER NOT NULL,
  kind TEXT NOT NULL DEFAULT 'text',
  text TEXT,
  -- A document's name and a voice message's length: history is sent once.
  file_name TEXT,
  seconds INTEGER,
  -- The person's own account the message came by.
  account TEXT,
  edited_at INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0,
  UNIQUE (chat_id, wa_id)
);
-- An edit or a delete that came before its message, kept by who asked until the sender is known.
CREATE TABLE held (
  chat_id TEXT NOT NULL,
  wa_id TEXT NOT NULL,
  sender_jid TEXT NOT NULL,
  deleted INTEGER NOT NULL,
  text TEXT,
  at INTEGER NOT NULL,
  PRIMARY KEY (chat_id, wa_id, sender_jid, deleted)
);
-- A LID is one phone and a phone one LID, as last heard.
CREATE TABLE lid_phones (lid TEXT PRIMARY KEY, phone TEXT NOT NULL UNIQUE);
-- One row: how far the reader's events are stored, and the connection as last heard.
CREATE TABLE link (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  cursor INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT '',
  self_jid TEXT,
  banned_until INTEGER,
  qr TEXT,
  progress INTEGER,
  request TEXT,
  -- Words were removed and the log may still hold them.
  scrub INTEGER NOT NULL DEFAULT 0
);
CREATE TRIGGER messages_changed AFTER UPDATE OF text, file_name ON messages
WHEN (old.text IS NOT NULL AND old.text IS NOT new.text)
  OR (old.file_name IS NOT NULL AND old.file_name IS NOT new.file_name)
BEGIN UPDATE link SET scrub = 1; END;
CREATE TRIGGER messages_dropped AFTER DELETE ON messages
WHEN old.text IS NOT NULL OR old.file_name IS NOT NULL
BEGIN UPDATE link SET scrub = 1; END;
CREATE TRIGGER held_changed AFTER UPDATE OF text ON held
WHEN old.text IS NOT NULL AND old.text IS NOT new.text
BEGIN UPDATE link SET scrub = 1; END;
CREATE TRIGGER held_dropped AFTER DELETE ON held WHEN old.text IS NOT NULL
BEGIN UPDATE link SET scrub = 1; END;
INSERT INTO link (id) VALUES (1);
-- One person's delete takes their edit, whichever came first.
CREATE TRIGGER held_delete AFTER INSERT ON held
BEGIN
  DELETE FROM held
  WHERE chat_id = new.chat_id AND wa_id = new.wa_id AND sender_jid = new.sender_jid
    AND NOT deleted
    AND EXISTS (SELECT 1 FROM held AS d WHERE d.chat_id = new.chat_id AND d.wa_id = new.wa_id
                AND d.sender_jid = new.sender_jid AND d.deleted);
END;
