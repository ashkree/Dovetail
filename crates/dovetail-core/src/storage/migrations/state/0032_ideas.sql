-- Ideas (ADR 0040, milestone 5): a chat that does not see the code, and the page it writes. The
-- page is a file; `words` started it; `sent` is what it said when the user sent it to the coordinator.
CREATE TABLE ideas (
    id         INTEGER PRIMARY KEY,
    title      TEXT NOT NULL,
    words      TEXT NOT NULL,
    file       TEXT NOT NULL,
    sent       TEXT,
    sent_ms    INTEGER,
    created_ms INTEGER NOT NULL,
    closed_ms  INTEGER
);
