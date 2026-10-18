//! Dreaming (ADR 0035): the background Dreamer is the only writer of derived Memory and
//! Guidance. A dream reads what changed in its scope since its checkpoint and stops on the kill
//! switch; every write is transactional with its checkpoint, so a stopped or interrupted dream
//! resumes without duplicate effects.
mod gather;
pub mod runs;
pub mod schedule;

use std::sync::Arc;

use rushdino_common::{config::DreamingConfig, jev::JevClient, Result};
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    background_model::BackgroundModels,
    safety::{self, KillSwitch},
    tracing::{scope, Purpose, SpanKind, SpanStart, TraceContext, TraceStore},
};
use gather::{Gathered, Gatherer};
pub use runs::{Checkpoint, DreamRun, DreamScope, DreamStatus, DreamTrigger};

#[derive(Clone)]
pub struct Dreamer {
    pool: Arc<SqlitePool>,
    kill: Arc<KillSwitch>,
    jev: Option<Arc<JevClient>>,
    tracer: Arc<TraceStore>,
    background: BackgroundModels,
}

impl crate::engine::AgentEngine {
    pub fn dreamer(&self) -> Dreamer {
        Dreamer {
            pool: self.pool.clone(),
            kill: self.safety.kill_switch.clone(),
            jev: self.jev.clone(),
            tracer: self.tracer.clone(),
            background: self.background.clone(),
        }
    }
}

/// Why a dream ended, when it did not complete.
type Outcome = (DreamStatus, Option<String>);

impl Dreamer {
    /// Starts a dream of `scope` in the background; refuses while one is running.
    pub async fn start(
        &self,
        scope: DreamScope,
        trigger: DreamTrigger,
        settings: DreamingConfig,
    ) -> Result<DreamRun> {
        let run = runs::begin(&self.pool, scope, trigger).await?;
        let dreamer = self.clone();
        let id = run.id.clone();
        tokio::spawn(async move { dreamer.execute(scope, &id, &settings).await });
        Ok(run)
    }

    async fn execute(&self, scope: DreamScope, id: &str, settings: &DreamingConfig) {
        let dreamed = safety::guarded::killable(
            self.kill.clone(),
            self.kill.guard(self.dream(scope, id, settings)),
        )
        .await;
        let (status, detail) = match dreamed {
            Ok(outcome) => outcome,
            Err(error) if safety::is_halted(&error) => (
                DreamStatus::Stopped,
                Some("the kill switch is engaged".to_owned()),
            ),
            Err(error) => {
                tracing::warn!(scope = scope.as_str(), %error, "dream failed");
                (DreamStatus::Failed, Some(error.to_string()))
            }
        };
        if let Err(error) = runs::finish(&self.pool, id, status, detail.as_deref()).await {
            tracing::warn!(dream = id, %error, "dream outcome not saved");
        }
    }

    async fn dream(
        &self,
        scope: DreamScope,
        id: &str,
        settings: &DreamingConfig,
    ) -> Result<Outcome> {
        let checkpoint = runs::checkpoint(&self.pool, scope).await?;
        let latest = latest(&self.pool, scope).await?;
        if !latest.is_beyond(&checkpoint) {
            return Ok((
                DreamStatus::Skipped,
                Some("nothing new since the checkpoint".to_owned()),
            ));
        }
        let runtime = self.background.runtime().await;
        let name = format!("dream: {}", scope.as_str());
        let trace = TraceContext::root(
            self.tracer.clone(),
            Uuid::new_v4().to_string(),
            runtime.trace_identity(),
            SpanStart {
                attributes: Some(json!({"purpose": Purpose::Dreaming.as_str(), "dreamId": id})),
                ..SpanStart::new(SpanKind::Request, &name)
            },
        );
        runs::set_trace(&self.pool, id, &trace.trace_id).await?;
        let gatherer = Gatherer {
            pool: &self.pool,
            jev: self.jev.as_deref(),
            provider: &runtime.provider,
            model: &runtime.model,
            dream_id: id,
            scope,
            token_budget: settings.token_budget,
        };
        let gathered = scope::within(Some(&trace), gatherer.run(checkpoint)).await;
        match &gathered {
            Ok(_) => trace.finish_ok(None),
            Err(error) => trace.finish_error(Some(&error.to_string())),
        }
        Ok(match gathered? {
            Gathered::Deferred(reason) => (DreamStatus::Deferred, Some(reason)),
            Gathered::OverBudget => (
                DreamStatus::Completed,
                Some("stopped at the token budget; the rest waits for the next dream".to_owned()),
            ),
            Gathered::Done => {
                // Consolidating the scope's Observations is the next stage; until it reads
                // them, the dream has seen every one.
                let consolidated = latest_observation(&self.pool, scope).await?;
                let mut tx = self.pool.begin().await?;
                runs::advance(
                    &mut tx,
                    scope,
                    Checkpoint {
                        observation_sequence: consolidated,
                        ..Checkpoint::default()
                    },
                )
                .await?;
                tx.commit().await?;
                (DreamStatus::Completed, None)
            }
        })
    }
}

impl Checkpoint {
    fn is_beyond(&self, other: &Checkpoint) -> bool {
        self.message_rowid > other.message_rowid
            || self.tool_rowid > other.tool_rowid
            || self.observation_sequence > other.observation_sequence
    }
}

/// Main's global operator conversations, which the global dream reads.
pub(crate) const GLOBAL_CONVERSATIONS: &str = "SELECT id FROM conversations \
     WHERE kind='user' AND project_id IS NULL AND source IN ('desktop','mobile','telegram')";

/// The newest message, tool failure and Observation of `scope`.
async fn latest(pool: &SqlitePool, scope: DreamScope) -> Result<Checkpoint> {
    let DreamScope::Global = scope;
    let message_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM messages WHERE conversation_id IN ({GLOBAL_CONVERSATIONS})"
    ))
    .fetch_one(pool)
    .await?;
    let tool_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM tool_invocations \
         WHERE status IN ('failed','blocked') AND conversation_id IN ({GLOBAL_CONVERSATIONS})"
    ))
    .fetch_one(pool)
    .await?;
    let observation_sequence = latest_observation(pool, scope).await?;
    Ok(Checkpoint {
        message_rowid,
        tool_rowid,
        observation_sequence,
    })
}

async fn latest_observation(pool: &SqlitePool, scope: DreamScope) -> Result<i64> {
    let DreamScope::Global = scope;
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(MAX(sequence),0) FROM observations WHERE project_id IS NULL",
    )
    .fetch_one(pool)
    .await?)
}
