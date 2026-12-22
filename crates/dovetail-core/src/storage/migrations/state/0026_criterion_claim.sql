-- A claimed criterion waits in Needs you (task #69): the claimant's short title for it and
-- when it was claimed, so it sorts by age with the inbox items.
ALTER TABLE criteria ADD COLUMN claim_title TEXT;
ALTER TABLE criteria ADD COLUMN claimed_ms INTEGER;
