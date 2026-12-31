-- Areas and their jobs (ADR 0038, ADR 0040). An area is off unless it has a job; what lasts is
-- its notes. A job goes through the stages it started with.
CREATE TABLE areas (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    paths TEXT NOT NULL,
    notes TEXT NOT NULL,
    colour INTEGER NOT NULL,
    created_ms INTEGER NOT NULL,
    last_on_ms INTEGER,
    closed_ms INTEGER
);
CREATE UNIQUE INDEX areas_open_name ON areas(name) WHERE closed_ms IS NULL;

CREATE TABLE jobs (
    id INTEGER PRIMARY KEY,
    area_id INTEGER NOT NULL REFERENCES areas(id),
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    repo_id INTEGER,
    brief TEXT NOT NULL,
    model TEXT,
    effort TEXT,
    state TEXT NOT NULL,
    stages TEXT NOT NULL,
    stage TEXT,
    branch TEXT,
    base TEXT,
    -- What the session of the stage has to be told and was not yet: a job cut off between two
    -- sessions goes on from here.
    pending TEXT,
    summary TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    finished_ms INTEGER
);
CREATE INDEX jobs_by_area ON jobs(area_id);

CREATE TABLE passed_stages (
    id INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL REFERENCES jobs(id),
    stage TEXT NOT NULL,
    result TEXT NOT NULL,
    why TEXT NOT NULL,
    page TEXT NOT NULL,
    commit_id TEXT,
    at_ms INTEGER NOT NULL
);
CREATE INDEX passed_stages_by_job ON passed_stages(job_id);
