//! Derived Memory and Guidance record types and FTS5 recall queries.
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use rushdino_common::Result;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedRecord {
    pub id: String,
    /// `memory` or `guidance`.
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub memory_scope: String,
    pub polarity: String,
    pub conditions: String,
    pub target: Option<String>,
    /// The recurring problem a Guidance item addresses.
    pub issue: Option<String>,
    pub tier: String,
    pub text: String,
    pub qualifiers: Vec<String>,
    /// Ids of the Observations the record rests on.
    pub evidence: Vec<String>,
    pub status: String,
    /// 0 until the record is first applied.
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

pub const RECORD_COLUMNS: &str =
    "id,kind,subject,attribute,claim_scope,memory_scope,polarity,conditions,\
     target,tier,text,qualifiers_json,evidence_json,status,version,created_at,updated_at,issue";

// Team was formerly unsupported; only newly admitted, globally scoped records whose
// evidence still exists and is shareable may participate in planning or delivery.
pub const ELIGIBLE_TEAM: &str =
    "(kind<>'guidance' OR target IS NOT 'team' OR (team_delivery_eligible=1 \
    AND claim_scope='global' AND memory_scope='general' \
    AND json_array_length(evidence_json)>0 \
    AND NOT EXISTS (SELECT 1 FROM json_each(derived_records.evidence_json) e \
        WHERE NOT EXISTS (SELECT 1 FROM shareable_observations s WHERE s.id=e.value))))";

fn from_json(row: &SqliteRow, column: &str) -> Result<Vec<String>> {
    let raw: String = row.try_get(column)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

pub fn map_record(row: &SqliteRow) -> Result<DerivedRecord> {
    Ok(DerivedRecord {
        id: row.try_get("id")?,
        kind: row.try_get("kind")?,
        subject: row.try_get("subject")?,
        attribute: row.try_get("attribute")?,
        claim_scope: row.try_get("claim_scope")?,
        memory_scope: row.try_get("memory_scope")?,
        polarity: row.try_get("polarity")?,
        conditions: row.try_get("conditions")?,
        target: row.try_get("target")?,
        issue: row.try_get("issue")?,
        tier: row.try_get("tier")?,
        text: row.try_get("text")?,
        qualifiers: from_json(row, "qualifiers_json")?,
        evidence: from_json(row, "evidence_json")?,
        status: row.try_get("status")?,
        version: row.try_get("version")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub fn record_columns_with_alias(alias: &str) -> String {
    RECORD_COLUMNS
        .split(',')
        .map(|col| format!("{alias}.{}", col.trim()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn build_fts5_match_expression(query: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    for term in query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() > 1)
    {
        if seen.insert(term.to_owned()) {
            terms.push(format!("\"{term}\"*"));
            if terms.len() >= 32 {
                break;
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// Active Memory records in `scopes` matching `query` via SQLite FTS5 BM25 ranking (then
/// newest), at most `limit`.
pub async fn search_memory(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
    scopes: &[String],
) -> Result<Vec<DerivedRecord>> {
    if limit == 0 || scopes.is_empty() {
        return Ok(Vec::new());
    }
    let Some(match_expression) = build_fts5_match_expression(query) else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT {} FROM derived_records_fts f \
         JOIN derived_records r ON f.rowid = r.rowid \
         WHERE derived_records_fts MATCH ?1 \
           AND r.kind = 'memory' \
           AND r.status = 'active' \
           AND r.memory_scope IN ({}) \
         ORDER BY bm25(derived_records_fts) ASC, r.updated_at DESC, r.id ASC \
         LIMIT ?2",
        record_columns_with_alias("r"),
        crate::memory_scope::placeholders(3, scopes.len())
    );
    let mut select = sqlx::query(&sql)
        .bind(&match_expression)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX));
    for scope in scopes {
        select = select.bind(scope);
    }
    select
        .fetch_all(pool)
        .await?
        .iter()
        .map(map_record)
        .collect()
}

/// Search active learned guidance available to this recipient as fallible memory.
pub async fn search_guidance(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
    scopes: &[String],
    recipient: &str,
    include_personal: bool,
) -> Result<Vec<DerivedRecord>> {
    if limit == 0 || scopes.is_empty() {
        return Ok(Vec::new());
    }
    let Some(expression) = build_fts5_match_expression(query) else {
        return Ok(Vec::new());
    };
    let target = if recipient == rushdino_common::bot_identity::main_id(pool).await? {
        "main".to_owned()
    } else {
        format!("agent:{recipient}")
    };
    let sql = format!(
        "SELECT {} FROM derived_records_fts f \
         JOIN derived_records ON f.rowid = derived_records.rowid \
         WHERE derived_records_fts MATCH ?1 AND kind='guidance' AND status='active' \
         AND (target='team' OR (?3 AND target=?4)) AND {ELIGIBLE_TEAM} \
         AND memory_scope IN ({}) \
         ORDER BY bm25(derived_records_fts), updated_at DESC, id ASC LIMIT ?2",
        record_columns_with_alias("derived_records"),
        crate::memory_scope::placeholders(5, scopes.len())
    );
    let mut select = sqlx::query(&sql)
        .bind(expression)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .bind(include_personal)
        .bind(target);
    for scope in scopes {
        select = select.bind(scope);
    }
    select
        .fetch_all(pool)
        .await?
        .iter()
        .map(map_record)
        .collect()
}
