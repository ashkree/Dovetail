-- Builds (ADR 0040): an effort's planned work, from its plan over the user's go to their "good".
-- An effort's latest row is its build; the ones before it are done.
CREATE TABLE builds (
    id INTEGER PRIMARY KEY,
    effort_id INTEGER NOT NULL REFERENCES efforts(id),
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    area_id INTEGER NOT NULL REFERENCES areas(id),
    repo_id INTEGER,
    size TEXT NOT NULL,
    plan TEXT NOT NULL,
    stage TEXT NOT NULL,
    try_first INTEGER NOT NULL,
    to_try TEXT NOT NULL DEFAULT '',
    asked TEXT,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE INDEX builds_by_effort ON builds(effort_id);

ALTER TABLE jobs ADD COLUMN build_id INTEGER REFERENCES builds(id);
-- The commit a job goes on from, on a branch an earlier job of its build left.
ALTER TABLE jobs ADD COLUMN from_commit TEXT;
-- The job is done, and its work is not on the default branch yet: a pull request nobody merged.
ALTER TABLE jobs ADD COLUMN unmerged INTEGER NOT NULL DEFAULT 0;
CREATE INDEX jobs_by_build ON jobs(build_id);
