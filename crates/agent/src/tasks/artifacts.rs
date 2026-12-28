//! Markdown grants are exact, revision-scoped capabilities. A task cannot
//! turn read access into edit access or name a replacement at the same path.
use super::{access::denied, *};
use crate::safety::link_check::{space_file_link, PERSONAL_SPACE_ID};
use serde_json::{json, Value};

pub(super) async fn bind(
    db: &mut SqliteConnection,
    task: &Task,
    paths: &[String],
    files: media::Files<'_>,
) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    if paths.len() > 16
        || task.origin.channel != "desktop"
        || task.origin.requester_id != "local"
        || task
            .space_id
            .as_deref()
            .is_some_and(|id| id != PERSONAL_SPACE_ID)
    {
        return Err(denied());
    }
    let Some((ctx, Some(request))) = files.operator else {
        let parent = task.parent_task_id.as_ref().ok_or_else(denied)?;
        for item in paths {
            let (path, region) = item.rsplit_once('#').unwrap_or((item, ""));
            if region.is_empty() {
                return Err(denied());
            }
            let rows = sqlx::query(
                "INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
                SELECT ?1,?2,path,?3,local_id,grant_hash FROM active_artifact_access
                WHERE task_id=?4 AND path=?5 AND (region='' OR region=?3)",
            )
            .bind(&task.task_id)
            .bind(task.revision)
            .bind(region)
            .bind(parent)
            .bind(path)
            .execute(&mut *db)
            .await?;
            if rows.rows_affected() != 1 {
                return Err(denied());
            }
        }
        return Ok(());
    };
    if !crate::team_ops::is_operator_turn(ctx)
        || ctx.actor() != task.origin.reply_bot_id
        || ctx.conversation_id.as_deref() != Some(&task.origin.conversation_id)
    {
        return Err(denied());
    }
    for item in paths {
        let (path, region) = item.rsplit_once('#').unwrap_or((item, ""));
        if !media::valid_path(path)
            || !path.to_ascii_lowercase().ends_with(".md")
            || region.len() > 128
            || (region.is_empty() && item != path)
        {
            return Err(denied());
        }
        // An explicit request may reserve one absent path. The first successful
        // save exchanges this exclusive-create capability for its stable ID.
        if region.is_empty() && media::named(request, path) {
            let created=sqlx::query("INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
                SELECT ?1,?2,?3,'','',token_hash FROM space_local_grants WHERE space_id=?4 AND
                NOT EXISTS(SELECT 1 FROM space_local_entries WHERE space_id=?4 AND lower(path)=lower(?3) AND active=1)
                AND NOT EXISTS(SELECT 1 FROM task_handoffs h JOIN tasks t USING(task_id,revision)
                    WHERE h.delivery_path=?3 COLLATE NOCASE AND t.status NOT IN ('done','cancelled'))")
                .bind(&task.task_id).bind(task.revision).bind(path).bind(PERSONAL_SPACE_ID).execute(&mut *db).await?;
            if created.rows_affected() == 1 {
                continue;
            }
        }
        // Existing user files must be named; a new draft may be shared from
        // the same originating chat after a confirmed device save.
        let rows=sqlx::query("INSERT INTO task_artifact_access(task_id,revision,path,region,local_id,grant_hash)
        SELECT ?1,?2,e.path,?3,e.local_id,g.token_hash FROM space_local_entries e
        JOIN space_local_grants g USING(space_id) WHERE e.active=1 AND e.space_id=?4 AND e.path=?5 AND e.kind!='folder'
        AND (?6 OR EXISTS (SELECT 1 FROM space_local_jobs j WHERE j.space_id=e.space_id AND j.actor=?7 AND j.conversation=?8
        AND j.kind='create' AND j.local_id LIKE 'write:%' AND j.result=e.path AND j.state='completed' AND j.grant_hash=g.token_hash
        AND j.edit_file_id=e.local_id AND j.modified_at=e.modified_at))")
        .bind(&task.task_id).bind(task.revision).bind(region).bind(PERSONAL_SPACE_ID).bind(path)
        .bind(media::named(request,path)).bind(ctx.actor()).bind(&ctx.conversation_id).execute(&mut *db).await?;
        if rows.rows_affected() != 1 {
            return Err(denied());
        }
    }
    Ok(())
}

pub(super) async fn validate_completion(db: &mut SqliteConnection, task: &Task) -> Result<()> {
    let missing:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_artifact_access a
        LEFT JOIN task_artifact_results r USING(task_id,revision,path,region,local_id)
        LEFT JOIN space_local_grants g ON g.token_hash=a.grant_hash
        LEFT JOIN space_local_entries e ON e.space_id=g.space_id AND e.path=a.path AND e.local_id=a.local_id AND e.active=1
        WHERE a.task_id=? AND a.revision=? AND (r.operation_id IS NULL OR e.local_id IS NULL OR r.modified_at IS NOT e.modified_at))")
        .bind(&task.task_id).bind(task.revision).fetch_one(db).await?;
    if missing {
        return Err(AppError::Conflict(
            "Missing confirmed Markdown edits. Resolve conflicts or report a blocker.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn context(pool: &SqlitePool, task: &Task, inputs: &[Task]) -> Result<Vec<Value>> {
    let mut results = Vec::new();
    for t in std::iter::once(task).chain(
        inputs
            .iter()
            .filter(|input| input.status == TaskStatus::Done),
    ) {
        let rows:Vec<(String,String,Option<String>,Option<String>)>=sqlx::query_as("SELECT a.path,a.region,r.modified_at,e.modified_at
            FROM task_artifact_access a LEFT JOIN task_artifact_results r USING(task_id,revision,path,region,local_id)
            LEFT JOIN space_local_grants g ON g.token_hash=a.grant_hash
            LEFT JOIN space_local_entries e ON e.space_id=g.space_id AND e.local_id=a.local_id AND e.active=1 AND e.path=a.path
            WHERE a.task_id=? AND a.revision=? ORDER BY a.path,a.region")
            .bind(&t.task_id).bind(t.revision).fetch_all(pool).await?;
        for (path, region, saved, current) in rows {
            let link = current
                .as_ref()
                .filter(|v| Some(*v) == saved.as_ref())
                .map(|_| space_file_link(PERSONAL_SPACE_ID, &path));
            results.push(json!({"task":t.task_id,"editable":t.task_id==task.task_id,"path":path,"region":region,"saved":saved,"current":current,"link":link}));
        }
    }
    // A direct turn can save a draft before delegating. A matching receipt
    // supplies a link to the coordinator only, never a task edit grant.
    if task.coordinator_run_id.is_some() && inputs.iter().all(|t| t.status == TaskStatus::Done) {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let drafts: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT path,modified_at,receipt FROM task_source_drafts
             WHERE task_id=? AND revision=? ORDER BY path,receipt",
        )
        .bind(&task.task_id)
        .bind(task.revision)
        .fetch_all(&mut *tx)
        .await?;
        if !drafts.is_empty() {
            let receipts: Vec<_> = drafts.iter().map(|row| &row.2).collect();
            let pinned = sqlx::query(
                "UPDATE task_handoffs SET source_receipts=?1
                 WHERE task_id=?2 AND revision=?3 AND (source_receipts IS NULL OR source_receipts=?1)
                 AND EXISTS(SELECT 1 FROM tasks WHERE task_id=?2 AND revision=?3
                     AND run_id=?4 AND status='in_progress' AND lease_expires_at>unixepoch())",
            ).bind(Json(receipts)).bind(&task.task_id).bind(task.revision).bind(&task.run_id)
            .execute(&mut *tx).await?;
            if pinned.rows_affected() != 1 {
                return Err(stale());
            }
        }
        tx.commit().await?;
        for (path, revision, _) in drafts {
            results.push(json!({"source_draft":true,"editable":false,"path":path,
                "saved":revision,"current":revision,"link":space_file_link(PERSONAL_SPACE_ID,&path)}));
        }
    }
    Ok(results)
}

/// Check the entire required input graph again at dispatch. A delivery can
/// sit in the queue while a device is offline or the operator revises a file.
pub(crate) async fn stale_outputs(db: &mut SqliteConnection, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("WITH RECURSIVE inputs(id) AS (SELECT ? UNION
        SELECT d.input_id FROM inputs i JOIN tasks t ON t.task_id=i.id
        JOIN task_dependencies d ON d.task_id=t.task_id AND d.revision=t.revision AND d.required=1)
        SELECT EXISTS(SELECT 1 FROM inputs i JOIN tasks t ON t.task_id=i.id
          JOIN task_artifact_results r ON r.task_id=t.task_id AND r.revision=t.revision
          LEFT JOIN task_artifact_access a ON a.task_id=r.task_id AND a.revision=r.revision AND a.path=r.path AND a.region=r.region
          LEFT JOIN space_local_grants g ON g.token_hash=a.grant_hash
          LEFT JOIN space_local_entries e ON e.space_id=g.space_id AND e.path=r.path AND e.local_id=r.local_id AND e.active=1
          WHERE r.modified_at IS NOT e.modified_at
          UNION ALL
          SELECT 1 FROM inputs i JOIN tasks t ON t.task_id=i.id
          JOIN task_handoffs h ON h.task_id=t.task_id AND h.revision=t.revision
          JOIN json_each(h.source_receipts) p
          WHERE NOT EXISTS(SELECT 1 FROM task_source_drafts d
              WHERE d.task_id=t.task_id AND d.revision=t.revision AND d.receipt=p.value))").bind(id).fetch_one(db).await?)
}
