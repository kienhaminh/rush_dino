-- Only identifiers and revision hashes are retained, never the exposed content.
CREATE TABLE dream_exposures (
    trace_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('skill', 'guidance')),
    subject TEXT NOT NULL,
    version TEXT NOT NULL,
    PRIMARY KEY (trace_id, agent_id, kind, subject, version)
);
CREATE INDEX dream_exposures_subject ON dream_exposures(agent_id, kind, subject, version);
