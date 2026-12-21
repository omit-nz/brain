-- Where each slip stands, and how many ticks could not read the room it was being posted to.
-- `kept` is a slip that is never posted. Every UPDATE here also runs on the rows a fold brings in
-- from an earlier release's file.
ALTER TABLE slips ADD COLUMN state TEXT NOT NULL DEFAULT 'pending'
    CHECK (state IN ('pending', 'posting', 'posted', 'failed', 'kept'));
ALTER TABLE slips ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;
UPDATE slips SET state = CASE
    WHEN posted IS NOT NULL THEN 'posted'
    WHEN posting IS NOT NULL THEN 'posting'
    WHEN kind <> 'unshown' THEN 'kept'
    ELSE 'pending' END;
