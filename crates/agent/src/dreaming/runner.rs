//! Agentic nightly dream runner: prunes stale memories, checks for new work, runs a bounded
//! ReAct pass over `prompts/dream.md` with dedicated `dreaming::tools`, and logs `dream_runs`.
use chrono::{DateTime, Utc};
use rushdino_common::{
    Result,
    models::{Message, Role},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    store::DreamStore,
    tools::dream_registry,
    types::{DreamConfig, DreamRun, DreamStatus},
};
use crate::{
    constants::{BACKGROUND_MAX_TOKENS, DREAM_AUTHOR, MEMORY_MAX_SEARCH_LIMIT},
    guard::ToolGuard,
    memory::{MemoryItem, MemoryKind, MemoryStore, MemoryTier},
    react_loop::{self, LoopConfig, ModelClient},
    session::{CompactionConfig, SessionMeta, SessionStore},
};

/// System prompt for the nightly agentic dreamer compiled from `prompts/dream.md`.
pub const DREAM_SYSTEM_PROMPT: &str = include_str!("../prompts/dream.md");

/// Orchestrates one nightly or manual dream consolidation cycle.
#[derive(Clone)]
pub struct DreamRunner {
    sessions: SessionStore,
    memory: MemoryStore,
}

impl DreamRunner {
    pub fn new(sessions: SessionStore, memory: MemoryStore) -> Self {
        Self { sessions, memory }
    }

    /// Executes one full dream cycle and returns the persisted [`DreamRun`] record.
    pub async fn run(
        &self,
        model: &dyn ModelClient,
        config: &DreamConfig,
        cancel: Option<&CancellationToken>,
    ) -> Result<DreamRun> {
        let dream_store = DreamStore::from_pool(self.sessions.pool().clone()).await?;
        let since = dream_store
            .latest_completed()
            .await?
            .and_then(|r| r.finished_at.or(Some(r.started_at)));

        let run = dream_store.begin().await?;
        let started_at = run.started_at;

        let result = self
            .execute_cycle(model, config, since, started_at, cancel)
            .await;

        match result {
            Ok(CycleReport::Skipped { pruned }) => {
                dream_store
                    .finish(
                        &run.id,
                        DreamStatus::Skipped,
                        0,
                        0,
                        pruned,
                        Some("No new memories or sessions to consolidate."),
                    )
                    .await
            }
            Ok(CycleReport::Completed {
                episodes_processed,
                rules_upserted,
                memories_pruned,
                summary,
            }) => {
                dream_store
                    .finish(
                        &run.id,
                        DreamStatus::Completed,
                        episodes_processed,
                        rules_upserted,
                        memories_pruned,
                        Some(&summary),
                    )
                    .await
            }
            Err(err) => {
                let msg = err.to_string();
                let _ = dream_store
                    .finish(&run.id, DreamStatus::Failed, 0, 0, 0, Some(&msg))
                    .await;
                Err(err)
            }
        }
    }

    async fn execute_cycle(
        &self,
        model: &dyn ModelClient,
        config: &DreamConfig,
        since: Option<DateTime<Utc>>,
        started_at: DateTime<Utc>,
        cancel: Option<&CancellationToken>,
    ) -> Result<CycleReport> {
        // Phase 1: deterministic decay pruning (0 LLM tokens).
        let pruned_report = self
            .memory
            .prune_stale(config.episode_ttl_days, config.rule_decay_days)
            .await?;
        let decayed = pruned_report.episodes_pruned + pruned_report.rules_pruned;

        // Phase 2: gather pending episodes from finished sessions, active rules, and finished
        // bot timelines updated since the previous dream.
        let pending_episodes = self
            .memory
            .list_pending_episodes(MEMORY_MAX_SEARCH_LIMIT)
            .await?;
        let active_rules = self
            .memory
            .list_active(None, Some(MemoryTier::Rule), None, MEMORY_MAX_SEARCH_LIMIT)
            .await?;
        let recent_sessions = self.sessions.list_sessions_updated_since(since, 20).await?;

        let profile_count = active_rules
            .iter()
            .filter(|m| m.kind == MemoryKind::Profile)
            .count();
        let needs_compression = active_rules.len() > config.max_active_rules
            || profile_count > config.max_profile_rules;

        if pending_episodes.is_empty() && recent_sessions.is_empty() && !needs_compression {
            return Ok(CycleReport::Skipped { pruned: decayed });
        }

        let episodes_processed = pending_episodes.len();

        // Phase 3: bounded agentic ReAct loop with strictly dedicated dreaming tools.
        let registry = dream_registry(self.sessions.clone(), self.memory.clone(), since);

        let briefing = build_briefing(
            since,
            &pending_episodes,
            &active_rules,
            &recent_sessions,
            config,
        );
        let messages = vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                DREAM_SYSTEM_PROMPT,
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, briefing),
        ];

        let loop_cfg = LoopConfig {
            model: config.model.clone(),
            max_steps: config.max_steps,
            temperature: Some(config.temperature),
            compact_threshold: Some(CompactionConfig::threshold_for_window(
                config.context_window,
            )),
            max_total_tokens: Some(BACKGROUND_MAX_TOKENS),
            ..LoopConfig::default()
        };
        let guarded = ToolGuard::for_turn(std::sync::Arc::new(registry), None, true);
        let outcome = react_loop::run(model, &guarded, messages, &loop_cfg, cancel, None).await?;

        let rules_upserted = self
            .memory
            .count_rules_touched_since(DREAM_AUTHOR, started_at)
            .await?;
        let total_archived = self.memory.count_archived_since(started_at).await?;
        let summary = match outcome.response.content.trim() {
            "" => "Dream consolidation finished.".to_owned(),
            text => text.to_owned(),
        };

        Ok(CycleReport::Completed {
            episodes_processed,
            rules_upserted,
            memories_pruned: total_archived.max(decayed),
            summary,
        })
    }
}

enum CycleReport {
    Skipped {
        pruned: usize,
    },
    Completed {
        episodes_processed: usize,
        rules_upserted: usize,
        memories_pruned: usize,
        summary: String,
    },
}

fn build_briefing(
    since: Option<DateTime<Utc>>,
    recent_memories: &[MemoryItem],
    active_rules: &[MemoryItem],
    recent_sessions: &[SessionMeta],
    config: &DreamConfig,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Consolidation window: since={}\nCaps: max_active_rules={}, max_profile_rules={}\n\n",
        since
            .map(|ts| ts.to_rfc3339())
            .unwrap_or_else(|| "beginning".to_owned()),
        config.max_active_rules,
        config.max_profile_rules,
    ));

    out.push_str("## Pending Episodes (from finished sessions)\n");
    if recent_memories.is_empty() {
        out.push_str("(none)\n");
    } else {
        for m in recent_memories {
            let anchor = match (m.session_id.as_deref(), m.source_seq) {
                (Some(sid), Some(seq)) => format!(" · session={sid} · seq={seq}"),
                (Some(sid), None) => format!(" · session={sid}"),
                _ => String::new(),
            };
            out.push_str(&format!(
                "- [{}] ({} · {} · owner={} · by {} · evidence={} · uses={}{anchor}) {}: {}\n",
                m.id,
                m.tier,
                m.kind,
                m.owner,
                m.author,
                m.evidence_count,
                m.use_count,
                m.title,
                m.content
            ));
        }
    }

    out.push_str("\n## Current Active Rules\n");
    if active_rules.is_empty() {
        out.push_str("(none)\n");
    } else {
        for r in active_rules {
            out.push_str(&format!(
                "- [{}] ({} · owner={} · by {} · evidence={} · uses={}) {}: {}\n",
                r.id, r.kind, r.owner, r.author, r.evidence_count, r.use_count, r.title, r.content
            ));
        }
    }

    out.push_str("\n## Active Bot Timelines Since Last Dream\n");
    if recent_sessions.is_empty() {
        out.push_str("(none)\n");
    } else {
        for s in recent_sessions {
            let title = if s.title.trim().is_empty() {
                "(untitled)"
            } else {
                s.title.trim()
            };
            out.push_str(&format!(
                "- {} | bot={} | title={} | updated={}\n",
                s.id,
                s.bot_id,
                title,
                s.updated_at.to_rfc3339()
            ));
        }
    }
    out
}
