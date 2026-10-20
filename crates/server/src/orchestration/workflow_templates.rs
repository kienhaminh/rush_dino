//! Immutable, scoped Workflow templates and independent template Runs.

use super::OrchestrationService;
use rushdino_agent::WorkflowToolContext;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::Row;

/// Scope already resolved by the graph tool's conversation and Project authority checks.
#[derive(Debug, Clone)]
pub(crate) enum WorkflowTemplateScope {
    Operator,
    Conversation(String),
    Project { project_id: String },
}

impl WorkflowTemplateScope {
    fn key(&self, owner: &str) -> (&'static str, String) {
        match self {
            Self::Operator => ("operator", owner.to_owned()),
            Self::Conversation(conversation) => ("conversation", conversation.clone()),
            Self::Project { project_id } => ("project", project_id.clone()),
        }
    }
}

const TEMPLATES_RETIRED: &str = "Workflow templates ran schemaVersion 3 graphs, which are retired (ADR 0036). Use a fixed script Workflow process instead; saved templates stay readable.";

impl OrchestrationService {
    /// Dispatches template actions after `graph_tool` has resolved caller scope.
    pub(crate) async fn workflow_template_tool(
        &self,
        _context: WorkflowToolContext,
        scope: WorkflowTemplateScope,
        args: Value,
    ) -> Result<Value> {
        let owner = self.graph_owner()?.to_owned();
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action required".into()))?;
        validate_template_arguments(&args, action)?;
        match action {
            // Templates hold schemaVersion 3 graphs, which no longer run (ADR 0036).
            "template_save" | "template_run" => Err(AppError::Validation(TEMPLATES_RETIRED.into())),
            "template_list" => self.list_templates(&owner, &scope, &args).await,
            "template_get" => self.get_template(&owner, &scope, &args).await,
            _ => Err(AppError::Validation(format!(
                "unsupported workflow template action: {action}"
            ))),
        }
    }

    async fn list_templates(
        &self,
        owner: &str,
        scope: &WorkflowTemplateScope,
        args: &Value,
    ) -> Result<Value> {
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(100)
            .clamp(1, 100) as i64;
        let (scope_kind, scope_id) = scope.key(owner);
        let rows = sqlx::query(
            "SELECT template_id,name,current_version,created_at,updated_at \
             FROM workflow_templates WHERE owner_id=? AND scope_kind=? AND scope_id=? \
             ORDER BY updated_at DESC,template_id LIMIT ?",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(scope_id)
        .bind(limit)
        .fetch_all(self.store.pool())
        .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                json!({
                    "templateId": row.get::<String, _>("template_id"),
                    "name": row.get::<String, _>("name"),
                    "version": row.get::<i64, _>("current_version"),
                    "createdAt": row.get::<String, _>("created_at"),
                    "updatedAt": row.get::<String, _>("updated_at"),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({"items": items}))
    }

    async fn get_template(
        &self,
        owner: &str,
        scope: &WorkflowTemplateScope,
        args: &Value,
    ) -> Result<Value> {
        let template_id = required_string(args, "templateId")?;
        let version = args
            .get("version")
            .and_then(Value::as_u64)
            .filter(|version| *version > 0)
            .map(|version| {
                i64::try_from(version)
                    .map_err(|_| AppError::Validation("version is too large".into()))
            })
            .transpose()?;
        self.read_template(owner, scope, template_id, version).await
    }

    async fn read_template(
        &self,
        owner: &str,
        scope: &WorkflowTemplateScope,
        template_id: &str,
        requested_version: Option<i64>,
    ) -> Result<Value> {
        let (scope_kind, scope_id) = scope.key(owner);
        let row = sqlx::query(
            "SELECT t.template_id,t.name,t.current_version,t.created_at,t.updated_at, \
                    v.version,v.graph_json,v.input_schema_json,v.graph_digest,v.created_at AS version_created_at \
             FROM workflow_templates t JOIN workflow_template_versions v \
               ON v.template_id=t.template_id AND v.owner_id=t.owner_id \
             WHERE t.owner_id=? AND t.scope_kind=? AND t.scope_id=? AND t.template_id=? \
               AND v.version=COALESCE(?,t.current_version)",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(scope_id)
        .bind(template_id)
        .bind(requested_version)
        .fetch_optional(self.store.pool())
        .await?
        .ok_or_else(|| AppError::NotFound("workflow template not found".into()))?;
        let graph: Value =
            serde_json::from_str(&row.get::<String, _>("graph_json")).map_err(|_| {
                AppError::Validation("stored Workflow template graph is corrupt".into())
            })?;
        let input_schema: Value = serde_json::from_str(&row.get::<String, _>("input_schema_json"))
            .map_err(|_| {
                AppError::Validation("stored Workflow template schema is corrupt".into())
            })?;
        Ok(json!({
            "templateId": row.get::<String, _>("template_id"),
            "name": row.get::<String, _>("name"),
            "version": row.get::<i64, _>("version"),
            "currentVersion": row.get::<i64, _>("current_version"),
            "graph": graph,
            "inputSchema": input_schema,
            "graphDigest": row.get::<String, _>("graph_digest"),
            "createdAt": row.get::<String, _>("created_at"),
            "updatedAt": row.get::<String, _>("updated_at"),
            "versionCreatedAt": row.get::<String, _>("version_created_at"),
        }))
    }
}

fn required_string<'a>(args: &'a Value, field: &str) -> Result<&'a str> {
    args.get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| AppError::Validation(format!("{field} is required")))
}

fn validate_template_arguments(args: &Value, action: &str) -> Result<()> {
    let object = args
        .as_object()
        .ok_or_else(|| AppError::Validation("template arguments must be an object".into()))?;
    let allowed = match action {
        "template_save" => &["action", "name", "expectedVersion", "graph", "inputSchema"][..],
        "template_list" => &["action", "limit"],
        "template_get" => &["action", "templateId", "version"],
        "template_run" => &["action", "templateId", "version", "input"],
        _ => {
            return Err(AppError::Validation(
                "unsupported workflow template action".into(),
            ));
        }
    };
    if object
        .keys()
        .any(|field| !allowed.contains(&field.as_str()))
    {
        return Err(AppError::Validation(
            "unknown workflow template argument".into(),
        ));
    }
    match action {
        "template_save" => {
            required_string(args, "name")?;
            if object
                .get("expectedVersion")
                .and_then(Value::as_u64)
                .is_none_or(|version| version > i64::MAX as u64)
            {
                return Err(AppError::Validation(
                    "expectedVersion must be a non-negative integer".into(),
                ));
            }
            if !object.get("graph").is_some_and(Value::is_object)
                || !object.get("inputSchema").is_some_and(Value::is_object)
            {
                return Err(AppError::Validation(
                    "graph and inputSchema are required objects".into(),
                ));
            }
        }
        "template_list" => {
            if let Some(limit) = object.get("limit") {
                if !limit
                    .as_u64()
                    .is_some_and(|limit| (1..=100).contains(&limit))
                {
                    return Err(AppError::Validation(
                        "limit must be between 1 and 100".into(),
                    ));
                }
            }
        }
        "template_get" | "template_run" => {
            required_string(args, "templateId")?;
            let version = object.get("version").and_then(Value::as_u64);
            if action == "template_run"
                && !version.is_some_and(|version| version > 0 && version <= i64::MAX as u64)
            {
                return Err(AppError::Validation(
                    "version must be a positive integer".into(),
                ));
            }
            if action == "template_get"
                && object.contains_key("version")
                && !version.is_some_and(|version| version > 0 && version <= i64::MAX as u64)
            {
                return Err(AppError::Validation(
                    "version must be a positive integer".into(),
                ));
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
