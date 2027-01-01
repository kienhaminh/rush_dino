//! SQLite + FTS5 persistence for shared long-term memories.
use std::str::FromStr;

use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result, db};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool, sqlite::SqliteRow};
use uuid::Uuid;

use super::types::{
    MemoryItem, MemoryKind, MemoryQuery, MemoryTier, MemoryUpdate, NewMemory, PruneReport,
};
use crate::constants::{
    MEMORY_DEFAULT_AUTHOR, MEMORY_MAX_CONTENT_CHARS, MEMORY_MAX_SEARCH_LIMIT,
    MEMORY_MAX_TITLE_CHARS, MEMORY_SHARED_OWNER,
};

const SELECT_COLS: &str = "m.id, m.owner, m.author, m.tier, m.kind, m.title, m.content, \
    m.session_id, m.source_seq, m.evidence_count, m.use_count, m.last_used_at, m.superseded_by, m.created_at, m.updated_at";

/// Concrete SQLite-backed memory store sharing `sessions.db`'s [`SqlitePool`].
#[derive(Clone)]
pub struct MemoryStore {
    pool: SqlitePool,
}

impl MemoryStore {
    /// Connects to a SQLite URL (e.g. `sqlite::memory:`) and applies baseline migrations.
    pub async fn connect(database_url: &str) -> Result<Self> {
        let pool = db::open_pool(database_url).await?;
        Self::from_pool(pool).await
    }

    /// Wraps an existing [`SqlitePool`] and ensures baseline migrations are applied.
    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Inserts a new active memory record.
    pub async fn save(&self, entry: NewMemory) -> Result<MemoryItem> {
        let title = validate_text("title", &entry.title, MEMORY_MAX_TITLE_CHARS)?;
        let content = validate_text("content", &entry.content, MEMORY_MAX_CONTENT_CHARS)?;
        let owner = normalize_label(&entry.owner, MEMORY_SHARED_OWNER);
        let author = normalize_label(&entry.author, MEMORY_DEFAULT_AUTHOR);
        let evidence_count = entry.evidence_count.max(1);
        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let now_str = now.to_rfc3339();

        let session_id = entry
            .session_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        sqlx::query(
            "INSERT INTO memories
             (id, owner, author, tier, kind, title, content, session_id, source_seq, evidence_count, use_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?11)",
        )
        .bind(&id)
        .bind(&owner)
        .bind(&author)
        .bind(entry.tier.as_str())
        .bind(entry.kind.as_str())
        .bind(&title)
        .bind(&content)
        .bind(&session_id)
        .bind(entry.source_seq)
        .bind(evidence_count)
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        Ok(MemoryItem {
            id,
            owner,
            author,
            tier: entry.tier,
            kind: entry.kind,
            title,
            content,
            session_id,
            source_seq: entry.source_seq,
            evidence_count,
            use_count: 0,
            last_used_at: None,
            superseded_by: None,
            created_at: now,
            updated_at: now,
        })
    }

    /// Updates fields of an existing active memory record and refreshes its FTS5 entry.
    pub async fn update(&self, id: &str, patch: MemoryUpdate) -> Result<MemoryItem> {
        let existing = self
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("memory '{id}' not found")))?;

        let title = match patch.title {
            Some(raw) => validate_text("title", &raw, MEMORY_MAX_TITLE_CHARS)?,
            None => existing.title,
        };
        let content = match patch.content {
            Some(raw) => validate_text("content", &raw, MEMORY_MAX_CONTENT_CHARS)?,
            None => existing.content,
        };
        let owner = match patch.owner {
            Some(raw) => normalize_label(&raw, MEMORY_SHARED_OWNER),
            None => existing.owner,
        };
        let author = normalize_label(&patch.author, MEMORY_DEFAULT_AUTHOR);
        let kind = patch.kind.unwrap_or(existing.kind);
        let tier = patch.tier.unwrap_or(existing.tier);
        let evidence_count = if patch.bump_evidence {
            existing.evidence_count.saturating_add(1)
        } else {
            existing.evidence_count
        };
        let now = Utc::now();
        let now_str = now.to_rfc3339();

        sqlx::query(
            "UPDATE memories
             SET owner = ?1, author = ?2, tier = ?3, kind = ?4, title = ?5, content = ?6,
                 evidence_count = ?7, updated_at = ?8
             WHERE id = ?9 AND archived_at IS NULL",
        )
        .bind(&owner)
        .bind(&author)
        .bind(tier.as_str())
        .bind(kind.as_str())
        .bind(&title)
        .bind(&content)
        .bind(evidence_count)
        .bind(&now_str)
        .bind(id)
        .execute(&self.pool)
        .await?;

        Ok(MemoryItem {
            id: existing.id,
            owner,
            author,
            tier,
            kind,
            title,
            content,
            session_id: existing.session_id,
            source_seq: existing.source_seq,
            evidence_count,
            use_count: existing.use_count,
            last_used_at: existing.last_used_at,
            superseded_by: existing.superseded_by,
            created_at: existing.created_at,
            updated_at: now,
        })
    }

    /// Fetches one active (non-archived) memory by ID.
    pub async fn get(&self, id: &str) -> Result<Option<MemoryItem>> {
        let sql = format!(
            "SELECT {SELECT_COLS} FROM memories m WHERE m.id = ?1 AND m.archived_at IS NULL"
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_to_item).transpose()
    }

    /// Returns `true` when at least one active shared `profile` rule exists.
    pub async fn has_shared_profile(&self) -> Result<bool> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM memories
                WHERE archived_at IS NULL
                  AND owner = ?1
                  AND tier = 'rule'
                  AND kind = 'profile'
            )",
        )
        .bind(MEMORY_SHARED_OWNER)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists != 0)
    }

    /// Lists top active `rule` records visible to `bot_id` (`owner IN ("shared", bot_id)`),
    /// ordered by evidence, usage, and recency. Does NOT increment `use_count`.
    pub async fn list_rules_for_bot(&self, bot_id: &str, limit: usize) -> Result<Vec<MemoryItem>> {
        let limit = clamp_limit(limit);
        let sql = format!(
            "SELECT {SELECT_COLS}
             FROM memories m
             WHERE m.archived_at IS NULL
               AND m.tier = 'rule'
               AND m.owner IN (?1, ?2)
             ORDER BY m.evidence_count DESC, m.use_count DESC,
                      COALESCE(m.last_used_at, m.updated_at) DESC, m.id ASC
             LIMIT ?3"
        );
        let rows = sqlx::query(&sql)
            .bind(MEMORY_SHARED_OWNER)
            .bind(bot_id.trim())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(row_to_item).collect()
    }

    /// Lists active memories matching optional `owner`, `tier`, and `kind` filters.
    pub async fn list_active(
        &self,
        owner: Option<&str>,
        tier: Option<MemoryTier>,
        kind: Option<MemoryKind>,
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        let limit = clamp_limit(limit);
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {SELECT_COLS} FROM memories m WHERE m.archived_at IS NULL"
        ));
        push_filters(&mut qb, owner, tier, kind);
        qb.push(" ORDER BY m.updated_at DESC, m.id ASC LIMIT ");
        qb.push_bind(limit);
        let rows = qb.build().fetch_all(&self.pool).await?;
        rows.into_iter().map(row_to_item).collect()
    }

    /// Lists active `episode` records ready for dreaming (excluding episodes linked to a session
    /// whose status is currently `'running'`).
    pub async fn list_pending_episodes(&self, limit: usize) -> Result<Vec<MemoryItem>> {
        let limit = clamp_limit(limit);
        let sql = format!(
            "SELECT {SELECT_COLS}
             FROM memories m
             LEFT JOIN sessions s ON s.id = m.session_id
             WHERE m.archived_at IS NULL
               AND m.tier = 'episode'
               AND COALESCE(s.status, 'idle') != 'running'
             ORDER BY m.updated_at ASC, m.id ASC
             LIMIT ?1"
        );
        let rows = sqlx::query(&sql).bind(limit).fetch_all(&self.pool).await?;
        rows.into_iter().map(row_to_item).collect()
    }

    /// Counts active `rule` memories written or updated by `author` since `since`.
    pub async fn count_rules_touched_since(
        &self,
        author: &str,
        since: DateTime<Utc>,
    ) -> Result<usize> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memories
             WHERE archived_at IS NULL AND tier = 'rule' AND author = ?1 AND updated_at >= ?2",
        )
        .bind(author)
        .bind(since.to_rfc3339())
        .fetch_one(&self.pool)
        .await?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Counts memories archived at or after `since`.
    pub async fn count_archived_since(&self, since: DateTime<Utc>) -> Result<usize> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memories
             WHERE archived_at IS NOT NULL AND archived_at >= ?1",
        )
        .bind(since.to_rfc3339())
        .fetch_one(&self.pool)
        .await?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Searches active memories using FTS5 (falling back to recent listing when query is blank)
    /// and records genuine retrieval usage on returned hits.
    pub async fn search(&self, query: &MemoryQuery) -> Result<Vec<MemoryItem>> {
        let tokens = query
            .query
            .as_deref()
            .map(extract_search_tokens)
            .unwrap_or_default();
        if tokens.is_empty() {
            return self
                .list_active(query.owner.as_deref(), query.tier, query.kind, query.limit)
                .await;
        }

        let limit = clamp_limit(query.limit);
        let and_expr = format_fts_expr(&tokens, " ");
        let mut items = self
            .run_fts_query(
                &and_expr,
                query.owner.as_deref(),
                query.tier,
                query.kind,
                limit,
            )
            .await?;

        if items.is_empty() && tokens.len() > 1 {
            let or_expr = format_fts_expr(&tokens, " OR ");
            items = self
                .run_fts_query(
                    &or_expr,
                    query.owner.as_deref(),
                    query.tier,
                    query.kind,
                    limit,
                )
                .await?;
        }

        if !items.is_empty() {
            let hit_ids: Vec<String> = items.iter().map(|m| m.id.clone()).collect();
            let now = Utc::now();
            self.record_used_at(&hit_ids, now).await?;
            for item in &mut items {
                item.use_count = item.use_count.saturating_add(1);
                item.last_used_at = Some(now);
            }
        }
        Ok(items)
    }

    /// Increments `use_count` and sets `last_used_at` for active memories verified as useful.
    pub async fn record_used(&self, ids: &[String]) -> Result<usize> {
        self.record_used_at(ids, Utc::now()).await
    }

    /// Archives old memories and links `superseded_by` to `replacement_id` for auditability.
    pub async fn supersede(&self, old_ids: &[String], replacement_id: &str) -> Result<usize> {
        if old_ids.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        let mut count = 0usize;
        for old_id in old_ids {
            if old_id == replacement_id {
                continue;
            }
            let res = sqlx::query(
                "UPDATE memories
                 SET superseded_by = ?1, archived_at = ?2, updated_at = ?2
                 WHERE id = ?3 AND archived_at IS NULL",
            )
            .bind(replacement_id)
            .bind(&now)
            .bind(old_id)
            .execute(&mut *tx)
            .await?;
            count += usize::try_from(res.rows_affected()).unwrap_or(0);
        }
        tx.commit().await?;
        Ok(count)
    }

    /// Soft-archives one active memory by ID. Returns `true` if a row was archived.
    pub async fn archive(&self, id: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query(
            "UPDATE memories SET archived_at = ?1, updated_at = ?1
             WHERE id = ?2 AND archived_at IS NULL",
        )
        .bind(&now)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }

    /// Archives stale unused episodes and non-profile rules past their decay TTLs.
    /// `profile` rules are never auto-pruned.
    pub async fn prune_stale(
        &self,
        episode_ttl_days: i64,
        rule_decay_days: i64,
    ) -> Result<PruneReport> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let ep_cutoff = (now - Duration::days(episode_ttl_days.max(1))).to_rfc3339();
        let rule_cutoff = (now - Duration::days(rule_decay_days.max(1))).to_rfc3339();

        let ep_res = sqlx::query(
            "UPDATE memories
             SET archived_at = ?1, updated_at = ?1
             WHERE archived_at IS NULL
               AND tier = 'episode'
               AND use_count = 0
               AND evidence_count < 2
               AND COALESCE(last_used_at, updated_at) < ?2",
        )
        .bind(&now_str)
        .bind(&ep_cutoff)
        .execute(&self.pool)
        .await?;

        let rule_res = sqlx::query(
            "UPDATE memories
             SET archived_at = ?1, updated_at = ?1
             WHERE archived_at IS NULL
               AND tier = 'rule'
               AND kind != 'profile'
               AND use_count = 0
               AND COALESCE(last_used_at, updated_at) < ?2",
        )
        .bind(&now_str)
        .bind(&rule_cutoff)
        .execute(&self.pool)
        .await?;

        Ok(PruneReport {
            episodes_pruned: usize::try_from(ep_res.rows_affected()).unwrap_or(0),
            rules_pruned: usize::try_from(rule_res.rows_affected()).unwrap_or(0),
        })
    }

    async fn run_fts_query(
        &self,
        fts_expr: &str,
        owner: Option<&str>,
        tier: Option<MemoryTier>,
        kind: Option<MemoryKind>,
        limit: i64,
    ) -> Result<Vec<MemoryItem>> {
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {SELECT_COLS}
             FROM memories_fts f
             JOIN memories m ON m.rowid = f.rowid
             WHERE memories_fts MATCH "
        ));
        qb.push_bind(fts_expr);
        qb.push(" AND m.archived_at IS NULL");
        push_filters(&mut qb, owner, tier, kind);
        qb.push(" ORDER BY bm25(memories_fts), m.evidence_count DESC, m.use_count DESC LIMIT ");
        qb.push_bind(limit);
        let rows = qb.build().fetch_all(&self.pool).await?;
        rows.into_iter().map(row_to_item).collect()
    }

    async fn record_used_at(&self, ids: &[String], now: DateTime<Utc>) -> Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let now_str = now.to_rfc3339();
        let mut tx = self.pool.begin().await?;
        let mut updated = 0usize;
        for id in ids {
            let res = sqlx::query(
                "UPDATE memories
                 SET use_count = use_count + 1, last_used_at = ?1
                 WHERE id = ?2 AND archived_at IS NULL",
            )
            .bind(&now_str)
            .bind(id)
            .execute(&mut *tx)
            .await?;
            updated += usize::try_from(res.rows_affected()).unwrap_or(0);
        }
        tx.commit().await?;
        Ok(updated)
    }
}

fn push_filters<'a>(
    qb: &mut QueryBuilder<'a, Sqlite>,
    owner: Option<&'a str>,
    tier: Option<MemoryTier>,
    kind: Option<MemoryKind>,
) {
    if let Some(owner) = owner.map(str::trim).filter(|s| !s.is_empty()) {
        qb.push(" AND m.owner = ");
        qb.push_bind(owner);
    }
    if let Some(tier) = tier {
        qb.push(" AND m.tier = ");
        qb.push_bind(tier.as_str());
    }
    if let Some(kind) = kind {
        qb.push(" AND m.kind = ");
        qb.push_bind(kind.as_str());
    }
}

fn extract_search_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(str::to_owned)
        .collect()
}

fn format_fts_expr(tokens: &[String], joiner: &str) -> String {
    tokens
        .iter()
        .map(|tok| format!("\"{tok}\"*"))
        .collect::<Vec<_>>()
        .join(joiner)
}

fn validate_text(field: &str, raw: &str, max_chars: usize) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!(
            "memory {field} must not be empty"
        )));
    }
    let count = trimmed.chars().count();
    if count > max_chars {
        return Err(AppError::Validation(format!(
            "memory {field} exceeds {max_chars} chars ({count})"
        )));
    }
    Ok(trimmed.to_owned())
}

fn normalize_label(raw: &str, default: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        default.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn clamp_limit(limit: usize) -> i64 {
    i64::try_from(limit.clamp(1, MEMORY_MAX_SEARCH_LIMIT)).unwrap_or(10)
}

fn row_to_item(row: SqliteRow) -> Result<MemoryItem> {
    let tier_raw: String = row.try_get("tier")?;
    let kind_raw: String = row.try_get("kind")?;
    let last_used_raw: Option<String> = row.try_get("last_used_at")?;
    let created_raw: String = row.try_get("created_at")?;
    let updated_raw: String = row.try_get("updated_at")?;

    Ok(MemoryItem {
        id: row.try_get("id")?,
        owner: row.try_get("owner")?,
        author: row.try_get("author")?,
        tier: MemoryTier::from_str(&tier_raw)?,
        kind: MemoryKind::from_str(&kind_raw)?,
        title: row.try_get("title")?,
        content: row.try_get("content")?,
        session_id: row.try_get("session_id")?,
        source_seq: row.try_get("source_seq")?,
        evidence_count: row.try_get("evidence_count")?,
        use_count: row.try_get("use_count")?,
        last_used_at: last_used_raw.as_deref().map(parse_ts).transpose()?,
        superseded_by: row.try_get("superseded_by")?,
        created_at: parse_ts(&created_raw)?,
        updated_at: parse_ts(&updated_raw)?,
    })
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| AppError::Validation(format!("invalid timestamp '{raw}': {e}")))
}
