//! Dreaming (ADR 0035): the background Dreamer is the only writer of derived Memory and
//! Guidance. A dream reads what changed in its scope since its checkpoint;
//! every write is transactional with its checkpoint, so an interrupted dream
//! resumes without duplicate effects.
use rushdino_workspace_hack as _;

mod chat_memory;
mod checks;
mod comprehend;
mod consolidate;
pub(crate) mod experience;
mod experience_sources;
mod gather;
pub(crate) mod idle_gate;
pub mod impact;
mod issues;
pub mod judge;
mod private_pins;
pub mod records;
pub(crate) mod routing;
pub mod runs;
pub mod schedule;
pub mod signals;
pub use rushdino_agent::tracing::dream_telemetry as telemetry;

use std::sync::Arc;

use rushdino_common::{config::DreamingConfig, Result};
use rushdino_context::MaintenanceReport;
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

use consolidate::{Consolidated, Consolidator};
use gather::{Gathered, Gatherer};
pub use runs::{Checkpoint, DreamRun, DreamStatus};
use rushdino_agent::{
    agent_manager::{AgentManager, MAIN_BOT_SLUG},
    background_model::BackgroundModels,
    jev::JevClient,
    tracing::{scope, Purpose, SpanKind, SpanStart, TraceContext, TraceStore},
};

/// Refresh deterministic task diagnostics after request traces settle. No provider access.
pub async fn collect_task_signals(pool: &SqlitePool) -> Result<()> {
    issues::collect_if_dirty(pool).await
}

pub(crate) fn target_scope_for_bot(bot_id: &str) -> String {
    if bot_id == MAIN_BOT_SLUG {
        MAIN_BOT_SLUG.to_owned()
    } else {
        format!("agent:{bot_id}")
    }
}

/// Flushes staged Dreaming changes for bots that are now sleeping past `cooldown_minutes`.
pub async fn flush_staged_changes(pool: &SqlitePool, cooldown_minutes: u32) -> Result<usize> {
    idle_gate::flush_staged_for_idle_bots(
        pool,
        chrono::Duration::minutes(i64::from(cooldown_minutes)),
        chrono::Utc::now(),
    )
    .await
}

#[derive(Clone)]
pub struct Dreamer {
    pool: Arc<SqlitePool>,
    jev: Option<Arc<JevClient>>,
    decisions: Option<Arc<judge::DecisionsClient>>,
    tracer: Arc<TraceStore>,
    background: BackgroundModels,
    bots: Arc<AgentManager>,
    /// Main's base prompt without guidance/pins, for comprehension tests.
    base_prompt: Arc<String>,
    /// The longest a Pinned instruction may be, as Main's pins are bounded.
    pin_max_chars: usize,
    /// Runtime safety guards (daily/weekly spend budgets).
    safety: Arc<rushdino_agent::safety::Safety>,
}

/// Why a dream ended, when it did not complete.
type Outcome = (DreamStatus, Option<String>);

impl Dreamer {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        pool: Arc<SqlitePool>,
        jev: Option<Arc<JevClient>>,
        decisions: Option<Arc<judge::DecisionsClient>>,
        tracer: Arc<TraceStore>,
        background: BackgroundModels,
        bots: Arc<AgentManager>,
        base_prompt: Arc<String>,
        pin_max_chars: usize,
        safety: Arc<rushdino_agent::safety::Safety>,
    ) -> Self {
        Self {
            pool,
            jev,
            decisions,
            tracer,
            background,
            bots,
            base_prompt,
            pin_max_chars,
            safety,
        }
    }

    /// Construct a `Dreamer` from an `AgentEngine`'s shared dependencies.
    pub fn from_engine(engine: &rushdino_agent::AgentEngine) -> Self {
        let parts = engine.dreamer_parts();
        Self::new(
            parts.pool,
            parts.jev,
            parts.decisions,
            parts.tracer,
            parts.background,
            parts.agent_manager,
            parts.base_prompt,
            parts.pinned_instructions_max_chars,
            parts.safety,
        )
    }

    /// Dreams to completion and returns the finished run; refuses while one is running.
    pub async fn run(&self, settings: DreamingConfig) -> Result<DreamRun> {
        let run = runs::begin(&self.pool).await?;
        self.execute(&run.id, &settings).await;
        runs::get(&self.pool, &run.id).await
    }

    async fn execute(&self, id: &str, settings: &DreamingConfig) {
        let dreamed = Box::pin(self.dream(id, settings)).await;
        let (status, mut detail) = match dreamed {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::warn!(%error, "dream failed");
                (DreamStatus::Failed, Some(error.to_string()))
            }
        };
        if status == DreamStatus::Completed {
            match sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM dream_judge_retries")
                .fetch_one(self.pool.as_ref())
                .await
            {
                Ok(count) if count > 0 => {
                    let pending = format!("pending evaluations for a later dream: {count}");
                    detail = Some(
                        detail
                            .map_or_else(|| pending.clone(), |prior| format!("{prior}. {pending}")),
                    );
                }
                Err(error) => {
                    tracing::warn!(dream = id, %error, "could not count pending evaluations")
                }
                _ => {}
            }
        }
        if let Err(error) = runs::finish(&self.pool, id, status, detail.as_deref()).await {
            tracing::warn!(dream = id, %error, "dream outcome not saved");
        }
    }

    async fn dream(&self, id: &str, settings: &DreamingConfig) -> Result<Outcome> {
        flush_staged_changes(&self.pool, settings.idle_commit_cooldown_minutes).await?;
        collect_task_signals(&self.pool).await?;
        if let Err(error) = maintain_context_graph(&self.pool).await {
            tracing::warn!(%error, "context graph maintenance deferred");
        }
        issues::sync_changes(&self.pool).await?;
        let queued = issues::pending(&self.pool).await?;
        let checkpoint = runs::checkpoint(&self.pool).await?;
        let latest = latest(&self.pool).await?;
        let experience_pending = experience_sources::has_pending(&self.pool).await?;
        let experience_ready =
            settings.max_operations > 0 && settings.token_budget / 2 >= experience::RESERVE;
        let chat_memory_pending = settings.max_operations > 0
            && settings.token_budget / 2 >= chat_memory::RESERVE
            && chat_memory::has_pending(&self.pool).await?;
        let pending_judgments: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dream_judge_retries)")
                .fetch_one(self.pool.as_ref())
                .await?;
        let has_work = queued
            || pending_judgments
            || (experience_pending && experience_ready)
            || chat_memory_pending
            || latest.is_beyond(&checkpoint);
        let skipped = || {
            Ok((
                DreamStatus::Skipped,
                Some(if experience_pending && !experience_ready {
                    "personal experience waits for a larger token or operation budget".to_owned()
                } else {
                    "nothing new since the checkpoint".to_owned()
                }),
            ))
        };
        // Skip idle installs before probing subscription CLIs. An active rule can still
        // need a regression check when its owner's available model has changed.
        if !has_work && records::active_guidance(&self.pool).await?.is_empty() {
            return skipped();
        }
        let choices = routing::DreamChoices::resolve(&self.background, &self.bots).await;
        let routes = routing::DreamRoutes::new(
            &choices,
            self.jev.as_deref(),
            self.decisions.as_deref(),
            &self.pool,
            id,
            settings.token_budget,
        );
        if !has_work && !records::stale_regressions(&self.pool, &routes).await? {
            return skipped();
        }
        if let Err(err) = self.safety.check_spend_budget().await {
            return Ok((
                DreamStatus::Deferred,
                Some(format!("spend budget reached; dreaming deferred: {err}")),
            ));
        }
        let name = "dream";
        let trace = TraceContext::root(
            self.tracer.clone(),
            Uuid::new_v4().to_string(),
            routes
                .get(MAIN_BOT_SLUG)
                .map(|route| route.choice.trace_identity())
                .unwrap_or_default(),
            SpanStart {
                attributes: Some(json!({"purpose": Purpose::Dreaming.as_str(), "dreamId": id})),
                ..SpanStart::new(SpanKind::Request, name)
            },
        );
        runs::set_trace(&self.pool, id, &trace.trace_id).await?;
        // Nested provider and consolidation futures are large in debug builds.
        // Pass pointers through the tracing scopes to keep worker stack use bounded.
        let stages = Box::pin(async {
            let remaining = if queued {
                (settings.token_budget / 4)
                    .max(1)
                    .min(settings.token_budget)
            } else {
                settings.token_budget
            };
            if remaining == 0 {
                return Ok(over_budget());
            }
            let gatherer = Gatherer {
                pool: &self.pool,
                routes: &routes,
                dream_id: id,
                token_budget: remaining,
            };
            let more = matches!(gatherer.run(checkpoint).await?, Gathered::OverBudget);
            if runs::get(&self.pool, id).await?.observations > 0 {
                issues::collect_if_dirty(&self.pool).await?;
            }
            let prioritized = queued || issues::pending(&self.pool).await?;
            if prioritized {
                issues::Investigator {
                    pool: &self.pool,
                    routes: &routes,
                    dream: id,
                    budget: settings.token_budget,
                    max_items: settings.max_operations,
                }
                .run()
                .await?;
            }
            let before_maintenance = runs::spent(&self.pool, id).await?;
            if before_maintenance >= settings.token_budget {
                return Ok(over_budget());
            }
            // Use spare capacity on quiet nights. Reserve validation headroom on busy nights.
            let maintenance = settings
                .token_budget
                .saturating_sub(before_maintenance)
                .min(if prioritized {
                    settings.token_budget / 10
                } else {
                    settings.token_budget.saturating_mul(3) / 4
                });
            match (experience::Distiller {
                pool: &self.pool,
                routes: &routes,
                dream_id: id,
                budget: maintenance.min(settings.token_budget / 2),
                max_operations: settings.max_operations,
            })
            .run()
            .await
            {
                Ok(count) => tracing::debug!(
                    dream = id,
                    reviewed = count,
                    "personal experience stage finished"
                ),
                Err(error) => tracing::warn!(dream = id, %error, "experience stage failed"),
            }
            let consolidator = Consolidator {
                pool: &self.pool,
                routes: &routes,
                scope_bot: routes.main_id(),
                base_prompt: &self.base_prompt,
                dream_id: id,
                max_operations: settings.max_operations,
                token_budget: settings.token_budget,
                pin_max_chars: self.pin_max_chars,
                idle_commit_cooldown_minutes: settings.idle_commit_cooldown_minutes,
            };
            consolidator.rerun_regressions().await?;
            let after = runs::checkpoint(&self.pool).await?.observation_sequence;
            let outcome = match Box::pin(consolidator.run(after)).await? {
                Consolidated::Done => (DreamStatus::Completed, None),
                Consolidated::Bounded => bounded(settings),
                Consolidated::OverBudget => return Ok(over_budget()),
            };
            issues::sync_changes(&self.pool).await?;
            if more || runs::spent(&self.pool, id).await? >= settings.token_budget {
                return Ok(over_budget());
            }
            // Tidy with spare capacity after validation, including nights with a busy queue.
            let spent = runs::spent(&self.pool, id).await?;
            match (chat_memory::Tidier {
                pool: &self.pool,
                routes: &routes,
                dream_id: id,
                budget: settings
                    .token_budget
                    .saturating_sub(spent)
                    .min(settings.token_budget / 2),
                max_operations: settings.max_operations,
            })
            .run()
            .await
            {
                Ok(count) => {
                    tracing::debug!(dream = id, chats = count, "chat memory stage finished")
                }
                Err(error) => tracing::warn!(dream = id, %error, "chat memory stage failed"),
            }
            Ok(outcome)
        });
        let outcome: Result<Outcome> = scope::within(Some(&trace), stages).await;
        match &outcome {
            Ok(_) => trace.finish_ok(None),
            Err(error) => trace.finish_error(Some(&error.to_string())),
        }
        outcome
    }
}

fn bounded(settings: &DreamingConfig) -> Outcome {
    (
        DreamStatus::Completed,
        Some(format!(
            "stopped at {} operations; the rest waits for the next dream",
            settings.max_operations
        )),
    )
}

fn over_budget() -> Outcome {
    (
        DreamStatus::Completed,
        Some("stopped at the token budget; the rest waits for the next dream".to_owned()),
    )
}

impl Checkpoint {
    fn is_beyond(&self, other: &Checkpoint) -> bool {
        self.message_rowid > other.message_rowid
            || self.tool_rowid > other.tool_rowid
            || self.observation_sequence > other.observation_sequence
    }
}

/// The JSON object a model reply embeds: the text from its first `{` to its last `}`.
fn embedded_json(content: &str) -> Option<&str> {
    match (content.find('{'), content.rfind('}')) {
        (Some(start), Some(end)) if start < end => Some(&content[start..=end]),
        _ => None,
    }
}

/// Operator conversations, which the dream reads; never outside channels or event triggers.
pub(crate) const CONVERSATIONS: &str =
    "SELECT id FROM conversations WHERE (kind='user' AND (source IN ('desktop','session') \
      OR (source='desktop_peer' AND owner_id='local' AND parent_id IS NULL \
          AND id IN (SELECT 'desktop-peer:' || id FROM bots WHERE is_main=0)) \
      OR (source='telegram_dm' AND id LIKE 'telegram-dm:' || COALESCE((SELECT id FROM bots WHERE is_main=1), 'main') || ':%'))) \
     OR (kind='agent' AND id NOT LIKE 'inbox-%@channel-%' AND id NOT LIKE 'inbox-%@trigger-%')";

/// Messages in operator conversations.
pub(crate) fn messages_of() -> String {
    // Legacy Home mirrors are already gathered through their original inbox.
    format!("conversation_id IN ({CONVERSATIONS}) AND id NOT GLOB 'desktop-inbox:*'")
}

/// The newest message, tool failure and Observation of `scope`.
async fn latest(pool: &SqlitePool) -> Result<Checkpoint> {
    let message_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM messages WHERE {}",
        messages_of()
    ))
    .fetch_one(pool)
    .await?;
    let tool_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM tool_invocations \
         WHERE status IN ('failed','blocked') AND conversation_id IN ({CONVERSATIONS})"
    ))
    .fetch_one(pool)
    .await?;
    let observation_sequence = latest_observation(pool).await?;
    Ok(Checkpoint {
        message_rowid,
        tool_rowid,
        observation_sequence,
    })
}

async fn latest_observation(pool: &SqlitePool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COALESCE(MAX(sequence),0) FROM observations")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn maintain_context_graph(pool: &SqlitePool) -> Result<MaintenanceReport> {
    rushdino_context::maintain_context_graph(pool, 5, 0.05).await
}
