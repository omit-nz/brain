-- A node with an `adapter_kind` and an `adapter_ref` is closed only by asking the program a person
-- named for that kind. Two open nodes never hold one reference, so what adds nodes can run again.
CREATE UNIQUE INDEX work_nodes_held ON work_nodes(adapter_kind, adapter_ref)
    WHERE adapter_ref <> '' AND state NOT IN ('done', 'dropped');

-- When the program was last asked. Neither column is a change of the node: they leave its version.
ALTER TABLE work_nodes ADD COLUMN asked_at INTEGER;
-- Why that asking settled nothing, empty when the program said not yet.
ALTER TABLE work_nodes ADD COLUMN ask_trouble TEXT NOT NULL DEFAULT '';
