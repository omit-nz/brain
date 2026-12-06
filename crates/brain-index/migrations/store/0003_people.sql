-- People: who said no to being recorded. A name matches by its folded form; facts are only added.
CREATE TABLE people (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('self', 'person')),
    made_by TEXT NOT NULL CHECK (made_by IN ('source', 'user', 'proposal')),
    created_at TEXT NOT NULL
);
CREATE TABLE person_names (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    name TEXT NOT NULL,
    folded TEXT NOT NULL,
    origin TEXT NOT NULL
);
CREATE INDEX person_names_by_folded ON person_names(folded);
-- `scope` and `source` carry no CHECK: a later release adds to them. `at` is `YYYY-MM-DDTHH:MM:SSZ`,
-- so text order is time order.
CREATE TABLE person_facts (
    id TEXT PRIMARY KEY,
    person TEXT NOT NULL REFERENCES people(id),
    scope TEXT NOT NULL,
    source TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('declined', 'granted')),
    at TEXT NOT NULL CHECK (length(at) = 20),
    evidence_key TEXT NOT NULL DEFAULT ''
);
CREATE INDEX person_facts_by_person ON person_facts(person, scope, source, at);
