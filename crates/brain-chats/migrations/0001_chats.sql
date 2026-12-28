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
-- One row a message. A row with arrived = 0 holds an edit or a delete that came first.
CREATE TABLE messages (
  chat_id TEXT NOT NULL,
  wa_id TEXT NOT NULL,
  arrived INTEGER NOT NULL,
  sender_jid TEXT,
  from_me INTEGER NOT NULL DEFAULT 0,
  at INTEGER NOT NULL,
  kind TEXT NOT NULL DEFAULT 'text',
  text TEXT,
  edited_at INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0,
  UNIQUE (chat_id, wa_id)
);
CREATE TABLE lid_phones (lid TEXT PRIMARY KEY, phone TEXT NOT NULL);
-- One row: how far the reader's events are stored, and the connection as last heard.
CREATE TABLE link (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  cursor INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT '',
  self_jid TEXT,
  banned_until INTEGER,
  qr TEXT,
  progress INTEGER,
  request TEXT
);
INSERT INTO link (id) VALUES (1);
