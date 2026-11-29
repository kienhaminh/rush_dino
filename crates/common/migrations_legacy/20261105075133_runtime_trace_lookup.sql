-- Index runtime/trace identity for lifecycle projection without scanning run history.
-- ADR 0087: durable run state settles orphaned approval-recovery request roots.
CREATE INDEX idx_runtime_runs_trace_id ON runtime_runs(trace_id) WHERE trace_id IS NOT NULL;
