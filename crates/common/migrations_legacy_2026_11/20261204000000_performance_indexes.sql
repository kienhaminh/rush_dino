-- Add composite and partial performance indexes for hot polling endpoints
-- (/api/agents, /api/attention, /api/team-activity, /api/tasks, /api/traces, /api/metrics)
-- and background workers, and drop the redundant observations(sequence) index
-- that duplicates the INTEGER PRIMARY KEY (docs/schema.md).

-- agent_messages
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

-- runtime_runs
CREATE INDEX idx_runtime_runs_active
  ON runtime_runs(updated_at DESC)
  WHERE state NOT IN ('completed', 'failed', 'aborted');
CREATE INDEX idx_runtime_runs_updated
  ON runtime_runs(updated_at DESC);
CREATE INDEX idx_runtime_runs_completed
  ON runtime_runs(completed_at DESC, updated_at DESC)
  WHERE state IN ('completed', 'failed');

-- trace_spans
CREATE INDEX idx_trace_spans_kind_started
  ON trace_spans(kind, started_at);
CREATE INDEX idx_trace_spans_roots_created
  ON trace_spans(created_at DESC, span_id DESC)
  WHERE parent_span_id IS NULL;

-- usage_metrics & messages & conversations
CREATE INDEX idx_usage_metrics_created
  ON usage_metrics(created_at);
CREATE INDEX idx_messages_created
  ON messages(created_at);
CREATE INDEX idx_conversations_owner_kind_updated
  ON conversations(owner_id, kind, updated_at DESC);
CREATE INDEX idx_conversations_created
  ON conversations(created_at);

-- dreaming & derived records
CREATE INDEX idx_derived_records_kind_status_target
  ON derived_records(kind, status, target);
CREATE INDEX idx_dream_changes_status_gate
  ON dream_changes(status, gate, gate_reason);
CREATE INDEX idx_dream_changes_record
  ON dream_changes(record_id);
CREATE INDEX idx_dream_regression_cases_record_created
  ON dream_regression_cases(record_id, created_at DESC);

-- loops, tools, tasks, channels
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

-- observations
CREATE INDEX idx_observations_kind_created
  ON observations(kind, created_at);
DROP INDEX IF EXISTS idx_observations_sequence;
