-- Hours per client. Not a cache: the directory is what the person told brain, and a span placed
-- by the person, or imported, cannot be rebuilt from anything. Times are milliseconds since 1970.

CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- A client, by the id the person's own records give it (a CRM's company id, or any word).
CREATE TABLE clients(
    id     TEXT PRIMARY KEY,
    name   TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    no_ai  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE client_domains(
    client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    domain    TEXT NOT NULL,
    PRIMARY KEY(client_id, domain)
);

-- Names and addresses of a client's people: used only to keep text out of a model.
CREATE TABLE client_contacts(
    client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    contact   TEXT NOT NULL,
    PRIMARY KEY(client_id, contact)
);

CREATE TABLE projects(
    id        TEXT PRIMARY KEY,
    client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    active    INTEGER NOT NULL DEFAULT 1
);

-- What tells a project's work apart: a repository (remote or path prefix), a site (host and path
-- prefix), a word in a window title, a branch name prefix, or an app's bundle id.
CREATE TABLE project_signs(
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('repo', 'url', 'word', 'branch', 'app')),
    value      TEXT NOT NULL,
    PRIMARY KEY(project_id, kind, value)
);

-- A request to loosen a no-ai mark, which only the person's yes in a window carries out.
CREATE TABLE loosen_requests(
    id        INTEGER PRIMARY KEY,
    client_id TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('unmark', 'remove')),
    at_ms     INTEGER NOT NULL,
    answer    TEXT CHECK (answer IN ('yes', 'no'))
);

CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- Whatever places hours, counted as it changes: hours already placed are read again once the
-- count has moved. A contact and a no-ai mark place nothing. A client's domains, projects and
-- signs go only with the client.
INSERT INTO settings(key, value) VALUES ('directory_version', '0');
CREATE TRIGGER client_added AFTER INSERT ON clients BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER client_removed AFTER DELETE ON clients BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER client_changed AFTER UPDATE OF name, active ON clients
WHEN old.name IS NOT new.name OR old.active IS NOT new.active BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER domain_added AFTER INSERT ON client_domains BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER project_added AFTER INSERT ON projects BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER project_changed AFTER UPDATE OF client_id, name ON projects
WHEN old.client_id IS NOT new.client_id OR old.name IS NOT new.name BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;
CREATE TRIGGER sign_added AFTER INSERT ON project_signs BEGIN
    UPDATE settings SET value = value + 1 WHERE key = 'directory_version';
END;

-- Time placed on a client, or left unassigned for the person's review. A key names where the
-- span came from (a segment piece, an import's own id), so writing it again replaces it.
CREATE TABLE hour_spans(
    key           TEXT PRIMARY KEY,
    start_ms      INTEGER NOT NULL,
    end_ms        INTEGER NOT NULL,
    client_id     TEXT,
    project_id    TEXT,
    -- Moved out of the count by the person.
    out           INTEGER NOT NULL DEFAULT 0,
    app_type      TEXT NOT NULL CHECK (app_type IN ('terminal', 'editor', 'browser', 'other')),
    source        TEXT NOT NULL CHECK (source IN ('rules', 'model', 'person', 'import')),
    -- The rule that placed a `rules` span.
    rule          TEXT,
    -- The client first placed, against which a week's moves are counted.
    first_client  TEXT,
    written_at_ms INTEGER NOT NULL,
    CHECK (end_ms > start_ms)
);
CREATE INDEX hour_spans_start ON hour_spans(start_ms);

-- A week by its Monday's date, not the instant it starts at, which is another one once the
-- computer's time zone changes: when the person was asked about it, and when they said it was
-- right.
CREATE TABLE weeks(
    monday       TEXT PRIMARY KEY,
    asked_at_ms  INTEGER,
    locked_at_ms INTEGER
);
