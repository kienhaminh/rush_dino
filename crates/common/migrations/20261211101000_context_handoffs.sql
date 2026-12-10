-- Silent handoffs do not enqueue work. The operation receipt and revision commit together.
CREATE TABLE context_handoffs (
 id TEXT PRIMARY KEY, recipient TEXT NOT NULL, scope_kind TEXT NOT NULL,
 scope_id TEXT NOT NULL, head_revision TEXT NOT NULL
);
CREATE TABLE context_handoff_revisions (
 id TEXT PRIMARY KEY, handoff_id TEXT NOT NULL REFERENCES context_handoffs(id),
 parent_revision TEXT, author TEXT NOT NULL, content TEXT NOT NULL,
 source_ids TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE context_handoff_operations (
 operation_id TEXT NOT NULL, author TEXT NOT NULL, payload TEXT NOT NULL,
 revision_id TEXT NOT NULL REFERENCES context_handoff_revisions(id),
 PRIMARY KEY (author, operation_id)
);
CREATE TABLE context_handoff_snapshots (
 event_id TEXT PRIMARY KEY, recipient TEXT NOT NULL, scope_chat TEXT, scope_mission TEXT
);
CREATE TABLE context_handoff_snapshot_revisions (
 event_id TEXT NOT NULL REFERENCES context_handoff_snapshots(event_id),
 revision_id TEXT NOT NULL REFERENCES context_handoff_revisions(id),
 PRIMARY KEY (event_id, revision_id)
);
CREATE TABLE context_handoff_source_grants (
 id TEXT PRIMARY KEY, source_id TEXT NOT NULL, recipient_agent TEXT NOT NULL,
 target_conversation TEXT NOT NULL, granted_by TEXT NOT NULL, revoked_at TEXT
);
CREATE INDEX context_handoff_grant_lookup ON context_handoff_source_grants(source_id, recipient_agent, target_conversation) WHERE revoked_at IS NULL;
-- Binds a tracked peer run to the durable inbox-event snapshot it is allowed to inspect.
CREATE TABLE context_handoff_run_events (
 run_id TEXT PRIMARY KEY, event_id TEXT NOT NULL REFERENCES context_handoff_snapshots(event_id)
);
