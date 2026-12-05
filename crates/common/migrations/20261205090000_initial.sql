-- The whole application schema as one baseline: every table, index, view and trigger, and the
-- rows a new database starts with (the Desktop conversation, the Main bot, the dream checkpoint,
-- the claim attribute vocabulary and the conversation feed heads).
--
-- It replaces two frozen histories: `migrations_legacy/` (up to 2026-11-29) and
-- `migrations_legacy_2026_11/` (the 2026-11-29 baseline and what followed it, up to the bot
-- hierarchy). A database on either history finishes it in place, keeping its data, and then
-- records this baseline instead (`crates/common/src/db.rs`). Nothing is reset.
-- Durable work starts are gated while an update checks for idle (update_gate_* triggers); see
-- docs/features/operations.md.

-- Tables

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
  background_kind TEXT
, parent_id TEXT, context_compacted_at TEXT);

CREATE TABLE messages (
  id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  role TEXT NOT NULL,
  content TEXT NOT NULL,
  tool_calls TEXT,
  rich_content TEXT,
  thinking TEXT,
  created_at TEXT NOT NULL
, rich_content_encoding TEXT NOT NULL DEFAULT 'json'
  CHECK (rich_content_encoding IN ('json', 'plain_text', 'markdown', 'blocks')), anthropic_content TEXT);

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
  updated_at TEXT NOT NULL
, parent_session_id TEXT, parent_run_id TEXT, selected_skills_json TEXT NOT NULL DEFAULT '[]', summary TEXT, review_reference_json TEXT, steering_closed INTEGER NOT NULL DEFAULT 0);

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

CREATE TABLE runtime_logs (
  id TEXT PRIMARY KEY,
  level TEXT NOT NULL,
  target TEXT NOT NULL,
  message TEXT NOT NULL,
  fields TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE agent_messages (
  id TEXT PRIMARY KEY,
  from_agent TEXT NOT NULL,
  to_agent TEXT NOT NULL,
  content TEXT NOT NULL,
  read INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'pending',
  reply_to_message_id TEXT,
  failure_reason TEXT,
  created_at TEXT NOT NULL
, queue_key TEXT NOT NULL DEFAULT '', permission_policy TEXT NOT NULL DEFAULT 'standard'
    CHECK (permission_policy IN ('standard', 'auto_review', 'full_access')), permission_task TEXT, assignment_tier TEXT
    CHECK (assignment_tier IS NULL OR assignment_tier IN ('fast', 'balanced', 'deep')), assignment_profile_id TEXT
    CHECK (assignment_profile_id IS NULL OR length(assignment_profile_id) > 0), assignment_model TEXT
    CHECK (assignment_model IS NULL OR length(assignment_model) > 0), mission_id TEXT, root_chat_conversation_id TEXT, root_run_id TEXT, kind TEXT NOT NULL DEFAULT 'request', expected_proof TEXT, boundaries TEXT, artifact_refs_json TEXT, hop_count INTEGER NOT NULL DEFAULT 0, permission_verified INTEGER NOT NULL DEFAULT 0, loop_id TEXT, channel_card TEXT);

CREATE TABLE auto_pause (
  item_kind TEXT NOT NULL CHECK (item_kind IN ('cron_job', 'agent')),
  item_id TEXT NOT NULL,
  consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
  failing_run_ids TEXT NOT NULL DEFAULT '[]',
  paused_reason TEXT CHECK (paused_reason IS NULL OR paused_reason = 'auto_paused_failures'),
  paused_at TEXT,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (item_kind, item_id)
);

CREATE TABLE prompt_epochs (
  id TEXT PRIMARY KEY,
  digest TEXT NOT NULL UNIQUE,
  layers_json TEXT NOT NULL,
  agents_json TEXT NOT NULL,
  tool_digest TEXT NOT NULL,
  created_at TEXT NOT NULL,
  last_used_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE conversation_epochs (
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL,
  variant TEXT NOT NULL DEFAULT 'operator'
);

CREATE TABLE conversation_epoch_history (
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  epoch_id TEXT NOT NULL REFERENCES prompt_epochs(id),
  bound_at TEXT NOT NULL
);

CREATE TABLE epoch_retention_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  last_cleanup_json TEXT NOT NULL
);

CREATE TABLE operator (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  operator_id TEXT NOT NULL UNIQUE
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

CREATE TABLE service_usage (
  id INTEGER PRIMARY KEY,
  service TEXT NOT NULL,
  operation TEXT NOT NULL,
  estimated_cost_usd REAL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE subscription_quota_cache (
  profile_id TEXT PRIMARY KEY,
  fingerprint TEXT NOT NULL,
  attempted_at INTEGER NOT NULL,
  observed_at TEXT,
  snapshot TEXT,
  last_error TEXT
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

CREATE TABLE trace_message_links (
  message_id TEXT PRIMARY KEY,
  trace_id TEXT NOT NULL,
  conversation_id TEXT NOT NULL,
  created_at TEXT NOT NULL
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
  judge_status TEXT NOT NULL CHECK(judge_status IN (
    'not_ready', 'pending', 'evaluated', 'unavailable', 'error', 'timeout', 'skipped'
  )),
  relevance REAL CHECK(relevance BETWEEN 0 AND 1),
  arguments_alignment REAL CHECK(arguments_alignment BETWEEN 0 AND 1),
  usefulness REAL CHECK(usefulness BETWEEN 0 AND 1),
  judge_model TEXT,
  rubric_version INTEGER,
  created_at TEXT NOT NULL,
  completed_at TEXT,
  judged_at TEXT
);

CREATE VIRTUAL TABLE messages_fts USING fts5(
  content,
  content = 'messages',
  content_rowid = 'rowid',
  tokenize = 'unicode61 remove_diacritics 2'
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
  created_at TEXT NOT NULL
, dream_id TEXT REFERENCES dream_runs(id));

CREATE TABLE claim_attributes (
  name TEXT PRIMARY KEY,
  description TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE claim_attribute_aliases (
  alias TEXT PRIMARY KEY,
  attribute TEXT NOT NULL REFERENCES claim_attributes(name) ON UPDATE CASCADE ON DELETE CASCADE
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
  removed_at TEXT
, instructed_at TEXT, original_text TEXT, deleted_at TEXT);

CREATE TABLE dream_runs (
  id TEXT PRIMARY KEY,
  trigger TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
  status TEXT NOT NULL CHECK (status IN (
    'running', 'completed', 'skipped', 'stopped', 'deferred', 'failed', 'interrupted'
  )),
  detail TEXT,
  observations INTEGER NOT NULL DEFAULT 0,
  operations INTEGER NOT NULL DEFAULT 0,
  tokens INTEGER NOT NULL DEFAULT 0,
  trace_id TEXT,
  started_at TEXT NOT NULL,
  finished_at TEXT
, approvals INTEGER NOT NULL DEFAULT 0, notified_at TEXT);

CREATE TABLE trace_request_contexts (
    span_id TEXT PRIMARY KEY REFERENCES trace_spans(span_id) ON DELETE CASCADE,
    content_json TEXT NOT NULL CHECK(json_valid(content_json))
);

CREATE TABLE update_maintenance (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  generation INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);

CREATE TABLE approval_checkpoints (
  run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  request_id TEXT NOT NULL UNIQUE,
  checkpoint_json TEXT NOT NULL,
  request_json TEXT NOT NULL,
  answer_json TEXT,
  state TEXT NOT NULL CHECK (state IN ('pending', 'answered', 'claimed'))
);

CREATE TABLE process_start_operations (
  operation_id TEXT PRIMARY KEY,
  caller_json TEXT NOT NULL,
  request_json TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'claimed', 'done', 'failed')),
  result_json TEXT
);

CREATE TABLE durable_shells (
 id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
 caller_json TEXT NOT NULL, token_digest BLOB NOT NULL,
 spec_json TEXT NOT NULL, checkpoint_json TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('starting','running','done')),
 result_json TEXT, pid INTEGER
, heartbeat INTEGER NOT NULL DEFAULT 0);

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
    completed_at TEXT, operation_id TEXT, action_digest TEXT,
    CHECK ((status = 'completed' AND assessment_json IS NOT NULL AND failure IS NULL)
        OR (status <> 'completed' AND assessment_json IS NULL))
);

CREATE TABLE user_notifications (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    run_id TEXT,
    message_id TEXT UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('progress','outcome')),
    text TEXT NOT NULL,
    created_at TEXT NOT NULL, final_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    CHECK ((kind='progress' AND run_id IS NOT NULL AND message_id IS NULL)
        OR (kind='outcome' AND message_id IS NOT NULL))
);

CREATE TABLE turn_checkpoints (
  run_id TEXT PRIMARY KEY REFERENCES runtime_runs(id) ON DELETE CASCADE,
  checkpoint_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE approval_requests (
  request_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
  request_json TEXT NOT NULL,
  answer_json TEXT,
  checkpoint_json TEXT NOT NULL,
  call_path TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending', 'answered', 'claimed'))
);

CREATE TABLE shell_inflight (
  id TEXT PRIMARY KEY,
  run_id TEXT,
  conversation_id TEXT,
  command TEXT NOT NULL,
  cwd TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('running', 'unknown', 'done')),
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
    CHECK ((run_id IS NULL AND receipt_json IS NULL AND completed_at IS NULL)
        OR (run_id IS NOT NULL AND receipt_json IS NOT NULL AND completed_at IS NOT NULL))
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

CREATE TABLE run_steering (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL REFERENCES runtime_runs(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    UNIQUE(run_id, request_id)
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

CREATE TABLE space_migrations (
    space_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    description TEXT NOT NULL,
    checksum BLOB NOT NULL,
    applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (space_id, version)
);

CREATE TABLE space_objects (
    space_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('table', 'index', 'trigger', 'view')),
    name TEXT NOT NULL PRIMARY KEY
);

CREATE TABLE agent_loops (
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
  updated_at TEXT NOT NULL
, timezone TEXT, quiet_if_empty INTEGER NOT NULL DEFAULT 0);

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
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
, effort TEXT
    CHECK (effort IS NULL OR effort IN ('off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', 'adaptive')), profile_id TEXT, avatar_json TEXT, space_id TEXT, is_space_lead INTEGER NOT NULL DEFAULT 0, reports_to TEXT, autopull_paused INTEGER NOT NULL DEFAULT 0, autopull_streak INTEGER NOT NULL DEFAULT 0);

CREATE TABLE agent_loop_runs (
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

CREATE TABLE bot_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'backlog' CHECK (status IN ('backlog', 'in_progress', 'review', 'blocked', 'done')),
    priority TEXT NOT NULL DEFAULT 'medium' CHECK (priority IN ('low', 'medium', 'high', 'urgent')),
    assigned_agent TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT,
    expected_proof TEXT,
    labels_json TEXT NOT NULL DEFAULT '[]',
    created_by TEXT NOT NULL DEFAULT 'operator',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT
, origin_channel_id TEXT REFERENCES channels(id) ON DELETE SET NULL, parent_id TEXT REFERENCES bot_tasks(id) ON DELETE SET NULL, areas_json TEXT NOT NULL DEFAULT '[]');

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
  issue TEXT
, memory_scope TEXT NOT NULL DEFAULT 'general');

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

CREATE TABLE guidance_measurements (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  admission_id TEXT,
  conversation_id TEXT NOT NULL,
  reply_message_id TEXT NOT NULL,
  epoch_id TEXT,
  request TEXT NOT NULL,
  opportunity INTEGER NOT NULL CHECK (opportunity IN (0, 1)),
  complied INTEGER NOT NULL CHECK (complied IN (0, 1)),
  harm INTEGER NOT NULL CHECK (harm IN (0, 1)),
  flagged INTEGER NOT NULL CHECK (flagged IN (0, 1)),
  correction_id TEXT,
  labeled_opportunity INTEGER CHECK (labeled_opportunity IN (0, 1)),
  labeled_complied INTEGER CHECK (labeled_complied IN (0, 1)),
  labeled_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (record_id, reply_message_id)
);

CREATE TABLE dream_regression_cases (
  id TEXT PRIMARY KEY,
  record_id TEXT NOT NULL REFERENCES derived_records(id),
  change_id TEXT NOT NULL REFERENCES dream_changes(id),
  episode TEXT NOT NULL,
  applies INTEGER NOT NULL CHECK (applies IN (0, 1)),
  model TEXT NOT NULL,
  created_at TEXT NOT NULL,
  passed INTEGER NOT NULL DEFAULT 1 CHECK (passed IN (0, 1))
);

CREATE TABLE mission_folders (
    mission_id TEXT PRIMARY KEY NOT NULL,
    folder TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
, retired_folder TEXT, retired_at TEXT, build_project_id TEXT);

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
    state TEXT NOT NULL DEFAULT 'disconnected'
        CHECK (state IN ('disconnected', 'pairing', 'connected', 'error')),
    last_error TEXT,
    last_connected_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE reviewed_folders (
    folder TEXT PRIMARY KEY NOT NULL,
    reviewed_at TEXT NOT NULL
);

CREATE TABLE bot_task_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bot_id TEXT NOT NULL,
    mission_id TEXT,
    build_project_id TEXT,
    task TEXT NOT NULL,
    outcome TEXT NOT NULL,
    created_at TEXT NOT NULL,
    import_key TEXT UNIQUE
);

CREATE TABLE memory_file_import (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    imported_at TEXT NOT NULL
);

CREATE TABLE "bot_seat_notes" (
    bot_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    text TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('operator', 'dreamer', 'import', 'undo', 'self')),
    created_at TEXT NOT NULL,
    PRIMARY KEY (bot_id, version)
);

CREATE TABLE channels (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL CHECK (platform IN ('telegram')),
    external_chat_id TEXT NOT NULL,
    external_thread_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL CHECK (kind IN ('dm', 'group', 'topic')),
    title TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'active', 'paused', 'blocked')),
    notes TEXT NOT NULL DEFAULT '',
    conversation_id TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')), headline TEXT NOT NULL DEFAULT '', summary TEXT NOT NULL DEFAULT '', summary_updated_at TEXT,
    UNIQUE (platform, external_chat_id, external_thread_id)
);

CREATE TABLE channel_seats (
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('lead', 'member', 'observer')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (channel_id, bot_id)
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
    state TEXT NOT NULL
        CHECK (state IN ('received', 'routed', 'held', 'pending', 'sending', 'sent', 'failed', 'skipped')),
    error TEXT,
    source_ref TEXT UNIQUE,
    agent_message_id TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
, attempts INTEGER NOT NULL DEFAULT 0, next_attempt_at INTEGER);

CREATE VIRTUAL TABLE derived_records_fts USING fts5(
  text,
  subject,
  attribute,
  content = 'derived_records',
  content_rowid = 'rowid',
  tokenize = 'porter unicode61 remove_diacritics 2'
);

CREATE TABLE "dream_checkpoints" (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  message_rowid INTEGER NOT NULL DEFAULT 0,
  tool_rowid INTEGER NOT NULL DEFAULT 0,
  observation_sequence INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL,
  measured_rowid INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE "dream_skill_skipped_observations" (
  skill TEXT NOT NULL,
  observation_id TEXT NOT NULL REFERENCES observations(id),
  reason TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (skill, observation_id)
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

CREATE TABLE dream_sim_entries (
  id TEXT PRIMARY KEY,
  dream_id TEXT REFERENCES dream_runs(id),
  change_id TEXT REFERENCES dream_changes(id),
  proposal_id TEXT,
  record_id TEXT REFERENCES derived_records(id),
  issue_key TEXT NOT NULL,
  target_scope TEXT NOT NULL,
  target_model TEXT NOT NULL,
  edit_diff TEXT NOT NULL,
  rationale TEXT NOT NULL DEFAULT '',
  predicted_effect TEXT NOT NULL DEFAULT '',
  observed_effect TEXT,
  status TEXT NOT NULL CHECK (status IN ('staged', 'applied', 'reverted', 'rejected', 'stale_model')),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE "dream_skill_proposals" (
  id TEXT PRIMARY KEY,
  dream_id TEXT NOT NULL REFERENCES dream_runs(id),
  skill TEXT NOT NULL CHECK (length(trim(skill)) > 0),
  base_hash TEXT NOT NULL,
  candidate TEXT NOT NULL,
  diff TEXT NOT NULL,
  rationale TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  through_sequence INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('proposed', 'acknowledged', 'dismissed', 'applied')),
  created_at TEXT NOT NULL,
  decided_at TEXT,
  applied_at TEXT
);

CREATE TABLE "dream_skill_checkpoints" (
  skill TEXT PRIMARY KEY CHECK (length(trim(skill)) > 0),
  through_sequence INTEGER NOT NULL
);

CREATE TABLE event_triggers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  target_bot_id TEXT NOT NULL,
  source TEXT NOT NULL,
  event_filter TEXT NOT NULL DEFAULT '*',
  prompt_template TEXT NOT NULL,
  trust_level TEXT NOT NULL DEFAULT 'external' CHECK (trust_level IN ('operator', 'external')),
  cooldown_seconds INTEGER NOT NULL DEFAULT 0 CHECK (cooldown_seconds >= 0),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  last_fired_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE event_trigger_deliveries (
  id TEXT PRIMARY KEY,
  trigger_id TEXT NOT NULL REFERENCES event_triggers(id) ON DELETE CASCADE,
  event_type TEXT NOT NULL,
  dedupe_key TEXT,
  status TEXT NOT NULL CHECK (status IN ('dispatched', 'filtered', 'cooldown', 'deduped', 'blocked')),
  message_id TEXT,
  detail TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE dream_learning_agenda (
  id TEXT PRIMARY KEY,
  gap_key TEXT NOT NULL UNIQUE,
  target_scope TEXT NOT NULL,
  query TEXT NOT NULL,
  summary TEXT NOT NULL,
  evidence_json TEXT NOT NULL,
  occurrence_count INTEGER NOT NULL DEFAULT 2,
  priority INTEGER NOT NULL DEFAULT 1,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'researched', 'dismissed', 'failed')),
  brief_id TEXT,
  last_error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE dream_research_briefs (
  id TEXT PRIMARY KEY,
  agenda_id TEXT NOT NULL REFERENCES dream_learning_agenda(id) ON DELETE CASCADE,
  dream_id TEXT NOT NULL,
  provenance TEXT NOT NULL DEFAULT 'third_party' CHECK (provenance = 'third_party'),
  target_scope TEXT NOT NULL,
  query TEXT NOT NULL,
  summary TEXT NOT NULL,
  sources_json TEXT NOT NULL,
  lint_status TEXT NOT NULL CHECK (lint_status IN ('passed', 'flagged')),
  lint_findings_json TEXT NOT NULL DEFAULT '[]',
  proposal_id TEXT,
  freshness_at TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE bot_task_notes (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES bot_tasks(id) ON DELETE CASCADE,
    author TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    seen_at TEXT
);

-- Seed rows

-- Seed rows: conversations
INSERT INTO conversations (id, title, kind, owner_id, source, archived_at, created_at, updated_at, context_model, context_start_id, context_summary, background_kind, parent_id, context_compacted_at) VALUES ('desktop', 'Desktop', 'user', 'local', 'desktop', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), NULL, NULL, NULL, NULL, NULL, NULL);

-- Seed rows: claim_attributes
INSERT INTO claim_attributes (name, description, created_at) VALUES ('response language', 'Which human language replies and messages are written in', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('response length', 'How long or detailed replies are', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('response tone', 'The tone or voice of replies', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('response formatting', 'How replies are laid out: lists, headings, tables, code blocks', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('commit message language', 'Which human language commit messages are written in', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('commit message style', 'The format or convention of commit messages', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('branch naming', 'How git branches are named', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('code indentation', 'Whether code is indented with tabs or spaces, and how wide', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('naming convention', 'How identifiers such as variables, functions and files are named', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('code comments', 'Whether and how code is commented', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('test framework', 'Which framework or runner tests use', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('package manager', 'Which tool installs and manages dependencies', '2026-10-18T13:00:00+00:00');
INSERT INTO claim_attributes (name, description, created_at) VALUES ('date format', 'How dates and times are written', '2026-10-18T13:00:00+00:00');

-- Seed rows: claim_attribute_aliases
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('reply language', 'response language');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('answer language', 'response language');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('language of replies', 'response language');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('verbosity', 'response length');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('reply length', 'response length');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('answer length', 'response length');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('tone', 'response tone');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('writing tone', 'response tone');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('reply formatting', 'response formatting');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('markdown style', 'response formatting');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('commit language', 'commit message language');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('commit format', 'commit message style');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('commit convention', 'commit message style');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('branch names', 'branch naming');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('indentation', 'code indentation');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('indent style', 'code indentation');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('tabs or spaces', 'code indentation');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('identifier naming', 'naming convention');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('comment style', 'code comments');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('testing framework', 'test framework');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('test runner', 'test framework');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('dependency manager', 'package manager');
INSERT INTO claim_attribute_aliases (alias, attribute) VALUES ('date style', 'date format');

-- Seed rows: conversation_change_meta
INSERT INTO conversation_change_meta (id, head, pruned_through) VALUES (1, 0, 0);

-- Seed rows: conversation_feed_generations
INSERT INTO conversation_feed_generations (conversation_id) VALUES ('desktop');

-- Seed rows: bots
INSERT INTO bots (id, display_name, description, system_prompt, rules, icon, tools, skills, color, model, model_tier, inbox_enabled, claim_tags, temperament, created_at, updated_at, effort, profile_id, avatar_json, space_id, is_space_lead, reports_to, autopull_paused, autopull_streak) VALUES ('main', 'Dino', 'Primary workspace bot', 'You are Dino, a concise, capable local-first AI assistant.', 'Coordinate with peer bots when specialist work helps. Keep replies direct, verified, and in the user''s language.', '🦕', NULL, NULL, NULL, NULL, NULL, 1, NULL, NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), NULL, NULL, NULL, NULL, 0, NULL, 0, 0);

-- Seed rows: dream_checkpoints
INSERT INTO dream_checkpoints (singleton, message_rowid, tool_rowid, observation_sequence, updated_at, measured_rowid) VALUES (1, 0, 0, 0, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 0);

-- Indexes

CREATE INDEX idx_conversations_owner_source_updated
  ON conversations(owner_id, source, updated_at DESC);

CREATE INDEX idx_messages_conversation_created
  ON messages(conversation_id, created_at);

CREATE INDEX idx_runtime_runs_created ON runtime_runs(created_at DESC);

CREATE INDEX idx_runtime_runs_session_state
  ON runtime_runs(session_id, state, created_at DESC);

CREATE INDEX idx_runtime_runs_conversation_created
  ON runtime_runs(conversation_id, created_at DESC);

CREATE INDEX idx_runtime_run_events_run_created
  ON runtime_run_events(run_id, created_at DESC);

CREATE INDEX idx_runtime_logs_created_at ON runtime_logs(created_at DESC);

CREATE INDEX idx_agent_messages_to
  ON agent_messages(to_agent, read, created_at DESC);

CREATE INDEX idx_conversation_epoch_history ON conversation_epoch_history(conversation_id, bound_at);

CREATE INDEX idx_usage_metrics_conversation_created
  ON usage_metrics(conversation_id, created_at DESC);

CREATE INDEX idx_service_usage_created_at ON service_usage(created_at);

CREATE INDEX idx_trace_spans_trace ON trace_spans(trace_id, started_at);

CREATE INDEX idx_trace_spans_roots ON trace_spans(trace_id) WHERE parent_span_id IS NULL;

CREATE INDEX idx_trace_spans_conversation_created ON trace_spans(conversation_id, created_at DESC);

CREATE INDEX idx_trace_spans_agent ON trace_spans(agent_id) WHERE agent_id IS NOT NULL;

CREATE INDEX idx_trace_message_links_trace ON trace_message_links(trace_id);

CREATE INDEX idx_trace_message_links_conversation ON trace_message_links(conversation_id);

CREATE INDEX idx_tool_invocations_created ON tool_invocations(created_at);

CREATE INDEX idx_tool_invocations_call ON tool_invocations(tool_call_id);

CREATE INDEX idx_tool_invocations_trace ON tool_invocations(trace_id);

CREATE INDEX idx_conversations_parent_id ON conversations(parent_id);

CREATE INDEX idx_runtime_runs_parent_session ON runtime_runs(parent_session_id);

CREATE INDEX idx_runtime_runs_parent_run ON runtime_runs(parent_run_id);

CREATE INDEX idx_agent_messages_pending
  ON agent_messages(queue_key, state, created_at DESC);

CREATE INDEX idx_observations_dream ON observations(dream_id, sequence);

CREATE INDEX shell_reviews_run ON shell_reviews(run_id, created_at);

CREATE INDEX shell_reviews_operation ON shell_reviews(operation_id, created_at);

CREATE INDEX user_notifications_conversation ON user_notifications(conversation_id, created_at);

CREATE INDEX user_notifications_run ON user_notifications(run_id, kind, created_at);

CREATE INDEX idx_runtime_runs_trace_id ON runtime_runs(trace_id) WHERE trace_id IS NOT NULL;

CREATE INDEX idx_approval_requests_run_state ON approval_requests(run_id, state);

CREATE UNIQUE INDEX idx_pinned_instructions_active_key
  ON pinned_instructions(subject, attribute)
  WHERE superseded_by IS NULL AND removed_at IS NULL;

CREATE INDEX conversation_progress_final ON user_notifications(conversation_id,final_message_id)
    WHERE kind='progress' AND final_message_id IS NOT NULL;

CREATE INDEX conversation_progress_order ON user_notifications(conversation_id,created_at)
    WHERE kind='progress';

CREATE INDEX conversation_changes_conversation_seq ON conversation_changes(conversation_id,seq);

CREATE INDEX space_objects_by_space ON space_objects (space_id);

CREATE INDEX idx_agent_messages_mission
  ON agent_messages(mission_id, created_at ASC);

CREATE INDEX idx_agent_loops_due
  ON agent_loops(enabled, next_run_at);

CREATE INDEX idx_agent_loops_agent
  ON agent_loops(agent_id, created_at DESC);

CREATE INDEX idx_agent_loop_runs_loop_started
    ON agent_loop_runs(loop_id, started_at DESC);

CREATE INDEX idx_bot_tasks_status_pos
    ON bot_tasks(status, position ASC, updated_at DESC);

CREATE INDEX idx_bot_tasks_agent
    ON bot_tasks(assigned_agent, status);

CREATE INDEX idx_bot_tasks_message
    ON bot_tasks(last_message_id);

CREATE INDEX idx_guidance_measurements_record ON guidance_measurements(record_id, created_at);

CREATE INDEX idx_derived_records_memory_scope ON derived_records(memory_scope, kind, status);

CREATE INDEX idx_bot_task_log_bot ON bot_task_log(bot_id, id);

CREATE UNIQUE INDEX idx_channel_seats_one_lead
    ON channel_seats(channel_id) WHERE role = 'lead';

CREATE INDEX idx_channel_seats_bot ON channel_seats(bot_id);

CREATE UNIQUE INDEX idx_channel_messages_platform
    ON channel_messages(channel_id, direction, platform_message_id)
    WHERE platform_message_id IS NOT NULL;

CREATE INDEX idx_channel_messages_channel
    ON channel_messages(channel_id, created_at);

CREATE INDEX idx_channel_messages_agent_message
    ON channel_messages(agent_message_id) WHERE agent_message_id IS NOT NULL;

CREATE INDEX idx_dream_runs_started ON dream_runs(started_at DESC);

CREATE UNIQUE INDEX idx_dream_runs_one_running ON dream_runs(status) WHERE status = 'running';

CREATE INDEX idx_derived_records_key ON derived_records(subject, attribute);

CREATE INDEX idx_dream_changes_created ON dream_changes(created_at);

CREATE INDEX idx_file_read_state_updated ON file_read_state(updated_at);

CREATE INDEX idx_channel_messages_pending
    ON channel_messages(state, next_attempt_at, created_at)
    WHERE state IN ('pending', 'sending');

CREATE INDEX idx_dream_sim_issue_target ON dream_sim_entries(issue_key, target_scope, created_at DESC);

CREATE INDEX idx_dream_sim_target_status ON dream_sim_entries(target_scope, status);

CREATE INDEX idx_dream_sim_record ON dream_sim_entries(record_id);

CREATE INDEX idx_dream_skill_proposals_created ON dream_skill_proposals(created_at);

CREATE UNIQUE INDEX idx_dream_skill_proposal_pending ON dream_skill_proposals(skill) WHERE status = 'proposed';

CREATE INDEX idx_event_triggers_bot ON event_triggers(target_bot_id, enabled);

CREATE INDEX idx_event_trigger_deliveries_trigger
  ON event_trigger_deliveries(trigger_id, created_at DESC);

CREATE INDEX idx_event_trigger_deliveries_dedupe
  ON event_trigger_deliveries(trigger_id, dedupe_key)
  WHERE dedupe_key IS NOT NULL;

CREATE INDEX idx_dream_learning_agenda_status
  ON dream_learning_agenda(status, priority DESC, updated_at ASC);

CREATE INDEX idx_dream_research_briefs_created ON dream_research_briefs(created_at DESC);

CREATE INDEX idx_agent_messages_created_id
  ON agent_messages(created_at DESC, id DESC);

CREATE INDEX idx_agent_messages_active_state
  ON agent_messages(state, created_at DESC)
  WHERE state IN ('pending', 'processing');

CREATE INDEX idx_agent_messages_state_created
  ON agent_messages(state, created_at DESC);

CREATE INDEX idx_agent_messages_attention
  ON agent_messages(kind, created_at DESC)
  WHERE kind IN ('blocker', 'question', 'review_request');

CREATE INDEX idx_agent_messages_reply_to
  ON agent_messages(reply_to_message_id, created_at ASC)
  WHERE reply_to_message_id IS NOT NULL;

CREATE INDEX idx_agent_messages_root_conv
  ON agent_messages(root_chat_conversation_id, created_at ASC)
  WHERE root_chat_conversation_id IS NOT NULL;

CREATE INDEX idx_agent_messages_from_to_created
  ON agent_messages(from_agent, to_agent, created_at);

CREATE INDEX idx_runtime_runs_active
  ON runtime_runs(updated_at DESC)
  WHERE state NOT IN ('completed', 'failed', 'aborted');

CREATE INDEX idx_runtime_runs_updated
  ON runtime_runs(updated_at DESC);

CREATE INDEX idx_runtime_runs_completed
  ON runtime_runs(completed_at DESC, updated_at DESC)
  WHERE state IN ('completed', 'failed');

CREATE INDEX idx_trace_spans_kind_started
  ON trace_spans(kind, started_at);

CREATE INDEX idx_trace_spans_roots_created
  ON trace_spans(created_at DESC, span_id DESC)
  WHERE parent_span_id IS NULL;

CREATE INDEX idx_usage_metrics_created
  ON usage_metrics(created_at);

CREATE INDEX idx_messages_created
  ON messages(created_at);

CREATE INDEX idx_conversations_owner_kind_updated
  ON conversations(owner_id, kind, updated_at DESC);

CREATE INDEX idx_conversations_created
  ON conversations(created_at);

CREATE INDEX idx_derived_records_kind_status_target
  ON derived_records(kind, status, target);

CREATE INDEX idx_dream_changes_status_gate
  ON dream_changes(status, gate, gate_reason);

CREATE INDEX idx_dream_changes_record
  ON dream_changes(record_id);

CREATE INDEX idx_dream_regression_cases_record_created
  ON dream_regression_cases(record_id, created_at DESC);

CREATE INDEX idx_agent_loop_runs_message
  ON agent_loop_runs(message_id);

CREATE INDEX idx_tool_logs_created
  ON tool_logs(created_at);

CREATE INDEX idx_tool_invocations_created_status
  ON tool_invocations(created_at, status);

CREATE INDEX idx_bot_tasks_pos_updated
  ON bot_tasks(position ASC, updated_at DESC);

CREATE INDEX idx_channels_state_created
  ON channels(state, created_at DESC);

CREATE INDEX idx_agent_loops_last_status_updated
  ON agent_loops(last_status, updated_at DESC);

CREATE INDEX idx_observations_kind_created
  ON observations(kind, created_at);

CREATE INDEX idx_bot_tasks_origin_channel
    ON bot_tasks(origin_channel_id, created_at)
    WHERE origin_channel_id IS NOT NULL;

CREATE INDEX idx_bot_task_notes_task ON bot_task_notes(task_id, created_at);

-- Views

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

-- Triggers

CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, content) VALUES (NEW.rowid, NEW.content);
END;

CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
    VALUES ('delete', OLD.rowid, OLD.content);
END;

CREATE TRIGGER messages_fts_update AFTER UPDATE OF content, rowid ON messages
WHEN OLD.content IS NOT NEW.content OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, content)
    VALUES ('delete', OLD.rowid, OLD.content);
  INSERT INTO messages_fts(rowid, content) VALUES (NEW.rowid, NEW.content);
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

CREATE TRIGGER runtime_run_command_admission_immutable
BEFORE UPDATE ON runtime_run_command_admissions
WHEN OLD.receipt_json IS NOT NULL
    OR NEW.logical_owner != OLD.logical_owner
    OR NEW.request_id != OLD.request_id
    OR NEW.payload_digest != OLD.payload_digest
BEGIN
    SELECT RAISE(ABORT, 'run command admission is immutable');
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

CREATE TRIGGER conversation_feed_epoch_insert AFTER INSERT ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_epoch_update AFTER UPDATE ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_epoch_delete AFTER DELETE ON conversation_epochs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_message_insert AFTER INSERT ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;

CREATE TRIGGER conversation_feed_message_update AFTER UPDATE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.id);
END;

CREATE TRIGGER conversation_feed_message_delete AFTER DELETE ON messages BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.id);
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

CREATE TRIGGER conversation_feed_notification_delete AFTER DELETE ON user_notifications BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message','notification:'||OLD.id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'message',OLD.final_message_id WHERE OLD.final_message_id IS NOT NULL;
END;

CREATE TRIGGER conversation_feed_trace_insert AFTER INSERT ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;

CREATE TRIGGER conversation_feed_trace_update AFTER UPDATE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'message',NEW.message_id);
END;

CREATE TRIGGER conversation_feed_trace_delete AFTER DELETE ON trace_message_links BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'message',OLD.message_id);
END;

CREATE TRIGGER conversation_feed_run_insert AFTER INSERT ON runtime_runs WHEN NEW.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'run',NEW.id);
END;

CREATE TRIGGER conversation_feed_run_update AFTER UPDATE ON runtime_runs BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT OLD.conversation_id,'run',OLD.id WHERE OLD.conversation_id IS NOT NULL;
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) SELECT NEW.conversation_id,'run',NEW.id WHERE NEW.conversation_id IS NOT NULL;
END;

CREATE TRIGGER conversation_feed_run_delete AFTER DELETE ON runtime_runs WHEN OLD.conversation_id IS NOT NULL BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'run',OLD.id);
END;

CREATE TRIGGER conversation_feed_approval_insert AFTER INSERT ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=NEW.run_id),CASE WHEN json_valid(NEW.request_json) THEN json_extract(NEW.request_json,'$.conversationId') END,''),'state','');
END;

CREATE TRIGGER conversation_feed_approval_update AFTER UPDATE ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=OLD.run_id),CASE WHEN json_valid(OLD.request_json) THEN json_extract(OLD.request_json,'$.conversationId') END,''),'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=NEW.run_id),CASE WHEN json_valid(NEW.request_json) THEN json_extract(NEW.request_json,'$.conversationId') END,''),'state','');
END;

CREATE TRIGGER conversation_feed_approval_delete AFTER DELETE ON approval_requests BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(COALESCE((SELECT conversation_id FROM runtime_runs WHERE id=OLD.run_id),CASE WHEN json_valid(OLD.request_json) THEN json_extract(OLD.request_json,'$.conversationId') END,''),'state','');
END;

CREATE TRIGGER conversation_feed_usage_insert AFTER INSERT ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_usage_update AFTER UPDATE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(NEW.conversation_id,'state','');
END;

CREATE TRIGGER conversation_feed_usage_delete AFTER DELETE ON usage_metrics BEGIN
    INSERT INTO conversation_changes(conversation_id,kind,entity_id) VALUES(OLD.conversation_id,'state','');
END;

CREATE TRIGGER derived_records_fts_insert AFTER INSERT ON derived_records BEGIN
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

CREATE TRIGGER derived_records_fts_delete AFTER DELETE ON derived_records BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
END;

CREATE TRIGGER derived_records_fts_update AFTER UPDATE OF text, subject, attribute, rowid ON derived_records
WHEN OLD.text IS NOT NEW.text OR OLD.subject IS NOT NEW.subject OR OLD.attribute IS NOT NEW.attribute OR OLD.rowid IS NOT NEW.rowid
BEGIN
  INSERT INTO derived_records_fts(derived_records_fts, rowid, text, subject, attribute)
    VALUES ('delete', OLD.rowid, OLD.text, OLD.subject, OLD.attribute);
  INSERT INTO derived_records_fts(rowid, text, subject, attribute)
    VALUES (NEW.rowid, NEW.text, NEW.subject, NEW.attribute);
END;

CREATE TRIGGER dream_checkpoints_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET message_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE message_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;

CREATE TRIGGER dream_checkpoints_measured_after_message_delete AFTER DELETE ON messages
BEGIN
  UPDATE dream_checkpoints
     SET measured_rowid = COALESCE((SELECT MAX(rowid) FROM messages), 0)
   WHERE measured_rowid > COALESCE((SELECT MAX(rowid) FROM messages), 0);
END;
