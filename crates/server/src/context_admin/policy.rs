//! Only the authenticated operator can activate policy or grant a source across chats.
use crate::AppState;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Activation {
    space_id: String,
    path: String,
    revision: String,
    topic: String,
    #[serde(default)]
    locked: bool,
    subject_kind: String,
    subject_id: String,
    scope_kind: String,
    scope_id: String,
    /// Explicitly authorize distributing this policy text beyond its source Space.
    #[serde(default)]
    publish_to_scope: bool,
    /// Replace only this previously displayed binding of the same rule and scope.
    #[serde(default)]
    replace_binding: Option<String>,
}

async fn valid_scope(pool: &SqlitePool, kind: &str, id: &str) -> Result<bool> {
    let query = match kind {
        "all" | "team" => return Ok(id.is_empty()),
        "connection" => {
            let Some(account)=id.strip_prefix("telegram:").filter(|s|s.parse::<u64>().is_ok()) else{return Ok(false);};
            return Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_channel_accounts WHERE connection_id=?) OR EXISTS(SELECT 1 FROM conversations JOIN bots WHERE source='telegram_dm' AND owner_id='local' AND conversations.id GLOB 'telegram-dm:'||bots.id||':'||?||':*')").bind(id).bind(account).fetch_one(pool).await?);
        }
        "bot" => "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?)",
        "space" => "SELECT EXISTS(SELECT 1 FROM spaces WHERE id=?)",
        "conversation" => "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND archived_at IS NULL)",
        "mission" => "SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id=? AND retired_at IS NULL)",
        "channel" => "SELECT EXISTS(SELECT 1 FROM channels WHERE id=?)",
        "channel_group" => "SELECT EXISTS(SELECT 1 FROM channels WHERE id=? AND external_thread_id='' AND kind='group')",
        _=>return Ok(false),
    };
    Ok(sqlx::query_scalar(query).bind(id).fetch_one(pool).await?)
}

async fn load_policy_revision(
    pool: &SqlitePool,
    space_id: &str,
    path: &str,
    revision: &str,
) -> Result<(String, String)> {
    crate::spaces::require_personal(space_id)?;
    let path = crate::spaces::clean_path(path)?;
    let content: Option<String> = sqlx::query_scalar(
        "SELECT content FROM knowledge_revisions WHERE space_id=? AND path=? AND revision=?",
    )
    .bind(space_id)
    .bind(&path)
    .bind(revision)
    .fetch_optional(pool)
    .await?;
    let content = content.ok_or_else(|| AppError::NotFound("Knowledge revision".into()))?;
    if rushdino_common::digest::sha256_hex(&content) != revision {
        return Err(AppError::Validation(
            "Knowledge revision checksum mismatch".into(),
        ));
    }
    let mut lines = content.split_inclusive('\n');
    let first = lines
        .next()
        .ok_or_else(|| AppError::Validation("not an OKF page".into()))?;
    if first.trim_end() != "---" {
        return Err(AppError::Validation("not an OKF page".into()));
    }
    let mut offset = first.len();
    let mut yaml_end = None;
    for line in lines {
        if line.trim_end() == "---" {
            yaml_end = Some(offset);
            break;
        }
        offset += line.len();
    }
    let yaml_end =
        yaml_end.ok_or_else(|| AppError::Validation("invalid OKF frontmatter".into()))?;
    let metadata: serde_yaml::Value = serde_yaml::from_str(&content[first.len()..yaml_end])
        .map_err(|_| AppError::Validation("invalid OKF frontmatter".into()))?;
    let is_policy = metadata
        .get("type")
        .and_then(|v| v.as_str())
        .is_some_and(|t| t.eq_ignore_ascii_case("policy"));
    if !is_policy || content.len() > 16 * 1024 {
        return Err(AppError::Validation(
            "Choose a Policy revision within the 16 KiB limit".into(),
        ));
    }
    Ok((path, revision.to_owned()))
}

pub(crate) async fn activate(state: &AppState, mut req: Activation) -> Result<Value> {
    let pool = state.pool();
    if req.subject_kind == "bot" {
        req.subject_id =
            crate::agent_workspace_service::validate_assigned_agent(state, &req.subject_id).await?;
    }
    if !matches!(req.subject_kind.as_str(), "team" | "bot")
        || !matches!(
            req.scope_kind.as_str(),
            "all"
                | "connection"
                | "conversation"
                | "mission"
                | "space"
                | "channel"
                | "channel_group"
        )
        || !valid_scope(&pool, &req.subject_kind, &req.subject_id).await?
        || !valid_scope(&pool, &req.scope_kind, &req.scope_id).await?
        || req.topic.trim().is_empty()
        || req.topic.len() > 120
        || req.topic.chars().any(char::is_control)
    {
        return Err(AppError::Validation(
            "Invalid policy recipient, topic or environment".into(),
        ));
    }
    if !(req.publish_to_scope || req.scope_kind == "space" && req.scope_id == req.space_id) {
        return Err(AppError::Validation(
            "Publishing a policy outside its Space requires publishToScope".into(),
        ));
    }
    let (path, revision) =
        load_policy_revision(&pool, &req.space_id, &req.path, &req.revision).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(previous) = &req.replace_binding {
        let old: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT revision,revoked_at FROM context_policy_bindings WHERE id=? AND space_id=? AND path=?
             AND subject_kind=? AND subject_id=? AND scope_kind=? AND scope_id=? AND topic=? AND locked=?",
        )
        .bind(previous).bind(&req.space_id).bind(&path)
        .bind(&req.subject_kind).bind(&req.subject_id).bind(&req.scope_kind).bind(&req.scope_id)
        .bind(req.topic.trim()).bind(req.locked).fetch_optional(&mut *tx).await?;
        let (old_revision, revoked) = old
            .ok_or_else(|| AppError::Conflict("Rule scope changed; reload its bindings".into()))?;
        if revoked.is_some() {
            let current: Option<String> = sqlx::query_scalar(
                "SELECT id FROM context_policy_bindings WHERE space_id=? AND path=? AND subject_kind=? AND subject_id=?
                 AND scope_kind=? AND scope_id=? AND topic=? AND locked=? AND revision=? AND revoked_at IS NULL",
            )
            .bind(&req.space_id).bind(&path).bind(&req.subject_kind).bind(&req.subject_id)
            .bind(&req.scope_kind).bind(&req.scope_id).bind(req.topic.trim()).bind(req.locked)
            .bind(&revision).fetch_optional(&mut *tx).await?;
            let id = current
                .ok_or_else(|| AppError::Conflict("Rule changed; reload its bindings".into()))?;
            tx.commit().await?;
            return Ok(json!({"id":id,"revision":revision}));
        }
        if old_revision != revision {
            sqlx::query(
                "UPDATE context_policy_bindings SET revoked_at=CURRENT_TIMESTAMP WHERE id=?",
            )
            .bind(previous)
            .execute(&mut *tx)
            .await?;
        }
    }
    let id = Uuid::new_v4().to_string();
    let row: String=sqlx::query_scalar("INSERT INTO context_policy_bindings(id,subject_kind,subject_id,scope_kind,scope_id,topic,locked,space_id,path,revision,activated_by)
        VALUES (?,?,?,?,?,?,?,?,?,?,(SELECT operator_id FROM operator WHERE singleton=1))
        ON CONFLICT DO UPDATE SET revision=excluded.revision RETURNING id")
        .bind(&id).bind(req.subject_kind).bind(req.subject_id).bind(req.scope_kind).bind(req.scope_id)
        .bind(req.topic.trim()).bind(req.locked).bind(req.space_id).bind(&path).bind(&revision).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({"id":row,"revision":revision}))
}

pub(crate) async fn list(state: &AppState) -> Result<Value> {
    let rows = sqlx::query(
        "SELECT * FROM context_policy_bindings WHERE revoked_at IS NULL ORDER BY topic,id",
    )
    .fetch_all(state.pool().as_ref())
    .await?;
    let items:Vec<_>=rows.iter().map(|r| json!({"id":r.get::<String,_>("id"),"topic":r.get::<String,_>("topic"),"locked":r.get::<bool,_>("locked"),"scopeKind":r.get::<String,_>("scope_kind"),"scopeId":r.get::<String,_>("scope_id"),"subjectKind":r.get::<String,_>("subject_kind"),"subjectId":r.get::<String,_>("subject_id"),"spaceId":r.get::<String,_>("space_id"),"path":r.get::<String,_>("path"),"revision":r.get::<String,_>("revision")})).collect();
    Ok(json!({"items":items}))
}

pub(crate) async fn revoke(state: &AppState, id: String) -> Result<Value> {
    let affected=sqlx::query("UPDATE context_policy_bindings SET revoked_at=COALESCE(revoked_at,CURRENT_TIMESTAMP) WHERE id=?").bind(&id).execute(state.pool().as_ref()).await?.rows_affected();
    if affected == 0 {
        return Err(AppError::NotFound("policy binding".into()));
    }
    Ok(json!({"id":id,"revoked":true}))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Grant {
    source_id: String,
    source_conversation: String,
    recipient_agent: String,
    target_conversation: String,
    #[serde(default)]
    publish_to_channel: bool,
}

pub(crate) async fn grant(state: &AppState, mut req: Grant) -> Result<Value> {
    let pool = state.pool();
    req.recipient_agent =
        crate::agent_workspace_service::validate_assigned_agent(state, &req.recipient_agent)
            .await?;
    if let Some(channel) =
        rushdino_agent::channel_turn::channel_of_conversation(&req.target_conversation)
    {
        let seated:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM channels c JOIN channel_seats s ON s.channel_id=c.id WHERE c.id=? AND c.conversation_id=? AND c.state='active' AND s.bot_id=? AND s.role IN ('lead','member'))")
            .bind(channel).bind(&req.target_conversation).bind(&req.recipient_agent).fetch_one(pool.as_ref()).await?;
        if !req.publish_to_channel || !seated {
            return Err(AppError::Validation("Publishing a source to a channel requires an active speaking seat and publishToChannel".into()));
        }
    } else if !valid_scope(&pool, "conversation", &req.target_conversation).await? {
        return Err(AppError::Validation(
            "Invalid source grant destination".into(),
        ));
    }
    let id:Option<String>=sqlx::query_scalar("INSERT INTO context_handoff_source_grants(id,source_id,recipient_agent,target_conversation,granted_by)
        SELECT ?,id,?,?,(SELECT operator_id FROM operator WHERE singleton=1) FROM context_hub_sources WHERE id=? AND conversation_id=? AND ready=1
        ON CONFLICT DO UPDATE SET source_id=excluded.source_id RETURNING id")
        .bind(Uuid::new_v4().to_string()).bind(req.recipient_agent).bind(req.target_conversation).bind(req.source_id).bind(req.source_conversation).fetch_optional(pool.as_ref()).await?;
    Ok(
        json!({"id":id.ok_or_else(||AppError::NotFound("context source in the specified conversation".into()))?}),
    )
}

pub(crate) async fn revoke_grant(state: &AppState, id: String) -> Result<Value> {
    let affected=sqlx::query("UPDATE context_handoff_source_grants SET revoked_at=COALESCE(revoked_at,CURRENT_TIMESTAMP) WHERE id=?").bind(&id).execute(state.pool().as_ref()).await?.rows_affected();
    if affected == 0 {
        return Err(AppError::NotFound("source grant".into()));
    }
    Ok(json!({"id":id,"revoked":true}))
}
