-- Several jobs in a build, and several builds and jobs at once (ADR 0040, milestone 3).

-- The planned jobs of a build, in the order of the plan. They take the place of the one task and
-- area a build had.
CREATE TABLE build_jobs (
    id INTEGER PRIMARY KEY,
    build_id INTEGER NOT NULL REFERENCES builds(id),
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    area_id INTEGER NOT NULL REFERENCES areas(id)
);
CREATE INDEX build_jobs_by_build ON build_jobs(build_id);
INSERT INTO build_jobs (build_id, task_id, area_id)
    SELECT id, task_id, area_id FROM builds ORDER BY id;
ALTER TABLE builds DROP COLUMN task_id;
ALTER TABLE builds DROP COLUMN area_id;

-- The branch the jobs of a large build land on when the user tries it first.
ALTER TABLE builds ADD COLUMN branch TEXT;
-- Its place in the queue, from the go on: the order of approval until the user changes it.
ALTER TABLE builds ADD COLUMN place INTEGER NOT NULL DEFAULT 0;
UPDATE builds SET place = id WHERE stage != 'shape';
-- A job of it has begun.
ALTER TABLE builds ADD COLUMN started INTEGER NOT NULL DEFAULT 0;
UPDATE builds SET started = 1
    WHERE id IN (SELECT build_id FROM jobs WHERE base IS NOT NULL OR state != 'queued');

-- The code copy its area has was made ready for this job. An area that waits can lose its copy and
-- get another one.
ALTER TABLE jobs ADD COLUMN placed INTEGER NOT NULL DEFAULT 0;
UPDATE jobs SET placed = 1 WHERE base IS NOT NULL;
