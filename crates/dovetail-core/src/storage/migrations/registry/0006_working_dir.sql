-- ADR 0031: projects gain an optional local working_dir; repos hold git repositories only.
-- Legacy non-git folder projects (git_common_dir IS NULL) migrate into projects.working_dir.
CREATE TABLE projects_new (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  account TEXT,
  working_dir TEXT UNIQUE,
  last_opened_ms INTEGER
);
INSERT INTO projects_new (id, name, account, working_dir, last_opened_ms)
  SELECT p.id, p.name, p.account,
         (SELECT r.path FROM repos r
          WHERE r.project_id = p.id AND r.git_common_dir IS NULL
          ORDER BY r.id LIMIT 1),
         p.last_opened_ms
  FROM projects p;
CREATE TABLE repos_new (
  id INTEGER PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects_new (id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  path TEXT NOT NULL,
  git_common_dir TEXT NOT NULL UNIQUE,
  added_ms INTEGER NOT NULL,
  UNIQUE (project_id, name),
  UNIQUE (project_id, path)
);
INSERT INTO repos_new (id, project_id, name, path, git_common_dir, added_ms)
  SELECT id, project_id, name, path, git_common_dir, added_ms
  FROM repos WHERE git_common_dir IS NOT NULL;
DROP TABLE repos;
DROP TABLE projects;
ALTER TABLE projects_new RENAME TO projects;
ALTER TABLE repos_new RENAME TO repos;
