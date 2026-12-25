-- What the user's Claude and Gemini limits go to (docs/plan/logging-and-usage.md). Numbers and
-- names only: never message text, error text or an email address.

-- One row per model used in a finished turn. Input excludes the cached tokens. `cost_usd` is
-- NULL when the driver gives no price (agy). `account` is a profile name or `default`.
CREATE TABLE turns (
    id                    INTEGER PRIMARY KEY,
    at_ms                 INTEGER NOT NULL,
    project               TEXT NOT NULL,
    agent                 TEXT NOT NULL,
    role                  TEXT NOT NULL,
    driver                TEXT NOT NULL,
    model                 TEXT NOT NULL,
    account               TEXT NOT NULL,
    input_tokens          INTEGER NOT NULL,
    output_tokens         INTEGER NOT NULL,
    cache_read_tokens     INTEGER NOT NULL,
    cache_creation_tokens INTEGER NOT NULL,
    cost_usd              REAL,
    ended                 TEXT NOT NULL CHECK (ended IN ('ok', 'interrupted', 'error'))
);
CREATE INDEX turns_at ON turns (at_ms);

-- One row per change of a limit by a whole percent, or of its reset time.
CREATE TABLE limits (
    id           INTEGER PRIMARY KEY,
    at_ms        INTEGER NOT NULL,
    driver       TEXT NOT NULL,
    account      TEXT NOT NULL,
    name         TEXT NOT NULL,
    used_percent INTEGER NOT NULL,
    resets_at_ms INTEGER
);
CREATE INDEX limits_latest ON limits (driver, account, name, id);
