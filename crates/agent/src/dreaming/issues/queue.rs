use chrono::Utc;
use rushdino_common::Result;
use sqlx::SqlitePool;

use crate::dreaming::{impact, signals};

/// The scheduler and the Dreamer share one path; collect fresh feedback once more after gather.
pub(in crate::dreaming) async fn collect_if_dirty(pool: &SqlitePool) -> Result<()> {
    // Bound backfill per tick, and never clear a request that finished during collection.
    let through: Option<i64> = sqlx::query_scalar(
        "SELECT max(ticket) FROM (SELECT ticket FROM dream_task_refresh ORDER BY ticket LIMIT 500)",
    )
    .fetch_one(pool)
    .await?;
    if let Some(ticket) = through {
        signals::collect_pending(pool, ticket).await?;
        prioritize(pool).await?;
        sync_changes(pool).await?;
        impact::refresh(pool).await?;
        sqlx::query("DELETE FROM dream_task_refresh WHERE ticket<=?1")
            .bind(ticket)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// The one-row-per-task constraint ensures retries only affect occurrences.
/// A dismissed hypothesis needs at least two new independent incidents before another review.
pub(super) async fn prioritize(pool: &SqlitePool) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Sample an otherwise unflagged task every twenty completions per bot, deterministically.
    sqlx::query(
        "WITH numbered AS (
           SELECT task_id,row_number() OVER (PARTITION BY agent_id ORDER BY ended_at,task_id) AS n
           FROM dream_tasks WHERE status='completed'
         )
         INSERT OR IGNORE INTO dream_task_signals(task_id,detector,signature,occurrences)
         SELECT task_id,'exploration','sample',1 FROM numbered n WHERE n.n%20=0
         AND NOT EXISTS(SELECT 1 FROM dream_task_signals s WHERE s.task_id=n.task_id)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH groups_ AS (
            SELECT t.agent_id,s.detector,s.signature,coalesce(t.model,'') model,coalesce(t.cohort,'') cohort,
                   count(*) tasks, sum(s.occurrences) occurrences,
                   sum(t.status='failed') failures, sum(t.feedback='correction') corrections
            FROM dream_tasks t JOIN dream_task_signals s ON s.task_id=t.task_id
            GROUP BY t.agent_id,s.detector,s.signature,t.model,t.cohort
         ), noise AS (
            SELECT i.detector FROM dream_reviews r JOIN dream_issues i ON i.id=r.issue_id
            WHERE r.verdict!='deferred' GROUP BY i.detector
            HAVING count(*)>=5 AND 4*sum(r.verdict='dismissed')>=3*count(*)
         )
         INSERT INTO dream_issues(id,agent_id,detector,signature,model,cohort,priority,status,
                                  tasks,occurrences,created_at,updated_at)
         SELECT lower(hex(randomblob(16))),agent_id,detector,signature,model,cohort,
           CASE WHEN detector='exploration' THEN 3
                WHEN corrections>0 OR failures>0 OR tasks>=3 THEN 1
                WHEN detector IN (SELECT detector FROM noise) OR detector='tool_recovery' THEN 3
                WHEN tasks>=2 OR detector LIKE '%outlier' THEN 2 ELSE 3 END,
           'queued',tasks,occurrences,?1,?1
         FROM groups_ WHERE true
         ON CONFLICT(agent_id,detector,signature,model,cohort) DO UPDATE SET
           tasks=excluded.tasks, occurrences=excluded.occurrences,updated_at=?1,
           priority=CASE WHEN dream_issues.status='reopened' THEN 0 ELSE excluded.priority END,
           status=CASE
             WHEN dream_issues.status IN ('watching','engineering','dismissed','investigated')
               AND excluded.tasks>=dream_issues.reviewed_tasks+
                    CASE WHEN dream_issues.status IN ('dismissed','engineering') THEN 2 ELSE 1 END
               AND NOT EXISTS (SELECT 1 FROM dream_changes c WHERE c.id=dream_issues.change_id AND c.status='proposed')
             THEN 'queued' ELSE dream_issues.status END,
           attempts=0,next_attempt_at=NULL,steps_json=CASE WHEN dream_issues.status IN ('queued','reopened')
                THEN '[]' ELSE dream_issues.steps_json END
         WHERE excluded.tasks<>dream_issues.tasks OR excluded.occurrences<>dream_issues.occurrences"
    ).bind(&now).execute(&mut *tx).await?;
    // Revoked or merged intervals are no longer grounds for an investigation.
    sqlx::query(
        "DELETE FROM dream_issues AS i WHERE NOT EXISTS (
        SELECT 1 FROM dream_task_signals s JOIN dream_tasks t ON t.task_id=s.task_id
        WHERE s.detector=i.detector AND s.signature=i.signature AND t.agent_id=i.agent_id
        AND coalesce(t.model,'')=i.model AND coalesce(t.cohort,'')=i.cohort)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Activation can be delayed by the idle gate. An investigation alone is never an intervention.
pub(in crate::dreaming) async fn sync_changes(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "UPDATE dream_issues AS i SET applied_at=c.decided_at,status='measuring',updated_at=?1
         FROM dream_changes c WHERE c.id=i.change_id AND i.status='investigated'
         AND c.status IN ('applied','approved') AND c.decided_at IS NOT NULL AND c.undone_at IS NULL"
    ).bind(Utc::now().to_rfc3339()).execute(pool).await?;
    sqlx::query(
        "UPDATE dream_issues AS i SET status='reopened',priority=0,updated_at=?1
         WHERE status IN ('measuring','improved') AND EXISTS (
           SELECT 1 FROM dream_changes c LEFT JOIN dream_sim_entries h ON h.change_id=c.id
           WHERE c.id=i.change_id AND (c.undone_at IS NOT NULL OR h.status='reverted'))",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(in crate::dreaming) async fn pending(pool: &SqlitePool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dream_issues WHERE status IN ('queued','reopened')
         AND (next_attempt_at IS NULL OR julianday(next_attempt_at)<=julianday('now')))",
    )
    .fetch_one(pool)
    .await?)
}
