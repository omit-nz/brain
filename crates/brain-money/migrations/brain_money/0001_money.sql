-- Money: one record per transaction read from the person's own bank exports. Not a cache: the
-- files may be gone once read, and the person's rules and mappings are what they told brain.
-- Amounts are integer cents, money in positive. A day is the civil date the bank printed.

CREATE TABLE money_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE money_transactions(
    account     TEXT NOT NULL,
    day         TEXT NOT NULL,
    cents       INTEGER NOT NULL,
    description TEXT NOT NULL,
    -- Which of the same account, day, amount and description this is, in file order, from 1.
    nth         INTEGER NOT NULL,
    -- SHA-256 of the file it was first read from.
    source      TEXT NOT NULL,
    imported_ms INTEGER NOT NULL,
    PRIMARY KEY(account, day, cents, description, nth)
);
CREATE INDEX money_transactions_day ON money_transactions(day);

-- A layout the person or their agent mapped, by its exact header row.
CREATE TABLE money_layouts(
    header  TEXT PRIMARY KEY,
    mapping TEXT NOT NULL
);

-- Words in a description that place it in a category, tried in position order; the first wins.
CREATE TABLE money_rules(
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    words    TEXT NOT NULL,
    category TEXT NOT NULL
);
