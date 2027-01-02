-- The work graph. Not a cache: who owes what, and when it moved, cannot be rebuilt from anything.
-- Times are milliseconds since 1970, but for `work_clears.since`. Every row's id is a uuid v7.
-- STRICT refuses a value of another type, and a key that is NULL.

CREATE TABLE work_pools(
    id   TEXT PRIMARY KEY,
    name TEXT NOT NULL
         CHECK (trim(name, ' ' || char(9) || char(10) || char(13)) <> ''),
    kind TEXT NOT NULL CHECK (kind IN ('agent', 'human', 'external')),
    -- Nodes active at once. An external pool has no cap, written 0.
    cap  INTEGER NOT NULL CHECK (cap >= 0),
    CHECK (kind <> 'external' OR cap = 0)
) STRICT;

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
    -- Minutes of work, by whoever guessed. NULL until someone does.
    guess_minutes  INTEGER CHECK (guess_minutes > 0),
    -- What it waits for, in words, and what kind of work it is.
    waits_on       TEXT NOT NULL DEFAULT '',
    work_kind      TEXT NOT NULL DEFAULT '',
    version        INTEGER NOT NULL DEFAULT 0 CHECK (version >= 0),
    created_at     INTEGER NOT NULL,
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
-- What the open list reads, so closed nodes cost it nothing.
CREATE INDEX work_nodes_open ON work_nodes(owner) WHERE state NOT IN ('done', 'dropped');

-- `serves`: `from_node` is part of `to_node`. `blocks`: `from_node` finishes before `to_node`
-- starts.
CREATE TABLE work_edges(
    id        TEXT PRIMARY KEY,
    from_node TEXT NOT NULL REFERENCES work_nodes(id),
    to_node   TEXT NOT NULL REFERENCES work_nodes(id),
    kind      TEXT NOT NULL CHECK (kind IN ('serves', 'blocks')),
    UNIQUE (from_node, to_node, kind),
    CHECK (from_node <> to_node)
) STRICT;
CREATE INDEX work_edges_to ON work_edges(to_node);

-- Every change of state, the source of every duration. Append only, but that the undo of a batch
-- removes the rows that batch added.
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
CREATE INDEX work_moves_node ON work_moves(node, at);
-- What an undo removes.
CREATE INDEX work_moves_batch ON work_moves(batch);

-- A node that closes itself when `author` answers in `room` after `since`, in whole seconds as a
-- post's time is.
CREATE TABLE work_clears(
    node   TEXT PRIMARY KEY REFERENCES work_nodes(id),
    room   TEXT NOT NULL
           CHECK (trim(room, ' ' || char(9) || char(10) || char(13)) <> ''),
    author TEXT NOT NULL
           CHECK (trim(author, ' ' || char(9) || char(10) || char(13)) <> ''),
    since  INTEGER NOT NULL
) STRICT;
