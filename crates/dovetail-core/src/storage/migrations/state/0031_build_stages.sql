-- The stages of a build's jobs stay with it, now that the user can change them in a file (ADR 0040,
-- milestone 4). Until here they followed from its size.
ALTER TABLE builds ADD COLUMN stages TEXT NOT NULL DEFAULT '["build","review","land"]';
ALTER TABLE builds ADD COLUMN tried INTEGER NOT NULL DEFAULT 1;
UPDATE builds SET stages = '["build","land"]', tried = 0, try_first = 0 WHERE size = 'small';
UPDATE builds SET size = 'large'
    WHERE (SELECT COUNT(*) FROM build_jobs j WHERE j.build_id = builds.id) > 1;
