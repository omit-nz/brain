-- A pass over named files reads only its records.
CREATE INDEX notes_here_path ON notes(source, here, path COLLATE NOCASE);
CREATE INDEX notes_file ON notes(source, file_id) WHERE file_id IS NOT NULL;
