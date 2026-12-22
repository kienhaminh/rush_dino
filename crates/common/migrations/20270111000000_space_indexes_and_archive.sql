-- Secondary indexes for Space catalog sync, job polling, and mission lookups,
-- plus explicit archive/retry/parent/truncation columns.

ALTER TABLE space_files ADD COLUMN archived_at TEXT;
ALTER TABLE space_local_jobs ADD COLUMN parent_local_id TEXT;
ALTER TABLE space_local_jobs ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE space_local_catalogs ADD COLUMN truncated INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_space_local_jobs_claim
    ON space_local_jobs (space_id, state, created_at, id);

CREATE INDEX IF NOT EXISTS idx_space_local_jobs_local_state
    ON space_local_jobs (space_id, local_id, state);

CREATE INDEX IF NOT EXISTS idx_space_local_jobs_state_created
    ON space_local_jobs (state, created_at);

CREATE INDEX IF NOT EXISTS idx_space_local_entries_active_path
    ON space_local_entries (space_id, active, path);

CREATE INDEX IF NOT EXISTS idx_space_local_entries_kind_active_path
    ON space_local_entries (space_id, kind, active, path);

CREATE INDEX IF NOT EXISTS idx_space_local_entries_lower_path
    ON space_local_entries (space_id, lower(path));

CREATE INDEX IF NOT EXISTS idx_space_files_mission_id
    ON space_files (mission_id);

CREATE INDEX IF NOT EXISTS idx_space_files_lower_path
    ON space_files (space_id, lower(path));
