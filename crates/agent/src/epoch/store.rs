use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::{config::PromptConfig, AppError, Result};

use super::{Epoch, EpochSnapshot, PromptVariant};

const EPOCH_COLUMNS: &str = "e.id, e.digest, e.layers_json, e.agents_json, e.tool_digest";

pub struct EpochStore {
    pub(super) pool: Arc<SqlitePool>,
    cache_ttl: Duration,
    settled: Mutex<HashMap<String, Settled>>,
}

/// A conversation's prompt as it stood when its last turn ended.
struct Settled {
    digest: String,
    at: Instant,
}

pub struct ConversationBinding {
    pub epoch: Epoch,
    pub bound_at: DateTime<Utc>,
    pub variant: PromptVariant,
}

impl EpochStore {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            cache_ttl: Duration::from_secs(PromptConfig::default().cache_ttl_secs),
            settled: Mutex::default(),
        }
    }

    pub fn with_cache_ttl(mut self, cache_ttl: Duration) -> Self {
        self.cache_ttl = cache_ttl;
        self
    }

    /// The conversation's Epoch for the next request: its bound one while nothing in the prompt has
    /// changed, else a fresh one, so a change takes effect with the next message and a request
    /// already running keeps the Epoch it started with.
    pub async fn conversation_epoch(
        &self,
        conversation_id: &str,
        variant: PromptVariant,
        fresh: EpochSnapshot,
    ) -> Result<Epoch> {
        if let Some(binding) = self.conversation_binding(conversation_id).await? {
            if self.keeps(conversation_id, &binding, variant, &fresh) {
                return Ok(binding.epoch);
            }
        }
        self.rebind_conversation(conversation_id, variant, fresh)
            .await
    }

    /// Whether the conversation's next request keeps its bound Epoch: the prompt is unchanged, or
    /// only its own agent changed it during the last turn while the provider still caches the
    /// prompt, which the agent saw happen. A change to the agents or the tools is never held back,
    /// since delegation and tool calls go by the Epoch's lists.
    pub(crate) fn keeps(
        &self,
        conversation_id: &str,
        binding: &ConversationBinding,
        variant: PromptVariant,
        fresh: &EpochSnapshot,
    ) -> bool {
        if binding.variant != variant {
            return false;
        }
        let digest = fresh.digest();
        if binding.epoch.digest == digest {
            return true;
        }
        let bound = &binding.epoch.snapshot;
        if fresh.agents != bound.agents || fresh.tool_digest != bound.tool_digest {
            return false;
        }
        self.settled
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(conversation_id)
            .is_some_and(|settled| {
                settled.digest == digest && settled.at.elapsed() < self.cache_ttl
            })
    }

    /// Records the prompt a turn ended with, so the next message can tell what the conversation's
    /// own agent changed from what was changed elsewhere.
    pub(crate) fn settle(&self, conversation_id: &str, digest: String) {
        let mut settled = self
            .settled
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        settled.retain(|_, entry| entry.at.elapsed() < self.cache_ttl);
        settled.insert(
            conversation_id.to_owned(),
            Settled {
                digest,
                at: Instant::now(),
            },
        );
    }

    /// Drops what `settle` recorded; the next message takes up any change.
    pub(crate) fn forget_settled(&self, conversation_id: &str) {
        self.settled
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(conversation_id);
    }

    pub async fn rebind_conversation(
        &self,
        conversation_id: &str,
        variant: PromptVariant,
        fresh: EpochSnapshot,
    ) -> Result<Epoch> {
        let epoch = self.capture(fresh).await?;
        self.bind_conversation(conversation_id, &epoch.id, variant)
            .await?;
        Ok(epoch)
    }

    /// Stores `snapshot`, or returns the existing Epoch with the same digest.
    pub async fn capture(&self, snapshot: EpochSnapshot) -> Result<Epoch> {
        let digest = snapshot.digest();
        sqlx::query(
            "INSERT INTO prompt_epochs (id, digest, layers_json, agents_json, tool_digest, created_at, last_used_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(digest) DO UPDATE SET last_used_at = excluded.last_used_at",
        )
        .bind(format!("epoch_{}", uuid::Uuid::new_v4().simple()))
        .bind(&digest)
        .bind(to_json(&snapshot.layers)?)
        .bind(to_json(&snapshot.agents)?)
        .bind(&snapshot.tool_digest)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        let row = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS} FROM prompt_epochs e WHERE e.digest = ?1"
        ))
        .bind(&digest)
        .fetch_one(self.pool.as_ref())
        .await?;
        map_epoch(&row)
    }

    pub async fn epoch(&self, id: &str) -> Result<Epoch> {
        let row = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS} FROM prompt_epochs e WHERE e.id = ?1"
        ))
        .bind(id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("epoch {id}")))?;
        map_epoch(&row)
    }

    pub async fn conversation_binding(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ConversationBinding>> {
        let row = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS}, c.bound_at, c.variant FROM conversation_epochs c JOIN prompt_epochs e ON e.id = c.epoch_id WHERE c.conversation_id = ?1"
        ))
        .bind(conversation_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.map(|row| {
            let bound_at: String = row.get("bound_at");
            let bound_at = DateTime::parse_from_rfc3339(&bound_at)
                .map_err(|e| AppError::Agent(format!("invalid epoch bound_at: {e}")))?
                .with_timezone(&Utc);
            Ok(ConversationBinding {
                epoch: map_epoch(&row)?,
                bound_at,
                variant: PromptVariant::parse(row.get("variant")),
            })
        })
        .transpose()
    }

    pub(crate) async fn bind_conversation(
        &self,
        conversation_id: &str,
        epoch_id: &str,
        variant: PromptVariant,
    ) -> Result<()> {
        let bound_at = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO conversation_epochs (conversation_id, epoch_id, bound_at, variant) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(conversation_id) DO UPDATE SET epoch_id = excluded.epoch_id, bound_at = excluded.bound_at, variant = excluded.variant",
        )
        .bind(conversation_id)
        .bind(epoch_id)
        .bind(&bound_at)
        .bind(variant.as_str())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO conversation_epoch_history (conversation_id, epoch_id, bound_at)
             SELECT ?1, ?2, ?3 WHERE COALESCE((SELECT epoch_id FROM conversation_epoch_history
               WHERE conversation_id = ?1 ORDER BY bound_at DESC, rowid DESC LIMIT 1), '') <> ?2",
        )
        .bind(conversation_id)
        .bind(epoch_id)
        .bind(&bound_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, epoch_id: &str) -> Result<Option<Epoch>> {
        let row = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS} FROM prompt_epochs e WHERE e.id = ?1"
        ))
        .bind(epoch_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.as_ref().map(map_epoch).transpose()
    }

    /// Epochs the conversation has been bound to, oldest first, with bound time.
    pub async fn conversation_history(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<(Epoch, String)>> {
        let rows = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS}, h.bound_at FROM conversation_epoch_history h \
             JOIN prompt_epochs e ON e.id = h.epoch_id WHERE h.conversation_id = ?1 \
             ORDER BY h.bound_at, h.rowid"
        ))
        .bind(conversation_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter()
            .map(|row| Ok((map_epoch(row)?, row.try_get("bound_at")?)))
            .collect()
    }

    /// The Plan run's Epoch with its bound time; a run keeps one Epoch.
    pub async fn plan_run_history(&self, plan_id: &str) -> Result<Vec<(Epoch, String)>> {
        let rows = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS}, p.bound_at FROM plan_run_epochs p \
             JOIN prompt_epochs e ON e.id = p.epoch_id WHERE p.plan_id = ?1"
        ))
        .bind(plan_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        rows.iter()
            .map(|row| Ok((map_epoch(row)?, row.try_get("bound_at")?)))
            .collect()
    }

    /// Binds `epoch_id` to the Plan run unless it already has one; returns the bound Epoch.
    pub async fn bind_plan_run_once(&self, plan_id: &str, epoch_id: &str) -> Result<Epoch> {
        sqlx::query(
            "INSERT OR IGNORE INTO plan_run_epochs (plan_id, epoch_id, bound_at) VALUES (?1, ?2, ?3)",
        )
        .bind(plan_id)
        .bind(epoch_id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        self.plan_run_epoch(plan_id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("plan run epoch {plan_id}")))
    }

    pub async fn plan_run_epoch(&self, plan_id: &str) -> Result<Option<Epoch>> {
        let row = sqlx::query(&format!(
            "SELECT {EPOCH_COLUMNS} FROM plan_run_epochs p JOIN prompt_epochs e ON e.id = p.epoch_id WHERE p.plan_id = ?1"
        ))
        .bind(plan_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        row.as_ref().map(map_epoch).transpose()
    }

    pub async fn plan_run_epoch_id(&self, plan_id: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT epoch_id FROM plan_run_epochs WHERE plan_id = ?1")
                .bind(plan_id)
                .fetch_optional(self.pool.as_ref())
                .await?,
        )
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| AppError::Agent(format!("epoch encode: {e}")))
}

fn map_epoch(row: &SqliteRow) -> Result<Epoch> {
    let decode = |column: &str| -> Result<String> { Ok(row.try_get::<String, _>(column)?) };
    let layers = serde_json::from_str(&decode("layers_json")?)
        .map_err(|e| AppError::Agent(format!("epoch layers decode: {e}")))?;
    let agents = serde_json::from_str(&decode("agents_json")?)
        .map_err(|e| AppError::Agent(format!("epoch agents decode: {e}")))?;
    Ok(Epoch {
        id: decode("id")?,
        digest: decode("digest")?,
        snapshot: EpochSnapshot {
            layers,
            agents,
            tool_digest: decode("tool_digest")?,
        },
    })
}
