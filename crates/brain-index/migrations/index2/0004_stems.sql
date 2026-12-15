-- A note's lowercased file stem, which a link and a declaration name a note by. It is stored so a
-- name is looked up in an index and a search never reads every note to find it. `brain_stem` is
-- the function the reindex writer's stem is made by, so an existing row and a new one agree.
ALTER TABLE notes ADD COLUMN stem TEXT NOT NULL DEFAULT '';
UPDATE notes SET stem = brain_stem(path);
CREATE INDEX notes_stem ON notes(stem);
CREATE INDEX notes_frontmatter_id ON notes(frontmatter_id) WHERE frontmatter_id IS NOT NULL;
-- The notes that correct or supersede another: a search reads these and what they name.
CREATE INDEX notes_declares ON notes(id) WHERE corrects IS NOT NULL OR supersedes IS NOT NULL;
