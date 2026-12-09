-- WhatsApp as a source (docs/omit/specs/2026-12-03-whatsapp-source.md). A chat's address is held
-- as its keyed hash, never as itself.
CREATE TABLE wa_account (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    vault TEXT NOT NULL REFERENCES vaults(id),
    state TEXT NOT NULL CHECK (state IN ('linking', 'linked', 'unlinked', 'attention')),
    request TEXT CHECK (request IN ('linking', 'unlink', 'erase')),
    asked_at TEXT,
    number_tail TEXT,
    reviewed INTEGER NOT NULL DEFAULT 0 CHECK (reviewed IN (0, 1)),
    told INTEGER NOT NULL DEFAULT 0 CHECK (told IN (0, 1)),
    ban_code INTEGER,
    ban_until TEXT
);

-- The port's storage: namespaced keys, values encrypted under a key held in the Keychain.
CREATE TABLE wa_session (key BLOB PRIMARY KEY, value BLOB NOT NULL);

CREATE TABLE wa_chats (
    id INTEGER PRIMARY KEY,
    vault TEXT NOT NULL REFERENCES vaults(id),
    jid_hash BLOB NOT NULL UNIQUE,
    name TEXT NOT NULL,
    is_group INTEGER NOT NULL CHECK (is_group IN (0, 1))
);

-- The folder in `whatsapp/` that has a chat's notes: chosen when its first note is written, or
-- found by the mark brain left in it, for a chat the store may have no row of.
CREATE TABLE wa_folders (
    vault TEXT NOT NULL REFERENCES vaults(id),
    -- A chat's folder is its own, on a disk that ignores case too.
    dir TEXT NOT NULL COLLATE NOCASE,
    -- Whose it is. A folder found by its mark says only a digest of that, `mark`, and is no
    -- chat's until brain next has a hash that digest is of, which takes the mark's place.
    jid_hash BLOB,
    mark BLOB,
    PRIMARY KEY (vault, dir)
);
-- A hold finds its chat's folders, and every read of a note asks for the held ones.
CREATE INDEX wa_folders_chat ON wa_folders(jid_hash, vault);

-- A held chat is only its rows here.
CREATE TABLE wa_holds (
    jid_hash BLOB NOT NULL,
    held_by TEXT NOT NULL CHECK (held_by IN ('person', 'crm')),
    delete_pending INTEGER NOT NULL DEFAULT 0 CHECK (delete_pending IN (0, 1)),
    -- An unhold waiting for its yes: when it was asked, and the last digits of the number it
    -- named, if it named one.
    lift_at TEXT,
    lift_tail TEXT,
    -- The keyed hash of the name the held chat had, so that a chat brain deleted can still be
    -- named: a group has no number.
    name_hash BLOB,
    PRIMARY KEY (jid_hash, held_by)
);

CREATE TABLE wa_lines (
    chat INTEGER NOT NULL REFERENCES wa_chats(id),
    sender BLOB NOT NULL,
    msg_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    day TEXT NOT NULL,
    -- Seconds the zone `day` was fixed in was ahead of UTC then, so a line keeps its time.
    utc_offset INTEGER NOT NULL DEFAULT 0,
    sender_name TEXT,
    kind TEXT NOT NULL,
    text TEXT,
    quote TEXT,
    -- Whose words the quote is, so that a hold finds them: the hashes of the chat it was said in
    -- and of who said it. And which message, so that an edit or a delete of it finds them.
    quote_chat BLOB,
    quote_author BLOB,
    quote_id TEXT,
    voice TEXT NOT NULL DEFAULT 'none' CHECK (voice IN ('none', 'pending', 'done')),
    media_ref BLOB,
    -- How often the audio was fetched to be heard, and the second from which it may be again.
    voice_tries INTEGER NOT NULL DEFAULT 0,
    voice_after INTEGER NOT NULL DEFAULT 0,
    -- A deleted line with no `text` was deleted before it arrived: it shows nowhere, and is there
    -- so that it never does.
    state TEXT NOT NULL DEFAULT 'live' CHECK (state IN ('live', 'edited', 'deleted')),
    -- When the edit the line shows was made, in milliseconds, so that no older one replaces it.
    edited_at INTEGER,
    PRIMARY KEY (chat, sender, msg_id)
);
CREATE INDEX wa_lines_day ON wa_lines(chat, day, at);
-- The newest voice note still to be heard is looked for every second.
CREATE INDEX wa_lines_voice ON wa_lines(at) WHERE voice = 'pending';
-- A hold and a new name find a sender's lines in every chat.
CREATE INDEX wa_lines_sender ON wa_lines(sender);
-- And what quotes them. Every message of a linked id's person says the pair, which asks these.
CREATE INDEX wa_lines_quote_chat ON wa_lines(quote_chat) WHERE quote_chat IS NOT NULL;
CREATE INDEX wa_lines_quote_author ON wa_lines(quote_author) WHERE quote_author IS NOT NULL;
CREATE INDEX wa_lines_quote_id ON wa_lines(quote_id) WHERE quote_id IS NOT NULL;
-- An edit or a delete names its message by id before brain knows its chat has it.
CREATE INDEX wa_lines_msg_id ON wa_lines(msg_id);
-- What the person's address book calls an address, which wins over what its sender calls
-- themselves.
CREATE TABLE wa_contacts (jid_hash BLOB PRIMARY KEY, name TEXT NOT NULL);

-- An edit that came before its original. A delete that did is a line of its own.
CREATE TABLE wa_pending (
    chat INTEGER NOT NULL REFERENCES wa_chats(id),
    sender BLOB NOT NULL,
    msg_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    -- When the edit was made, in milliseconds, and when brain set it aside, in seconds.
    edited_at INTEGER NOT NULL,
    parked_at INTEGER NOT NULL,
    PRIMARY KEY (chat, sender, msg_id)
);

-- What the renderer last wrote for a day; a day too long for one file has more parts.
CREATE TABLE wa_days (
    chat INTEGER NOT NULL REFERENCES wa_chats(id),
    day TEXT NOT NULL,
    part INTEGER NOT NULL,
    note_path TEXT NOT NULL,
    wrote_hash BLOB NOT NULL,
    stopped INTEGER NOT NULL DEFAULT 0 CHECK (stopped IN (0, 1)),
    stop_told INTEGER NOT NULL DEFAULT 0 CHECK (stop_told IN (0, 1)),
    rendered_at TEXT NOT NULL,
    -- Words of a sender the company's records hold may be in the file: it is out of every answer,
    -- and unless brain has stopped writing the day, the daemon has still to judge whose it is.
    held_words INTEGER NOT NULL DEFAULT 0 CHECK (held_words IN (0, 1)),
    -- brain has said it is deleting the file as its own and has not recorded that it did: a file
    -- that is gone then, and is seen nowhere else, was deleted by brain.
    removing INTEGER NOT NULL DEFAULT 0 CHECK (removing IN (0, 1)),
    -- The person has asked for the day to be written again, which the daemon does.
    resume_asked INTEGER NOT NULL DEFAULT 0 CHECK (resume_asked IN (0, 1)),
    -- What brain is about to leave at the path, recorded before it touches the file, so that a
    -- death between the two leaves no file that brain or a hold knows nothing of: the hash of the
    -- bytes, or empty for no file. NULL once that is recorded as done. `wrote_hash` is then what
    -- was there, empty for nothing.
    claim_hash BLOB,
    -- Asked to be written again, which could not be done.
    resume_failed INTEGER NOT NULL DEFAULT 0 CHECK (resume_failed IN (0, 1)),
    PRIMARY KEY (chat, day, part)
);
-- Every read of a note asks for the days with held words, and where a held day's note has been.
CREATE INDEX wa_days_held ON wa_days(chat) WHERE held_words = 1;
CREATE INDEX history_old_path ON history(old_path);

-- Days whose rows changed since they were rendered.
CREATE TABLE wa_stale (chat INTEGER NOT NULL, day TEXT NOT NULL, PRIMARY KEY (chat, day));

-- Linked ids still without a number: each sealed under the Session key, as the row of the hash a
-- hold of it is matched on.
CREATE TABLE wa_pending_lids (
    lid_hash BLOB PRIMARY KEY,
    lid BLOB NOT NULL,
    first_seen TEXT NOT NULL,
    tries INTEGER NOT NULL
);

CREATE TABLE wa_backoff (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    attempt INTEGER NOT NULL,
    last_up_at TEXT
);

-- Files a hold took, which the daemon still owes deleting, with what it holds of them in the
-- index, the log and the traces.
CREATE TABLE wa_purge (
    id INTEGER PRIMARY KEY,
    vault TEXT NOT NULL REFERENCES vaults(id),
    path TEXT NOT NULL,
    queued_at TEXT NOT NULL,
    -- The file is deleted already and only what brain holds of it is owed: nothing that stands at
    -- the path since is deleted.
    removed INTEGER NOT NULL DEFAULT 0 CHECK (removed IN (0, 1))
);

-- Folders a hold left to be removed, each once nothing is in it: a chat's, and its place in the
-- archive. What else stands there is the person's, and the folder stays with it.
CREATE TABLE wa_purge_dirs (
    id INTEGER PRIMARY KEY,
    vault TEXT NOT NULL REFERENCES vaults(id),
    path TEXT NOT NULL
);

-- Records of day notes with held words whose day brain forgot with its group. They stay out of
-- every answer wherever their files go.
CREATE TABLE wa_kept (note TEXT PRIMARY KEY);

-- Day notes that had words their sender has since edited or deleted, until the index and the
-- traces have nothing of them. One brain does not write stays after that.
CREATE TABLE wa_withdrawn (
    -- A new one each time more is taken back, never one used before: a purge answers only for
    -- the marks it listed.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat INTEGER NOT NULL,
    day TEXT NOT NULL,
    path TEXT NOT NULL,
    -- The index and the traces were purged while brain did not write the day.
    purged INTEGER NOT NULL DEFAULT 0 CHECK (purged IN (0, 1)),
    UNIQUE (chat, day, path)
);

-- Words a hold or a delete for everyone took out of the store, which the daemon still owes
-- taking out of what brain kept of past AI sessions that quoted them. Gone with the last of them.
CREATE TABLE wa_quoted (
    id INTEGER PRIMARY KEY,
    words TEXT NOT NULL UNIQUE
);
