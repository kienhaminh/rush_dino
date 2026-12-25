-- RushDino SQLite baseline schema.

-- Tables
CREATE TABLE "auto_pause" (
    item_kind TEXT NOT NULL CHECK (item_kind IN ('cron_job', 'agent')),
    item_id TEXT NOT NULL,
    consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    failing_run_ids TEXT NOT NULL DEFAULT '[]',
    paused_reason TEXT CHECK ( paused_reason IS NULL OR paused_reason IN ('auto_paused_failures', 'auto_paused_boundary') ),
    paused_at TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (item_kind, item_id)
);

CREATE TABLE board_grants (
    id TEXT PRIMARY KEY,
    delegate TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    board TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    scope TEXT NOT NULL CHECK (scope IN ('read', 'edit')),
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);

CREATE TABLE bot_experience_failures (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    retry_after TEXT NOT NULL,
    PRIMARY KEY (bot_id, request_id)
);

CREATE TABLE bot_experience_processed (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    processed_at TEXT NOT NULL,
    lesson TEXT COLLATE NOCASE,
    PRIMARY KEY (bot_id, request_id),
    FOREIGN KEY (bot_id, lesson) REFERENCES bot_personal_lessons(bot_id, lesson)
);

CREATE TABLE bot_experience_queue (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    source_kind TEXT NOT NULL,
    source_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY (source_kind, source_id, bot_id)
);

CREATE TABLE bot_heartbeat_state (
    bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    last_fingerprint TEXT,
    last_wake_at TEXT,
    last_outcome TEXT,
    consecutive_noops INTEGER NOT NULL DEFAULT 0,
    cooldown_until TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE "bot_messages" (
    id TEXT PRIMARY KEY,
    from_agent TEXT NOT NULL,
    to_agent TEXT NOT NULL,
    content TEXT NOT NULL,
    read INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'pending',
    reply_to_message_id TEXT,
    failure_reason TEXT,
    created_at TEXT NOT NULL,
    queue_key TEXT NOT NULL DEFAULT '',
    permission_policy TEXT NOT NULL DEFAULT 'standard' CHECK (permission_policy IN ('standard', 'auto_review', 'full_access')),
    permission_task TEXT,
    assignment_tier TEXT CHECK (assignment_tier IS NULL OR assignment_tier IN ('fast', 'balanced', 'deep')),
    assignment_profile_id TEXT CHECK (assignment_profile_id IS NULL OR length(assignment_profile_id) > 0),
    assignment_model TEXT CHECK (assignment_model IS NULL OR length(assignment_model) > 0),
    mission_id TEXT,
    root_chat_conversation_id TEXT,
    root_run_id TEXT,
    kind TEXT NOT NULL DEFAULT 'request',
    expected_proof TEXT,
    boundaries TEXT,
    artifact_refs_json TEXT,
    hop_count INTEGER NOT NULL DEFAULT 0,
    permission_verified INTEGER NOT NULL DEFAULT 0,
    loop_id TEXT,
    channel_card TEXT,
    outside_sources_json TEXT
, rich_content TEXT, not_before TEXT);

CREATE TABLE "bot_notes" (
    bot_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    text TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('operator', 'dreamer', 'import', 'undo', 'self')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, version)
);

CREATE TABLE bot_personal_lessons (
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    lesson TEXT NOT NULL COLLATE NOCASE,
    search_text TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, lesson)
);

CREATE TABLE bot_self_rules (
    bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE bot_service_identities (
    account_id TEXT NOT NULL,
    service_key TEXT NOT NULL,
    service_identity_id TEXT NOT NULL UNIQUE DEFAULT ( lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + abs(random() % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))) ),
    PRIMARY KEY (account_id, service_key),
    UNIQUE (account_id, service_key, service_identity_id)
);

CREATE TABLE bot_task_confirmations (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    review_token TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    confirmed_by TEXT,
    confirmed_at TEXT,
    CHECK ((confirmed_by IS NULL) = (confirmed_at IS NULL))
);

CREATE TABLE bot_task_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bot_id TEXT NOT NULL,
    mission_id TEXT,
    space_id TEXT,
    task TEXT NOT NULL,
    outcome TEXT NOT NULL,
    created_at TEXT NOT NULL,
    import_key TEXT UNIQUE
);

CREATE TABLE bot_task_notes (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    seen_at TEXT
, kind TEXT NOT NULL DEFAULT 'comment', reply_to_note_id TEXT, mentions_json TEXT);

CREATE TABLE bot_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'urgent')),
    assigned_agent TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT,
    expected_proof TEXT,
    labels_json TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL DEFAULT 'operator',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT,
    check_asked_at TEXT,
    origin_channel_id TEXT REFERENCES channels(id) ON DELETE SET NULL,
    parent_id TEXT REFERENCES bot_tasks(id) ON DELETE SET NULL,
    areas_json TEXT NOT NULL DEFAULT '[]'
, origin_group_id TEXT REFERENCES group_chats(id) ON DELETE SET NULL, status TEXT NOT NULL DEFAULT 'todo'
    CHECK (status IN ('todo', 'in_progress', 'needs_you', 'completed')), archived_at TEXT, keep INTEGER NOT NULL DEFAULT 0 CHECK (keep IN (0,1)));

CREATE TABLE bot_telegram_connections (
    agent_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    bot_username TEXT,
    bot_display_name TEXT,
    allowed_chat_id INTEGER,
    allowed_username TEXT,
    pairing_code TEXT,
    pairing_expires_at TEXT,
    last_update_id INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'disconnected' CHECK (state IN ('disconnected', 'pairing', 'connected', 'error')),
    last_error TEXT,
    last_connected_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE bots (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    system_prompt TEXT NOT NULL DEFAULT '',
    rules TEXT,
    icon TEXT,
    tools TEXT,
    skills TEXT,
    color TEXT,
    model TEXT,
    model_tier TEXT,
    inbox_enabled INTEGER NOT NULL DEFAULT 1,
    claim_tags TEXT,
    temperament TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    effort TEXT CHECK (effort IS NULL OR effort IN ('off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'adaptive')),
    profile_id TEXT,
    avatar_json TEXT,
    reports_to TEXT,
    autopull_paused INTEGER NOT NULL DEFAULT 0,
    autopull_streak INTEGER NOT NULL DEFAULT 0,
    slug TEXT NOT NULL DEFAULT '',
    is_main INTEGER NOT NULL DEFAULT 0 CHECK (is_main IN (0,1))
);

CREATE TABLE channel_delivery_choices (
    receipt_id TEXT PRIMARY KEY NOT NULL REFERENCES channel_message_turns(agent_message_id) ON DELETE CASCADE,
    next_bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
    reply_to_message_id TEXT
);

CREATE TABLE channel_memory_items (
    id TEXT PRIMARY KEY NOT NULL,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('about', 'decided', 'instruction', 'open', 'lesson')),
    text TEXT NOT NULL,
    -- The message an item came from; required for an instruction (the operator or staff).
    source_message_id TEXT REFERENCES channel_messages(id) ON DELETE SET NULL,
    written_by TEXT REFERENCES bots(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE channel_message_turns (
    inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    agent_message_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (inbound_id, bot_id)
);

CREATE TABLE channel_messages (
    id TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    platform_message_id TEXT,
    sender_user_id TEXT,
    sender_name TEXT,
    bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
    reply_to_platform_message_id TEXT,
    text TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('received', 'routed', 'held', 'pending', 'sending', 'sent', 'failed', 'skipped')),
    error TEXT,
    source_ref TEXT UNIQUE,
    agent_message_id TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER,
    per_account_turns INTEGER NOT NULL DEFAULT 0 CHECK (per_account_turns IN (0, 1)),
    discussion_root_id TEXT REFERENCES channel_messages(id) ON DELETE SET NULL,
    telegram_reply_to TEXT,
    next_bot_id TEXT REFERENCES bots(id) ON DELETE SET NULL,
    peer_wake_done INTEGER NOT NULL DEFAULT 0 CHECK (peer_wake_done IN (0,1)),
    indirect INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE channel_participants (
    platform TEXT NOT NULL CHECK (platform IN ('telegram')),
    platform_user_id TEXT NOT NULL,
    display_name TEXT NOT NULL DEFAULT '',
    username TEXT,
    role TEXT NOT NULL DEFAULT 'customer' CHECK (role IN ('staff', 'customer', 'blocked')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (platform, platform_user_id)
);

CREATE TABLE channel_seats (
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('lead', 'member', 'observer')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (channel_id, bot_id)
);

CREATE TABLE channel_turn_runs (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE
);

CREATE TABLE channels (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL CHECK (platform IN ('telegram')),
    external_chat_id TEXT NOT NULL,
    external_thread_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL CHECK (kind IN ('dm', 'group', 'topic')),
    title TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'active', 'paused', 'blocked')),
    notes TEXT NOT NULL DEFAULT '',
    conversation_id TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    headline TEXT NOT NULL DEFAULT '',
    memory_tidied_at TEXT, memory_message_rowid INTEGER NOT NULL DEFAULT 0,
    UNIQUE (platform, external_chat_id, external_thread_id)
);

CREATE TABLE claim_attribute_aliases (
    alias TEXT PRIMARY KEY,
    attribute TEXT NOT NULL REFERENCES claim_attributes(name) ON UPDATE CASCADE ON DELETE CASCADE
);

CREATE TABLE claim_attributes (
    name TEXT PRIMARY KEY,
    description TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE context_channel_accounts (
    inbound_id TEXT NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
    recipient TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    PRIMARY KEY(inbound_id,recipient)
);

CREATE TABLE context_policy_bindings (
    id TEXT PRIMARY KEY,
    subject_kind TEXT NOT NULL CHECK(subject_kind IN ('team','bot','room')),
    subject_id TEXT NOT NULL,
    scope_kind TEXT NOT NULL CHECK(scope_kind IN ('all','space','conversation','channel','channel_group','connection','mission')),
    scope_id TEXT NOT NULL,
    topic TEXT NOT NULL,
    locked INTEGER NOT NULL CHECK(locked IN (0,1)),
    space_id TEXT NOT NULL,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    activated_by TEXT NOT NULL,
    revoked_at TEXT,
    FOREIGN KEY(space_id,path,revision) REFERENCES policy_revisions(space_id,path,revision)
);

CREATE TABLE context_policy_turns (
    event_id TEXT NOT NULL PRIMARY KEY,
    bot_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    mission_id TEXT,
    rendered TEXT NOT NULL DEFAULT ''
);

CREATE TABLE "context_source_pieces" (
    source_id TEXT NOT NULL REFERENCES context_sources(id) ON DELETE CASCADE,
    offset INTEGER NOT NULL,
    bytes BLOB NOT NULL,
    PRIMARY KEY (source_id, offset)
);

CREATE TABLE "context_sources" (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    written INTEGER NOT NULL DEFAULT 0,
    ready INTEGER NOT NULL DEFAULT 0,
    generation INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE TABLE conversation_change_meta (
    id INTEGER PRIMARY KEY CHECK(id=1),
    head INTEGER NOT NULL DEFAULT 0,
    pruned_through INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE conversation_changes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL
);

CREATE TABLE conversation_feed_generations (
    conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
    generation TEXT NOT NULL DEFAULT (lower(hex(randomblob(16))))
);

CREATE TABLE conversations (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'user',
    owner_id TEXT NOT NULL DEFAULT 'local',
    source TEXT NOT NULL,
    archived_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    context_model TEXT,
    context_start_id TEXT,
    context_summary TEXT,
    background_kind TEXT,
    parent_id TEXT,
    context_compacted_at TEXT
);

CREATE TABLE deleted_task_counts (
    created_day TEXT PRIMARY KEY NOT NULL,
    completed INTEGER NOT NULL
);

CREATE TABLE derived_record_versions (
    record_id TEXT NOT NULL REFERENCES derived_records(id),
    version INTEGER NOT NULL,
    text TEXT NOT NULL,
    qualifiers_json TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    change_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (record_id, version)
);

CREATE TABLE "derived_records" (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('memory', 'guidance')),
    subject TEXT NOT NULL,
    attribute TEXT NOT NULL,
    claim_scope TEXT NOT NULL,
    polarity TEXT NOT NULL CHECK (polarity IN ('positive', 'negative')),
    conditions TEXT NOT NULL DEFAULT '',
    target TEXT,
    tier TEXT NOT NULL DEFAULT 'short_term' CHECK (tier IN ('short_term', 'long_term')),
    text TEXT NOT NULL,
    qualifiers_json TEXT NOT NULL DEFAULT '[]',
    evidence_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'active', 'rejected', 'dropped', 'superseded', 'retired', 'deleted')),
    version INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    issue TEXT,
    memory_scope TEXT NOT NULL DEFAULT 'general',
    team_delivery_eligible INTEGER NOT NULL DEFAULT 0 CHECK (team_delivery_eligible IN (0, 1))
);

CREATE TABLE document_reviews (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    requested_by TEXT NOT NULL,
    reviewer TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','changes_requested')),
    comment TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    FOREIGN KEY(space_id,path,revision) REFERENCES policy_revisions(space_id,path,revision)
);

CREATE TABLE dream_changes (
    id TEXT PRIMARY KEY,
    dream_id TEXT NOT NULL REFERENCES dream_runs(id),
    operation TEXT NOT NULL CHECK (operation IN ('add', 'merge', 'split', 'rephrase', 'retire', 'return', 'delete', 'flag_conflict', 'reclassify', 'attach', 'near_collision', 'mark_outdated', 'repair_link', 'move', 'pin_rephrase', 'pin_retire', 'pin_delete')),
    record_id TEXT REFERENCES derived_records(id),
    inputs_json TEXT NOT NULL DEFAULT '[]',
    base_version INTEGER,
    text TEXT,
    detail_json TEXT NOT NULL DEFAULT '{}',
    evidence_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL CHECK (status IN ('waiting', 'proposed', 'applied', 'approved', 'rejected', 'dropped', 'logged')),
    reason TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    gate TEXT CHECK (gate IN ('auto', 'approval')),
    gate_reason TEXT,
    undone_at TEXT,
    decided_by TEXT CHECK (decided_by IN ('operator', 'expiry')),
    pin_id TEXT REFERENCES pinned_instructions(id)
);

CREATE TABLE "dream_checkpoints" (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    message_rowid INTEGER NOT NULL DEFAULT 0,
    tool_rowid INTEGER NOT NULL DEFAULT 0,
    observation_sequence INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    measured_rowid INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE dream_exposures (
    trace_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('skill', 'guidance')),
    subject TEXT NOT NULL,
    version TEXT NOT NULL,
    PRIMARY KEY (trace_id, agent_id, kind, subject, version)
);

CREATE TABLE dream_issues (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    detector TEXT NOT NULL,
    signature TEXT NOT NULL,
    model TEXT NOT NULL,
    cohort TEXT NOT NULL,
    priority INTEGER NOT NULL CHECK(priority BETWEEN 0 AND 3),
    status TEXT NOT NULL CHECK(status IN ('queued','reopened','investigated','watching','engineering','dismissed','measuring','improved')),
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

CREATE TABLE dream_judge_retries (
    stage TEXT NOT NULL,
    item_key TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '{}',
    last_dream TEXT NOT NULL,
    PRIMARY KEY (stage, item_key)
);

CREATE TABLE dream_priority_sources (
    observation_id TEXT PRIMARY KEY REFERENCES observations(id) ON DELETE CASCADE,
    issue_id TEXT NOT NULL REFERENCES dream_issues(id) ON DELETE CASCADE
);

CREATE TABLE dream_proposal_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    proposal_id TEXT NOT NULL REFERENCES dream_proposals(id),
    dream_id TEXT,
    status TEXT NOT NULL,
    reason TEXT,
    created_at TEXT NOT NULL,
    data_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(data_json))
);

CREATE TABLE dream_proposal_usage (
    span_id TEXT PRIMARY KEY,
    proposal_id TEXT NOT NULL,
    stage TEXT,
    model TEXT,
    tokens INTEGER,
    cost_micro_usd INTEGER,
    trace_id TEXT NOT NULL,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER
);

CREATE TABLE dream_proposals (
    id TEXT PRIMARY KEY,
    dream_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    subject TEXT NOT NULL,
    before_text TEXT,
    after_text TEXT,
    diff TEXT,
    evidence_json TEXT NOT NULL CHECK(json_valid(evidence_json)),
    created_at TEXT NOT NULL,
    redacted INTEGER NOT NULL DEFAULT 0,
    automatic INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE dream_regression_cases (
    id TEXT PRIMARY KEY,
    record_id TEXT NOT NULL REFERENCES derived_records(id),
    change_id TEXT NOT NULL REFERENCES dream_changes(id),
    episode TEXT NOT NULL,
    applies INTEGER NOT NULL CHECK (applies IN (0, 1)),
    model TEXT NOT NULL,
    created_at TEXT NOT NULL,
    passed INTEGER NOT NULL DEFAULT 1 CHECK (passed IN (0, 1)),
    bot_id TEXT NOT NULL DEFAULT 'main'
);

CREATE TABLE dream_reviews (
    issue_id TEXT NOT NULL REFERENCES dream_issues(id) ON DELETE CASCADE,
    dream_id TEXT NOT NULL REFERENCES dream_runs(id),
    verdict TEXT NOT NULL CHECK(verdict IN ('guidance','engineering','watching','dismissed','deferred')),
    created_at TEXT NOT NULL,
    steps_json TEXT NOT NULL DEFAULT '[]',
    evidence_json TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY(issue_id,dream_id)
);

CREATE TABLE dream_runs (
    id TEXT PRIMARY KEY,
    trigger TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    status TEXT NOT NULL CHECK (status IN ( 'running', 'completed', 'skipped', 'stopped', 'deferred', 'failed', 'interrupted' )),
    detail TEXT,
    observations INTEGER NOT NULL DEFAULT 0,
    operations INTEGER NOT NULL DEFAULT 0,
    tokens INTEGER NOT NULL DEFAULT 0,
    trace_id TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    approvals INTEGER NOT NULL DEFAULT 0,
    notified_at TEXT
);

CREATE TABLE dream_task_refresh (
    ticket INTEGER PRIMARY KEY AUTOINCREMENT,
    trace_id TEXT NOT NULL UNIQUE
);

CREATE TABLE dream_task_signals (
    task_id TEXT NOT NULL REFERENCES dream_tasks(task_id) ON DELETE CASCADE,
    detector TEXT NOT NULL,
    signature TEXT NOT NULL,
    occurrences INTEGER NOT NULL,
    PRIMARY KEY(task_id, detector, signature)
);

CREATE TABLE dream_tasks (
    task_id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    status TEXT NOT NULL,
    duration_ms INTEGER,
    total_tokens INTEGER,
    cost_micro_usd INTEGER,
    model TEXT NOT NULL DEFAULT '',
    cohort TEXT NOT NULL DEFAULT '',
    trace_ids TEXT NOT NULL,
    feedback TEXT NOT NULL DEFAULT 'unknown',
    observation_ids TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE egress_hosts (
    bot_id TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    verdict TEXT NOT NULL CHECK (verdict IN ('known', 'new', 'denylisted', 'private')),
    connections INTEGER NOT NULL DEFAULT 0,
    first_at TEXT NOT NULL,
    last_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, host, port)
);

CREATE TABLE file_read_state (
    session_key TEXT NOT NULL,
    path TEXT NOT NULL,
    hash BLOB NOT NULL,
    modified_secs INTEGER,
    modified_nanos INTEGER,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (session_key, path)
);

CREATE TABLE fresh_install_bootstrap (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    state TEXT NOT NULL CHECK (state IN ('pending', 'completed')),
    turns_used INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE group_absences (
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, bot_id)
);

CREATE TABLE group_chats (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    lead TEXT NOT NULL,
    space_id TEXT REFERENCES spaces(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
, kind TEXT NOT NULL DEFAULT 'group'
    CHECK (kind IN ('group', 'file')));

CREATE TABLE group_members (
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    PRIMARY KEY (group_id, bot_id)
);

CREATE TABLE group_messages (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    parent_id TEXT REFERENCES group_messages(id),
    root_operator_id TEXT,
    request_id TEXT,
    silent INTEGER NOT NULL DEFAULT 0 CHECK (silent IN (0,1)),
    wake_message_id TEXT UNIQUE,
    created_at TEXT NOT NULL,
    UNIQUE (group_id, seq),
    UNIQUE (group_id, author, request_id)
);

CREATE TABLE group_wakes (
    message_id TEXT PRIMARY KEY REFERENCES bot_messages(id) ON DELETE CASCADE,
    group_id TEXT NOT NULL REFERENCES group_chats(id) ON DELETE CASCADE,
    group_message_id TEXT NOT NULL REFERENCES group_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    root_operator_id TEXT NOT NULL,
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0,1)),
    created_at TEXT NOT NULL
);

CREATE TABLE heartbeat_settings (
    id INTEGER PRIMARY KEY CHECK(id=1),
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1))
, self_heal_enabled INTEGER NOT NULL DEFAULT 1
        CHECK (self_heal_enabled IN (0, 1)), reconcile_interval_secs INTEGER NOT NULL DEFAULT 300
        CHECK (reconcile_interval_secs >= 60 AND reconcile_interval_secs <= 86400));

CREATE TABLE kg_edges (
    src                 TEXT NOT NULL REFERENCES kg_nodes(id) ON DELETE CASCADE,
    dst                 TEXT NOT NULL REFERENCES kg_nodes(id) ON DELETE CASCADE,
    rel                 TEXT NOT NULL,
    edge_class          TEXT NOT NULL CHECK (edge_class IN ('causal', 'structural', 'anchor')),
    weight              REAL NOT NULL,
    provenance          TEXT NOT NULL CHECK (provenance IN ('runtime', 'db_fk', 'extractor', 'dreaming')),
    active              INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    created_at          TEXT NOT NULL,
    deactivated_at      TEXT,
    deactivation_reason TEXT,
    PRIMARY KEY (src, dst, rel)
);

CREATE TABLE kg_map_snapshots (
    event_key      TEXT NOT NULL,
    bot_id         TEXT NOT NULL,
    algo_version   TEXT NOT NULL,
    rendered_text  TEXT NOT NULL,
    manifest_json  TEXT NOT NULL CHECK (json_valid(manifest_json)),
    token_estimate INTEGER NOT NULL,
    build_us       INTEGER NOT NULL,
    created_at     TEXT NOT NULL,
    PRIMARY KEY (event_key, bot_id)
);

CREATE TABLE kg_map_telemetry (
    id             TEXT PRIMARY KEY,
    event_key      TEXT NOT NULL,
    bot_id         TEXT NOT NULL,
    signal_kind    TEXT NOT NULL CHECK (signal_kind IN ('map_hit', 'map_miss', 'inspect', 'expand', 'find')),
    node_id        TEXT,
    was_in_graph   INTEGER CHECK (was_in_graph IN (0, 1)),
    shortest_hops  INTEGER,
    ppr_score      REAL,
    cut_reason     TEXT,
    created_at     TEXT NOT NULL
);

CREATE TABLE kg_meta (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE kg_nodes (
    id               TEXT PRIMARY KEY,
    kind             TEXT NOT NULL CHECK (kind IN (
                         'task', 'msg', 'gmsg', 'note', 'wait',
                         'review', 'mem', 'obs', 'handoff', 'bot', 'anchor'
                     )),
    layer            TEXT NOT NULL CHECK (layer IN ('operational', 'memory', 'entity')),
    summary          TEXT NOT NULL,
    status           TEXT,
    owner_bot        TEXT,
    scope_kind       TEXT NOT NULL CHECK (scope_kind IN (
                         'global', 'team', 'bot', 'group', 'channel', 'space', 'outside_safe'
                     )),
    scope_id         TEXT NOT NULL DEFAULT '',
    mission_id       TEXT,
    degree           INTEGER NOT NULL DEFAULT 0,
    non_transmissive INTEGER NOT NULL DEFAULT 0 CHECK (non_transmissive IN (0, 1)),
    event_at         TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

CREATE TABLE mcp_tool_pins (
    server TEXT NOT NULL,
    tool TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    pinned_at TEXT NOT NULL,
    changed_at TEXT,
    PRIMARY KEY (server, tool)
);

CREATE TABLE memory_file_import (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    imported_at TEXT NOT NULL
);

CREATE TABLE messages (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    tool_calls TEXT,
    rich_content TEXT,
    thinking TEXT,
    created_at TEXT NOT NULL,
    rich_content_encoding TEXT NOT NULL DEFAULT 'json' CHECK (rich_content_encoding IN ('json', 'plain_text', 'markdown', 'blocks')),
    anthropic_content TEXT
);

CREATE TABLE observations (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    source_id TEXT NOT NULL UNIQUE,
    provenance TEXT NOT NULL CHECK (provenance IN ('user', 'system', 'agent', 'third_party')),
    kind TEXT NOT NULL CHECK (kind IN ('feedback', 'correction', 'trace', 'agent_note', 'question_answer', 'rejection')),
    signal TEXT,
    content TEXT NOT NULL,
    evidence_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    dream_id TEXT REFERENCES dream_runs(id)
);

CREATE TABLE operator (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    operator_id TEXT NOT NULL UNIQUE
);

CREATE TABLE operator_connect_codes (
    token_hash TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('cli', 'desktop', 'setup')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    used_at INTEGER,
    device_id TEXT REFERENCES operator_devices(id)
);

CREATE TABLE operator_devices (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    public_key TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER,
    revoked_at INTEGER
);

CREATE TABLE operator_run_sources (
    run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    content TEXT NOT NULL
);

CREATE TABLE peer_assignment_receipts (
    request_id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    message TEXT NOT NULL,
    assignment_id TEXT NOT NULL,
    agent_name TEXT NOT NULL,
    conversation_id TEXT NOT NULL
);

CREATE TABLE peer_inbox_runs (
    message_id TEXT PRIMARY KEY REFERENCES bot_messages(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL
);

CREATE TABLE pinned_instructions (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT 'user',
    attribute TEXT NOT NULL REFERENCES claim_attributes(name) ON UPDATE CASCADE,
    source_message_id TEXT UNIQUE,
    conversation_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    superseded_by TEXT REFERENCES pinned_instructions(id) DEFERRABLE INITIALLY DEFERRED,
    removed_at TEXT,
    instructed_at TEXT,
    original_text TEXT,
    deleted_at TEXT,
    scope_owner TEXT NOT NULL DEFAULT '',
    operator_message_id TEXT,
    source_bot_id TEXT,
    scoped_dedupe_key TEXT
);

CREATE TABLE "policy_revisions" (
    space_id TEXT NOT NULL,
    path TEXT NOT NULL,
    revision TEXT NOT NULL,
    content TEXT NOT NULL,
    PRIMARY KEY (space_id, path, revision)
);

CREATE TABLE private_instruction_sources (
    message_id TEXT PRIMARY KEY NOT NULL
);

CREATE TABLE proactive_deliveries (
    id TEXT PRIMARY KEY,
    destination TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('routine', 'goal', 'follow_up')),
    source_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    body TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('delivered', 'deferred', 'suppressed_dedup', 'suppressed_rate')),
    deliver_after TEXT,
    created_at TEXT NOT NULL,
    delivered_at TEXT
);

CREATE TABLE process_launches (
    process_id TEXT PRIMARY KEY,
    boot_id TEXT NOT NULL,
    event_json TEXT NOT NULL,
    suppress_wake INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE process_wakes (
    process_id TEXT PRIMARY KEY,
    event_json TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'observed', 'delivered')),
    created_at TEXT NOT NULL
);

CREATE TABLE "routine_occurrences" (
    loop_id TEXT NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
    due_at TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY (loop_id, due_at)
);

CREATE TABLE "routine_runs" (
    id TEXT PRIMARY KEY,
    loop_id TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    message_id TEXT,
    status TEXT NOT NULL,
    summary TEXT,
    error TEXT,
    started_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE "routines" (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    name TEXT NOT NULL,
    prompt TEXT NOT NULL,
    interval_secs INTEGER,
    cron_expr TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    model_tier TEXT,
    next_run_at TEXT,
    last_run_at TEXT,
    last_message_id TEXT,
    last_status TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    timezone TEXT,
    quiet_if_empty INTEGER NOT NULL DEFAULT 0,
    origin_chat_id TEXT
, schedule_kind TEXT NOT NULL DEFAULT 'recurring'
    CHECK (schedule_kind IN ('recurring', 'once')), run_at TEXT, delivery_mode TEXT NOT NULL DEFAULT 'new_thread'
    CHECK (delivery_mode IN ('new_thread', 'same_thread')), skill_name TEXT, playbook_settings_json TEXT, parent_loop_id TEXT, rearm_count INTEGER NOT NULL DEFAULT 0, max_rearms INTEGER NOT NULL DEFAULT 0);

CREATE TABLE run_checkpoints (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL,
    bot_id TEXT NOT NULL,
    repo TEXT NOT NULL,
    commit_id TEXT NOT NULL,
    head TEXT,
    untracked_left_out INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    restored_at TEXT,
    undo_commit TEXT,
    UNIQUE (run_id, repo)
);

CREATE TABLE run_steering (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    UNIQUE(run_id, request_id)
);

CREATE TABLE runtime_logs (
    id TEXT PRIMARY KEY,
    level TEXT NOT NULL,
    target TEXT NOT NULL,
    message TEXT NOT NULL,
    fields TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE runtime_run_command_admissions (
    logical_owner TEXT NOT NULL,
    request_id TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    run_id TEXT,
    receipt_json TEXT CHECK (receipt_json IS NULL OR json_valid(receipt_json)),
    created_at TEXT NOT NULL,
    completed_at TEXT,
    PRIMARY KEY (logical_owner, request_id),
    CHECK ((run_id IS NULL AND receipt_json IS NULL AND completed_at IS NULL) OR (run_id IS NOT NULL AND receipt_json IS NOT NULL AND completed_at IS NOT NULL))
);

CREATE TABLE runtime_run_events (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    state TEXT,
    tool_name TEXT,
    message TEXT,
    policy_decision TEXT NOT NULL DEFAULT 'allow',
    approval_state TEXT NOT NULL DEFAULT 'not_required',
    sandbox_state TEXT NOT NULL DEFAULT 'unknown',
    effective_scope TEXT NOT NULL DEFAULT 'workspace',
    reason TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE runtime_runs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    state TEXT NOT NULL,
    session_id TEXT,
    conversation_id TEXT,
    title TEXT NOT NULL,
    input_text TEXT,
    output_text TEXT,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    fallback_profile_id TEXT,
    queue_position INTEGER,
    active_tool TEXT,
    policy_decision TEXT NOT NULL DEFAULT 'allow',
    approval_state TEXT NOT NULL DEFAULT 'not_required',
    sandbox_state TEXT NOT NULL DEFAULT 'unknown',
    effective_scope TEXT NOT NULL DEFAULT 'workspace',
    reason TEXT,
    error TEXT,
    abort_requested INTEGER NOT NULL DEFAULT 0,
    source TEXT,
    trace_id TEXT,
    created_at TEXT NOT NULL,
    started_at TEXT,
    completed_at TEXT,
    updated_at TEXT NOT NULL,
    parent_session_id TEXT,
    parent_run_id TEXT,
    selected_skills_json TEXT NOT NULL DEFAULT '[]',
    summary TEXT,
    review_reference_json TEXT,
    steering_closed INTEGER NOT NULL DEFAULT 0,
    plan_json TEXT
);

CREATE TABLE "sandbox_grants" (
    bot_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('path', 'host', 'connector')),
    value TEXT NOT NULL,
    granted_by TEXT NOT NULL CHECK (granted_by IN ('reviewer', 'operator', 'learned')),
    reason TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    PRIMARY KEY (bot_id, kind, value)
);

CREATE TABLE security_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    actor_kind TEXT NOT NULL CHECK (actor_kind IN ('operator', 'bot', 'system')),
    actor_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '{}',
    prev_hash TEXT NOT NULL,
    hash TEXT NOT NULL UNIQUE
);

CREATE TABLE security_watch_state (
    source TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE service_usage (
    id INTEGER PRIMARY KEY,
    service TEXT NOT NULL,
    operation TEXT NOT NULL,
    estimated_cost_usd REAL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE "space_bindings" (
    mission_id TEXT PRIMARY KEY NOT NULL,
    folder TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    retired_folder TEXT,
    retired_at TEXT,
    space_id TEXT
);

CREATE TABLE space_files (
    id TEXT PRIMARY KEY NOT NULL,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')), archived_at TEXT, group_id TEXT REFERENCES group_chats(id) ON DELETE SET NULL,
    UNIQUE (space_id, path)
);

CREATE TABLE space_local_catalogs (
    space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
    device_name TEXT NOT NULL,
    last_seen TEXT NOT NULL
, truncated INTEGER NOT NULL DEFAULT 0);

CREATE TABLE space_local_entries (
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    local_id TEXT NOT NULL,
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    size INTEGER,
    modified_at TEXT,
    active INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (space_id, local_id),
    UNIQUE (space_id, path)
);

CREATE TABLE space_local_grants (
    space_id TEXT PRIMARY KEY REFERENCES spaces(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL
);

CREATE TABLE space_local_jobs (
    id TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    operation_id TEXT NOT NULL,
    local_id TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    modified_at TEXT NOT NULL,
    grant_hash TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'waiting_for_device',
    lease_id TEXT,
    lease_until TEXT,
    result TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    expires_at TEXT NOT NULL DEFAULT (datetime('now', '+1 day')),
    kind TEXT NOT NULL DEFAULT 'check',
    actor TEXT NOT NULL DEFAULT '',
    conversation TEXT NOT NULL DEFAULT '', parent_local_id TEXT, attempts INTEGER NOT NULL DEFAULT 0, request TEXT NOT NULL DEFAULT '',
    UNIQUE(space_id, operation_id)
);

CREATE TABLE spaces (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    managed INTEGER NOT NULL DEFAULT 0 CHECK (managed IN (0, 1))
);

CREATE TABLE subscription_quota_cache (
    profile_id TEXT PRIMARY KEY,
    fingerprint TEXT NOT NULL,
    attempted_at INTEGER NOT NULL,
    observed_at TEXT,
    snapshot TEXT,
    last_error TEXT
);

CREATE TABLE task_evidence (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    summary TEXT,
    urls_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(urls_json)),
    merged_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(merged_json)),
    verification_pending INTEGER NOT NULL DEFAULT 0,
    checked TEXT,
    recorded_at TEXT NOT NULL
);

CREATE TABLE task_retention_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    archive_days INTEGER NOT NULL CHECK(archive_days > 0),
    trim_days INTEGER NOT NULL CHECK(trim_days > archive_days),
    delete_days INTEGER NOT NULL CHECK(delete_days > trim_days)
);

CREATE TABLE telegram_card_replies (
    assignment_id TEXT PRIMARY KEY REFERENCES bot_messages(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'claimed', 'sent', 'suppressed', 'abandoned'))
);

CREATE TABLE telegram_cards (
    id TEXT PRIMARY KEY NOT NULL,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    outbound_id TEXT UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
    message_id TEXT,
    prompt TEXT NOT NULL,
    markup TEXT NOT NULL,
    choices TEXT NOT NULL
);

CREATE TABLE telegram_inbound_messages (
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY (bot_id, account_id, chat_id, thread_id, message_id)
);

CREATE TABLE telegram_interactive_messages (
    bot_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    thread_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    receipt_id TEXT,
    PRIMARY KEY (bot_id, account_id, chat_id, thread_id, message_id)
);

CREATE TABLE telegram_message_media (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('url', 'file_id', 'upload')),
    reference TEXT NOT NULL,
    blob BLOB,
    caption TEXT NOT NULL
);

CREATE TABLE tool_invocations (
    id TEXT PRIMARY KEY,
    tool_call_id TEXT NOT NULL,
    trace_id TEXT,
    span_id TEXT,
    conversation_id TEXT,
    agent_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    selection_source TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('running', 'succeeded', 'failed', 'blocked')),
    failure_kind TEXT,
    failure_code TEXT,
    duration_ms INTEGER,
    repeat_count INTEGER NOT NULL DEFAULT 1,
    task_excerpt TEXT NOT NULL,
    arguments_excerpt TEXT NOT NULL,
    result_excerpt TEXT,
    judge_status TEXT NOT NULL CHECK(judge_status IN ( 'not_ready', 'pending', 'evaluated', 'unavailable', 'error', 'timeout', 'skipped' )),
    relevance REAL CHECK(relevance BETWEEN 0 AND 1),
    arguments_alignment REAL CHECK(arguments_alignment BETWEEN 0 AND 1),
    usefulness REAL CHECK(usefulness BETWEEN 0 AND 1),
    judge_model TEXT,
    rubric_version INTEGER,
    created_at TEXT NOT NULL,
    completed_at TEXT,
    judged_at TEXT
);

CREATE TABLE tool_logs (
    id TEXT PRIMARY KEY,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    arguments TEXT NOT NULL,
    result TEXT NOT NULL,
    is_error INTEGER NOT NULL,
    duration_ms INTEGER,
    success INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);

CREATE TABLE trace_bot_services (
    trace_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    service_key TEXT NOT NULL,
    service_identity_id TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (trace_id, service_identity_id),
    FOREIGN KEY (account_id, service_key, service_identity_id) REFERENCES bot_service_identities(account_id, service_key, service_identity_id)
);

CREATE TABLE "trace_daily_aggregates" (
    day TEXT NOT NULL,
    agent_id TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    span_count INTEGER NOT NULL,
    failure_count INTEGER NOT NULL,
    failures_by_class_json TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL,
    completion_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_tokens INTEGER NOT NULL,
    cost_micro_usd INTEGER NOT NULL,
    latency_p50_ms INTEGER,
    latency_p95_ms INTEGER,
    latency_p99_ms INTEGER,
    created_at TEXT NOT NULL,
    PRIMARY KEY (day, agent_id, model, kind)
);

CREATE TABLE trace_message_links (
    message_id TEXT PRIMARY KEY,
    trace_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE "trace_purpose_rollups" (
    day TEXT NOT NULL,
    agent_id TEXT NOT NULL DEFAULT '',
    provider TEXT NOT NULL DEFAULT '',
    model TEXT NOT NULL DEFAULT '',
    epoch_id TEXT NOT NULL DEFAULT '',
    conversation_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    purpose TEXT NOT NULL DEFAULT '',
    call_count INTEGER NOT NULL,
    turn_count INTEGER NOT NULL,
    failure_count INTEGER NOT NULL,
    failures_by_class_json TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL,
    completion_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_tokens INTEGER NOT NULL,
    cost_micro_usd INTEGER NOT NULL,
    latency_p50_ms INTEGER,
    latency_p95_ms INTEGER,
    latency_p99_ms INTEGER,
    prompt_breakdown_json TEXT NOT NULL,
    result_bytes INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    ttft_sum_ms INTEGER NOT NULL DEFAULT 0,
    ttft_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, agent_id, provider, model, epoch_id, conversation_id, kind, purpose)
);

CREATE TABLE trace_request_contexts (
    span_id TEXT PRIMARY KEY REFERENCES trace_spans(span_id) ON DELETE CASCADE,
    content_json TEXT NOT NULL CHECK(json_valid(content_json))
);

CREATE TABLE trace_spans (
    span_id TEXT PRIMARY KEY,
    trace_id TEXT NOT NULL,
    parent_span_id TEXT,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    status TEXT NOT NULL,
    conversation_id TEXT,
    agent_id TEXT,
    epoch_id TEXT,
    failure_class TEXT,
    attributes_json TEXT,
    retention_pin INTEGER NOT NULL DEFAULT 0,
    provider TEXT,
    model TEXT,
    auth_method TEXT,
    prompt_tokens INTEGER,
    completion_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    cost_micro_usd INTEGER,
    duration_ms INTEGER,
    input_excerpt TEXT,
    output_excerpt TEXT,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE update_maintenance (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    generation INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE usage_metrics (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    auth_method TEXT,
    prompt_tokens INTEGER NOT NULL,
    completion_tokens INTEGER NOT NULL,
    total_tokens INTEGER NOT NULL,
    ttft_ms INTEGER,
    total_ms INTEGER,
    created_at TEXT NOT NULL,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    context_tokens INTEGER
);

CREATE TABLE user_notifications (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    run_id TEXT,
    message_id TEXT UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('progress','outcome')),
    text TEXT NOT NULL,
    created_at TEXT NOT NULL,
    final_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    CHECK ((kind='progress' AND run_id IS NOT NULL AND message_id IS NULL) OR (kind='outcome' AND message_id IS NOT NULL))
);

-- Full-text search indexes
CREATE VIRTUAL TABLE derived_records_fts USING fts5(
  text,
  subject,
  attribute,
  content = 'derived_records',
  content_rowid = 'rowid',
  tokenize = 'porter unicode61 remove_diacritics 2'
);

CREATE VIRTUAL TABLE kg_nodes_fts USING fts5(
    id,
    summary,
    content = 'kg_nodes',
    content_rowid = 'rowid',
    tokenize = 'porter unicode61 remove_diacritics 2'
);

CREATE VIRTUAL TABLE messages_fts USING fts5(
  content,
  content = 'messages',
  content_rowid = 'rowid',
  tokenize = 'unicode61 remove_diacritics 2'
);

-- Indexes
CREATE INDEX board_grants_delegate ON board_grants(delegate, expires_at) WHERE revoked_at IS NULL;
CREATE INDEX idx_bot_experience_queue_receipt ON bot_experience_queue(bot_id, request_id);
CREATE INDEX idx_agent_messages_active_state
  ON "bot_messages"(state, created_at DESC)
  WHERE state IN ('pending', 'processing');
CREATE INDEX idx_agent_messages_attention
  ON "bot_messages"(kind, created_at DESC)
  WHERE kind IN ('blocker', 'question', 'review_request');
CREATE INDEX idx_agent_messages_created_id
  ON "bot_messages"(created_at DESC, id DESC);
CREATE INDEX idx_agent_messages_from_to_created
  ON "bot_messages"(from_agent, to_agent, created_at);
CREATE INDEX idx_agent_messages_mission
  ON "bot_messages"(mission_id, created_at ASC);
CREATE INDEX idx_agent_messages_pending
  ON "bot_messages"(queue_key, state, created_at DESC);
CREATE INDEX idx_agent_messages_reply_to
  ON "bot_messages"(reply_to_message_id, created_at ASC)
  WHERE reply_to_message_id IS NOT NULL;
CREATE INDEX idx_agent_messages_root_conv
  ON "bot_messages"(root_chat_conversation_id, created_at ASC)
  WHERE root_chat_conversation_id IS NOT NULL;
CREATE INDEX idx_agent_messages_state_created
  ON "bot_messages"(state, created_at DESC);
CREATE INDEX idx_agent_messages_to
  ON "bot_messages"(to_agent, read, created_at DESC);
CREATE INDEX bot_personal_lessons_recent ON bot_personal_lessons (bot_id, created_at DESC);
CREATE INDEX idx_bot_task_log_bot ON bot_task_log(bot_id, id);
CREATE INDEX idx_bot_task_notes_task ON bot_task_notes(task_id, created_at);
CREATE INDEX bot_tasks_group ON bot_tasks(origin_group_id) WHERE origin_group_id IS NOT NULL;
CREATE INDEX idx_bot_tasks_agent ON bot_tasks(assigned_agent, status);
CREATE INDEX idx_bot_tasks_message
    ON bot_tasks(last_message_id);
CREATE INDEX idx_bot_tasks_origin_channel
    ON bot_tasks(origin_channel_id, created_at)
    WHERE origin_channel_id IS NOT NULL;
CREATE INDEX idx_bot_tasks_pos_updated
  ON bot_tasks(position ASC, updated_at DESC);
CREATE INDEX idx_bot_tasks_status_pos ON bot_tasks(status, position ASC, updated_at DESC);
CREATE UNIQUE INDEX bots_primary ON bots(is_main) WHERE is_main=1;
CREATE UNIQUE INDEX bots_slug ON bots(slug COLLATE NOCASE);
CREATE INDEX idx_channel_memory_items_channel ON channel_memory_items(channel_id, created_at);
CREATE INDEX idx_channel_messages_agent_message
    ON channel_messages(agent_message_id) WHERE agent_message_id IS NOT NULL;
CREATE INDEX idx_channel_messages_by_channel_rowid ON channel_messages(channel_id);
CREATE INDEX idx_channel_messages_channel
    ON channel_messages(channel_id, created_at);
CREATE INDEX idx_channel_messages_peer_root ON channel_messages(discussion_root_id)
    WHERE discussion_root_id IS NOT NULL;
CREATE INDEX idx_channel_messages_peer_wake ON channel_messages(updated_at)
    WHERE direction='out' AND state='sent' AND next_bot_id IS NOT NULL AND peer_wake_done=0;
CREATE INDEX idx_channel_messages_pending
    ON channel_messages(state, next_attempt_at, created_at)
    WHERE state IN ('pending', 'sending');
CREATE UNIQUE INDEX idx_channel_messages_platform
    ON channel_messages(channel_id, direction, platform_message_id)
    WHERE platform_message_id IS NOT NULL;
CREATE INDEX idx_channel_messages_published_replies
    ON channel_messages(channel_id, reply_to_platform_message_id, bot_id)
    WHERE direction = 'out' AND state = 'sent';
CREATE INDEX idx_channel_messages_telegram_order ON channel_messages(channel_id,
    CASE WHEN platform_message_id <> '' AND platform_message_id NOT GLOB '*[^0-9]*'
         THEN CAST(platform_message_id AS INTEGER) END);
CREATE INDEX idx_channel_seats_bot ON channel_seats(bot_id);
CREATE UNIQUE INDEX idx_channel_seats_one_lead
    ON channel_seats(channel_id) WHERE role = 'lead';
CREATE INDEX idx_channel_turn_runs_inbound ON channel_turn_runs(inbound_id);
CREATE INDEX idx_channels_state_created
  ON channels(state, created_at DESC);
CREATE INDEX context_policy_active ON context_policy_bindings(scope_kind,scope_id) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX context_policy_same_active ON context_policy_bindings(subject_kind,subject_id,scope_kind,scope_id,topic,locked,space_id,path,revision) WHERE revoked_at IS NULL;
CREATE INDEX context_hub_unfinished ON "context_sources"(updated_at, size) WHERE ready = 0;
CREATE INDEX conversation_changes_conversation_seq ON conversation_changes(conversation_id,seq);
CREATE INDEX idx_conversations_created
  ON conversations(created_at);
CREATE INDEX idx_conversations_owner_kind_updated
  ON conversations(owner_id, kind, updated_at DESC);
CREATE INDEX idx_conversations_owner_source_updated
  ON conversations(owner_id, source, updated_at DESC);
CREATE INDEX idx_conversations_parent_id ON conversations(parent_id);
CREATE INDEX idx_derived_records_key ON derived_records(subject, attribute);
CREATE INDEX idx_derived_records_kind_status_target
  ON derived_records(kind, status, target);
CREATE INDEX idx_derived_records_memory_scope ON derived_records(memory_scope, kind, status);
CREATE INDEX document_reviews_path ON document_reviews(space_id,path,created_at);
CREATE INDEX idx_dream_changes_created ON dream_changes(created_at);
CREATE INDEX idx_dream_changes_record
  ON dream_changes(record_id);
CREATE INDEX idx_dream_changes_status_gate
  ON dream_changes(status, gate, gate_reason);
CREATE INDEX dream_exposures_subject ON dream_exposures(agent_id, kind, subject, version);
CREATE INDEX dream_issues_queue ON dream_issues(status,priority,updated_at);
CREATE INDEX dream_sources_by_issue ON dream_priority_sources(issue_id);
CREATE INDEX dream_proposal_timeline ON dream_proposal_events(proposal_id,id DESC);
CREATE INDEX dream_proposal_calls ON dream_proposal_usage(proposal_id);
CREATE INDEX dream_proposals_date ON dream_proposals(created_at DESC,id DESC);
CREATE INDEX idx_dream_regression_cases_record_created
  ON dream_regression_cases(record_id, created_at DESC);
CREATE UNIQUE INDEX idx_dream_runs_one_running ON dream_runs(status) WHERE status = 'running';
CREATE INDEX idx_dream_runs_started ON dream_runs(started_at DESC);
CREATE INDEX dream_signals_lookup ON dream_task_signals(detector,signature,task_id);
CREATE INDEX dream_tasks_cohort ON dream_tasks(agent_id,model,cohort,started_at);
CREATE INDEX idx_egress_hosts_last ON egress_hosts(last_at);
CREATE INDEX idx_file_read_state_updated ON file_read_state(updated_at);
CREATE INDEX group_wakes_post ON group_wakes(group_message_id);
CREATE INDEX group_wakes_root ON group_wakes(group_id, root_operator_id);
CREATE INDEX kg_edges_class ON kg_edges(edge_class) WHERE active = 1;
CREATE INDEX kg_edges_dst ON kg_edges(dst) WHERE active = 1;
CREATE INDEX kg_edges_src ON kg_edges(src) WHERE active = 1;
CREATE INDEX kg_map_snapshots_created ON kg_map_snapshots(created_at);
CREATE INDEX kg_map_telemetry_event ON kg_map_telemetry(event_key, bot_id);
CREATE INDEX kg_map_telemetry_signal ON kg_map_telemetry(signal_kind, created_at);
CREATE INDEX kg_nodes_kind_status ON kg_nodes(kind, status);
CREATE INDEX kg_nodes_mission ON kg_nodes(mission_id) WHERE mission_id IS NOT NULL;
CREATE INDEX kg_nodes_scope ON kg_nodes(scope_kind, scope_id);
CREATE INDEX idx_messages_conversation_created
  ON messages(conversation_id, created_at);
CREATE INDEX idx_messages_created
  ON messages(created_at);
CREATE INDEX idx_observations_dream ON observations(dream_id, sequence);
CREATE INDEX idx_observations_kind_created
  ON observations(kind, created_at);
CREATE INDEX idx_personal_pin_source ON pinned_instructions(operator_message_id)
  WHERE scope_owner <> '' AND operator_message_id IS NOT NULL;
CREATE UNIQUE INDEX idx_pinned_instructions_active_key
  ON pinned_instructions(subject, attribute, scope_owner)
  WHERE superseded_by IS NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX idx_pinned_instructions_scoped_dedupe ON pinned_instructions(scoped_dedupe_key);
CREATE INDEX idx_proactive_deliveries_dedup
    ON proactive_deliveries(destination, source_id, content_hash, created_at);
CREATE INDEX idx_proactive_deliveries_deferred
    ON proactive_deliveries(state, deliver_after)
    WHERE state = 'deferred';
CREATE INDEX idx_proactive_deliveries_rate
    ON proactive_deliveries(destination, state, delivered_at);
CREATE INDEX process_wakes_pending ON process_wakes(state, created_at);
CREATE INDEX idx_agent_loop_runs_loop_started
    ON "routine_runs"(loop_id, started_at DESC);
CREATE INDEX idx_agent_loop_runs_message
  ON "routine_runs"(message_id);
CREATE INDEX idx_agent_loops_agent
  ON "routines"(agent_id, created_at DESC);
CREATE INDEX idx_agent_loops_due
  ON "routines"(enabled, next_run_at);
CREATE INDEX idx_agent_loops_kind_enabled
    ON "routines"(schedule_kind, enabled, next_run_at);
CREATE INDEX idx_agent_loops_last_status_updated
  ON "routines"(last_status, updated_at DESC);
CREATE INDEX idx_agent_loops_origin_kind
    ON "routines"(origin_chat_id, schedule_kind, enabled);
CREATE INDEX run_checkpoints_bot ON run_checkpoints (bot_id, created_at);
CREATE INDEX run_checkpoints_repo ON run_checkpoints (repo, created_at);
CREATE INDEX idx_runtime_logs_created_at ON runtime_logs(created_at DESC);
CREATE INDEX idx_runtime_run_events_run_created
  ON runtime_run_events(run_id, created_at DESC);
CREATE INDEX idx_runtime_runs_active
  ON runtime_runs(updated_at DESC)
  WHERE state NOT IN ('completed', 'failed', 'aborted');
CREATE INDEX idx_runtime_runs_completed
  ON runtime_runs(completed_at DESC, updated_at DESC)
  WHERE state IN ('completed', 'failed');
CREATE INDEX idx_runtime_runs_conversation_created
  ON runtime_runs(conversation_id, created_at DESC);
CREATE INDEX idx_runtime_runs_created ON runtime_runs(created_at DESC);
CREATE INDEX idx_runtime_runs_parent_run ON runtime_runs(parent_run_id);
CREATE INDEX idx_runtime_runs_parent_session ON runtime_runs(parent_session_id);
CREATE INDEX idx_runtime_runs_session_state
  ON runtime_runs(session_id, state, created_at DESC);
CREATE INDEX idx_runtime_runs_trace_id ON runtime_runs(trace_id) WHERE trace_id IS NOT NULL;
CREATE INDEX idx_runtime_runs_updated
  ON runtime_runs(updated_at DESC);
CREATE INDEX idx_security_log_kind ON security_log(kind, seq);
CREATE INDEX idx_service_usage_created_at ON service_usage(created_at);
CREATE INDEX idx_space_files_lower_path
    ON space_files (space_id, lower(path));
CREATE INDEX idx_space_files_mission_id
    ON space_files (mission_id);
CREATE INDEX space_files_conversation_idx ON space_files (conversation_id);
CREATE UNIQUE INDEX space_files_group ON space_files(group_id) WHERE group_id IS NOT NULL;
CREATE INDEX idx_space_local_entries_active_path
    ON space_local_entries (space_id, active, path);
CREATE INDEX idx_space_local_entries_kind_active_path
    ON space_local_entries (space_id, kind, active, path);
CREATE INDEX idx_space_local_entries_lower_path
    ON space_local_entries (space_id, lower(path));
CREATE INDEX idx_space_local_jobs_claim
    ON space_local_jobs (space_id, state, created_at, id);
CREATE INDEX idx_space_local_jobs_local_state
    ON space_local_jobs (space_id, local_id, state);
CREATE INDEX idx_space_local_jobs_state_created
    ON space_local_jobs (state, created_at);
CREATE INDEX telegram_card_replies_pending ON telegram_card_replies(bot_id, account_id, state);
CREATE INDEX idx_tool_invocations_call ON tool_invocations(tool_call_id);
CREATE INDEX idx_tool_invocations_conversation ON tool_invocations(conversation_id, created_at);
CREATE INDEX idx_tool_invocations_created ON tool_invocations(created_at);
CREATE INDEX idx_tool_invocations_created_status
  ON tool_invocations(created_at, status);
CREATE INDEX idx_tool_invocations_trace ON tool_invocations(trace_id);
CREATE INDEX idx_tool_logs_created
  ON tool_logs(created_at);
CREATE INDEX idx_trace_bot_services_created ON trace_bot_services(created_at);
CREATE INDEX idx_trace_bot_services_identity ON trace_bot_services(service_identity_id, trace_id);
CREATE INDEX idx_trace_bot_services_service ON trace_bot_services(service_key, trace_id);
CREATE INDEX idx_trace_message_links_conversation ON trace_message_links(conversation_id);
CREATE INDEX idx_trace_message_links_trace ON trace_message_links(trace_id);
CREATE INDEX idx_trace_spans_agent ON trace_spans(agent_id) WHERE agent_id IS NOT NULL;
CREATE INDEX idx_trace_spans_conversation_created ON trace_spans(conversation_id, created_at DESC);
CREATE INDEX idx_trace_spans_kind_started
  ON trace_spans(kind, started_at);
CREATE INDEX idx_trace_spans_roots ON trace_spans(trace_id) WHERE parent_span_id IS NULL;
CREATE INDEX idx_trace_spans_roots_created
  ON trace_spans(created_at DESC, span_id DESC)
  WHERE parent_span_id IS NULL;
CREATE INDEX idx_trace_spans_trace ON trace_spans(trace_id, started_at);
CREATE INDEX idx_usage_metrics_conversation_created
  ON usage_metrics(conversation_id, created_at DESC);
CREATE INDEX idx_usage_metrics_created
  ON usage_metrics(created_at);
CREATE INDEX conversation_progress_final ON user_notifications(conversation_id,final_message_id)
    WHERE kind='progress' AND final_message_id IS NOT NULL;
CREATE INDEX conversation_progress_order ON user_notifications(conversation_id,created_at)
    WHERE kind='progress';
CREATE INDEX user_notifications_conversation ON user_notifications(conversation_id, created_at);
CREATE INDEX user_notifications_run ON user_notifications(run_id, kind, created_at);

-- Views
CREATE VIEW bot_experience_signals AS
SELECT 'run' AS event_kind, r.id AS event_id, b.id AS bot_id, 'office' AS source_kind,
       r.id AS source_id, 'run:' || r.id AS request_id
FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id JOIN bots b ON b.is_main=1
WHERE r.kind='assistant' AND r.state='completed' AND r.source IS NULL AND r.parent_run_id IS NULL
  AND c.kind='user' AND c.source IN ('desktop','session','telegram_dm')
  AND r.input_text NOT LIKE '[Started by agent %' AND julianday(r.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'reply', a.id, b.id, 'private_inbox', q.id, 'inbox:' || q.id
FROM bot_messages a JOIN bot_messages q ON q.id=a.reply_to_message_id
JOIN bots b ON b.id=a.from_agent AND b.id=q.to_agent
WHERE a.kind='deliverable' AND a.to_agent='operator' AND q.from_agent='operator'
  AND q.kind='request' AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_inbox', q.id, 'inbox:' || q.id
FROM channel_messages o JOIN bot_messages a ON a.id=substr(o.source_ref,15)
JOIN bot_messages q ON q.id=a.reply_to_message_id JOIN bots b ON b.id=q.to_agent
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'agent_message:*'
  AND a.from_agent=b.id AND o.bot_id=b.id AND julianday(q.created_at)>=julianday(b.created_at)
UNION ALL
SELECT 'post', o.id, b.id, 'channel_run', n.run_id,
       COALESCE('inbox:' || t.agent_message_id, 'run:' || n.run_id)
FROM channel_messages o JOIN user_notifications n ON n.id=substr(o.source_ref,14)
JOIN channel_turn_runs tr ON tr.run_id=n.run_id JOIN bots b ON b.is_main=1
LEFT JOIN channel_message_turns t ON t.inbound_id=tr.inbound_id AND t.bot_id=b.id
WHERE o.direction='out' AND o.state='sent' AND o.source_ref GLOB 'notification:*'
  AND o.bot_id=b.id AND julianday(o.created_at)>=julianday(b.created_at);

CREATE VIEW bot_experience_unprocessed_signals AS
SELECT s.* FROM bot_experience_signals s
WHERE NOT EXISTS (SELECT 1 FROM bot_experience_processed p
                  WHERE p.bot_id=s.bot_id AND p.request_id=s.request_id);

CREATE VIEW current_channels AS
SELECT c.*
FROM channels c
WHERE c.platform <> 'telegram'
   OR c.kind NOT IN ('group', 'topic')
   OR EXISTS (SELECT 1 FROM channel_seats s WHERE s.channel_id = c.id);

CREATE VIEW dream_change_snapshots AS
SELECT c.id,c.dream_id,
    CASE WHEN c.operation LIKE 'pin_%' THEN 'pin'
         ELSE coalesce(r.kind,json_extract(c.detail_json,'$.kind'),'memory') END AS kind,
    coalesce(r.subject,json_extract(c.detail_json,'$.subject'),c.operation) AS subject,
    CASE WHEN c.operation LIKE 'pin_%' THEN NULL
         WHEN c.operation IN ('merge','split') THEN (
             SELECT group_concat(coalesce(original.text,
                    CASE WHEN current.version=i.value THEN current.text END),char(10)||char(10))
             FROM json_each(c.detail_json,'$.inputVersions') i
             JOIN derived_records current ON current.id=i.key
             LEFT JOIN derived_record_versions original
                 ON original.record_id=i.key AND original.version=i.value)
         WHEN c.operation='delete' THEN coalesce(v.text,c.text)
         ELSE coalesce(v.text,CASE WHEN r.version=c.base_version AND c.base_version>0 THEN r.text END)
         END AS before_text,
    CASE WHEN c.operation LIKE 'pin_%' OR c.operation IN ('delete','retire') THEN NULL
         WHEN c.operation='split' THEN (
             SELECT group_concat(coalesce(original.text,
                    CASE WHEN part.version=0 THEN part.text END),char(10)||char(10))
             FROM json_each(c.detail_json,'$.parts') i JOIN derived_records part ON part.id=i.value
             LEFT JOIN derived_record_versions original
                 ON original.record_id=part.id AND original.version=1 AND original.change_id=c.id)
         ELSE c.text END AS after_text,
    (SELECT json_group_array(DISTINCT e.value) FROM (
        SELECT value FROM json_each(c.evidence_json)
        UNION ALL SELECT value FROM json_each(v.evidence_json)
        UNION ALL SELECT value FROM json_each(r.evidence_json) WHERE r.version=c.base_version
        UNION ALL SELECT source.value FROM json_each(c.detail_json,'$.inputVersions') i
            JOIN derived_record_versions input ON input.record_id=i.key AND input.version=i.value
            JOIN json_each(input.evidence_json) source
    ) e) AS evidence_json,c.created_at,c.operation LIKE 'pin_%' AS redacted
FROM dream_changes c LEFT JOIN derived_records r ON r.id=c.record_id
LEFT JOIN derived_record_versions v ON v.record_id=c.record_id AND v.version=c.base_version;

CREATE VIEW operator_chat_dialogue AS
SELECT rowid AS position, conversation_id, role, content, created_at FROM messages
WHERE role IN ('user','assistant') AND (tool_calls IS NULL OR tool_calls IN ('','[]','null'))
  AND trim(content)<>'' AND content NOT LIKE '[Started by agent %';

CREATE VIEW shareable_observations AS
WITH private_messages(id) AS (
    SELECT message_id FROM private_instruction_sources
    UNION ALL
    SELECT 'inbox-user:' || message_id FROM private_instruction_sources
)
SELECT o.* FROM observations o
WHERE NOT EXISTS (SELECT 1 FROM private_messages)
   OR (
     COALESCE(json_extract(o.evidence_json, '$.userMessageId'), '') NOT IN private_messages
     AND COALESCE(json_extract(o.evidence_json, '$.messageId'), '') NOT IN private_messages
     AND (
       EXISTS (
         SELECT 1 FROM json_each(o.evidence_json, '$.derivedFrom')
         WHERE value = 'private-pin-context-redacted'
       )
       OR COALESCE((
         SELECT prior.id FROM messages reply JOIN messages prior
           ON prior.conversation_id = reply.conversation_id AND prior.rowid < reply.rowid
         WHERE reply.id = json_extract(o.evidence_json, '$.messageId') AND prior.role = 'user'
         ORDER BY prior.rowid DESC LIMIT 1
       ), '') NOT IN private_messages
     )
   );

CREATE VIEW telegram_group_dialogue AS
SELECT m.channel_id, m.rowid AS position,
       CASE WHEN m.platform_message_id <> '' AND m.platform_message_id NOT GLOB '*[^0-9]*'
            THEN CAST(m.platform_message_id AS INTEGER) END AS message_number,
       m.platform_message_id, m.reply_to_platform_message_id, m.telegram_reply_to,
       CASE m.direction WHEN 'in' THEN m.created_at ELSE m.updated_at END AS visible_at,
       m.direction,
       CASE m.direction WHEN 'in' THEN COALESCE(NULLIF(m.sender_name,''),m.sender_user_id,'Unknown')
            ELSE COALESCE(b.display_name,m.bot_id,'Unknown bot') END AS speaker,
       CASE m.direction WHEN 'in' THEN m.sender_user_id ELSE m.bot_id END AS speaker_id,
       m.text
FROM channel_messages m
JOIN channels c ON c.id=m.channel_id AND c.platform='telegram'
    AND c.kind IN ('group','topic') AND c.state='active'
LEFT JOIN bots b ON b.id=m.bot_id
WHERE m.error IS NULL AND m.platform_message_id IS NOT NULL
  AND ((m.direction='out' AND m.state='sent') OR
       (m.direction='in' AND m.state IN ('routed', 'skipped') AND NOT EXISTS (
           SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
             AND p.platform_user_id=m.sender_user_id AND p.role='blocked')));

CREATE VIEW tool_metrics_effective AS
SELECT tool_call_id AS message_id, tool_name,
       status IN ('failed', 'blocked') AS is_error,
       status = 'succeeded' AS success,
       duration_ms, created_at
FROM tool_invocations WHERE status != 'running'
UNION ALL
SELECT message_id, tool_name, is_error, success, duration_ms, created_at
FROM tool_logs old
WHERE NOT EXISTS (
  SELECT 1 FROM tool_invocations current WHERE current.tool_call_id = old.message_id AND current.status != 'running'
);

-- Initial data (before triggers to preserve the initial feed state).
INSERT INTO conversations (id, title, source, created_at, updated_at)
VALUES ('desktop', 'Desktop', 'desktop', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

INSERT INTO claim_attributes (name, description, created_at) VALUES
    ('response language', 'Which human language replies and messages are written in', '2026-10-18T13:00:00+00:00'),
    ('response length', 'How long or detailed replies are', '2026-10-18T13:00:00+00:00'),
    ('response tone', 'The tone or voice of replies', '2026-10-18T13:00:00+00:00'),
    ('response formatting', 'How replies are laid out: lists, headings, tables, code blocks', '2026-10-18T13:00:00+00:00'),
    ('commit message language', 'Which human language commit messages are written in', '2026-10-18T13:00:00+00:00'),
    ('commit message style', 'The format or convention of commit messages', '2026-10-18T13:00:00+00:00'),
    ('branch naming', 'How git branches are named', '2026-10-18T13:00:00+00:00'),
    ('code indentation', 'Whether code is indented with tabs or spaces, and how wide', '2026-10-18T13:00:00+00:00'),
    ('naming convention', 'How identifiers such as variables, functions and files are named', '2026-10-18T13:00:00+00:00'),
    ('code comments', 'Whether and how code is commented', '2026-10-18T13:00:00+00:00'),
    ('test framework', 'Which framework or runner tests use', '2026-10-18T13:00:00+00:00'),
    ('package manager', 'Which tool installs and manages dependencies', '2026-10-18T13:00:00+00:00'),
    ('date format', 'How dates and times are written', '2026-10-18T13:00:00+00:00');

INSERT INTO claim_attribute_aliases (alias, attribute) VALUES
    ('reply language', 'response language'),
    ('answer language', 'response language'),
    ('language of replies', 'response language'),
    ('verbosity', 'response length'),
    ('reply length', 'response length'),
    ('answer length', 'response length'),
    ('tone', 'response tone'),
    ('writing tone', 'response tone'),
    ('reply formatting', 'response formatting'),
    ('markdown style', 'response formatting'),
    ('commit language', 'commit message language'),
    ('commit format', 'commit message style'),
    ('commit convention', 'commit message style'),
    ('branch names', 'branch naming'),
    ('indentation', 'code indentation'),
    ('indent style', 'code indentation'),
    ('tabs or spaces', 'code indentation'),
    ('identifier naming', 'naming convention'),
    ('comment style', 'code comments'),
    ('testing framework', 'test framework'),
    ('test runner', 'test framework'),
    ('dependency manager', 'package manager'),
    ('date style', 'date format');

INSERT INTO conversation_change_meta (id, head, pruned_through) VALUES (1, 0, 0);
INSERT INTO conversation_feed_generations (conversation_id) VALUES ('desktop');
INSERT INTO dream_checkpoints (singleton, message_rowid, tool_rowid, observation_sequence, updated_at, measured_rowid)
VALUES (1, 0, 0, 0, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 0);

INSERT INTO bots (id, display_name, description, system_prompt, rules, icon, slug, is_main)
VALUES (
    lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
        substr(hex(randomblob(2)), 2) || '-' || substr('89ab', (abs(random() % 4) + 1), 1) ||
        substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))),
    'Dino', 'Primary workspace bot', 'You are Dino, a concise, capable local-first AI assistant.',
    'Coordinate with peer bots when specialist work helps. Keep replies direct, verified, and in the user''s language.',
    '🦕', 'main', 1
);

INSERT INTO heartbeat_settings (id, enabled) VALUES (1, 1);
INSERT INTO task_retention_policy (id, archive_days, trim_days, delete_days) VALUES (1, 7, 90, 180);
INSERT INTO kg_meta (id, version) VALUES (1, 0);

-- Triggers
CREATE TRIGGER bot_experience_consume AFTER INSERT ON bot_experience_processed BEGIN
    DELETE FROM bot_experience_queue WHERE bot_id=NEW.bot_id AND request_id=NEW.request_id;
END;

CREATE TRIGGER bot_experience_reply_insert AFTER INSERT ON bot_messages
WHEN NEW.kind='deliverable' AND NEW.to_agent='operator'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='reply' AND event_id=NEW.id;
END;

CREATE TRIGGER desktop_peer_history AFTER INSERT ON bot_messages
WHEN NEW.root_chat_conversation_id IS NULL AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> (SELECT id FROM bots WHERE is_main=1) AND NEW.to_agent <> 'operator'
     AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM bot_messages request
        WHERE request.id = NEW.reply_to_message_id AND request.from_agent = 'operator'
          AND request.to_agent = NEW.from_agent AND request.to_agent <> (SELECT id FROM bots WHERE is_main=1)
          AND request.to_agent <> 'operator' AND request.root_chat_conversation_id IS NULL
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
)
BEGIN
    INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
    VALUES ('desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            'user', 'local', 'desktop_peer', NEW.created_at, NEW.created_at);
    INSERT OR IGNORE INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('desktop-inbox:' || NEW.id,
            'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = MAX(updated_at, NEW.created_at)
    WHERE id = 'desktop-peer:' || CASE WHEN NEW.from_agent = 'operator' THEN NEW.to_agent ELSE NEW.from_agent END;
END;

CREATE TRIGGER telegram_dm_peer_history AFTER INSERT ON bot_messages
WHEN NEW.root_chat_conversation_id IS NOT NULL
 AND (
    (NEW.from_agent = 'operator' AND NEW.to_agent <> (SELECT id FROM bots WHERE is_main=1)
        AND NEW.kind = 'request' AND NEW.reply_to_message_id IS NULL)
    OR
    (NEW.to_agent = 'operator' AND NEW.kind = 'deliverable' AND EXISTS (
        SELECT 1 FROM bot_messages request
        WHERE request.id = NEW.reply_to_message_id
          AND request.from_agent = 'operator' AND request.to_agent = NEW.from_agent
          AND request.root_chat_conversation_id = NEW.root_chat_conversation_id
          AND request.kind = 'request' AND request.reply_to_message_id IS NULL
    ))
 )
 AND EXISTS (
    SELECT 1 FROM conversations WHERE id = NEW.root_chat_conversation_id AND source = 'telegram_dm'
 )
BEGIN
    INSERT INTO messages (id, conversation_id, role, content, created_at)
    VALUES ('telegram-inbox:' || NEW.id, NEW.root_chat_conversation_id,
            CASE WHEN NEW.from_agent = 'operator' THEN 'user' ELSE 'assistant' END,
            NEW.content, NEW.created_at);
    UPDATE conversations SET updated_at = NEW.created_at WHERE id = NEW.root_chat_conversation_id;
END;

CREATE TRIGGER task_operator_question AFTER INSERT ON bot_task_notes
WHEN NEW.kind='comment' AND NEW.author NOT IN ('operator','user','system')
    AND EXISTS (SELECT 1 FROM json_each(NEW.mentions_json) WHERE value='operator')
BEGIN
    UPDATE bot_tasks SET status='needs_you',updated_at=NEW.created_at
        WHERE id=NEW.task_id AND status IN ('todo','in_progress');
END;

CREATE TRIGGER task_operator_reply AFTER INSERT ON bot_task_notes
WHEN NEW.kind='comment' AND NEW.author IN ('operator','user')
BEGIN
    UPDATE bot_tasks SET status='in_progress',updated_at=NEW.created_at
        WHERE id=NEW.task_id AND status='needs_you';
END;

CREATE TRIGGER count_deleted_completion AFTER DELETE ON bot_tasks
WHEN OLD.status='completed'
BEGIN
    INSERT INTO deleted_task_counts(created_day,completed)
    VALUES (coalesce(date(OLD.created_at),''),1)
    ON CONFLICT(created_day) DO UPDATE SET completed=completed+1;
END;

CREATE TRIGGER task_confirmation_reset
AFTER UPDATE OF status, assigned_agent, title, description, expected_proof ON bot_tasks
WHEN NEW.status <> OLD.status OR NEW.assigned_agent IS NOT OLD.assigned_agent
  OR NEW.title <> OLD.title OR NEW.description <> OLD.description
  OR NEW.expected_proof IS NOT OLD.expected_proof
BEGIN
    DELETE FROM bot_task_confirmations WHERE task_id = NEW.id;
    INSERT INTO bot_task_confirmations(task_id)
        SELECT NEW.id WHERE NEW.status = 'completed' AND NEW.assigned_agent IS NOT NULL;
END;

CREATE TRIGGER task_unarchive AFTER UPDATE OF status ON bot_tasks
WHEN NEW.status <> 'completed' AND NEW.archived_at IS NOT NULL
BEGIN
    UPDATE bot_tasks SET archived_at=NULL WHERE id=NEW.id;
END;

CREATE TRIGGER telegram_card_reply_disconnect AFTER DELETE ON bot_telegram_connections
BEGIN
    UPDATE telegram_card_replies SET state='abandoned' WHERE bot_id=OLD.agent_id AND state='pending';
END;

CREATE TRIGGER telegram_card_reply_unpaired AFTER UPDATE OF allowed_chat_id, enabled ON bot_telegram_connections
WHEN NEW.enabled = 0 OR NEW.allowed_chat_id IS NOT OLD.allowed_chat_id
BEGIN
    UPDATE telegram_card_replies SET state='abandoned' WHERE bot_id=OLD.agent_id AND state='pending';
END;

CREATE TRIGGER bot_identity_fixed BEFORE UPDATE OF id,slug,is_main ON bots
WHEN OLD.id IS NOT NEW.id OR OLD.slug IS NOT NEW.slug OR OLD.is_main IS NOT NEW.is_main
BEGIN SELECT RAISE(ABORT, 'Bot identity is immutable'); END;

CREATE TRIGGER bot_identity_insert BEFORE INSERT ON bots
WHEN NEW.id IS NULL OR length(NEW.id) <> 36 OR
     NEW.id NOT GLOB '????????-????-????-????-????????????' OR
     length(replace(NEW.id,'-','')) <> 32 OR NEW.id GLOB '*[^a-f0-9-]*' OR
     trim(NEW.slug) = '' OR (lower(NEW.slug)='main') <> NEW.is_main
BEGIN SELECT RAISE(ABORT, 'Invalid bot UUID, slug or role'); END;

CREATE TRIGGER bot_primary_protected BEFORE DELETE ON bots WHEN OLD.is_main=1
BEGIN SELECT RAISE(ABORT, 'Cannot delete the primary bot'); END;

CREATE TRIGGER group_bot_deleted AFTER DELETE ON bots BEGIN
    UPDATE group_wakes SET cancelled=1 WHERE bot_id=OLD.id;
    UPDATE bot_messages SET state='failed', failure_reason='removed from group'
      WHERE state IN ('pending','processing') AND id IN
        (SELECT message_id FROM group_wakes WHERE bot_id=OLD.id);
    INSERT OR IGNORE INTO group_members(group_id,bot_id)
      SELECT id,(SELECT id FROM bots WHERE is_main=1) FROM group_chats
      WHERE lead=OLD.id AND EXISTS(SELECT 1 FROM bots WHERE is_main=1);
    UPDATE group_chats SET lead=(SELECT id FROM bots WHERE is_main=1),
      updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE lead=OLD.id;
    DELETE FROM group_members WHERE bot_id=OLD.id;
END;

CREATE TRIGGER bot_experience_post_insert AFTER INSERT ON channel_messages
WHEN NEW.direction='out' AND NEW.state='sent'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='post' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_post_update AFTER UPDATE OF state ON channel_messages
WHEN NEW.direction='out' AND NEW.state='sent'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='post' AND event_id=NEW.id;
END;

CREATE TRIGGER telegram_message_media_release_blob
AFTER UPDATE OF state ON channel_messages
WHEN NEW.state IN ('sent', 'failed')
BEGIN
    UPDATE telegram_message_media SET blob = NULL WHERE message_id = NEW.id;
END;

CREATE TRIGGER conversation_changes_bound AFTER INSERT ON conversation_changes BEGIN
    UPDATE conversation_change_meta SET head=NEW.seq,
        pruned_through=max(pruned_through,NEW.seq-65536) WHERE id=1;
    DELETE FROM conversation_changes WHERE seq <= (SELECT pruned_through FROM conversation_change_meta WHERE id=1);
END;

CREATE TRIGGER conversation_feed_create AFTER INSERT ON conversations BEGIN
    INSERT INTO conversation_feed_generations(conversation_id) VALUES(NEW.id);
END;

CREATE TRIGGER conversation_feed_update AFTER UPDATE ON conversations BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.id,'state','');
END;

CREATE TRIGGER derived_records_fts_delete AFTER DELETE ON derived_records BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
END;

CREATE TRIGGER derived_records_fts_insert AFTER INSERT ON derived_records BEGIN
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

CREATE TRIGGER derived_records_fts_update AFTER UPDATE OF text, subject, attribute, rowid ON derived_records
WHEN OLD.text IS NOT NEW.text OR OLD.subject IS NOT NEW.subject OR OLD.attribute IS NOT NEW.attribute OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

CREATE TRIGGER dream_archive_change AFTER INSERT ON dream_changes
WHEN NOT EXISTS(SELECT 1 FROM dream_proposals WHERE id=NEW.id)
BEGIN
    INSERT INTO dream_proposals(id,dream_id,kind,subject,before_text,after_text,evidence_json,created_at,redacted)
        SELECT * FROM dream_change_snapshots WHERE id=NEW.id;
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
        VALUES(NEW.id,NEW.dream_id,NEW.status,NEW.reason,NEW.created_at,
          json_object('operation',NEW.operation,'baseVersion',NEW.base_version,
                      'recordId',NEW.record_id,'inputs',json(NEW.inputs_json),
                      'detail',CASE WHEN NEW.pin_id IS NULL THEN json(NEW.detail_json) END));
END;

CREATE TRIGGER dream_archive_change_status AFTER UPDATE ON dream_changes
WHEN OLD.status<>NEW.status OR OLD.undone_at IS NOT NEW.undone_at
    OR OLD.gate_reason IS NOT NEW.gate_reason OR OLD.text IS NOT NEW.text
BEGIN
    INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
    VALUES(NEW.id,NEW.dream_id,
        CASE WHEN NEW.undone_at IS NOT NULL THEN 'rolled_back' ELSE NEW.status END,
        coalesce(NEW.reason,NEW.gate_reason),coalesce(NEW.undone_at,NEW.decided_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        json_object('gate',NEW.gate,'gateReason',NEW.gate_reason,
            'revision',CASE WHEN NEW.pin_id IS NULL AND OLD.text IS NOT NEW.text THEN NEW.text END));
END;

CREATE TRIGGER update_gate_dream_runs_insert
BEFORE INSERT ON dream_runs
WHEN NEW.status IN ('running')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_dream_runs_update
BEFORE UPDATE OF status ON dream_runs
WHEN NEW.status IN ('running') AND NOT (OLD.status IN ('running'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER kg_edges_meta_ad AFTER DELETE ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_edges_meta_ai AFTER INSERT ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_edges_meta_au AFTER UPDATE ON kg_edges BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_nodes_fts_ad AFTER DELETE ON kg_nodes BEGIN
    INSERT INTO kg_nodes_fts(kg_nodes_fts, rowid, id, summary)
        VALUES ('delete', OLD.rowid, OLD.id, OLD.summary);
END;

CREATE TRIGGER kg_nodes_fts_ai AFTER INSERT ON kg_nodes BEGIN
    INSERT INTO kg_nodes_fts(rowid, id, summary)
        VALUES (NEW.rowid, NEW.id, NEW.summary);
END;

CREATE TRIGGER kg_nodes_fts_au AFTER UPDATE OF id, summary, rowid ON kg_nodes
WHEN OLD.id IS NOT NEW.id OR OLD.summary IS NOT NEW.summary OR OLD.rowid IS NOT NEW.rowid
BEGIN
    INSERT INTO kg_nodes_fts(kg_nodes_fts, rowid, id, summary)
        VALUES ('delete', OLD.rowid, OLD.id, OLD.summary);
    INSERT INTO kg_nodes_fts(rowid, id, summary)
        VALUES (NEW.rowid, NEW.id, NEW.summary);
END;

CREATE TRIGGER kg_nodes_meta_ad AFTER DELETE ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_nodes_meta_ai AFTER INSERT ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER kg_nodes_meta_au AFTER UPDATE ON kg_nodes BEGIN
    INSERT INTO kg_meta (id, version) VALUES (1, 1)
        ON CONFLICT(id) DO UPDATE SET version = version + 1;
END;

CREATE TRIGGER conversation_feed_message_delete AFTER DELETE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
END;

CREATE TRIGGER conversation_feed_message_insert AFTER INSERT ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;

CREATE TRIGGER conversation_feed_message_update AFTER UPDATE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;

CREATE TRIGGER dream_checkpoints_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET message_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE message_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;

CREATE TRIGGER dream_retries_for_deleted_message AFTER DELETE ON messages
BEGIN
    DELETE FROM dream_judge_retries
     WHERE stage IN ('gather', 'measure') AND item_key = OLD.id;
END;

CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
    VALUES ('delete', OLD.rowid, OLD.content);
END;

CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, content) VALUES (NEW.rowid, NEW.content);
END;

CREATE TRIGGER messages_fts_update AFTER UPDATE OF content, rowid ON messages
WHEN OLD.content IS NOT NEW.content OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
    VALUES ('delete', OLD.rowid, OLD.content);
  INSERT INTO messages_fts(rowid, content) VALUES (NEW.rowid, NEW.content);
END;

CREATE TRIGGER dream_late_observation AFTER INSERT ON observations
WHEN NEW.provenance IN ('user','system') AND json_valid(NEW.evidence_json)
BEGIN
    INSERT INTO dream_task_refresh(trace_id)
        SELECT trace_id FROM trace_message_links WHERE message_id=json_extract(NEW.evidence_json,'$.messageId')
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;

CREATE TRIGGER observations_no_delete
BEFORE DELETE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;

CREATE TRIGGER observations_no_update
BEFORE UPDATE ON observations
BEGIN
  SELECT RAISE(ABORT, 'observations are append-only');
END;

CREATE TRIGGER private_instruction_source_insert AFTER INSERT ON pinned_instructions
WHEN NEW.scope_owner <> '' AND NEW.operator_message_id IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO private_instruction_sources(message_id)
    VALUES (CASE WHEN NEW.operator_message_id GLOB 'inbox-user:*'
                 THEN substr(NEW.operator_message_id, 12) ELSE NEW.operator_message_id END);
END;

CREATE TRIGGER private_instruction_source_update AFTER UPDATE OF scope_owner, operator_message_id ON pinned_instructions
WHEN NEW.scope_owner <> '' AND NEW.operator_message_id IS NOT NULL
BEGIN
    INSERT OR IGNORE INTO private_instruction_sources(message_id)
    VALUES (CASE WHEN NEW.operator_message_id GLOB 'inbox-user:*'
                 THEN substr(NEW.operator_message_id, 12) ELSE NEW.operator_message_id END);
END;

CREATE TRIGGER dream_private_source AFTER INSERT ON private_instruction_sources
BEGIN
    INSERT INTO dream_task_refresh(trace_id)
        SELECT trace_id FROM trace_message_links WHERE message_id IN (NEW.message_id,'inbox-user:'||NEW.message_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;

CREATE TRIGGER runtime_run_command_admission_immutable
BEFORE UPDATE ON runtime_run_command_admissions
WHEN OLD.receipt_json IS NOT NULL
    OR NEW.logical_owner != OLD.logical_owner
    OR NEW.request_id != OLD.request_id
    OR NEW.payload_digest != OLD.payload_digest
BEGIN
    SELECT RAISE(ABORT, 'run command admission is immutable');
END;

CREATE TRIGGER bot_experience_run_insert AFTER INSERT ON runtime_runs
WHEN NEW.kind='assistant' AND NEW.state='completed'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='run' AND event_id=NEW.id;
END;

CREATE TRIGGER bot_experience_run_update AFTER UPDATE OF state ON runtime_runs
WHEN NEW.kind='assistant' AND NEW.state='completed'
BEGIN
    INSERT OR IGNORE INTO bot_experience_queue (bot_id, source_kind, source_id, request_id)
    SELECT bot_id, source_kind, source_id, request_id FROM bot_experience_unprocessed_signals
    WHERE event_kind='run' AND event_id=NEW.id;
END;

CREATE TRIGGER conversation_feed_run_delete AFTER DELETE ON runtime_runs WHEN OLD.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'run',OLD.id);
END;

CREATE TRIGGER conversation_feed_run_insert AFTER INSERT ON runtime_runs WHEN NEW.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'run',NEW.id);
END;

CREATE TRIGGER conversation_feed_run_update AFTER UPDATE ON runtime_runs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'run',OLD.id WHERE OLD.conversation_id IS NOT NULL;
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'run',NEW.id WHERE NEW.conversation_id IS NOT NULL;
END;

CREATE TRIGGER dream_run_settled AFTER UPDATE OF state ON runtime_runs
WHEN NEW.trace_id IS NOT NULL AND OLD.state<>NEW.state AND NEW.state IN ('completed','failed','aborted')
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;

CREATE TRIGGER update_gate_runtime_runs_insert
BEFORE INSERT ON runtime_runs
WHEN NEW.state NOT IN ('completed','failed','aborted')
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER update_gate_runtime_runs_update
BEFORE UPDATE OF state ON runtime_runs
WHEN NEW.state NOT IN ('completed','failed','aborted') AND NOT (OLD.state NOT IN ('completed','failed','aborted'))
  AND EXISTS (SELECT 1 FROM update_maintenance WHERE singleton=1 AND expires_at>unixepoch())
BEGIN
  SELECT RAISE(ABORT, 'update_maintenance');
END;

CREATE TRIGGER security_log_append_only
BEFORE UPDATE ON security_log
BEGIN
    SELECT RAISE(ABORT, 'security_log rows are never changed');
END;

CREATE TRIGGER conversation_feed_trace_delete AFTER DELETE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
END;

CREATE TRIGGER conversation_feed_trace_insert AFTER INSERT ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;

CREATE TRIGGER conversation_feed_trace_update AFTER UPDATE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;

CREATE TRIGGER dream_message_linked AFTER INSERT ON trace_message_links
WHEN EXISTS(SELECT 1 FROM trace_spans s WHERE s.trace_id=NEW.trace_id AND s.kind='request'
    AND s.parent_span_id IS NULL AND s.agent_id IS NOT NULL AND s.ended_at IS NOT NULL)
BEGIN
    INSERT INTO dream_task_refresh(trace_id) VALUES(NEW.trace_id)
        ON CONFLICT(trace_id) DO UPDATE SET ticket=excluded.ticket;
END;

CREATE TRIGGER dream_archive_call AFTER INSERT ON trace_spans
WHEN NEW.kind='llm_call' AND json_valid(NEW.attributes_json)
    AND json_type(NEW.attributes_json,'$.dreamProposal')='text'
BEGIN
    INSERT OR IGNORE INTO dream_proposal_usage
    SELECT NEW.span_id,json_extract(NEW.attributes_json,'$.dreamProposal'),
        json_extract(NEW.attributes_json,'$.dreamStage'),NEW.model,
        NEW.prompt_tokens+NEW.completion_tokens,NEW.cost_micro_usd,NEW.trace_id,
        NEW.cache_read_tokens,NEW.cache_write_tokens;
END;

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

CREATE TRIGGER conversation_feed_usage_delete AFTER DELETE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_usage_insert AFTER INSERT ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_usage_update AFTER UPDATE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_notification_delete AFTER DELETE ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message','notification:'||OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'message',OLD.final_message_id WHERE OLD.final_message_id IS NOT NULL;
END;

CREATE TRIGGER conversation_feed_notification_insert AFTER INSERT ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message','notification:'||NEW.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'message',NEW.final_message_id WHERE NEW.final_message_id IS NOT NULL;
END;

CREATE TRIGGER conversation_feed_notification_update AFTER UPDATE ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message','notification:'||OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message','notification:'||NEW.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'message',OLD.final_message_id WHERE OLD.final_message_id IS NOT NULL;
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'message',NEW.final_message_id WHERE NEW.final_message_id IS NOT NULL;
END;

