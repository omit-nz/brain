-- Money: one record per transaction read from the person's own bank exports. Not a cache: the
-- files may be gone once read, and the person's rules and mappings are what they told brain.
-- An amount is an integer count of its currency's minor units, money in positive. A day is the
-- calendar date the bank printed, never a moment in UTC.

CREATE TABLE money_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE money_transactions(
    id          INTEGER PRIMARY KEY,
    -- The person's label, folded to lower case.
    account     TEXT NOT NULL,
    day         TEXT NOT NULL,
    -- ISO 4217, as NZD.
    currency    TEXT NOT NULL,
    amount      INTEGER NOT NULL,
    -- As read, one space between words.
    description TEXT NOT NULL,
    -- The description as duplicates are matched by: lower case, masked card numbers left out.
    matched     TEXT NOT NULL,
    -- The bank's own id for the transaction, where its export has one.
    bank_id     TEXT,
    -- The header row of the layout it was read by: a file is never read over a day its account
    -- holds from another layout, whose rows the same transactions would not match.
    layout      TEXT NOT NULL,
    imported_ms INTEGER NOT NULL
);
CREATE UNIQUE INDEX money_transactions_bank_id ON money_transactions(account, bank_id)
    WHERE bank_id IS NOT NULL;
CREATE INDEX money_transactions_match
    ON money_transactions(account, day, currency, amount, matched);
CREATE INDEX money_transactions_day ON money_transactions(day);

-- A layout the person or their agent mapped, by its exact header row and the account it was
-- mapped for: another account with the same header is mapped apart, never read by this one.
CREATE TABLE money_layouts(
    header  TEXT NOT NULL,
    account TEXT NOT NULL,
    mapping TEXT NOT NULL,
    -- Whether the person was told its dates would also read month first.
    warned  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(header, account)
);

-- Words in a description that place it, tried in position order; the first wins. A rule with no
-- category marks a transfer between the person's own accounts, left out of money in and out.
CREATE TABLE money_rules(
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    words    TEXT NOT NULL,
    category TEXT
);
