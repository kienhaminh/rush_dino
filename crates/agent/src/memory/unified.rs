//! Trusted callers resolve scopes before recall. A model never supplies a raw scope key.
use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::SqlitePool;

use super::scope::RecallScopes;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct MemoryItem {
    pub id: String,
    pub version: i64,
    pub scope: String,
    pub content: String,
    pub kind: String,
    pub attribute: String,
    pub updated_at: String,
    pub provenance: String,
    pub owner: String,
}

pub async fn turn_scopes(
    pool: &SqlitePool,
    actor: &str,
    mission: Option<&str>,
    conversation: &str,
    personal: bool,
) -> Vec<String> {
    if !personal {
        return vec![];
    }
    if conversation.starts_with("group:") {
        let Some(group) = crate::groups::wakes::group_of_conversation(conversation) else {
            return vec![];
        };
        if conversation != crate::groups::wakes::conversation_id(group, actor)
            || !group_member(pool, group, actor).await.unwrap_or(false)
        {
            return vec![];
        }
        return vec![format!("conversation:group:{group}")];
    }
    let mut scopes =
        RecallScopes::for_turn_with_conversation(pool, actor, mission, Some(conversation))
            .await
            .keys();
    if !conversation.is_empty() {
        scopes.push(format!("conversation:{conversation}"));
    }
    scopes
}

async fn group_member<'a>(
    db: impl sqlx::SqliteExecutor<'a>,
    group: &str,
    actor: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=? AND bot_id=?)",
    )
    .bind(group)
    .bind(actor)
    .fetch_one(db)
    .await?)
}

/// A broad FTS match is useful for explicit search. Automatic recall needs
/// a matching topic phrase, so one incidental word cannot attach evidence.
pub(crate) async fn relevant(
    pool: &SqlitePool,
    scopes: &[String],
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryItem>> {
    let candidates = search(pool, scopes, query, 32).await?;
    let request = words(query);
    Ok(candidates
        .into_iter()
        .filter(|item| {
            let topic = words(&item.attribute);
            let terms = if item.kind == "lesson" && topic.len() >= 2 {
                topic
            } else {
                words(&item.content)
            };
            overlaps(&request, &terms)
        })
        .take(limit)
        .collect())
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn overlaps(request: &[String], topic: &[String]) -> bool {
    let size = 2.min(request.len()).min(topic.len());
    size > 0
        && request
            .windows(size)
            .any(|phrase| topic.windows(size).any(|pair| pair == phrase))
}

/// Exact scope membership, never prefix matching. Empty query lists recent items.
pub async fn search(
    pool: &SqlitePool,
    scopes: &[String],
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryItem>> {
    if scopes.is_empty() || limit == 0 {
        return Ok(vec![]);
    }
    let keys = serde_json::to_string(scopes).map_err(|e| AppError::Validation(e.to_string()))?;
    let limit = limit.min(50) as i64;
    if query.trim().is_empty() {
        return Ok(sqlx::query_as(
            "SELECT * FROM memory_items WHERE scope IN (SELECT value FROM json_each(?1))
            ORDER BY updated_at DESC,id LIMIT ?2",
        )
        .bind(keys)
        .bind(limit)
        .fetch_all(pool)
        .await?);
    }
    let Some(expression) = super::derived_records::build_fts5_match_expression(query) else {
        return Ok(vec![]);
    };
    Ok(sqlx::query_as(
        "WITH hits(source_row,kind,score) AS (
            SELECT rowid,'lesson',rank FROM memory_lessons_fts WHERE memory_lessons_fts MATCH ?1
            UNION ALL SELECT rowid,'pin',rank FROM pinned_instructions_fts WHERE pinned_instructions_fts MATCH ?1
            UNION ALL SELECT rowid,'memory',rank FROM derived_records_fts WHERE derived_records_fts MATCH ?1
         )
         SELECT i.* FROM memory_items i JOIN hits USING(source_row,kind)
         WHERE i.scope IN (SELECT value FROM json_each(?2))
         ORDER BY hits.score,i.updated_at DESC,i.id LIMIT ?3")
        .bind(expression).bind(keys).bind(limit).fetch_all(pool).await?)
}
pub(crate) struct Lesson<'a> {
    pub owner: &'a str,
    pub scope: &'a str,
    pub content: &'a str,
    pub attribute: Option<&'a str>,
    pub provenance: &'a str,
}

impl Lesson<'_> {
    /// An edit never moves a lesson or changes its author. A stale receipt cannot
    /// overwrite a later save, even if another turn writes between search and edit.
    pub async fn write(
        &self,
        pool: &SqlitePool,
        target: Option<(&str, i64)>,
        forget: bool,
    ) -> Result<MemoryItem> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(group) = self.scope.strip_prefix("conversation:group:") {
            if !group_member(&mut *tx, group, self.owner).await? {
                return Err(AppError::forbidden(
                    "memory_scope",
                    "Group membership required",
                ));
            }
        }
        let now = chrono::Utc::now().to_rfc3339();
        let row =
            if let Some((id, version)) = target {
                sqlx::query_as::<_, MemoryItem>(
                    "UPDATE memory_lessons SET content=CASE WHEN ?1 THEN content ELSE ?2 END,
                 attribute=CASE WHEN ?1 THEN attribute ELSE COALESCE(?3,attribute) END,
                 provenance=?4,updated_at=?5,removed_at=CASE WHEN ?1 THEN ?5 END,version=version+1
                 WHERE owner=?6 AND scope=?7 AND id=?8 AND version=?9 AND removed_at IS NULL
                 AND (provenance GLOB 'operator:group:*')=(?4 GLOB 'operator:group:*')
                 RETURNING *, 'lesson' AS kind",
                )
                .bind(forget)
                .bind(self.content)
                .bind(self.attribute)
                .bind(self.provenance)
                .bind(now)
                .bind(self.owner)
                .bind(self.scope)
                .bind(id)
                .bind(version)
                .fetch_optional(&mut *tx)
                .await?
            } else if !forget {
                sqlx::query_as::<_,MemoryItem>(
                "INSERT INTO memory_lessons(id,owner,scope,content,attribute,provenance,updated_at)
                 VALUES (?,?,?,?,?,?,?) RETURNING *, 'lesson' AS kind")
                .bind(uuid::Uuid::new_v4().to_string()).bind(self.owner).bind(self.scope)
                .bind(self.content).bind(self.attribute.unwrap_or_default()).bind(self.provenance)
                .bind(now).fetch_optional(&mut *tx).await?
            } else {
                None
            };
        let item = row.ok_or_else(|| {
            AppError::Conflict("Lesson unavailable or changed. Search again before editing.".into())
        })?;
        tx.commit().await?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incidental_words_do_not_authorize_automatic_recall() {
        let topic = words("Bản tin Lục Bình");
        assert!(overlaps(&words("Theo tiêu chí Lục Bình?"), &topic));
        assert!(!overlaps(&words("Tôi ghi biên bản, có tin hay"), &topic));
        assert!(overlaps(&words("research"), &words("Research shared")));
        assert!(!overlaps(&words(""), &topic));
    }
}
