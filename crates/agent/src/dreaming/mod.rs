//! Dreaming (ADR 0035): the background Dreamer is the only writer of derived Memory and
//! Guidance. A dream reads what changed in its scope since its checkpoint and stops on the kill
//! switch; every write is transactional with its checkpoint, so a stopped or interrupted dream
//! resumes without duplicate effects.
pub mod runs;
pub mod schedule;

use std::sync::Arc;

use rushdino_common::Result;
use sqlx::SqlitePool;

use crate::safety::{self, KillSwitch};
pub use runs::{Checkpoint, DreamRun, DreamScope, DreamStatus, DreamTrigger};

#[derive(Clone)]
pub struct Dreamer {
    pool: Arc<SqlitePool>,
    kill: Arc<KillSwitch>,
}

impl crate::engine::AgentEngine {
    pub fn dreamer(&self) -> Dreamer {
        Dreamer {
            pool: self.pool.clone(),
            kill: self.safety.kill_switch.clone(),
        }
    }
}

/// Why a dream ended, when it did not complete.
type Outcome = (DreamStatus, Option<String>);

impl Dreamer {
    /// Starts a dream of `scope` in the background; refuses while one is running.
    pub async fn start(&self, scope: DreamScope, trigger: DreamTrigger) -> Result<DreamRun> {
        let run = runs::begin(&self.pool, scope, trigger).await?;
        let dreamer = self.clone();
        let id = run.id.clone();
        tokio::spawn(async move { dreamer.execute(scope, &id).await });
        Ok(run)
    }

    async fn execute(&self, scope: DreamScope, id: &str) {
        let dreamed =
            safety::guarded::killable(self.kill.clone(), self.kill.guard(self.dream(scope, id)))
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

    async fn dream(&self, scope: DreamScope, _id: &str) -> Result<Outcome> {
        let checkpoint = runs::checkpoint(&self.pool, scope).await?;
        let latest = latest(&self.pool, scope).await?;
        if !latest.is_beyond(&checkpoint) {
            return Ok((
                DreamStatus::Skipped,
                Some("nothing new since the checkpoint".to_owned()),
            ));
        }
        let mut tx = self.pool.begin().await?;
        runs::advance(&mut tx, scope, latest).await?;
        tx.commit().await?;
        Ok((DreamStatus::Completed, None))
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
    let observation_sequence: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(sequence),0) FROM observations WHERE project_id IS NULL",
    )
    .fetch_one(pool)
    .await?;
    Ok(Checkpoint {
        message_rowid,
        tool_rowid,
        observation_sequence,
    })
}
