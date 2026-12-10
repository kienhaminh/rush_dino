-- Bind approved immutable Knowledge to a recipient and a runtime environment.
CREATE TABLE context_policy_bindings (
    id TEXT PRIMARY KEY, subject_kind TEXT NOT NULL CHECK(subject_kind IN ('team','bot','room')),
    subject_id TEXT NOT NULL, scope_kind TEXT NOT NULL
        CHECK(scope_kind IN ('all','space','conversation','channel','channel_group','connection','mission')),
    scope_id TEXT NOT NULL, topic TEXT NOT NULL, locked INTEGER NOT NULL CHECK(locked IN (0,1)),
    space_id TEXT NOT NULL, path TEXT NOT NULL, revision TEXT NOT NULL,
    activated_by TEXT NOT NULL, revoked_at TEXT,
    FOREIGN KEY(space_id,path,revision) REFERENCES knowledge_revisions(space_id,path,revision)
);
CREATE INDEX context_policy_active ON context_policy_bindings(scope_kind,scope_id) WHERE revoked_at IS NULL;
CREATE TABLE context_policy_turns (
    event_id TEXT NOT NULL PRIMARY KEY, bot_id TEXT NOT NULL, conversation_id TEXT NOT NULL,
    mission_id TEXT, rendered TEXT NOT NULL DEFAULT ''
);
CREATE UNIQUE INDEX context_grants_live ON context_handoff_source_grants(source_id,recipient_agent,target_conversation) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX context_policy_same_active ON context_policy_bindings(subject_kind,subject_id,scope_kind,scope_id,topic,locked,space_id,path,revision) WHERE revoked_at IS NULL;

-- Provider account observed by the gateway before queuing this delivery.
CREATE TABLE context_channel_accounts (inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE, recipient TEXT NOT NULL, connection_id TEXT NOT NULL, PRIMARY KEY(inbound_id,recipient));
