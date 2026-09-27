use std::collections::HashSet;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

use crate::models::{ExtractedTriple, FactScope, GraphFact};

/// A source is visible when every source is, or it is global or the scoped Project's.
const SOURCE_VISIBLE: &str = "(?{all} OR s.project_id IS NULL OR s.project_id = ?{project})";

fn source_visible(all: usize, project: usize) -> String {
    SOURCE_VISIBLE
        .replace("{all}", &all.to_string())
        .replace("{project}", &project.to_string())
}

/// Every relation when unscoped; otherwise one with visible evidence.
fn relation_visible(all: usize, project: usize) -> String {
    format!(
        "(?{all} OR EXISTS (SELECT 1 FROM kg_relation_evidence e \
         JOIN kg_sources s ON s.id = e.source_id \
         WHERE e.relation_id = r.id AND {}))",
        source_visible(all, project)
    )
}

pub struct KnowledgeGraphRepository {
    pool: SqlitePool,
}

impl KnowledgeGraphRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn upsert_source(
        &self,
        source_type: &str,
        source_ref: &str,
        content_hash: &str,
        project_id: Option<&str>,
    ) -> Result<(String, bool)> {
        let row = sqlx::query(
            "SELECT id, content_hash FROM kg_sources WHERE source_type = ?1 AND source_ref = ?2",
        )
        .bind(source_type)
        .bind(source_ref)
        .fetch_optional(&self.pool)
        .await?;

        let now = Utc::now().to_rfc3339();

        if let Some(row) = row {
            let id: String = row.try_get("id")?;
            let existing_hash: String = row.try_get("content_hash")?;
            if existing_hash == content_hash {
                return Ok((id, false));
            }

            sqlx::query("UPDATE kg_sources SET content_hash = ?1, updated_at = ?2 WHERE id = ?3")
                .bind(content_hash)
                .bind(now)
                .bind(&id)
                .execute(&self.pool)
                .await?;
            return Ok((id, true));
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO kg_sources (id, source_type, source_ref, content_hash, updated_at, project_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&id)
        .bind(source_type)
        .bind(source_ref)
        .bind(content_hash)
        .bind(now)
        .bind(project_id)
        .execute(&self.pool)
        .await?;

        Ok((id, true))
    }

    pub async fn upsert_triples(
        &self,
        source_id: &str,
        triples: &[ExtractedTriple],
    ) -> Result<u32> {
        let mut count = 0_u32;
        for triple in triples {
            let subject_id = self
                .upsert_entity(&triple.subject, triple.subject_type.as_deref())
                .await?;
            let object_id = self
                .upsert_entity(&triple.object, triple.object_type.as_deref())
                .await?;
            let relation_id = self
                .upsert_relation(
                    &subject_id,
                    &normalize_predicate(&triple.predicate),
                    &object_id,
                    triple.confidence.unwrap_or(0.5),
                )
                .await?;
            self.insert_evidence(&relation_id, source_id, triple.evidence_snippet.as_deref())
                .await?;
            count = count.saturating_add(1);
        }
        Ok(count)
    }

    pub async fn query_facts(
        &self,
        query: &str,
        scope: &FactScope,
        limit: usize,
    ) -> Result<Vec<GraphFact>> {
        let needle = format!("%{}%", normalize_name(query));
        let (all, project) = scope.binds();
        let sql = format!(
            "SELECT r.id,
                    s.canonical_name AS subject,
                    r.predicate,
                    o.canonical_name AS object,
                    r.confidence,
                    r.support_count,
                    r.last_seen_at
             FROM kg_relations r
             INNER JOIN kg_entities s ON s.id = r.subject_entity_id
             INNER JOIN kg_entities o ON o.id = r.object_entity_id
             WHERE (s.normalized_name LIKE ?1 OR o.normalized_name LIKE ?1 OR r.predicate LIKE ?2)
               AND {}
             ORDER BY (r.confidence * r.support_count) DESC, r.last_seen_at DESC
             LIMIT ?3",
            relation_visible(4, 5)
        );
        let rows = sqlx::query(&sql)
            .bind(needle)
            .bind(format!("%{}%", normalize_predicate(query)))
            .bind(limit as i64)
            .bind(all)
            .bind(project)
            .fetch_all(&self.pool)
            .await?;

        let mut facts = Vec::with_capacity(rows.len());
        for row in rows {
            let relation_id: String = row.try_get("id")?;
            let evidence = self.load_evidence(&relation_id, scope, 3).await?;
            facts.push(GraphFact {
                id: relation_id,
                subject: row.try_get("subject")?,
                predicate: row.try_get("predicate")?,
                object: row.try_get("object")?,
                confidence: row.try_get::<f64, _>("confidence")? as f32,
                support_count: row.try_get("support_count")?,
                last_seen_at: row.try_get("last_seen_at")?,
                evidence,
            });
        }

        Ok(facts)
    }

    pub async fn recent_facts(&self, scope: &FactScope, limit: usize) -> Result<Vec<GraphFact>> {
        let (all, project) = scope.binds();
        let sql = format!(
            "SELECT r.id,
                    s.canonical_name AS subject,
                    r.predicate,
                    o.canonical_name AS object,
                    r.confidence,
                    r.support_count,
                    r.last_seen_at
             FROM kg_relations r
             INNER JOIN kg_entities s ON s.id = r.subject_entity_id
             INNER JOIN kg_entities o ON o.id = r.object_entity_id
             WHERE {}
             ORDER BY (r.confidence * r.support_count) DESC, r.last_seen_at DESC
             LIMIT ?1",
            relation_visible(2, 3)
        );
        let rows = sqlx::query(&sql)
            .bind(limit as i64)
            .bind(all)
            .bind(project)
            .fetch_all(&self.pool)
            .await?;

        let mut facts = Vec::with_capacity(rows.len());
        for row in rows {
            let relation_id: String = row.try_get("id")?;
            let evidence = self.load_evidence(&relation_id, scope, 3).await?;
            facts.push(GraphFact {
                id: relation_id,
                subject: row.try_get("subject")?,
                predicate: row.try_get("predicate")?,
                object: row.try_get("object")?,
                confidence: row.try_get::<f64, _>("confidence")? as f32,
                support_count: row.try_get("support_count")?,
                last_seen_at: row.try_get("last_seen_at")?,
                evidence,
            });
        }

        Ok(facts)
    }

    pub async fn jev_candidate_facts(
        &self,
        query: &str,
        scope: &FactScope,
        limit: usize,
    ) -> Result<Vec<GraphFact>> {
        let lexical_limit = limit / 2;
        let mut facts = Vec::new();
        let mut seen = HashSet::new();
        let mut terms: Vec<String> = query
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|term| term.chars().count() >= 4)
            .map(str::to_owned)
            .collect();
        terms.sort_by_key(|term| std::cmp::Reverse(term.chars().count()));
        terms.truncate(6);
        for term in terms {
            for fact in self.query_facts(&term, scope, lexical_limit).await? {
                if seen.insert(fact.id.clone()) {
                    facts.push(fact);
                }
                if facts.len() >= lexical_limit {
                    break;
                }
            }
            if facts.len() >= lexical_limit {
                break;
            }
        }

        for fact in self.recent_facts(scope, limit).await? {
            if seen.insert(fact.id.clone()) {
                facts.push(fact);
            }
            if facts.len() >= limit {
                break;
            }
        }

        Ok(facts)
    }

    pub async fn delete_fact(&self, id: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM kg_relations WHERE id = ?1")
            .bind(id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    async fn upsert_entity(
        &self,
        canonical_name: &str,
        entity_type: Option<&str>,
    ) -> Result<String> {
        let normalized = normalize_name(canonical_name);
        let now = Utc::now().to_rfc3339();

        let row = sqlx::query("SELECT id FROM kg_entities WHERE normalized_name = ?1")
            .bind(&normalized)
            .fetch_optional(&self.pool)
            .await?;

        if let Some(row) = row {
            let id: String = row.try_get("id")?;
            sqlx::query(
                "UPDATE kg_entities
                 SET canonical_name = ?1,
                     entity_type = COALESCE(?2, entity_type),
                     last_seen_at = ?3
                 WHERE id = ?4",
            )
            .bind(canonical_name)
            .bind(entity_type)
            .bind(now)
            .bind(&id)
            .execute(&self.pool)
            .await?;
            return Ok(id);
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO kg_entities (id, canonical_name, normalized_name, entity_type, first_seen_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(&id)
        .bind(canonical_name)
        .bind(&normalized)
        .bind(entity_type)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(id)
    }

    async fn upsert_relation(
        &self,
        subject_entity_id: &str,
        predicate: &str,
        object_entity_id: &str,
        confidence: f32,
    ) -> Result<String> {
        let now = Utc::now().to_rfc3339();

        let row = sqlx::query(
            "SELECT id, support_count, confidence
             FROM kg_relations
             WHERE subject_entity_id = ?1 AND predicate = ?2 AND object_entity_id = ?3",
        )
        .bind(subject_entity_id)
        .bind(predicate)
        .bind(object_entity_id)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(row) = row {
            let id: String = row.try_get("id")?;
            let support_count: i64 = row.try_get("support_count")?;
            let existing_confidence: f64 = row.try_get("confidence")?;
            let next_confidence = existing_confidence.max(confidence as f64);
            sqlx::query(
                "UPDATE kg_relations
                 SET confidence = ?1,
                     support_count = ?2,
                     last_seen_at = ?3
                 WHERE id = ?4",
            )
            .bind(next_confidence)
            .bind(support_count + 1)
            .bind(now)
            .bind(&id)
            .execute(&self.pool)
            .await?;
            return Ok(id);
        }

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO kg_relations (id, subject_entity_id, predicate, object_entity_id, confidence, support_count, first_seen_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(&id)
        .bind(subject_entity_id)
        .bind(predicate)
        .bind(object_entity_id)
        .bind(confidence)
        .bind(1_i64)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(id)
    }

    async fn insert_evidence(
        &self,
        relation_id: &str,
        source_id: &str,
        snippet: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO kg_relation_evidence (id, relation_id, source_id, snippet, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(relation_id)
        .bind(source_id)
        .bind(snippet)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn load_evidence(
        &self,
        relation_id: &str,
        scope: &FactScope,
        limit: usize,
    ) -> Result<Vec<String>> {
        let (all, project) = scope.binds();
        let sql = format!(
            "SELECT e.snippet
             FROM kg_relation_evidence e JOIN kg_sources s ON s.id = e.source_id
             WHERE e.relation_id = ?1 AND e.snippet IS NOT NULL AND e.snippet <> '' AND {}
             ORDER BY e.created_at DESC
             LIMIT ?2",
            source_visible(3, 4)
        );
        let rows = sqlx::query(&sql)
            .bind(relation_id)
            .bind(limit as i64)
            .bind(all)
            .bind(project)
            .fetch_all(&self.pool)
            .await?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row.try_get::<String, _>("snippet")?);
        }
        Ok(out)
    }
}

pub fn normalize_name(input: &str) -> String {
    input
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn normalize_predicate(input: &str) -> String {
    let normalized = normalize_name(input);
    normalized
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn repeated_triples_merge_and_are_queryable_with_evidence() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        let repository = KnowledgeGraphRepository::new(pool);
        let (source, changed) = repository
            .upsert_source("conversation_message", "m1", "hash-1", None)
            .await
            .unwrap();
        assert!(changed);
        let triple = ExtractedTriple {
            subject: "Kien".into(),
            predicate: "works on".into(),
            object: "RushDino".into(),
            subject_type: Some("person".into()),
            object_type: Some("project".into()),
            confidence: Some(0.9),
            evidence_snippet: Some("Kien is building RushDino".into()),
        };
        repository
            .upsert_triples(&source, &[triple.clone(), triple])
            .await
            .unwrap();
        let (_, unchanged) = repository
            .upsert_source("conversation_message", "m1", "hash-1", None)
            .await
            .unwrap();
        assert!(!unchanged, "same content is not extracted twice");

        let facts = repository
            .query_facts("rushdino", &FactScope::All, 10)
            .await
            .unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].predicate, "works_on");
        assert_eq!(facts[0].support_count, 2);
        assert_eq!(facts[0].evidence[0], "Kien is building RushDino");
    }
}
