-- Durable, action-bound automatic review evidence and outcomes (ADR 0087).
CREATE TABLE shell_reviews (
    id TEXT PRIMARY KEY,
    run_id TEXT,
    agent_id TEXT NOT NULL,
    tool_call_id TEXT,
    trace_id TEXT,
    parent_span_id TEXT,
    provider TEXT NOT NULL,
    requested_model TEXT NOT NULL,
    evidence_json TEXT NOT NULL CHECK (json_valid(evidence_json)),
    status TEXT NOT NULL CHECK (status IN ('pending', 'completed', 'failed', 'interrupted')),
    assessment_json TEXT CHECK (assessment_json IS NULL OR json_valid(assessment_json)),
    failure TEXT,
    created_at TEXT NOT NULL,
    completed_at TEXT,
    CHECK ((status = 'completed' AND assessment_json IS NOT NULL AND failure IS NULL)
        OR (status <> 'completed' AND assessment_json IS NULL))
);
CREATE INDEX shell_reviews_run ON shell_reviews(run_id, created_at);
