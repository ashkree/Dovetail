-- Task #69: the short gist an agent writes for an inbox item, shown in the side panel's
-- Needs you list. NULL for items raised without one (they fall back to their first sentence).
ALTER TABLE inbox_items ADD COLUMN title TEXT;
