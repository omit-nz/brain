PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO meta VALUES('schema_version','4');
CREATE TABLE vaults (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    fs_identity TEXT,
    save_folder TEXT NOT NULL,
    shared_folder TEXT,
    made INTEGER NOT NULL CHECK (made IN (0, 1))
);
CREATE TABLE sources (
    id INTEGER PRIMARY KEY,
    vault TEXT NOT NULL REFERENCES vaults(id),
    kind TEXT NOT NULL CHECK (kind IN ('home', 'folder', 'memory', 'rooms', 'served')),
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    served_at TEXT,
    served_by TEXT,
    UNIQUE (vault, name)
);
CREATE TABLE notes (
    id TEXT PRIMARY KEY,
    source INTEGER NOT NULL REFERENCES sources(id),
    path TEXT NOT NULL,
    path_hashed INTEGER NOT NULL DEFAULT 0,
    volume INTEGER,
    file_id BLOB,
    birth_ns INTEGER,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    file_hash BLOB NOT NULL,
    words_hash BLOB NOT NULL,
    here INTEGER NOT NULL CHECK (here IN (0, 1)),
    missed INTEGER NOT NULL DEFAULT 0,
    gone_at TEXT,
    purge_owed_at TEXT,
    made_hash BLOB,
    kept TEXT CHECK (kept IN ('kept', 'skipped')),
    status TEXT CHECK (status IN ('open', 'done')),
    status_at TEXT,
    owner TEXT,
    confirmed TEXT,
    confirmed_hash BLOB,
    review TEXT,
    line_owner TEXT,
    line_confirmed TEXT,
    line_review TEXT,
    line_status TEXT,
    first_seen TEXT NOT NULL,
    changed TEXT,
    changed_file_ns INTEGER,
    said TEXT,
    said_from TEXT,
    confirmed_for TEXT,
    shown_under TEXT
);
CREATE TABLE ids (id TEXT PRIMARY KEY, note TEXT NOT NULL REFERENCES notes(id));
CREATE TABLE history (
    id INTEGER PRIMARY KEY,
    note TEXT NOT NULL REFERENCES notes(id),
    at TEXT NOT NULL,
    what TEXT NOT NULL CHECK (what IN ('new', 'changed', 'moved', 'gone', 'returned', 'told')),
    old_path TEXT,
    new_path TEXT,
    file_hash BLOB,
    size INTEGER,
    file_ns INTEGER,
    who TEXT NOT NULL CHECK (who IN ('pass', 'command', 'sync'))
);
CREATE TABLE confirmed_words (
    note TEXT PRIMARY KEY REFERENCES notes(id),
    title TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE supersessions (
    id INTEGER PRIMARY KEY,
    from_note TEXT NOT NULL REFERENCES notes(id),
    to_note TEXT NOT NULL REFERENCES notes(id),
    kind TEXT NOT NULL CHECK (kind IN ('corrects', 'supersedes', 'copy_of')),
    by TEXT NOT NULL CHECK (by IN ('command', 'proposal')),
    state TEXT NOT NULL CHECK (state IN ('proposed', 'accepted', 'refused')),
    at TEXT NOT NULL,
    UNIQUE (from_note, to_note, kind)
);
CREATE UNIQUE INDEX notes_here ON notes(source, path) WHERE here = 1 AND missed = 0;
CREATE INDEX notes_file_hash ON notes(file_hash);
-- A vault with its home source, and three notes: one confirmed with its words, one with an owner
-- and a review day, one gone whose traces were purged, so its path is a hash.
INSERT INTO vaults VALUES('01938a2e-7c4f-7a51-9d3e-6b2f0c8e4a17','/Users/someone/notes','apfs:6c1f0e2a','inbox',NULL,0);
INSERT INTO sources VALUES(1,'01938a2e-7c4f-7a51-9d3e-6b2f0c8e4a17','home','home','/Users/someone/notes',NULL,NULL);
INSERT INTO notes VALUES('01938a2f-0d11-7b02-8e45-1f3c2a9b6d40',1,'decisions/pricing.md',0,1795327490,X'0000000000000000000000000004a1f3',1764201600123456789,412,1764547200987654321,X'5be0c6b8b6f4a0f1e0d4b2c9a7e3f1d5c8b6a4e2f0d8c6b4a2e0f8d6c4b2a0e8',X'a3f1c5e7d9b1a3c5e7f9d1b3a5c7e9f1d3b5a7c9e1f3d5b7a9c1e3f5d7b9a1c3',1,0,NULL,NULL,NULL,'kept',NULL,NULL,NULL,'2026-11-20',X'a3f1c5e7d9b1a3c5e7f9d1b3a5c7e9f1d3b5a7c9e1f3d5b7a9c1e3f5d7b9a1c3',NULL,NULL,'confirmed: 2026-11-20',NULL,NULL,'2026-11-01T09:12:44Z','2026-11-20T08:00:02Z',1764547200987654321,'2026-11-01','frontmatter','2026-11-20','decisions');
INSERT INTO notes VALUES('01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d',1,'clients/harbour.md',0,1795327490,X'0000000000000000000000000004a1f9',1764288000000000000,1033,1764633600000000000,X'9e7d5c3b1a0f8e6d4c2b0a9f7e5d3c1b0a8f6e4d2c0b9a7f5e3d1c0b8a6f4e2d',X'c2e4a6f8b0d2c4e6a8f0b2d4c6e8a0f2b4d6c8e0a2f4b6d8c0e2a4f6b8d0c2e4',1,0,NULL,NULL,NULL,NULL,'open','2026-11-15T10:30:00Z','sam',NULL,NULL,'2026-12-15','owner: sam',NULL,'review: 2026-12-15','status: open','2026-11-02T14:05:10Z',NULL,NULL,'2026-11-02','file',NULL,NULL);
INSERT INTO notes VALUES('01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b',1,'7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',1,NULL,NULL,NULL,88,1762000000000000000,X'1d3f5b7d9f1b3d5f7b9d1f3b5d7f9b1d3f5b7d9f1b3d5f7b9d1f3b5d7f9b1d3f',X'2e4a6c8e0a2c4e6a8c0e2a4c6e8a0c2e4a6c8e0a2c4e6a8c0e2a4c6e8a0c2e4a',0,0,'2026-11-10T07:00:00Z',NULL,NULL,'skipped',NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,'2026-10-28T11:00:00Z',NULL,NULL,NULL,NULL,NULL,NULL);
INSERT INTO ids VALUES('7c1d9e2a-4b3f-4e5a-8c6d-0f1e2a3b4c5d','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40');
INSERT INTO ids VALUES('8d2e0f3b-5c4a-4f6b-9d7e-1a2b3c4d5e6f','01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d');
INSERT INTO history VALUES(1,'01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','2026-11-01T09:12:44Z','new',NULL,'decisions/pricing.md',X'5be0c6b8b6f4a0f1e0d4b2c9a7e3f1d5c8b6a4e2f0d8c6b4a2e0f8d6c4b2a0e8',412,1764547200987654321,'pass');
INSERT INTO history VALUES(2,'01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','2026-11-20T08:00:02Z','told',NULL,NULL,NULL,NULL,NULL,'command');
INSERT INTO history VALUES(3,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','2026-11-09T07:00:00Z','moved','4b8e2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b2f6a0c4e8b','7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',NULL,88,1762000000000000000,'pass');
INSERT INTO history VALUES(4,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','2026-11-10T07:00:00Z','gone','7f3e9a1c5b2d8e4f6a0c3b7d1e9f5a2c8b4d0e6f3a9c7b5d1e8f2a4c6b0d9e3f',NULL,NULL,NULL,NULL,'pass');
INSERT INTO confirmed_words VALUES('01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','Pricing','We charge a fixed fee per project, half up front.');
INSERT INTO supersessions VALUES(1,'01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','corrects','command','accepted','2026-11-21T09:00:00Z');
INSERT INTO supersessions VALUES(2,'01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','01938a2f-0d11-7b02-8e45-1f3c2a9b6d40','supersedes','proposal','proposed','2026-11-22T09:00:00Z');
INSERT INTO supersessions VALUES(3,'01938a2f-3a90-7c4e-b1d2-7e8f9a0b1c2d','01938a2f-6b2c-7d11-a9e8-3c4d5e6f7a8b','copy_of','proposal','refused','2026-11-23T09:00:00Z');
CREATE TABLE people (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('self', 'person')),
    made_by TEXT NOT NULL CHECK (made_by IN ('source', 'user', 'proposal')),
    created_at TEXT NOT NULL
);
CREATE TABLE person_names (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    name TEXT NOT NULL,
    folded TEXT NOT NULL,
    origin TEXT NOT NULL
);
CREATE INDEX person_names_by_folded ON person_names(folded);
CREATE TABLE person_facts (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    scope TEXT NOT NULL,
    source TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('declined', 'granted')),
    at TEXT NOT NULL CHECK (length(at) = 20),
    evidence_key TEXT NOT NULL DEFAULT ''
);
CREATE INDEX person_facts_by_person ON person_facts(person, scope, source, at);
INSERT INTO people VALUES('01938a30-1111-7a51-9d3e-6b2f0c8e4a17','Ana Example','person','source','2026-11-24T10:00:00Z');
INSERT INTO person_names VALUES('01938a30-1111-7a51-9d3e-6b2f0c8e4a17:anaexample','01938a30-1111-7a51-9d3e-6b2f0c8e4a17','Ana Example','anaexample','source');
INSERT INTO person_facts VALUES('01938a30-2222-7a51-9d3e-6b2f0c8e4a17','01938a30-1111-7a51-9d3e-6b2f0c8e4a17','record','meet','declined','2026-11-24T10:00:00Z','abcdefghijklmnopqrst');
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
    utc_offset INTEGER NOT NULL DEFAULT 0,
    sender_name TEXT,
    kind TEXT NOT NULL,
    text TEXT,
    quote TEXT,
    -- Whose words the quote is, so that a hold finds them: the hashes of the chat it was said in
    -- and of who said it.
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
CREATE INDEX wa_days_held ON wa_days(chat) WHERE held_words = 1;
CREATE INDEX history_old_path ON history(old_path);

CREATE TABLE wa_stale (chat INTEGER NOT NULL, day TEXT NOT NULL, PRIMARY KEY (chat, day));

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
-- A held chat is something the person told brain.
INSERT INTO wa_holds VALUES(X'6a1d0f','person',0,NULL,NULL,NULL);
COMMIT;
