-- Published deliveries can outlive the process writing their chat reply.
CREATE INDEX context_receipts_run ON context_result_receipts(run_id);
CREATE TABLE context_result_recoveries (
    run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    PRIMARY KEY (run_id,conversation_id)
);
