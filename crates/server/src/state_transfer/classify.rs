//! What a state bundle carries: every table of the schema and every entry of the runtime home
//! is put in one class here, and a test fails when a migration adds a table nobody classified.

/// How a table moves to another server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableClass {
    /// The operator's and the bots' data: carried as it is.
    Carry,
    /// Diagnostics a bundle may leave out to stay small ("Skip traces and logs").
    Trace,
    /// Belongs to the server, not to its data: the receiving server keeps its own rows and the
    /// bundle carries none (paired desktops, connect codes, its security log).
    ServerIdentity,
    /// Live work of this process or caches of this machine (processes by pid, shells, leases,
    /// file read hashes): the bundle carries none.
    RuntimeOnly,
}

/// Every table of the current schema and its class. A table a migration adds must be listed.
pub(crate) const TABLES: &[(&str, TableClass)] = &[
    ("agent_loop_runs", TableClass::Carry),
    ("agent_loops", TableClass::Carry),
    ("agent_messages", TableClass::Carry),
    ("approval_checkpoints", TableClass::Carry),
    ("approval_requests", TableClass::Carry),
    ("auto_pause", TableClass::Carry),
    ("bot_experience_failures", TableClass::Carry),
    ("bot_experience_processed", TableClass::Carry),
    ("bot_experience_queue", TableClass::Carry),
    ("bot_personal_lessons", TableClass::Carry),
    ("bot_seat_notes", TableClass::Carry),
    ("bot_self_rules", TableClass::Carry),
    ("bot_service_identities", TableClass::Carry),
    ("bot_task_log", TableClass::Carry),
    ("bot_task_confirmations", TableClass::Carry),
    ("bot_task_notes", TableClass::Carry),
    ("task_retention_policy", TableClass::Carry),
    ("deleted_task_counts", TableClass::Carry),
    ("task_waits", TableClass::Carry),
    ("document_reviews", TableClass::Carry),
    ("board_grants", TableClass::ServerIdentity),
    ("bot_tasks", TableClass::Carry),
    ("task_evidence", TableClass::Carry),
    ("bot_telegram_connections", TableClass::Carry),
    ("bots", TableClass::Carry),
    ("channel_delivery_choices", TableClass::Carry),
    ("channel_memory_items", TableClass::Carry),
    ("channel_message_turns", TableClass::Carry),
    ("channel_messages", TableClass::Carry),
    ("channel_participants", TableClass::Carry),
    ("channel_seats", TableClass::Carry),
    ("channel_turn_runs", TableClass::Carry),
    ("channels", TableClass::Carry),
    ("claim_attribute_aliases", TableClass::Carry),
    ("claim_attributes", TableClass::Carry),
    ("context_channel_accounts", TableClass::Carry),
    ("context_handoff_operations", TableClass::Carry),
    ("context_handoff_revisions", TableClass::Carry),
    ("context_handoff_snapshot_revisions", TableClass::Carry),
    ("context_handoff_run_events", TableClass::Carry),
    ("context_handoff_snapshots", TableClass::Carry),
    ("context_handoff_source_grants", TableClass::Carry),
    ("context_handoffs", TableClass::Carry),
    ("context_policy_bindings", TableClass::Carry),
    ("context_policy_turns", TableClass::Carry),
    ("context_promotions", TableClass::Carry),
    ("context_result_recoveries", TableClass::Carry),
    ("context_result_receipts", TableClass::Carry),
    ("knowledge_share_withdrawals", TableClass::Carry),
    ("knowledge_index_progress", TableClass::Carry),
    ("knowledge_active_releases", TableClass::Carry),
    ("knowledge_turn_releases", TableClass::Carry),
    ("knowledge_releases", TableClass::Carry),
    ("knowledge_bundle_imports", TableClass::Carry),
    ("knowledge_reviews", TableClass::Carry),
    ("knowledge_revisions", TableClass::Carry),
    ("knowledge_shares", TableClass::Carry),
    ("kg_edges", TableClass::Carry),
    ("kg_map_snapshots", TableClass::RuntimeOnly),
    ("kg_map_telemetry", TableClass::Trace),
    ("kg_nodes", TableClass::Carry),
    ("context_hub_pieces", TableClass::Carry),
    ("context_hub_sources", TableClass::Carry),
    ("conversation_change_meta", TableClass::Carry),
    ("conversation_changes", TableClass::Carry),
    ("conversation_epoch_history", TableClass::Carry),
    ("conversation_epochs", TableClass::Carry),
    ("conversation_feed_generations", TableClass::Carry),
    ("conversations", TableClass::Carry),
    ("derived_record_versions", TableClass::Carry),
    ("derived_records", TableClass::Carry),
    ("dream_calibration_checks", TableClass::Carry),
    ("dream_internal_knowledge", TableClass::Carry),
    ("dream_exposures", TableClass::Carry),
    ("dream_proposals", TableClass::Carry),
    ("dream_proposal_events", TableClass::Carry),
    ("dream_proposal_usage", TableClass::Carry),
    ("dream_skill_versions", TableClass::Carry),
    ("dream_changes", TableClass::Carry),
    ("dream_checkpoints", TableClass::Carry),
    ("dream_issues", TableClass::Carry),
    ("dream_judge_retries", TableClass::Carry),
    ("dream_priority_sources", TableClass::Carry),
    ("dream_reviews", TableClass::Carry),
    ("dream_tasks", TableClass::Carry),
    ("dream_task_signals", TableClass::Carry),
    // Pending extraction needs the source traces, unlike the completed summaries.
    ("dream_task_refresh", TableClass::Trace),
    ("dream_team_nominations", TableClass::Carry),
    ("dream_learning_agenda", TableClass::Carry),
    ("dream_regression_cases", TableClass::Carry),
    ("dream_research_briefs", TableClass::Carry),
    ("dream_runs", TableClass::Carry),
    ("dream_sim_entries", TableClass::Carry),
    ("dream_skill_checkpoints", TableClass::Carry),
    ("dream_skill_proposals", TableClass::Carry),
    ("dream_skill_skipped_observations", TableClass::Carry),
    ("durable_shells", TableClass::RuntimeOnly),
    // What this machine's network proxy saw: another server learns its own.
    ("egress_hosts", TableClass::ServerIdentity),
    ("epoch_retention_state", TableClass::Carry),
    ("eval_iterations", TableClass::Carry),
    ("eval_prompt_versions", TableClass::Carry),
    ("eval_runs", TableClass::Carry),
    ("eval_suites", TableClass::Carry),
    ("event_trigger_deliveries", TableClass::Carry),
    ("event_trigger_receipts", TableClass::Carry),
    ("agent_loop_occurrences", TableClass::Carry),
    // What this server saw of its connectors' tools: another server pins its own listing.
    ("mcp_tool_pins", TableClass::ServerIdentity),
    ("peer_inbox_runs", TableClass::Carry),
    ("heartbeat_settings", TableClass::Carry),
    ("heartbeat_goals", TableClass::Carry),
    ("heartbeat_checks", TableClass::Carry),
    ("process_wakes", TableClass::RuntimeOnly),
    ("process_launches", TableClass::RuntimeOnly),
    ("peer_assignment_receipts", TableClass::Carry),
    ("event_triggers", TableClass::Carry),
    ("file_read_state", TableClass::RuntimeOnly),
    ("fresh_install_bootstrap", TableClass::Carry),
    ("guidance_measurements", TableClass::Carry),
    ("memory_file_import", TableClass::Carry),
    ("messages", TableClass::Carry),
    ("mission_folders", TableClass::Carry),
    ("observations", TableClass::Carry),
    // The operator's own id travels with the data, so earlier messages stay theirs.
    ("operator", TableClass::Carry),
    ("operator_connect_codes", TableClass::ServerIdentity),
    ("operator_devices", TableClass::ServerIdentity),
    ("operator_message_sources", TableClass::RuntimeOnly),
    ("operator_run_sources", TableClass::RuntimeOnly),
    ("pinned_instructions", TableClass::Carry),
    ("private_instruction_sources", TableClass::Carry),
    ("process_start_operations", TableClass::RuntimeOnly),
    ("prompt_epochs", TableClass::Carry),
    ("reviewed_folders", TableClass::Carry),
    ("run_steering", TableClass::RuntimeOnly),
    ("runtime_logs", TableClass::Trace),
    ("runtime_run_command_admissions", TableClass::RuntimeOnly),
    ("runtime_run_events", TableClass::Trace),
    ("runtime_runs", TableClass::Carry),
    // Snapshots of repositories on this disk, kept as commits in those repositories.
    ("run_checkpoints", TableClass::ServerIdentity),
    // Folders and hosts the sandbox let a bot reach on this machine: paths name this disk.
    ("sandbox_grants", TableClass::ServerIdentity),
    // Each server keeps its own append-only security log and what its watcher last saw.
    ("security_log", TableClass::ServerIdentity),
    ("security_watch_state", TableClass::ServerIdentity),
    ("service_usage", TableClass::Carry),
    ("shell_inflight", TableClass::RuntimeOnly),
    ("shell_reviews", TableClass::Carry),
    ("space_edits", TableClass::Carry),
    ("space_files", TableClass::Carry),
    ("space_local_catalogs", TableClass::Carry),
    ("space_local_entries", TableClass::Carry),
    ("space_local_grants", TableClass::ServerIdentity),
    ("space_local_jobs", TableClass::RuntimeOnly),
    ("space_legacy_imports", TableClass::Carry),
    ("space_results", TableClass::Carry),
    ("spaces", TableClass::Carry),
    ("subscription_quota_cache", TableClass::RuntimeOnly),
    ("team_room_members", TableClass::Carry),
    ("team_room_posts", TableClass::Carry),
    ("team_room_tasks", TableClass::Carry),
    ("team_room_wakes", TableClass::Carry),
    ("group_chats", TableClass::Carry),
    ("group_members", TableClass::Carry),
    ("group_messages", TableClass::Carry),
    ("group_wakes", TableClass::Carry),
    ("team_rooms", TableClass::Carry),
    ("telegram_card_replies", TableClass::Carry),
    ("telegram_cards", TableClass::Carry),
    ("telegram_inbound_messages", TableClass::Carry),
    ("telegram_interactive_messages", TableClass::Carry),
    ("telegram_message_media", TableClass::Carry),
    // A copied workspace must never replay a pending external delivery.
    ("telegram_scheduled_messages", TableClass::RuntimeOnly),
    ("tool_invocations", TableClass::Trace),
    ("tool_logs", TableClass::Trace),
    ("trace_bot_services", TableClass::Trace),
    ("trace_daily_aggregates", TableClass::Carry),
    ("trace_message_links", TableClass::Trace),
    ("trace_purpose_rollups", TableClass::Carry),
    ("trace_request_contexts", TableClass::Trace),
    ("trace_spans", TableClass::Trace),
    ("turn_checkpoints", TableClass::Carry),
    ("update_maintenance", TableClass::RuntimeOnly),
    ("usage_metrics", TableClass::Carry),
    ("user_notifications", TableClass::Carry),
];

/// Full-text indexes: carried with the tables they index (their shadow tables share the prefix).
#[cfg(test)]
pub(crate) const FULL_TEXT_INDEXES: &[&str] = &["derived_records_fts", "messages_fts"];

/// Columns that may hold a path inside the runtime home; an import moves them to its own home.
/// Only values under the old home change, so a folder outside it (a linked Space) stays as it is.
pub(crate) const PATH_COLUMNS: &[(&str, &str)] = &[
    ("spaces", "path"),
    ("mission_folders", "folder"),
    ("mission_folders", "retired_folder"),
    ("space_results", "path"),
    ("reviewed_folders", "folder"),
];

/// Runtime-home folders a bundle carries whole: the bots' workspaces, skills, documents and work
/// folder, and the folders of Spaces RushDino manages.
pub(crate) const CARRIED_DIRS: &[&str] = &["agents", "skills", "documents", "work", "space-files"];

/// Runtime-home entries that stay with the server that has them. Together with
/// [`CARRIED_DIRS`], `config.toml`, `credentials.toml` and the database, this names every entry
/// `rushdino init` makes (checked by the tests).
#[cfg(test)]
pub(crate) const SERVER_ONLY_ENTRIES: &[&str] = &[
    "logs",
    "updates",
    "service",
    "tools",
    "browser",
    "background-processes",
    "model-catalogs",
    "upload-staging",
    super::DIR,
];

pub(crate) fn class_of(table: &str) -> Option<TableClass> {
    TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, class)| *class)
}

/// Whether `table` is a full-text index or one of its shadow tables.
#[cfg(test)]
pub(crate) fn is_full_text(table: &str) -> bool {
    FULL_TEXT_INDEXES.iter().any(|index| {
        table == *index
            || table
                .strip_prefix(index)
                .is_some_and(|rest| rest.starts_with('_'))
    })
}

#[cfg(test)]
#[path = "classify_tests.rs"]
mod tests;
