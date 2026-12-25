-- How often each command and tool was used, per day (local time) and project. `source` is
-- 'command' (the user's) or 'tool' (an agent's MCP call); `name` comes from a list in the code.
CREATE TABLE features (
    day     TEXT NOT NULL,
    project TEXT NOT NULL,
    source  TEXT NOT NULL,
    name    TEXT NOT NULL,
    count   INTEGER NOT NULL,
    PRIMARY KEY (day, project, source, name)
) WITHOUT ROWID;

-- What went wrong, kept for 30 days. `kind` is one of the code's `ProblemKind`s; the error's own
-- text is never here, since it can quote a chat. `agent` is NULL for a failed upgrade.
CREATE TABLE problems (
    id      INTEGER PRIMARY KEY,
    at_ms   INTEGER NOT NULL,
    project TEXT NOT NULL,
    agent   TEXT,
    kind    TEXT NOT NULL,
    code    INTEGER,
    signal  INTEGER
);
CREATE INDEX problems_at ON problems (at_ms);
