-- Where each day's report stands. `outcome` stays as the detail a person reads. Every UPDATE here
-- also runs on the rows a fold brings in from an earlier release's file.
ALTER TABLE activity_sends ADD COLUMN state TEXT NOT NULL DEFAULT 'pending'
    CHECK (state IN ('pending', 'sent', 'refused', 'failed'));
UPDATE activity_sends SET state = CASE
    WHEN outcome = 'sent' THEN 'sent'
    WHEN outcome GLOB 'refused*' THEN 'refused'
    WHEN outcome GLOB 'failed*' THEN 'failed'
    ELSE 'pending' END;
