PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE batches (
    id TEXT NOT NULL PRIMARY KEY,
    seq INTEGER NOT NULL UNIQUE,
    writer_kind TEXT NOT NULL
        CHECK (writer_kind IN ('person', 'agent', 'bridge', 'import', 'daemon')),
    writer TEXT NOT NULL,
    at INTEGER NOT NULL,
    label TEXT NOT NULL,
    -- Nothing writes it yet.
    request TEXT,
    undoes TEXT REFERENCES batches(id) CHECK (undoes <> id)
) STRICT;
INSERT INTO "batches" VALUES('0194f000-0000-7000-8000-000000000008',1,'agent','s1',1791000000000,'block',NULL,NULL);
CREATE TABLE changes (
    id INTEGER PRIMARY KEY,
    batch TEXT NOT NULL REFERENCES batches(id),
    record_kind TEXT NOT NULL,
    record TEXT NOT NULL,
    verb TEXT NOT NULL,
    -- The version it was made from, none for a create: the log alone knows that of a record gone.
    version INTEGER,
    before TEXT,
    after TEXT
) STRICT;
INSERT INTO "changes" VALUES(1,'0194f000-0000-7000-8000-000000000008','work','0194f000-0000-7000-8000-000000000003','block',3,'{"state":"active"}','{"state":"blocked"}');
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO "meta" VALUES('schema_version','7');
CREATE TABLE work_clears(
    node   TEXT PRIMARY KEY REFERENCES work_nodes(id),
    room   TEXT NOT NULL
           CHECK (trim(room, ' ' || char(9) || char(10) || char(13)) <> ''),
    author TEXT NOT NULL
           CHECK (trim(author, ' ' || char(9) || char(10) || char(13)) <> ''),
    since  INTEGER NOT NULL
) STRICT;
INSERT INTO "work_clears" VALUES('0194f000-0000-7000-8000-000000000002','menus','noor',1791000000);
CREATE TABLE work_edges(
    id        TEXT PRIMARY KEY,
    from_node TEXT NOT NULL REFERENCES work_nodes(id),
    to_node   TEXT NOT NULL REFERENCES work_nodes(id),
    kind      TEXT NOT NULL CHECK (kind IN ('serves', 'blocks')),
    UNIQUE (from_node, to_node, kind),
    CHECK (from_node <> to_node)
) STRICT;
INSERT INTO "work_edges" VALUES('0194f000-0000-7000-8000-000000000005','0194f000-0000-7000-8000-000000000002','0194f000-0000-7000-8000-000000000003','blocks');
INSERT INTO "work_edges" VALUES('0194f000-0000-7000-8000-000000000006','0194f000-0000-7000-8000-000000000003','0194f000-0000-7000-8000-000000000004','serves');
CREATE TABLE work_late(
    node TEXT NOT NULL REFERENCES work_nodes(id),
    date INTEGER NOT NULL,
    post TEXT NOT NULL REFERENCES work_late_posts(id),
    PRIMARY KEY (node, date)
) STRICT;
INSERT INTO "work_late" VALUES('0194f000-0000-7000-8000-000000000003',1800000000000,'0194f000-0000-7000-8000-000000000012');
INSERT INTO "work_late" VALUES('0194f000-0000-7000-8000-000000000004',1810000000000,'0194f000-0000-7000-8000-000000000013');
CREATE TABLE work_late_posts(
    -- The id the post is made with.
    id        TEXT PRIMARY KEY,
    room      TEXT NOT NULL,
    -- The id of the vault the room is in.
    vault     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    posted_at INTEGER
) STRICT;
INSERT INTO "work_late_posts" VALUES('0194f000-0000-7000-8000-000000000012','menus','0194f000-0000-7000-8000-0000000000aa',1800000060000,1800000090000);
INSERT INTO "work_late_posts" VALUES('0194f000-0000-7000-8000-000000000013','menus','0194f000-0000-7000-8000-0000000000aa',1810000060000,NULL);
CREATE TABLE work_moves(
    id            TEXT PRIMARY KEY,
    node          TEXT NOT NULL REFERENCES work_nodes(id),
    from_state    TEXT NOT NULL
                  CHECK (from_state IN ('queued', 'locked', 'active', 'blocked', 'done', 'dropped')),
    to_state      TEXT NOT NULL
                  CHECK (to_state IN ('queued', 'locked', 'active', 'blocked', 'done', 'dropped')),
    -- The class in force on the side being left, when that is `blocked`.
    blocker_class TEXT CHECK (blocker_class IN ('owner_decision', 'external_wait', 'dependency',
                                                'missing_ruling', 'tooling_ci', 'tooling_access')),
    at            INTEGER NOT NULL,
    -- What closed it: a room post, an adapter's reference, or who did it by hand.
    evidence      TEXT NOT NULL DEFAULT '',
    batch         TEXT NOT NULL
                  CHECK (trim(batch, ' ' || char(9) || char(10) || char(13)) <> ''),
    CHECK (from_state <> to_state),
    CHECK ((from_state = 'blocked') = (blocker_class IS NOT NULL))
) STRICT;
INSERT INTO "work_moves" VALUES('0194f000-0000-7000-8000-000000000007','0194f000-0000-7000-8000-000000000003','active','blocked',NULL,1791000000000,'','0194f000-0000-7000-8000-000000000008');
CREATE TABLE work_nodes(
    id             TEXT PRIMARY KEY,
    title          TEXT NOT NULL
                   CHECK (trim(title, ' ' || char(9) || char(10) || char(13)) <> ''),
    tier           TEXT NOT NULL DEFAULT 'brief' CHECK (tier IN ('direct', 'brief', 'full')),
    state          TEXT NOT NULL DEFAULT 'queued'
                   CHECK (state IN ('queued', 'locked', 'active', 'blocked', 'done', 'dropped')),
    pool           TEXT REFERENCES work_pools(id),
    owner          TEXT NOT NULL DEFAULT '',
    -- What the work touches: a quote, an account, a document, a folder.
    target         TEXT NOT NULL DEFAULT '',
    -- A date set outside the graph.
    target_date    INTEGER,
    -- A hard date owed. A node with one is a promise.
    due            INTEGER,
    done_check     TEXT NOT NULL DEFAULT '',
    blocker_class  TEXT CHECK (blocker_class IN ('owner_decision', 'external_wait', 'dependency',
                                                 'missing_ruling', 'tooling_ci', 'tooling_access')),
    -- The blocking node's id for the first three classes, else a reason.
    blocker_ref    TEXT NOT NULL DEFAULT '' CHECK (blocker_ref <> id),
    follow_up_at   INTEGER,
    -- The held room post that nudges at `follow_up_at`.
    follow_up_post TEXT NOT NULL DEFAULT ''
                   CHECK (follow_up_post = ''
                          OR trim(follow_up_post, ' ' || char(9) || char(10) || char(13)) <> ''),
    adapter_kind   TEXT NOT NULL DEFAULT '',
    adapter_ref    TEXT NOT NULL DEFAULT '',
    -- An adapter's own data, an object never read by this crate.
    extensions     TEXT NOT NULL DEFAULT '{}'
                   CHECK (iif(json_valid(extensions), json_type(extensions) = 'object', 0)),
    -- Minutes of work, by whoever guessed. NULL until someone does.
    guess_minutes  INTEGER CHECK (guess_minutes > 0),
    -- What a locked node waits for, in words, and what kind of work it is.
    waits_on       TEXT NOT NULL DEFAULT '',
    work_kind      TEXT NOT NULL DEFAULT '',
    version        INTEGER NOT NULL DEFAULT 0 CHECK (version >= 0),
    created_at     INTEGER NOT NULL,
    -- The room `work block` named: where a blocked node's owner is told what became of its
    -- blocker. '' on a node blocked before rooms were kept.
    follow_up_room TEXT NOT NULL DEFAULT '' CHECK (state = 'blocked' OR follow_up_room = ''),
    -- The id of the vault that room is in, '' when it was not known.
    follow_up_vault TEXT NOT NULL DEFAULT '' CHECK (state = 'blocked' OR follow_up_vault = ''),
    -- Nothing is claimed or done without an owner and a target.
    CHECK (state IN ('queued', 'dropped')
           OR (trim(owner, ' ' || char(9) || char(10) || char(13)) <> ''
               AND trim(target, ' ' || char(9) || char(10) || char(13)) <> '')),
    -- Nor without saying how done is told.
    CHECK (state IN ('queued', 'dropped')
           OR trim(done_check, ' ' || char(9) || char(10) || char(13)) <> ''),
    -- Only a locked node says what it waits for, and then in words.
    CHECK (waits_on = ''
           OR (state = 'locked'
               AND trim(waits_on, ' ' || char(9) || char(10) || char(13)) <> '')),
    -- A blocked node says on what, and when to ask again.
    CHECK (state <> 'blocked'
           OR (blocker_class IS NOT NULL AND follow_up_at IS NOT NULL
               AND trim(blocker_ref, ' ' || char(9) || char(10) || char(13)) <> '')),
    -- Leaving blocked leaves nothing of it behind.
    CHECK (state = 'blocked'
           OR (blocker_class IS NULL AND blocker_ref = '' AND follow_up_at IS NULL
               AND follow_up_post = ''))
) STRICT;
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000002','Which oven to buy','direct','active','0194f000-0000-7000-8000-000000000001','noor','the new oven',1800000000000,NULL,'answer recorded',NULL,'',NULL,'','','','{}',90,'','decision',3,1790000000000,'','');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000004','The bakery opens','full','queued',NULL,'sam','the bakery',NULL,1810000000000,'',NULL,'',NULL,'','checklist','opening','{"checklist":{"page":2}}',NULL,'','',1,1790000000000,'','');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000003','Fit the oven','brief','blocked',NULL,'sam','the kitchen',1800000000000,NULL,'the oven heats','owner_decision','0194f000-0000-7000-8000-000000000002',1795000000000,'0194f000-0000-7000-8000-000000000009','','','{}',240,'','fitting',4,1790000000000,'menus','0194f000-0000-7000-8000-0000000000aa');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-00000000000a','Order the flour','brief','locked',NULL,'sam','the pantry',NULL,NULL,'the flour is in',NULL,'',NULL,'','','','{}',NULL,'the mill to call back','',1,1790000000000,'','');
CREATE TABLE work_pools(
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL
         CHECK (trim(name, ' ' || char(9) || char(10) || char(13)) <> ''),
    kind TEXT NOT NULL CHECK (kind IN ('agent', 'human', 'external')),
    -- Nodes active at once. An external pool has no cap, written 0.
    cap  INTEGER NOT NULL CHECK (cap >= 0),
    CHECK (kind <> 'external' OR cap = 0)
) STRICT;
INSERT INTO "work_pools" VALUES('0194f000-0000-7000-8000-000000000001','reviewers','human',3);
CREATE TABLE work_soon(
    node TEXT NOT NULL REFERENCES work_nodes(id),
    date INTEGER NOT NULL,
    post TEXT NOT NULL REFERENCES work_late_posts(id),
    PRIMARY KEY (node, date)
) STRICT;
INSERT INTO "work_soon" VALUES('0194f000-0000-7000-8000-000000000002',1800000000000,'0194f000-0000-7000-8000-000000000013');
CREATE TABLE work_wakes(
    -- The id the post is made with.
    id        TEXT PRIMARY KEY,
    node      TEXT NOT NULL REFERENCES work_nodes(id),
    blocker   TEXT NOT NULL REFERENCES work_nodes(id),
    kind      TEXT NOT NULL CHECK (kind IN ('done', 'dropped', 'late')),
    room      TEXT NOT NULL,
    vault     TEXT NOT NULL,
    at        INTEGER NOT NULL,
    -- When the blocker was dropped, or its date that passed.
    passed    INTEGER,
    -- The batch that set the node free, whose undo takes the wake back.
    batch     TEXT,
    posted_at INTEGER,
    CHECK ((kind = 'done') = (passed IS NULL)),
    CHECK ((kind = 'done') = (batch IS NOT NULL))
) STRICT;
INSERT INTO "work_wakes" VALUES('0194f000-0000-7000-8000-000000000010','0194f000-0000-7000-8000-000000000003','0194f000-0000-7000-8000-000000000002','done','menus','0194f000-0000-7000-8000-0000000000aa',1791000000000,NULL,'0194f000-0000-7000-8000-000000000008',1791000030000);
INSERT INTO "work_wakes" VALUES('0194f000-0000-7000-8000-000000000011','0194f000-0000-7000-8000-000000000003','0194f000-0000-7000-8000-000000000002','late','menus','0194f000-0000-7000-8000-0000000000aa',1800000060000,1800000000000,NULL,NULL);
CREATE UNIQUE INDEX batches_undoes ON batches(undoes) WHERE undoes IS NOT NULL;
CREATE INDEX changes_by_batch ON changes(batch);
CREATE INDEX changes_by_record ON changes(record_kind, record);
CREATE INDEX work_edges_to ON work_edges(to_node);
CREATE INDEX work_nodes_open ON work_nodes(owner) WHERE state NOT IN ('done', 'dropped');
CREATE INDEX work_moves_batch ON work_moves(batch);
CREATE INDEX work_moves_node ON work_moves(node, at);
CREATE INDEX work_nodes_blocked ON work_nodes(blocker_ref) WHERE state = 'blocked';
CREATE INDEX work_wakes_owed ON work_wakes(id) WHERE posted_at IS NULL;
CREATE INDEX work_wakes_batch ON work_wakes(batch);
CREATE UNIQUE INDEX work_wakes_once ON work_wakes(node, blocker, kind, passed);
CREATE INDEX work_late_posts_owed ON work_late_posts(id) WHERE posted_at IS NULL;
CREATE INDEX work_late_post ON work_late(post);
CREATE INDEX work_soon_post ON work_soon(post);
COMMIT;
