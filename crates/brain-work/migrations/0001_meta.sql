-- The work graph's own file, work.db. A later release keeps its other tables in brain.db with every
-- column but three of work_nodes: guess_minutes, waits_on and work_kind are first made here. This
-- table stays behind.
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
