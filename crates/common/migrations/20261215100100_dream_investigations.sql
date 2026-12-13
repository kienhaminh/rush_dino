-- One row per independent workload and detector fingerprint. No transcript copies.
CREATE INDEX dream_tasks_cohort ON dream_tasks(agent_id,model,cohort,started_at);
CREATE INDEX dream_signals_lookup ON dream_task_signals(detector,signature,task_id);

CREATE TABLE dream_issues (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    detector TEXT NOT NULL,
    signature TEXT NOT NULL,
    model TEXT NOT NULL,
    cohort TEXT NOT NULL,
    priority INTEGER NOT NULL CHECK(priority BETWEEN 0 AND 3),
    status TEXT NOT NULL CHECK(status IN
        ('queued','reopened','investigated','watching','engineering','dismissed','measuring','improved')),
    tasks INTEGER NOT NULL,
    occurrences INTEGER NOT NULL,
    finding TEXT,
    action TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    applied_at TEXT,
    reviewed_at TEXT,
    last_dream TEXT REFERENCES dream_runs(id),
    change_id TEXT REFERENCES dream_changes(id),
    reviewed_tasks INTEGER NOT NULL DEFAULT 0,
    steps_json TEXT NOT NULL DEFAULT '[]',
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TEXT,
    UNIQUE(agent_id,detector,signature,model,cohort)
);
CREATE INDEX dream_issues_queue ON dream_issues(status,priority,updated_at);
CREATE TABLE dream_reviews (
    issue_id TEXT NOT NULL REFERENCES dream_issues(id) ON DELETE CASCADE,
    dream_id TEXT NOT NULL REFERENCES dream_runs(id),
    verdict TEXT NOT NULL CHECK(verdict IN ('guidance','engineering','watching','dismissed','deferred')),
    created_at TEXT NOT NULL,
    steps_json TEXT NOT NULL DEFAULT '[]',
    evidence_json TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY(issue_id,dream_id)
);
-- One priority batch owns an observation. The ordinary checkpoint must not propose it twice.
CREATE TABLE dream_priority_sources (
    observation_id TEXT PRIMARY KEY REFERENCES observations(id) ON DELETE CASCADE,
    issue_id TEXT NOT NULL REFERENCES dream_issues(id) ON DELETE CASCADE
);
CREATE INDEX dream_sources_by_issue ON dream_priority_sources(issue_id);

-- Each affected trace has a single pending ticket. New activity moves it past the
-- collector's high-water mark, including completions racing a snapshot or late feedback.
CREATE TABLE dream_task_refresh (
    ticket INTEGER PRIMARY KEY AUTOINCREMENT,
    trace_id TEXT NOT NULL UNIQUE
);
INSERT OR IGNORE INTO dream_task_refresh(trace_id)
    SELECT trace_id FROM trace_spans WHERE kind='request' AND parent_span_id IS NULL
      AND agent_id IS NOT NULL AND ended_at IS NOT NULL AND julianday(ended_at)>=julianday('now','-30 days');
CREATE TRIGGER dream_request_finished AFTER UPDATE OF ended_at ON trace_spans
WHEN NEW.kind='request' AND NEW.parent_span_id IS NULL AND NEW.agent_id IS NOT NULL
 AND NEW.ended_at IS NOT NULL AND OLD.ended_at IS NULL
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
CREATE TRIGGER dream_request_recorded AFTER INSERT ON trace_spans
WHEN NEW.kind='request' AND NEW.parent_span_id IS NULL AND NEW.agent_id IS NOT NULL
 AND NEW.ended_at IS NOT NULL
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
CREATE TRIGGER dream_run_settled AFTER UPDATE OF state ON runtime_runs
WHEN NEW.trace_id IS NOT NULL AND OLD.state<>NEW.state AND NEW.state IN ('completed','failed','aborted')
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
-- A request may finish before the writer links its messages.
CREATE TRIGGER dream_message_linked AFTER INSERT ON trace_message_links
WHEN EXISTS(SELECT 1 FROM trace_spans s WHERE s.trace_id=NEW.trace_id AND s.kind='request'
    AND s.parent_span_id IS NULL AND s.agent_id IS NOT NULL AND s.ended_at IS NOT NULL)
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
CREATE TRIGGER dream_late_observation AFTER INSERT ON observations
WHEN NEW.provenance IN ('user','system') AND json_valid(NEW.evidence_json)
BEGIN
    INSERT INTO dream_task_refresh(trace_id)
        SELECT trace_id FROM trace_message_links WHERE message_id=json_extract(NEW.evidence_json,'$.messageId')
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
CREATE TRIGGER dream_private_source AFTER INSERT ON private_instruction_sources
BEGIN
    INSERT INTO dream_task_refresh(trace_id)
        SELECT trace_id FROM trace_message_links WHERE message_id IN (NEW.message_id,'inbox-user:'||NEW.message_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;
