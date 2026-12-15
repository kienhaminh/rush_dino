//! Only wording reviewed on the source bot's route can be sent to the team synthesizer.
use rushdino_common::Result;
use serde_json::json;
use sqlx::SqlitePool;

pub(super) async fn record(
    pool: &SqlitePool,
    owner: &str,
    evidence: &[String],
    wording: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO dream_team_nominations (observation_id, owner, wording) \
         SELECT s.id, ?1, ?2 FROM shareable_observations s, json_each(?3) e \
         WHERE s.id=e.value AND s.provenance IN ('user','system')",
    )
    .bind(owner)
    .bind(wording)
    .bind(json!(evidence).to_string())
    .execute(pool)
    .await?;
    Ok(())
}

/// One entry per supporting observation, in evidence order. Recheck privacy when
/// reading the nominations, including when a private pin was saved after nomination.
pub(super) async fn sources(pool: &SqlitePool, evidence: &[String]) -> Result<Option<Vec<String>>> {
    if evidence.is_empty() {
        return Ok(None);
    }
    let rows: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT (SELECT group_concat(wording, char(10)) FROM \
            (SELECT n.wording FROM dream_team_nominations n \
             JOIN shareable_observations s ON s.id=n.observation_id \
             WHERE s.id=e.value ORDER BY n.wording)) \
         FROM json_each(?1) e ORDER BY CAST(e.key AS INTEGER)",
    )
    .bind(json!(evidence).to_string())
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}
