//! Immutable, scoped Workflow templates and independent template Runs.

use super::{
    workflow_store::graph::{GraphAction, GraphCommand},
    OrchestrationService,
};
use rushdino_agent::WorkflowToolContext;
use rushdino_common::{
    orchestration::{
        command_digest, validate_workflow_graph, validate_workflow_template, WorkflowGraph,
    },
    AppError, Result,
};
use serde_json::{json, Value};
use sqlx::Row;

/// Scope already resolved by the graph tool's conversation and Project authority checks.
#[derive(Debug, Clone)]
pub(crate) enum WorkflowTemplateScope {
    Operator,
    Conversation(String),
    Project {
        project_id: String,
        agent_id: String,
    },
}

impl WorkflowTemplateScope {
    fn key(&self, owner: &str) -> (&'static str, String) {
        match self {
            Self::Operator => ("operator", owner.to_owned()),
            Self::Conversation(conversation) => ("conversation", conversation.clone()),
            Self::Project { project_id, .. } => ("project", project_id.clone()),
        }
    }

    fn project(&self) -> Option<(&str, &str)> {
        match self {
            Self::Project {
                project_id,
                agent_id,
            } => Some((project_id, agent_id)),
            _ => None,
        }
    }
}

impl OrchestrationService {
    /// Dispatches template actions after `graph_tool` has resolved caller scope.
    pub(crate) async fn workflow_template_tool(
        &self,
        context: WorkflowToolContext,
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
            "template_save" => self.save_template(&owner, &scope, &context, &args).await,
            "template_list" => self.list_templates(&owner, &scope, &args).await,
            "template_get" => self.get_template(&owner, &scope, &args).await,
            "template_run" => self.run_template(&owner, &scope, &context, &args).await,
            _ => Err(AppError::Validation(format!(
                "unsupported workflow template action: {action}"
            ))),
        }
    }

    async fn save_template(
        &self,
        owner: &str,
        scope: &WorkflowTemplateScope,
        context: &WorkflowToolContext,
        args: &Value,
    ) -> Result<Value> {
        let name = required_string(args, "name")?.trim();
        if name.len() > 128 || name.chars().any(char::is_control) {
            return Err(AppError::Validation("template name is invalid".into()));
        }
        let expected = args
            .get("expectedVersion")
            .and_then(Value::as_u64)
            .filter(|version| *version <= i64::MAX as u64)
            .ok_or_else(|| AppError::Validation("expectedVersion is required".into()))?;
        let mut graph: WorkflowGraph = serde_json::from_value(
            args.get("graph")
                .cloned()
                .ok_or_else(|| AppError::Validation("graph is required".into()))?,
        )
        .map_err(|error| AppError::Validation(format!("invalid template graph: {error}")))?;
        if graph.schema_version != 3 {
            return Err(AppError::Validation(
                "Workflow templates require graph schema version 3".into(),
            ));
        }
        let input_schema = args
            .get("inputSchema")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| AppError::Validation("inputSchema is required".into()))?;
        if graph
            .input_schema
            .as_ref()
            .is_some_and(|embedded| embedded != &input_schema)
        {
            return Err(AppError::Validation(
                "graph.inputSchema must match inputSchema".into(),
            ));
        }
        graph.input_schema = Some(input_schema.clone());
        validate_workflow_template(&graph).map_err(|diagnostics| {
            AppError::Validation(format_diagnostics("invalid_workflow_template", diagnostics))
        })?;
        super::workflow_functions::validate(&graph)?;

        let graph_json = serde_json::to_string(&graph)
            .map_err(|error| AppError::Validation(format!("invalid template graph: {error}")))?;
        let input_schema_json = serde_json::to_string(&input_schema)
            .map_err(|error| AppError::Validation(format!("invalid inputSchema: {error}")))?;
        let digest = command_digest("workflow_template_v1", &(&graph, &input_schema))
            .map_err(|error| AppError::Validation(format!("invalid template digest: {error}")))?;
        let (scope_kind, scope_id) = scope.key(owner);
        let payload_digest = command_digest("workflow_template_save_v1", args)
            .map_err(|error| AppError::Validation(format!("invalid save identity: {error}")))?;
        let now = chrono::Utc::now().to_rfc3339();
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(row) = sqlx::query(
            "SELECT payload_digest,response_json FROM workflow_template_call_receipts \
             WHERE owner_id=? AND scope_kind=? AND scope_id=? AND run_id=? AND tool_call_id=? \
               AND operation='template_save'",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(&scope_id)
        .bind(&context.run_id)
        .bind(&context.tool_call_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            if row.get::<String, _>("payload_digest") != payload_digest {
                return Err(AppError::Conflict(
                    "workflow template command identity was reused with different content".into(),
                ));
            }
            let response = serde_json::from_str(&row.get::<String, _>("response_json"))
                .map_err(|_| AppError::Validation("stored template receipt is corrupt".into()))?;
            tx.commit().await?;
            return Ok(response);
        }
        let existing = sqlx::query(
            "SELECT template_id,current_version FROM workflow_templates \
             WHERE owner_id=? AND scope_kind=? AND scope_id=? AND name=? COLLATE NOCASE",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(&scope_id)
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?;

        let (template_id, version) = if let Some(row) = existing {
            let template_id: String = row.get("template_id");
            let current: i64 = row.get("current_version");
            if expected != current as u64 {
                return Err(AppError::Conflict(
                    "workflow template version conflict".into(),
                ));
            }
            let next = current.checked_add(1).ok_or_else(|| {
                AppError::Conflict("workflow template version limit reached".into())
            })?;
            sqlx::query(
                "INSERT INTO workflow_template_versions \
                 (template_id,owner_id,version,graph_json,input_schema_json,graph_digest,created_at) \
                 VALUES (?,?,?,?,?,?,?)",
            )
            .bind(&template_id)
            .bind(owner)
            .bind(next)
            .bind(&graph_json)
            .bind(&input_schema_json)
            .bind(&digest)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            let changed = sqlx::query(
                "UPDATE workflow_templates SET current_version=?,updated_at=? \
                 WHERE owner_id=? AND template_id=? AND current_version=?",
            )
            .bind(next)
            .bind(&now)
            .bind(owner)
            .bind(&template_id)
            .bind(current)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed != 1 {
                return Err(AppError::Conflict(
                    "workflow template version conflict".into(),
                ));
            }
            (template_id, next)
        } else {
            if expected != 0 {
                return Err(AppError::Conflict(
                    "workflow template version conflict".into(),
                ));
            }
            let template_id = format!("wftpl_{}", uuid::Uuid::new_v4().simple());
            sqlx::query(
                "INSERT INTO workflow_templates \
                 (template_id,owner_id,scope_kind,scope_id,name,current_version,created_at,updated_at) \
                 VALUES (?,?,?,?,?,1,?,?)",
            )
            .bind(&template_id)
            .bind(owner)
            .bind(scope_kind)
            .bind(&scope_id)
            .bind(name)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO workflow_template_versions \
                 (template_id,owner_id,version,graph_json,input_schema_json,graph_digest,created_at) \
                 VALUES (?,?,1,?,?,?,?)",
            )
            .bind(&template_id)
            .bind(owner)
            .bind(&graph_json)
            .bind(&input_schema_json)
            .bind(&digest)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            (template_id, 1)
        };
        let response = json!({
            "templateId": template_id,
            "name": name,
            "version": version,
            "graphDigest": digest,
            "createdAt": now,
        });
        sqlx::query(
            "INSERT INTO workflow_template_call_receipts \
             (owner_id,scope_kind,scope_id,run_id,tool_call_id,operation,payload_digest,response_json,created_at) \
             VALUES (?,?,?,?,?,'template_save',?,?,?)",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(&scope_id)
        .bind(&context.run_id)
        .bind(&context.tool_call_id)
        .bind(&payload_digest)
        .bind(serde_json::to_string(&response).map_err(|error| {
            AppError::Validation(format!("could not encode template response: {error}"))
        })?)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(response)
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

    async fn run_template(
        &self,
        owner: &str,
        scope: &WorkflowTemplateScope,
        context: &WorkflowToolContext,
        args: &Value,
    ) -> Result<Value> {
        let requested_template = required_string(args, "templateId")?.to_owned();
        let requested_version = args["version"].as_u64().unwrap_or_default();
        let budget_usd = match args.get("budgetUsd") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_f64()
                    .filter(|usd| usd.is_finite() && *usd > 0.0)
                    .ok_or_else(|| {
                        AppError::Validation("budgetUsd must be a positive amount".into())
                    })?,
            ),
        };
        let (scope_kind, scope_id) = scope.key(owner);
        let run_digest = command_digest(
            "workflow_template_run_identity_v1",
            &(
                owner,
                scope_kind,
                &scope_id,
                &context.run_id,
                &context.tool_call_id,
            ),
        )
        .map_err(|error| AppError::Validation(format!("invalid template run identity: {error}")))?;
        // Unbudgeted runs keep their original digest so earlier bindings replay.
        let request = (&requested_template, requested_version, args.get("input"));
        let request_digest = match budget_usd {
            None => command_digest("workflow_template_run_request_v1", &request),
            Some(usd) => command_digest("workflow_template_run_request_v1", &(request, usd)),
        }
        .map_err(|error| AppError::Validation(format!("invalid template run request: {error}")))?;
        let work = format!(
            "work_{}",
            uuid::Uuid::from_bytes(
                hex::decode(&run_digest[..32])
                    .map_err(|error| AppError::Validation(format!(
                        "invalid run identity: {error}"
                    )))?
                    .try_into()
                    .map_err(|_| AppError::Validation("invalid run identity".into()))?,
            )
        );

        let binding = sqlx::query(
            "SELECT work_id,template_id,template_version,request_digest \
             FROM workflow_template_run_bindings \
             WHERE owner_id=? AND scope_kind=? AND scope_id=? AND run_id=? AND tool_call_id=?",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(&scope_id)
        .bind(&context.run_id)
        .bind(&context.tool_call_id)
        .fetch_optional(self.store.pool())
        .await?;
        let (template_id, version, work) = if let Some(row) = binding {
            let template_id: String = row.get("template_id");
            let version: i64 = row.get("template_version");
            let bound_work: String = row.get("work_id");
            let bound_digest: String = row.get("request_digest");
            if template_id != requested_template
                || version != requested_version as i64
                || bound_digest != request_digest
                || bound_work != work
            {
                return Err(AppError::Conflict(
                    "workflow template run identity was reused with different content".into(),
                ));
            }
            (template_id, version, bound_work)
        } else {
            match self.store.graph_get(owner, &work).await {
                Ok(_) => {
                    return Err(AppError::Conflict(
                        "Workflow run exists without its template binding".into(),
                    ));
                }
                Err(super::workflow_store::StoreError::NotFound) => {}
                Err(error) => return Err(graph_store_error(error)),
            }
            (
                requested_template.clone(),
                i64::try_from(requested_version)
                    .map_err(|_| AppError::Validation("version is too large".into()))?,
                work,
            )
        };

        // A durable binding makes retries independent of the mutable current
        // version and rejects a reused call identity with different arguments.
        match self.store.graph_get(owner, &work).await {
            Ok(existing) => {
                self.link_project_run(scope, &work).await?;
                if existing["state"] == "queued"
                    && existing["reason"] == "draft"
                    && existing["workflowVersion"] == 1
                {
                    let started = self
                        .execute_graph_command(
                            &work,
                            &GraphCommand {
                                budget_usd: None,
                                action: GraphAction::Start,
                                command_id: format!("template-run-{run_digest}-start"),
                                expected_version: 1,
                                graph: None,
                                reason: None,
                            },
                            None,
                            None,
                        )
                        .await?;
                    return Ok(template_run_result(
                        &template_id,
                        version as u64,
                        &work,
                        started,
                    ));
                }
                return Ok(template_run_result(
                    &template_id,
                    version as u64,
                    &work,
                    existing,
                ));
            }
            Err(super::workflow_store::StoreError::NotFound) => {}
            Err(error) => return Err(graph_store_error(error)),
        }

        let template = self
            .read_template(owner, scope, &template_id, Some(version))
            .await?;
        let mut graph: WorkflowGraph =
            serde_json::from_value(template["graph"].clone()).map_err(|_| {
                AppError::Validation("stored Workflow template graph is corrupt".into())
            })?;
        graph.input_schema = Some(template["inputSchema"].clone());
        graph.input = args
            .get("input")
            .cloned()
            .unwrap_or_else(|| graph.input.clone());
        validate_workflow_graph(&graph).map_err(|diagnostics| {
            AppError::Validation(format_diagnostics("invalid_workflow_input", diagnostics))
        })?;
        super::workflow_functions::validate(&graph)?;

        let conversation = context.conversation_id.as_str();
        match scope {
            WorkflowTemplateScope::Project { project_id, .. } => {
                super::workflow_specs::admit_for_project(&self.specs(), project_id, &graph).await?;
            }
            WorkflowTemplateScope::Operator | WorkflowTemplateScope::Conversation(_) => {
                super::workflow_specs::admit(
                    self.store.pool(),
                    &self.specs(),
                    conversation,
                    &graph,
                )
                .await?;
            }
        }
        self.bind_template_run(
            owner,
            scope_kind,
            &scope_id,
            context,
            &work,
            &template_id,
            version,
            &request_digest,
        )
        .await?;

        let created = self
            .execute_graph_command(
                &work,
                &GraphCommand {
                    budget_usd,
                    action: GraphAction::Create,
                    command_id: format!("template-run-{run_digest}-create"),
                    expected_version: 0,
                    graph: Some(graph),
                    reason: None,
                },
                Some(conversation),
                Some(&context.run_id),
            )
            .await?;
        self.link_project_run(scope, &work).await?;
        let workflow_version = created["workflowVersion"]
            .as_u64()
            .ok_or_else(|| AppError::Validation("missing workflow version".into()))?;
        let started = self
            .execute_graph_command(
                &work,
                &GraphCommand {
                    budget_usd: None,
                    action: GraphAction::Start,
                    command_id: format!("template-run-{run_digest}-start"),
                    expected_version: workflow_version,
                    graph: None,
                    reason: None,
                },
                None,
                None,
            )
            .await?;
        Ok(template_run_result(
            &template_id,
            version as u64,
            &work,
            started,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn bind_template_run(
        &self,
        owner: &str,
        scope_kind: &str,
        scope_id: &str,
        context: &WorkflowToolContext,
        work: &str,
        template_id: &str,
        version: i64,
        request_digest: &str,
    ) -> Result<()> {
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(row) = sqlx::query(
            "SELECT work_id,template_id,template_version,request_digest \
             FROM workflow_template_run_bindings \
             WHERE owner_id=? AND scope_kind=? AND scope_id=? AND run_id=? AND tool_call_id=?",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(scope_id)
        .bind(&context.run_id)
        .bind(&context.tool_call_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            if row.get::<String, _>("work_id") != work
                || row.get::<String, _>("template_id") != template_id
                || row.get::<i64, _>("template_version") != version
                || row.get::<String, _>("request_digest") != request_digest
            {
                return Err(AppError::Conflict(
                    "workflow template run identity was reused with different content".into(),
                ));
            }
            tx.commit().await?;
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO workflow_template_run_bindings \
             (owner_id,scope_kind,scope_id,run_id,tool_call_id,work_id,template_id,template_version,request_digest,created_at) \
             VALUES (?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(owner)
        .bind(scope_kind)
        .bind(scope_id)
        .bind(&context.run_id)
        .bind(&context.tool_call_id)
        .bind(work)
        .bind(template_id)
        .bind(version)
        .bind(request_digest)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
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

    async fn link_project_run(&self, scope: &WorkflowTemplateScope, work: &str) -> Result<()> {
        if let Some((project_id, agent_id)) = scope.project() {
            self.record_project_work(work, project_id, Some(agent_id))
                .await?;
        }
        Ok(())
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
        "template_run" => &["action", "templateId", "version", "input", "budgetUsd"],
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

fn format_diagnostics(
    prefix: &str,
    diagnostics: Vec<rushdino_common::orchestration::WorkflowGraphDiagnostic>,
) -> String {
    let listed = diagnostics
        .iter()
        .map(|diagnostic| format!("{} at {}", diagnostic.code, diagnostic.path))
        .collect::<Vec<_>>();
    format!("{prefix}: {}", listed.join("; "))
}

fn graph_store_error(error: super::workflow_store::StoreError) -> AppError {
    match error {
        super::workflow_store::StoreError::NotFound => {
            AppError::NotFound("workflow not found".into())
        }
        super::workflow_store::StoreError::Unavailable(error) => AppError::Db(Box::new(error)),
        other => AppError::Validation(other.to_string()),
    }
}

fn template_run_result(template_id: &str, version: u64, work: &str, workflow: Value) -> Value {
    json!({
        "templateId": template_id,
        "templateVersion": version,
        "workflowId": work,
        "workflow": workflow,
    })
}
