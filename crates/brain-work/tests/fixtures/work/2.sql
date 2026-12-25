PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE schema_migrations (namespace TEXT NOT NULL, id TEXT NOT NULL, applied_at TEXT NOT NULL, PRIMARY KEY (namespace, id));
INSERT INTO "schema_migrations" VALUES('work','0001_work','2026-12-23T00:00:00Z');
INSERT INTO "schema_migrations" VALUES('work','0002_asks','2026-12-25T00:00:00Z');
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
    -- The owner's own date.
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
    version        INTEGER NOT NULL DEFAULT 0 CHECK (version >= 0),
    created_at     INTEGER NOT NULL, asked_at INTEGER, ask_trouble TEXT NOT NULL DEFAULT '',
    -- Nothing is claimed or done without an owner, a target and a date.
    CHECK (state IN ('queued', 'dropped')
           OR (trim(owner, ' ' || char(9) || char(10) || char(13)) <> ''
               AND trim(target, ' ' || char(9) || char(10) || char(13)) <> ''
               AND target_date IS NOT NULL)),
    -- Nor without saying how done is told.
    CHECK (state IN ('queued', 'dropped')
           OR trim(done_check, ' ' || char(9) || char(10) || char(13)) <> ''),
    -- A blocked node says on what, and when to ask again.
    CHECK (state <> 'blocked'
           OR (blocker_class IS NOT NULL AND follow_up_at IS NOT NULL
               AND trim(blocker_ref, ' ' || char(9) || char(10) || char(13)) <> '')),
    -- Leaving blocked leaves nothing of it behind.
    CHECK (state = 'blocked'
           OR (blocker_class IS NULL AND blocker_ref = '' AND follow_up_at IS NULL
               AND follow_up_post = ''))
) STRICT;
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000002','Which oven to buy','direct','active','0194f000-0000-7000-8000-000000000001','noor','the new oven',1800000000000,NULL,'answer recorded',NULL,'',NULL,'','','','{}',3,1790000000000,NULL,'');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000004','The bakery opens','full','queued',NULL,'sam','the bakery',NULL,1810000000000,'',NULL,'',NULL,'','checklist','opening','{"checklist":{"page":2}}',1,1790000000000,NULL,'');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-000000000003','Fit the oven','brief','blocked',NULL,'sam','the kitchen',1800000000000,NULL,'the oven heats','owner_decision','0194f000-0000-7000-8000-000000000002',1795000000000,'0194f000-0000-7000-8000-000000000009','','','{}',4,1790000000000,NULL,'');
INSERT INTO "work_nodes" VALUES('0194f000-0000-7000-8000-00000000000a','The flour arrives','brief','locked',NULL,'noor','the flour order',1800000000000,NULL,'the flour is in the store room',NULL,'',NULL,'','shop','17','{}',1,1790000000000,1791000000000,'could not tell: its program took over 30 seconds');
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
CREATE INDEX work_edges_to ON work_edges(to_node);
CREATE INDEX work_nodes_open ON work_nodes(owner) WHERE state NOT IN ('done', 'dropped');
CREATE INDEX work_moves_batch ON work_moves(batch);
CREATE INDEX work_moves_node ON work_moves(node, at);
CREATE UNIQUE INDEX work_nodes_held ON work_nodes(adapter_kind, adapter_ref)
    WHERE adapter_ref <> '' AND state NOT IN ('done', 'dropped');
COMMIT;
