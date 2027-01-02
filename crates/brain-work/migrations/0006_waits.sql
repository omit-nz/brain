-- A claim needs no date, and only a locked node says what it waits for. SQLite cannot drop a CHECK
-- with no name, so work_nodes is made again under its own name, with its columns in their order.
-- The tables that point at it keep their rows: their keys are judged as the transaction ends, once every node is
-- back. No table is renamed over it, which would not count the nodes back for those keys.
PRAGMA defer_foreign_keys = ON;
CREATE TABLE work_nodes_kept AS SELECT * FROM work_nodes;
-- Only a locked node waits. Words on any other were written by hand, as no verb wrote them.
UPDATE work_nodes_kept SET waits_on = ''
 WHERE state <> 'locked' OR trim(waits_on, ' ' || char(9) || char(10) || char(13)) = '';
DROP TABLE work_nodes;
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
INSERT INTO work_nodes SELECT * FROM work_nodes_kept;
DROP TABLE work_nodes_kept;
-- What the open list reads, so closed nodes cost it nothing.
CREATE INDEX work_nodes_open ON work_nodes(owner) WHERE state NOT IN ('done', 'dropped');
-- What each look for a blocker that was dropped or is late reads, so nodes not blocked cost it
-- nothing.
CREATE INDEX work_nodes_blocked ON work_nodes(blocker_ref) WHERE state = 'blocked';
