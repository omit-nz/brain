-- Where each slip stands. `kept` is a slip that is never posted. What fills the column is also
-- `FILL_SLIP_STATES` in activity.rs, word for word: a fold runs it again.
ALTER TABLE slips ADD COLUMN state TEXT NOT NULL DEFAULT 'pending'
    CHECK (state IN ('pending', 'posting', 'posted', 'kept'));
UPDATE slips SET state = CASE
    WHEN posted IS NOT NULL THEN 'posted'
    WHEN posting IS NOT NULL THEN 'posting'
    WHEN kind <> 'unshown' THEN 'kept'
    ELSE 'pending' END;
