-- Which tool a caller is, which says where its config folder is while it runs. A row made
-- before this column names none.
ALTER TABLE callers ADD COLUMN tool TEXT NOT NULL DEFAULT '';
