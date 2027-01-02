-- Helpers (ADR 0038, ADR 0040, milestone 6): an area made for one job, closed after it. It may run
-- on another program than Claude Code.
ALTER TABLE areas ADD COLUMN helper INTEGER NOT NULL DEFAULT 0;
ALTER TABLE jobs ADD COLUMN driver TEXT NOT NULL DEFAULT 'claude';

-- Effort leads are gone. The open ones are closed, with their subagents and what they asked.
UPDATE inbox_items
   SET resolved_ms = CAST(strftime('%s', 'now') AS INTEGER) * 1000, answer = 'effort lead closed'
 WHERE resolved_ms IS NULL AND agent_id IN (
       SELECT id FROM agents WHERE kind = 'effort_lead'
        UNION SELECT id FROM agents
         WHERE parent_id IN (SELECT id FROM agents WHERE kind = 'effort_lead'));
UPDATE agents
   SET closed_ms = CAST(strftime('%s', 'now') AS INTEGER) * 1000
 WHERE closed_ms IS NULL AND (kind = 'effort_lead'
       OR parent_id IN (SELECT id FROM agents WHERE kind = 'effort_lead'));
