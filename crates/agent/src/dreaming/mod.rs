//! Dreaming (ADR 0035): the background Dreamer is the only writer of derived Memory and
//! Guidance. A dream reads what changed in its scope since its checkpoint and stops on the kill
//! switch; every write is transactional with its checkpoint, so a stopped or interrupted dream
//! resumes without duplicate effects.
mod checks;
mod comprehend;
mod consolidate;
mod gather;
mod library;
pub mod measure;
mod raise;
pub mod records;
pub mod runs;
pub mod schedule;
pub mod skill_proposals;

use std::sync::Arc;

use rushdino_common::{config::DreamingConfig, jev::JevClient, Result};
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::{
    background_model::BackgroundModels,
    epoch::PromptVariant,
    library::Library,
    safety::{self, KillSwitch},
    system_prompt::PromptLayers,
    tracing::{scope, Purpose, SpanKind, SpanStart, TraceContext, TraceStore},
};
use consolidate::{Consolidated, Consolidator};
use gather::{Gathered, Gatherer};
pub use runs::{Checkpoint, DreamRun, DreamScope, DreamStatus, DreamTrigger};

#[derive(Clone)]
pub struct Dreamer {
    pool: Arc<SqlitePool>,
    kill: Arc<KillSwitch>,
    jev: Option<Arc<JevClient>>,
    tracer: Arc<TraceStore>,
    background: BackgroundModels,
    /// Main's prompt as its next Epoch would freeze it, for the comprehension test.
    epoch: Arc<PromptLayers>,
    /// The runtime home, whose Project Libraries Project dreams keep.
    home: std::path::PathBuf,
    /// Applies pending conversation Epochs after this dream (idle maintenance boundary).
    post_dream: Option<Arc<crate::engine::AgentEngine>>,
}

impl crate::engine::AgentEngine {
    /// A Dreamer for `scope`; its comprehension test reads the prompt `scope`'s next Epoch would
    /// freeze: Main's, or the Project Main session's, with its tools, context and Guidance.
    pub async fn dreamer(self: &Arc<Self>, scope: &DreamScope) -> Dreamer {
        let epoch = match scope.project() {
            None => self.current_epoch_snapshot(PromptVariant::Operator).await,
            Some(project) => self.project_main_snapshot(project).await,
        };
        Dreamer {
            pool: self.pool.clone(),
            kill: self.safety.kill_switch.clone(),
            jev: self.jev.clone(),
            tracer: self.tracer.clone(),
            background: self.background.clone(),
            epoch: Arc::new(epoch.layers),
            home: self.memory.root().clone(),
            post_dream: Some(Arc::clone(self)),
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
        let run = self.begin(&scope, trigger).await?;
        let dreamer = self.clone();
        let id = run.id.clone();
        tokio::spawn(async move { dreamer.execute(&scope, &id, &settings).await });
        Ok(run)
    }

    /// Dreams `scope` to its end and returns the finished run; refuses while one is running.
    pub async fn run(
        &self,
        scope: DreamScope,
        trigger: DreamTrigger,
        settings: DreamingConfig,
    ) -> Result<DreamRun> {
        let run = self.begin(&scope, trigger).await?;
        self.execute(&scope, &run.id, &settings).await;
        runs::get(&self.pool, &run.id).await
    }

    async fn begin(&self, scope: &DreamScope, trigger: DreamTrigger) -> Result<DreamRun> {
        if let Some(project) = scope.project() {
            let known: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)")
                    .bind(project)
                    .fetch_one(self.pool.as_ref())
                    .await?;
            if !known {
                return Err(rushdino_common::AppError::NotFound(format!(
                    "project {project}"
                )));
            }
        }
        runs::begin(&self.pool, scope, trigger).await
    }

    async fn execute(&self, scope: &DreamScope, id: &str, settings: &DreamingConfig) {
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
        if let Some(engine) = self.post_dream.as_ref() {
            engine.invalidate_pending_epoch_cache();
            match engine.apply_pending_conversation_epochs().await {
                Ok(refreshed) if !refreshed.is_empty() => {
                    tracing::info!(count = refreshed.len(), "pending prompt epochs applied after dream");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "pending prompt epoch apply after dream failed"),
            }
        }
    }

    async fn dream(
        &self,
        scope: &DreamScope,
        id: &str,
        settings: &DreamingConfig,
    ) -> Result<Outcome> {
        records::expire(&self.pool, scope, settings.approval_expiry_hours).await?;
        let checkpoint = runs::checkpoint(&self.pool, scope).await?;
        let latest = latest(&self.pool, scope).await?;
        let runtime = self.background.runtime().await;
        let library_behind = scope.project().is_some()
            && latest.observation_sequence > runs::library_sequence(&self.pool, scope).await?;
        let questions = crate::main_questions::MainQuestions::new((*self.pool).clone());
        let questions_behind = questions.latest(scope.project()).await?
            > runs::question_sequence(&self.pool, scope).await?;
        if !latest.is_beyond(&checkpoint)
            && !library_behind
            && !questions_behind
            && !skill_proposals::has_ready(
                &self.pool,
                scope,
                &self.home,
                settings.token_budget,
                settings.max_operations,
            )
            .await?
            && !records::stale_regressions(&self.pool, scope, &runtime.model).await?
        {
            return Ok((
                DreamStatus::Skipped,
                Some("nothing new since the checkpoint".to_owned()),
            ));
        }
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
        let outcome: Result<Outcome> = scope::within(Some(&trace), async {
            match gatherer.run(checkpoint).await? {
                Gathered::Deferred(reason) => return Ok((DreamStatus::Deferred, Some(reason))),
                Gathered::OverBudget => return Ok(over_budget()),
                Gathered::Done => {}
            }
            let spent = u64::try_from(runs::get(&self.pool, id).await?.tokens).unwrap_or(0);
            let skill_failure = if let Err(error) = (skill_proposals::Proposer {
                pool: &self.pool,
                home: &self.home,
                provider: &runtime.provider,
                model: &runtime.model,
                dream_id: id,
                scope,
                budget: settings.token_budget.saturating_sub(spent),
                max_operations: settings.max_operations,
            })
            .run()
            .await
            {
                tracing::warn!(dream = id, %error, "skill proposal stage failed");
                true
            } else {
                false
            };
            let measurer = measure::Measurer {
                pool: &self.pool,
                jev: self.jev.as_deref(),
                dream_id: id,
                scope,
                settings,
            };
            if let measure::Measured::Deferred(reason) = measurer.run().await? {
                return Ok((DreamStatus::Deferred, Some(reason)));
            }
            let spent = u64::try_from(runs::get(&self.pool, id).await?.tokens).unwrap_or(0);
            let consolidator = Consolidator {
                pool: &self.pool,
                jev: self.jev.as_deref(),
                provider: &runtime.provider,
                model: &runtime.model,
                epoch: &self.epoch,
                dream_id: id,
                scope,
                max_operations: settings.max_operations,
                token_budget: settings.token_budget.saturating_sub(spent),
            };
            consolidator.rerun_regressions().await?;
            let after = runs::checkpoint(&self.pool, scope)
                .await?
                .observation_sequence;
            let outcome = match consolidator.run(after).await? {
                Consolidated::Done => (DreamStatus::Completed, None),
                Consolidated::Bounded => bounded(settings),
                Consolidated::OverBudget => return Ok(over_budget()),
                Consolidated::Deferred(reason) => return Ok((DreamStatus::Deferred, Some(reason))),
            };
            if let Some(project) = scope.project() {
                let library = Library::new((*self.pool).clone(), self.home.clone(), None);
                let spent = u64::try_from(runs::get(&self.pool, id).await?.tokens).unwrap_or(0);
                let housekept = library::Housekeeper {
                    pool: &self.pool,
                    library: &library,
                    provider: &runtime.provider,
                    model: &runtime.model,
                    dream_id: id,
                    scope,
                    project,
                    recent_hours: settings.recent_document_hours,
                    max_operations: settings.max_operations,
                    token_budget: settings.token_budget.saturating_sub(spent),
                }
                .run()
                .await?;
                match housekept {
                    library::Housekept::Done => {}
                    library::Housekept::Bounded => return Ok(bounded(settings)),
                    library::Housekept::OverBudget => return Ok(over_budget()),
                }
            }
            let outcome = if skill_failure {
                let (status, detail) = outcome;
                let warning = "skill proposal stage failed; see server log";
                (
                    status,
                    Some(detail.map_or_else(
                        || warning.to_owned(),
                        |detail| format!("{detail}; {warning}"),
                    )),
                )
            } else {
                outcome
            };
            Ok(outcome)
        })
        .await;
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

/// Main's global operator conversations, which the global dream reads.
pub(crate) const GLOBAL_CONVERSATIONS: &str = "SELECT id FROM conversations \
     WHERE kind='user' AND project_id IS NULL AND source IN ('desktop','mobile','telegram')";

/// The conversations of the scope whose Project id is bound at `?{n}`: Main's global ones when
/// it is NULL, else every conversation of that Project.
pub(crate) fn conversations_of(n: usize) -> String {
    format!(
        "SELECT id FROM conversations WHERE (?{n} IS NULL AND id IN ({GLOBAL_CONVERSATIONS})) \
         OR project_id=?{n}"
    )
}

/// The messages the user sent a Project from Main's conversation, by id.
const PROJECT_REQUESTS: &str = "SELECT 'project-user-' || run_id FROM runtime_run_projects";

/// The condition on `messages` that keeps what the user and Main said in the scope whose Project
/// id is bound at `?{n}`: for the global dream, Main's global conversations without the requests
/// the user sent a Project; for a Project dream, those requests, the Project's own user
/// conversations and its Project Main session, without the session's copy of a request the
/// user sent.
pub(crate) fn messages_of(n: usize) -> String {
    format!(
        "((?{n} IS NULL AND conversation_id IN ({GLOBAL_CONVERSATIONS}) \
           AND id NOT IN ({PROJECT_REQUESTS})) \
          OR conversation_id IN (SELECT id FROM conversations WHERE project_id=?{n} AND kind='user') \
          OR id IN ({PROJECT_REQUESTS} WHERE project_id=?{n}) \
          OR (conversation_id='project-main-' || ?{n} \
              AND id NOT IN (SELECT 'project-input-' || run_id || '-task' FROM runtime_run_projects \
                  WHERE project_id=?{n} \
                  AND EXISTS (SELECT 1 FROM messages m WHERE m.id='project-user-' || run_id))))"
    )
}

/// The newest message, tool failure and Observation of `scope`.
async fn latest(pool: &SqlitePool, scope: &DreamScope) -> Result<Checkpoint> {
    let message_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM messages WHERE {}",
        messages_of(1)
    ))
    .bind(scope.project())
    .fetch_one(pool)
    .await?;
    let tool_rowid: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(MAX(rowid),0) FROM tool_invocations \
         WHERE status IN ('failed','blocked') AND conversation_id IN ({})",
        conversations_of(1)
    ))
    .bind(scope.project())
    .fetch_one(pool)
    .await?;
    let observation_sequence = latest_observation(pool, scope).await?;
    Ok(Checkpoint {
        message_rowid,
        tool_rowid,
        observation_sequence,
    })
}

async fn latest_observation(pool: &SqlitePool, scope: &DreamScope) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(MAX(sequence),0) FROM observations WHERE project_id IS ?1",
    )
    .bind(scope.project())
    .fetch_one(pool)
    .await?)
}
