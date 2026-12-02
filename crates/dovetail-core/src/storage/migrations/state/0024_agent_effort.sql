-- Opt-in effort lead sessions (ADR 0035): bind an agent row to the effort it leads.
ALTER TABLE agents ADD COLUMN effort_id INTEGER REFERENCES efforts(id);
CREATE INDEX agents_by_effort ON agents(effort_id);
