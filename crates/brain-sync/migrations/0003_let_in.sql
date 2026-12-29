-- The computers an owner let into a folder, as this owner's computer saw while they were an owner,
-- each with the entry it has been listed since. The log cannot say it later: it holds no order
-- between a grant and the moment the team log let its sender go.
CREATE TABLE let_in (
    log    TEXT NOT NULL,
    device TEXT NOT NULL,
    since  INTEGER NOT NULL,
    PRIMARY KEY (log, device)
) STRICT, WITHOUT ROWID;
