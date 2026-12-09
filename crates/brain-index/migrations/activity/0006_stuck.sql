-- Stuck work: the open items brain keeps, the moves and ties that join them, the needs they
-- read, the waits limits are learned from, and the stalls raised. Times are Unix milliseconds,
-- so they compare as numbers; waits and limits are milliseconds too. Items' details stay on this
-- machine, and no report reads them.

CREATE TABLE work (
    key TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    open INTEGER NOT NULL,
    owner TEXT,
    next TEXT NOT NULL,
    by INTEGER,
    progress INTEGER,
    why TEXT,
    no_ai INTEGER NOT NULL,
    first_seen INTEGER NOT NULL,
    last_event TEXT,
    last_event_at INTEGER,
    anchor TEXT NOT NULL,
    stuck_at INTEGER
);

CREATE INDEX work_due ON work(stuck_at) WHERE open = 1 AND stuck_at IS NOT NULL;
CREATE INDEX work_anchor ON work(anchor);

-- The time of an item's latest move of each kind.
CREATE TABLE moves (
    key TEXT NOT NULL,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (key, kind)
);

-- The spellings by which text may refer to an item.
CREATE TABLE names (
    name TEXT NOT NULL,
    key TEXT NOT NULL,
    PRIMARY KEY (name, key)
);

CREATE INDEX names_key ON names(key);

-- `replaces`: key replaces other. `need`: the need key names other, by `name`.
CREATE TABLE ties (
    key TEXT NOT NULL,
    other TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (key, other, kind)
);

CREATE INDEX ties_other ON ties(other);

CREATE TABLE needs (
    key TEXT PRIMARY KEY,
    status TEXT NOT NULL,
    closed_by TEXT,
    closed_at INTEGER,
    said INTEGER,
    review_start INTEGER NOT NULL,
    text TEXT NOT NULL
);

-- How long an expected event took to come, once per rule, item and event.
CREATE TABLE waits (
    id INTEGER PRIMARY KEY,
    rule TEXT NOT NULL,
    source TEXT NOT NULL,
    item TEXT NOT NULL,
    event TEXT NOT NULL,
    waited INTEGER NOT NULL,
    at INTEGER NOT NULL,
    UNIQUE (rule, item, event)
);

CREATE INDEX waits_rule ON waits(rule, source, at);

-- A raised piece of work. `holds` is a JSON list of [reason, key].
CREATE TABLE stuck (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    anchor TEXT NOT NULL,
    reason TEXT NOT NULL,
    holds TEXT NOT NULL,
    raised_to TEXT NOT NULL,
    action TEXT NOT NULL,
    "limit" INTEGER NOT NULL,
    waited INTEGER NOT NULL,
    posting TEXT,
    posted INTEGER,
    recheck_at INTEGER,
    rechecks INTEGER NOT NULL DEFAULT 0,
    cleared INTEGER,
    cleared_by TEXT,
    -- When a live session was told of the stall on a turn; set once, by `mark_stuck_shown`.
    shown INTEGER
);

CREATE UNIQUE INDEX stuck_open ON stuck(anchor) WHERE cleared IS NULL;

-- The posting time of the newest room post stuck work has taken: where its start scan reads
-- from, so a post written while the daemon was down is taken whatever was put since.
CREATE TABLE posts_taken (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    at INTEGER NOT NULL
);

-- Each room post stuck work has taken, by id, so the start scan taking a post again changes
-- nothing; ids older than the mark's second are never read again and are dropped.
CREATE TABLE post_ids (
    id TEXT PRIMARY KEY,
    at INTEGER NOT NULL
);

CREATE TABLE cases (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    "from" TEXT NOT NULL,
    kind TEXT NOT NULL,
    anchor TEXT NOT NULL,
    keys TEXT NOT NULL,
    events TEXT NOT NULL,
    expected TEXT NOT NULL,
    verdict TEXT,
    fixed_by TEXT
);
