//! Queue create-only local jobs and verify each folder and file against the linked device.
use super::{
    local_jobs::{self, ArtifactGrant, Creation, EditScope},
    SpaceStore,
};
use rushdino_agent::{runtime_context::RunTrigger, ToolContext};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use uuid::Uuid;

impl SpaceStore {
    pub(crate) async fn create_artifact(
        &self,
        ctx: &ToolContext,
        space: String,
        path: String,
        content: String,
        run: Option<String>,
        origin_run_id: Option<String>,
    ) -> Result<Value> {
        let chat = ctx
            .conversation_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::Validation("Local content requires a chat".into()))?;
        let pool = self.pool();
        let owner = super::access::selected_owner(pool, &path, None).await?;
        super::access::require(pool, owner, None).await?;
        let grant: String =
            sqlx::query_scalar("SELECT token_hash FROM space_local_grants WHERE space_id=?")
                .bind(&space)
                .fetch_optional(pool)
                .await?
                .ok_or_else(|| {
                    AppError::NotFound("Link My Space in Desktop before creating a file.".into())
                })?;
        if ctx.trigger == RunTrigger::TaskCoordinator {
            rushdino_agent::tasks::reserve_delivery(ctx, &path).await?;
        }
        if let Some(run) = run.as_deref() {
            let reserved: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM active_artifact_access WHERE space_id=? AND grant_hash=?
                 AND run_id=? AND assignee_bot_id=? AND execution_conversation_id=?
                 AND path=? AND region='' AND local_id='')"
            ).bind(&space).bind(&grant).bind(run).bind(ctx.actor()).bind(chat).bind(&path)
                .fetch_one(pool).await?;
            if !reserved {
                return Err(AppError::Conflict(
                    "No live task reservation for this artifact.".into(),
                ));
            }
        }
        // Bound the whole call, including any number of intermediate folders.
        let deadline = Instant::now() + Duration::from_secs(10);
        let folders = path
            .match_indices('/')
            .map(|(i, _)| (&path[..i], Creation::Template("folder")));
        let file = Creation::Text {
            content,
            revision: None,
        };
        let mut parent = None;
        for (target, creation) in folders.chain(std::iter::once((path.as_str(), file))) {
            let folder = target != path;
            if folder {
                let existing = sqlx::query_scalar::<_,String>(
                    "SELECT local_id FROM space_local_entries WHERE space_id=? AND path=? AND active=1 AND kind='folder'"
                ).bind(&space).bind(target).fetch_optional(pool).await?;
                if existing.is_some() {
                    parent = existing;
                    continue;
                }
            }
            let scope = EditScope {
                expected_grant: Some(ArtifactGrant {
                    owner,
                    device: grant.clone(),
                    parent,
                }),
                run: run.clone(),
                origin_run_id: origin_run_id.clone(),
                ..Default::default()
            };
            let queued = local_jobs::save_file(
                pool,
                &space,
                target,
                &Uuid::new_v4().to_string(),
                creation,
                ctx.actor(),
                chat,
                scope,
            )
            .await?;
            let operation = queued["operationId"]
                .as_str()
                .ok_or_else(|| AppError::Conflict("Missing save operation".into()))?;
            let job = local_jobs::wait_for_job_completion(
                pool,
                &space,
                operation,
                ctx.actor(),
                chat,
                ctx.mission_id.as_deref(),
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64,
            )
            .await?;
            if matches!(
                job["state"].as_str(),
                Some("waiting_for_device" | "running")
            ) {
                if ctx.is_task() {
                    return Ok(json!({"state":"unconfirmed","path":path,
                        "message":"Desktop did not confirm the Board save in time. Do not retry automatically. Check My Space before resuming the task."}));
                }
                return Ok(
                    json!({"state":job["state"],"path":target,"operation_id":operation,
                    "message": if folder { "Folder pending. Reconnect Desktop and retry artifact with the same path and content." }
                               else { "Save pending. Reconnect Desktop. Do not claim success until confirmed." }}),
                );
            }
            if job["state"] != "completed" || job["result"] != target {
                return Err(AppError::Conflict(format!(
                    "Could not create {target}: {}",
                    job["reason"]
                        .as_str()
                        .or_else(|| job["result"].as_str())
                        .or_else(|| job["state"].as_str())
                        .unwrap_or("unconfirmed")
                )));
            }
            if folder {
                parent = Some(sqlx::query_scalar::<_,String>(
                    "SELECT e.local_id FROM space_local_jobs j JOIN space_local_entries e
                     ON e.space_id=j.space_id AND e.path=j.path AND e.local_id=j.edit_file_id
                     WHERE j.space_id=? AND j.operation_id=? AND j.grant_hash=? AND e.active=1 AND e.kind='folder'"
                ).bind(&space).bind(operation).bind(&grant).fetch_optional(pool).await?
                    .ok_or_else(|| AppError::Conflict("Desktop has not confirmed the folder identity.".into()))?);
                continue;
            }
            let verified: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_local_jobs j
                 JOIN space_local_grants g ON g.space_id=j.space_id AND g.token_hash=j.grant_hash
                 JOIN space_local_entries e ON e.space_id=j.space_id AND e.path=j.path AND e.active=1
                    AND e.local_id=j.edit_file_id AND e.modified_at=j.modified_at
                 WHERE j.space_id=? AND j.operation_id=? AND j.grant_hash=? AND j.result=j.path
                   AND e.kind NOT IN ('folder','canvas') AND e.size>0
                   AND (j.task_run_id IS NULL OR EXISTS(SELECT 1 FROM live_task_jobs WHERE id=j.id)))"
            ).bind(&space).bind(operation).bind(&grant).fetch_one(pool).await?;
            if !verified {
                return Err(AppError::Conflict(
                    "Desktop has not confirmed the current file identity and revision.".into(),
                ));
            }
            return Ok(job);
        }
        unreachable!("the file follows its parent folders")
    }
}
