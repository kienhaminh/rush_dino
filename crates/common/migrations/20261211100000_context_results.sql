-- Additional delivery metadata; existing path-only Results remain explicitly unversioned.
CREATE TABLE context_result_receipts (
    result_id TEXT PRIMARY KEY REFERENCES space_results(id) ON DELETE CASCADE,
    operation_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    run_id TEXT,
    manifest_json TEXT NOT NULL,
    sources_json TEXT NOT NULL,
    knowledge_reads_json TEXT NOT NULL,
    skill_reads_json TEXT NOT NULL,
    UNIQUE(operation_id)
);
