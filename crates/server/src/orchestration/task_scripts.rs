//! Script workflow batches remain in one phase and preserve the approved validator.
use super::{
    process::{ProcessDefinition, WorkflowMode},
    workflow_store::{
        graph::{GraphAction, GraphCommand},
        StoreError,
    },
    OrchestrationService,
};
use rushdino_common::{
    commands::Catalog,
    models::{Message, Role, DESKTOP_CONVERSATION_ID},
    orchestration::{validate_workflow_graph, WorkflowGraph},
    AppError, Result,
};
use serde_json::{json, Value};
use sqlx::Row;

const MAX_BATCHES: i64 = 32;
const OVERRUN_SLACK_SECONDS: i64 = 120;
/// Consecutive batches whose nodes failed before the phase stops for attention.
const MAX_FAILED_BATCHES: i64 = 3;
const NODE_ERROR_CHARS: usize = 400;
const PLANNER: &str = r#"SCRIPT_WORKFLOW_PLANNER. You are the Project Manager. Return only JSON {"processId":string|null,"graph":<schemaVersion 4 WorkflowGraph>,"reason":string}. Select an available fixed workflow without modifying its graph, or create an adaptive script batch from the task, prior validated outputs, and validator feedback. When selection is adaptive never select fixed. A v4 graph has objective,criteria,maxConcurrency,nodes,edges,validator:{source,criteria}; each node has id,capability:"script",instructions,dependsOn,arguments,inputSchema,outputSchema,script:{source},validator:{source,criteria},timeoutSeconds,maxAttempts. Every node validator and the final validator need both source and criteria. edges is required: [{from,to,mappings:[{fromPointer,toPointer}]}] with JSON Pointers; every dependsOn entry needs one edge from that node (mappings may be []), and no edge may exist without its dependsOn entry. A script's input is its node arguments overlaid by its edge mappings, and must match inputSchema. Use typed object schemas; every properties entry is itself a schema with a type, such as {"type":"string"}, never a bare type name or {}. JavaScript source has input, rd.call(command,args), rd.emit and return JSON. Command arguments: files.read {workspaceId,path}; files.write {workspaceId,path,content,createOnly?}; agent.run {prompt,workspaceId|environmentId,cwd?,timeoutSecs?<=1800,agent?,modelTier?} runs RushDino's own agent on the prompt with the basic tools, writing only inside that workspace or environment, and returns data {agent,status,result,changedFiles}; agent optionally names a teammate such as ankylo (the default, for code) or triceratops (review) whose prompt it uses; for each new agent.run set modelTier to fast by default, balanced for ordinary work needing more capability, or deep for complex reasoning and coding; the tier uses the Workflow provider, and omitting it keeps the Workflow pinned model; exec.process {workspaceId,argv:[program,...args],cwd?,timeoutMs?,mode:"oneshot"} starts a process and answers status "accepted" with executionId on the result itself; execution.wait {executionId,cursor?,timeoutMs?<=30000} returns data {state,cursor,exit,output:{stdout,stderr}} at the next change, so loop passing back data.cursor until data.state is succeeded, failed, expired, cancelled or unknown. Every rd.call returns {status,data,error}; check status before reading data. Do plain file edits, such as documents, configuration or data, in the script itself with files.read and files.write; reserve agent.run for code changes and other work that needs an agent to read, edit and run checks. environment.create makes a runnable environment of the Project (worktree, branch, services, URL), agent.run takes its environmentId to build there, environment.probe checks its URL and environment.release stops it after handoff. workspaceId is an id from request.workspaces; cwd is a relative path inside that workspace, omitted for its root. Teammates are not commands; a script reaches one only through agent.run with its name. Scripts may return continuation:{graph:<v4>,reason:string}. Validators return {passed,summary,criteria:[{criterion,passed,evidence:[{nodeId,quote}]}]} matching every supplied criterion and quoting literal nonempty substrings of inputs.outputs[nodeId] (serialized JSON strings). Node validator receives {criteria,inputs:{outputs:{nodeId:serializedCandidate}},value,input}; workflow validator receives {criteria,inputs:{outputs}}. Prior batches are namespaced batch0_nodeId. All scripts must join required children. Do not weaken the final validator. For a new adaptive workflow provide a final validator for ALL Task criteria; it runs after each batch and may reject partial progress. Failed or unvalidated executionOutcomes may guide repairs but cannot prove completion. Respect project scope and bounded execution. The final validator, not the planner, decides completion."#;

const LEGACY_PROCESS_RETIRED: &str = "This phase uses a Workflow process without a fixed or adaptive mode, which only the retired legacy planner could run. Cancel the Task and start a new one.";
const LEGACY_PLAN_RETIRED: &str = "This Task was planned by the retired legacy planner and cannot continue. Cancel the Task and start a new one.";

impl OrchestrationService {
    pub(super) async fn tick_script_task(
        &self,
        owner: &str,
        task: &Value,
        phase: &sqlx::sqlite::SqliteRow,
    ) -> Result<()> {
        let phase_id: String = phase.get("phase_id");
        let snapshot = phase.get::<Option<String>, _>("process_snapshot_json");
        let mut process: Option<ProcessDefinition> = snapshot
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(encoding)?;
        let catalog: Vec<ProcessDefinition> =
            serde_json::from_str(&phase.get::<String, _>("catalog_snapshot_json"))
                .map_err(encoding)?;
        if process.as_ref().is_some_and(|p| p.mode.is_none()) {
            return Err(AppError::Conflict(LEGACY_PROCESS_RETIRED.into()));
        }
        if process.is_none() {
            let legacy_call: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM task_planner_calls c JOIN task_phases p ON p.phase_id=c.phase_id WHERE p.owner_id=? AND p.task_id=?)",
            )
            .bind(owner)
            .bind(task["id"].as_str())
            .fetch_one(self.store.pool())
            .await?;
            if legacy_call {
                return Err(AppError::Conflict(LEGACY_PLAN_RETIRED.into()));
            }
        }
        let latest=sqlx::query("SELECT ordinal,workflow_id,graph_json FROM task_script_batches WHERE phase_id=? ORDER BY ordinal DESC LIMIT 1").bind(&phase_id).fetch_optional(self.store.pool()).await?;
        let ordinal = latest.as_ref().map_or(0, |b| b.get::<i64, _>("ordinal"));
        if !self
            .commands
            .get()
            .is_some_and(|commands| commands.script_runtime_available())
        {
            return Err(AppError::Conflict(
                crate::commands::SCRIPT_RUNTIME_UNAVAILABLE.into(),
            ));
        }
        if let Some(batch) = latest {
            let work: String = batch.get("workflow_id");
            let graph: WorkflowGraph =
                serde_json::from_str(&batch.get::<String, _>("graph_json")).map_err(encoding)?;
            let child = self
                .ensure_script_batch(owner, task, &phase_id, ordinal, &work, graph)
                .await?;
            if child["attempts"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|a| matches!(a["status"].as_str(), Some("running" | "unknown")))
            {
                if child["state"] == "unknown" {
                    return Err(AppError::Conflict(
                        "Script effects need reconciliation before continuing.".into(),
                    ));
                }
                if let Some(node) = overrun_attempt(&child, chrono::Utc::now()) {
                    return Err(AppError::Conflict(format!(
                        "Script node {node} is still running past its timeout. Review the batch Workflow and resume the Task once it settles."
                    )));
                }
                return Ok(());
            }
            match child["state"].as_str() {
                Some("completed") => {
                    let summary = child["attempts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|a| a["nodeId"] == "__verify" && a["status"] == "succeeded")
                        .and_then(|a| a["output"].as_str())
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .and_then(|v| v["summary"].as_str().map(str::to_owned))
                        .unwrap_or_else(|| "Workflow and Task criteria verified.".into());
                    let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
                    let now = chrono::Utc::now().to_rfc3339();
                    let changed=sqlx::query("UPDATE tasks SET state='completed',result=?,reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND state IN ('planning','running')").bind(&summary).bind(&now).bind(owner).bind(task["id"].as_str()).execute(&mut *tx).await?.rows_affected();
                    if changed > 0 {
                        sqlx::query("UPDATE task_phases SET state='completed',summary=?,reason=NULL,updated_at=? WHERE phase_id=?").bind(&summary).bind(&now).bind(&phase_id).execute(&mut *tx).await?;
                        super::task::publish_task_outcome(
                            &mut tx,
                            owner,
                            task["id"].as_str().unwrap_or_default(),
                            "completed",
                            &summary,
                            &now,
                        )
                        .await?;
                    }
                    tx.commit().await?;
                    return Ok(());
                }
                Some("failed") => {
                    // A script that never received an execution failed at
                    // admission; another batch would only repeat the refusal.
                    let unadmitted: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM workflow_attempts a \
                         WHERE a.owner_id=? AND a.work_id=? AND a.status='failed' \
                         AND NOT EXISTS(SELECT 1 FROM workflow_script_bindings b \
                         WHERE b.attempt_id=a.attempt_id AND b.execution_id IS NOT NULL))",
                    )
                    .bind(owner)
                    .bind(&work)
                    .fetch_one(self.store.pool())
                    .await?;
                    if unadmitted {
                        return Err(AppError::Conflict(
                            "A Workflow script could not be admitted. Review its error and explicitly retry; no further batch was planned.".into(),
                        ));
                    }
                    // A resume grants a fresh run of attempts, so only batches
                    // planned since the latest resume count.
                    let recent: Vec<String> = sqlx::query_scalar(
                        "SELECT w.state || ':' || w.reason FROM task_script_batches b \
                         JOIN works w ON w.work_id=b.workflow_id AND w.owner_id=b.owner_id \
                         WHERE b.phase_id=? AND b.created_at > COALESCE((SELECT MAX(r.created_at) \
                         FROM task_command_receipts r WHERE r.owner_id=? AND r.task_id=? \
                         AND r.operation='resume'), '') ORDER BY b.ordinal DESC LIMIT ?",
                    )
                    .bind(&phase_id)
                    .bind(owner)
                    .bind(task["id"].as_str())
                    .bind(MAX_FAILED_BATCHES)
                    .fetch_all(self.store.pool())
                    .await?;
                    if recent.len() as i64 == MAX_FAILED_BATCHES
                        && recent.iter().all(|r| r == "failed:node_failed")
                    {
                        return Err(AppError::Conflict(format!(
                            "{MAX_FAILED_BATCHES} script batches in a row failed in their nodes; no further batch was planned. Last errors: {}",
                            node_errors(&child)
                        )));
                    }
                }
                Some("executing" | "queued") => return Ok(()),
                // A paused child holds the Task where it is until it resumes.
                Some("waiting_for_input")
                    if child["reason"]
                        .as_str()
                        .is_some_and(super::workflow_store::graph::is_paused_reason) =>
                {
                    return Ok(())
                }
                _ => {
                    return Err(AppError::Conflict(
                        "Workflow execution needs review before continuing.".into(),
                    ))
                }
            }
            let policy = process
                .as_ref()
                .ok_or_else(|| AppError::Agent("Missing script policy.".into()))?;
            if policy.mode == Some(WorkflowMode::Fixed) {
                return Err(AppError::Conflict("Fixed workflow failed validation. Review its evidence, retry or update the workflow, and resume the Task once the workflow completes.".into()));
            }
            if ordinal + 1 >= MAX_BATCHES {
                return Err(AppError::Validation(
                    "Adaptive workflow reached its batch limit. Review the evidence.".into(),
                ));
            }
            let mut continuation = None;
            for attempt in child["attempts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| {
                    a["status"] == "succeeded"
                        && a["nodeId"] != "__verify"
                        && a["revisionId"] == child["revisionId"]
                })
            {
                let value: Value = attempt["output"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(Value::Null);
                if value["continuation"]["graph"].is_object() {
                    if continuation.is_some() {
                        return Err(AppError::Validation(
                            "Multiple adaptive continuations conflict; review the plan.".into(),
                        ));
                    }
                    continuation = Some(
                        serde_json::from_value::<WorkflowGraph>(
                            value["continuation"]["graph"].clone(),
                        )
                        .map_err(encoding)?,
                    );
                }
            }
            let graph = match continuation {
                Some(graph) => graph,
                None => {
                    self.plan_script_batch(
                        task,
                        &phase_id,
                        ordinal + 1,
                        Some(policy),
                        &catalog,
                        Some(child),
                    )
                    .await?
                    .1
                }
            };
            self.admit_script_batch(owner, task, &phase_id, ordinal + 1, policy, graph)
                .await?;
            return Ok(());
        }
        let graph = if let Some(policy) = &process {
            match &policy.graph {
                Some(graph) => graph.clone(),
                None => {
                    self.plan_script_batch(task, &phase_id, 0, Some(policy), &catalog, None)
                        .await?
                        .1
                }
            }
        } else {
            let (selected, graph) = self
                .plan_script_batch(task, &phase_id, 0, None, &catalog, None)
                .await?;
            process = Some(selected);
            graph
        };
        self.admit_script_batch(
            owner,
            task,
            &phase_id,
            0,
            process
                .as_ref()
                .ok_or_else(|| AppError::Agent("Missing Workflow policy".into()))?,
            graph,
        )
        .await?;
        Ok(())
    }

    async fn admit_script_batch(
        &self,
        owner: &str,
        task: &Value,
        phase: &str,
        ordinal: i64,
        process: &ProcessDefinition,
        mut graph: WorkflowGraph,
    ) -> Result<()> {
        if graph.schema_version != 4
            || graph.nodes.len() > process.max_nodes
            || graph
                .nodes
                .iter()
                .any(|n| n.max_attempts > 2 || n.timeout_seconds > 3600)
        {
            return Err(AppError::Validation(
                "Script batch exceeds its policy limits.".into(),
            ));
        }
        validate_workflow_graph(&graph).map_err(|diagnostics| {
            let listed: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
            tracing::warn!(phase, diagnostics = %listed.join("; "), "invalid adaptive script graph");
            AppError::Validation("Invalid adaptive script graph.".into())
        })?;
        graph.validator = process.validator.clone();
        graph.criteria = process.completion_criteria.clone();
        for criterion in task["criteria"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !graph.criteria.iter().any(|c| c == criterion) {
                graph.criteria.push(criterion.to_owned());
            }
        }
        graph
            .validator
            .as_mut()
            .ok_or_else(|| AppError::Validation("Workflow final validator is required.".into()))?
            .criteria = graph.criteria.clone();
        validate_workflow_graph(&graph).map_err(|_| {
            AppError::Validation("Invalid final Workflow validator contract.".into())
        })?;
        let encoded = serde_json::to_string(&graph).map_err(encoding)?;
        if encoded.len() > rushdino_common::orchestration::MAX_WORKFLOW_GRAPH_BYTES {
            return Err(AppError::Validation(
                "Script batch exceeds the graph size limit.".into(),
            ));
        }
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let state: String =
            sqlx::query_scalar("SELECT state FROM tasks WHERE owner_id=? AND task_id=?")
                .bind(owner)
                .bind(task["id"].as_str())
                .fetch_one(&mut *tx)
                .await?;
        if !matches!(state.as_str(), "planning" | "running") {
            return Ok(());
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM task_script_batches WHERE phase_id=? AND ordinal=?)",
        )
        .bind(phase)
        .bind(ordinal)
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            return Ok(());
        }
        // Admission follows only a settled prior batch; never replay uncertain effects.
        super::task::ensure_settled_task_children(
            &mut tx,
            owner,
            task["id"].as_str().unwrap_or_default(),
        )
        .await?;
        let now = chrono::Utc::now().to_rfc3339();
        let work = format!("work_{phase}_batch_{ordinal}");
        sqlx::query("INSERT INTO task_script_batches(phase_id,owner_id,task_id,ordinal,workflow_id,graph_json,created_at) VALUES(?,?,?,?,?,?,?)").bind(phase).bind(owner).bind(task["id"].as_str()).bind(ordinal).bind(&work).bind(&encoded).bind(&now).execute(&mut *tx).await?;
        if ordinal == 0 {
            sqlx::query("UPDATE task_phases SET process_snapshot_json=?,graph_json=?,workflow_id=?,state='running',updated_at=? WHERE phase_id=? AND graph_json IS NULL").bind(serde_json::to_string(process).map_err(encoding)?).bind(&encoded).bind(&work).bind(&now).bind(phase).execute(&mut *tx).await?;
        }
        sqlx::query(
            "UPDATE task_phases SET state='running',reason=NULL,updated_at=? WHERE phase_id=?",
        )
        .bind(&now)
        .bind(phase)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE tasks SET state='running',reason=NULL,version=version+1,updated_at=? WHERE task_id=?").bind(&now).bind(task["id"].as_str()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn ensure_script_batch(
        &self,
        owner: &str,
        task: &Value,
        phase: &str,
        ordinal: i64,
        work: &str,
        graph: WorkflowGraph,
    ) -> Result<Value> {
        let mut child = match self.store.graph_get(owner, work).await {
            Ok(child) => child,
            Err(StoreError::NotFound) => {
                self.create_project_graph(
                    work,
                    &GraphCommand {
                        action: GraphAction::Create,
                        command_id: format!("{phase}_batch_{ordinal}_create"),
                        expected_version: 0,
                        graph: Some(graph),
                        reason: None,
                    },
                    task["originConversationId"]
                        .as_str()
                        .unwrap_or(DESKTOP_CONVERSATION_ID),
                    None,
                    task["projectId"].as_str().unwrap_or_default(),
                    None,
                )
                .await?;
                self.store
                    .graph_get(owner, work)
                    .await
                    .map_err(super::workflow_service::store_error)?
            }
            Err(e) => return Err(super::workflow_service::store_error(e)),
        };
        if child["state"] == "queued" && child["reason"] == "draft" {
            self.execute_graph_command(
                work,
                &GraphCommand {
                    action: GraphAction::Start,
                    command_id: format!("{phase}_batch_{ordinal}_start"),
                    expected_version: child["workflowVersion"].as_u64().unwrap_or_default(),
                    graph: None,
                    reason: None,
                },
                None,
                None,
            )
            .await?;
            child = self
                .store
                .graph_get(owner, work)
                .await
                .map_err(super::workflow_service::store_error)?;
        }
        Ok(child)
    }

    async fn plan_script_batch(
        &self,
        task: &Value,
        phase: &str,
        ordinal: i64,
        policy: Option<&ProcessDefinition>,
        catalog: &[ProcessDefinition],
        history: Option<Value>,
    ) -> Result<(ProcessDefinition, WorkflowGraph)> {
        let call = format!("{phase}_script_{ordinal}_v{}", task["version"]);
        let stored =
            sqlx::query("SELECT state,response_text FROM task_script_plans WHERE call_id=?")
                .bind(&call)
                .fetch_optional(self.store.pool())
                .await?;
        let response = if let Some(stored) = stored {
            if stored.get::<String, _>("state") != "completed" {
                return Err(AppError::Conflict(
                    "Script planning did not settle; review and resume.".into(),
                ));
            }
            stored.get::<String, _>("response_text")
        } else {
            let available: Vec<_> = catalog
                .iter()
                .filter(|p| {
                    p.available()
                        && p.mode.is_some()
                        && (task["workflowSelection"] != "adaptive"
                            || p.mode == Some(WorkflowMode::Adaptive))
                })
                .collect();
            let rows=sqlx::query("SELECT b.ordinal,s.attempt_id,s.stage,s.state,s.execution_id,s.outcome_json FROM task_script_batches b JOIN workflow_script_bindings s ON s.work_id=b.workflow_id AND s.owner_id=b.owner_id WHERE b.phase_id=? ORDER BY b.ordinal,s.created_at").bind(phase).fetch_all(self.store.pool()).await?;
            let mut outcomes = Vec::new();
            let mut size = 0usize;
            let mut truncated = false;
            for row in rows {
                let outcome: Value = row
                    .get::<Option<String>, _>("outcome_json")
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or(Value::Null);
                let item = json!({"batchOrdinal":row.get::<i64,_>("ordinal"),"attemptId":row.get::<String,_>("attempt_id"),"stage":row.get::<String,_>("stage"),"state":row.get::<String,_>("state"),"executionId":row.get::<Option<String>,_>("execution_id"),"outcome":outcome});
                size += item.to_string().len();
                if size > 65536 {
                    truncated = true;
                    break;
                }
                outcomes.push(item);
            }
            let workspaces: Vec<Value> = sqlx::query(
                "SELECT id,path FROM project_folders WHERE project_id=? ORDER BY id",
            )
            .bind(task["projectId"].as_str().unwrap_or_default())
            .fetch_all(self.store.pool())
            .await?
            .iter()
            .map(|row| json!({"id":row.get::<String,_>("id"),"path":row.get::<String,_>("path")}))
            .collect();
            let request = json!({"task":task,"workspaces":workspaces,"process":policy,"processes":available,"batchOrdinal":ordinal,"previous":history,"executionOutcomes":outcomes,"executionOutcomesTruncated":truncated});
            let input = request.to_string();
            if input.len() > 196608 {
                return Err(AppError::Validation(
                    "Script planning history exceeds the input limit.".into(),
                ));
            }
            let tokens = (input.len() + PLANNER.len() + 8192) as i64;
            let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
            let owner = self.graph_owner()?;
            let state: String =
                sqlx::query_scalar("SELECT state FROM tasks WHERE owner_id=? AND task_id=?")
                    .bind(owner)
                    .bind(task["id"].as_str())
                    .fetch_one(&mut *tx)
                    .await?;
            if !matches!(state.as_str(), "planning" | "running") {
                return Err(AppError::Conflict("Task is no longer active.".into()));
            }
            super::task::ensure_settled_task_children(
                &mut tx,
                owner,
                task["id"].as_str().unwrap_or_default(),
            )
            .await?;
            sqlx::query("INSERT INTO task_script_plans(call_id,phase_id,request_json,planned_tokens,state,created_at) VALUES(?,?,?,?,'planning',?)").bind(&call).bind(phase).bind(input.clone()).bind(tokens).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await?;
            tx.commit().await?;
            let planned = match self
                .call_task_router_prompt(task, &call, input.clone(), PLANNER)
                .await
            {
                Ok(response) => match plan_error(&response, &task["criteria"], policy, catalog) {
                    None => Ok(response),
                    // A malformed plan gets one repair turn before the Task needs attention.
                    Some(error) => {
                        tracing::warn!(%error, "PM plan is invalid; asking for a corrected plan");
                        self.call_task_router_messages(
                            task,
                            vec![
                                Message::new(format!("{call}_system"), Role::System, PLANNER),
                                Message::new(format!("{call}_user"), Role::User, input),
                                Message::new(format!("{call}_plan"), Role::Assistant, response),
                                Message::new(
                                    format!("{call}_repair"),
                                    Role::User,
                                    format!(
                                        "That reply is not a valid plan: {error}. Reply with only the corrected, complete JSON object."
                                    ),
                                ),
                            ],
                        )
                        .await
                        .and_then(|repaired| match plan_error(&repaired, &task["criteria"], policy, catalog) {
                            None => Ok(repaired),
                            Some(error) => Err(AppError::Validation(format!(
                                "The PM plan is still invalid after one repair: {error}"
                            ))),
                        })
                    }
                },
                Err(e) => Err(e),
            };
            match planned {
                Ok(response) => {
                    sqlx::query("UPDATE task_script_plans SET state='completed',response_text=? WHERE call_id=?").bind(&response).bind(&call).execute(self.store.pool()).await?;
                    response
                }
                Err(e) => {
                    sqlx::query(
                        "UPDATE task_script_plans SET state='needs_attention' WHERE call_id=?",
                    )
                    .bind(&call)
                    .execute(self.store.pool())
                    .await?;
                    return Err(e);
                }
            }
        };
        let decision = decision(&response, &task["criteria"]).map_err(encoding)?;
        let graph: WorkflowGraph =
            serde_json::from_value(decision["graph"].clone()).map_err(encoding)?;
        let selected = if let Some(policy) = policy {
            policy.clone()
        } else if let Some(id) = decision["processId"].as_str() {
            catalog
                .iter()
                .find(|p| {
                    p.id == id
                        && p.available()
                        && p.mode.is_some()
                        && (task["workflowSelection"] != "adaptive"
                            || p.mode == Some(WorkflowMode::Adaptive))
                })
                .cloned()
                .ok_or_else(|| {
                    AppError::Validation("PM selected an unavailable Workflow.".into())
                })?
        } else {
            ProcessDefinition {
                id: format!("adaptive_{phase}"),
                version: 1,
                name: "Adaptive discovery".into(),
                purpose: task["title"].as_str().unwrap_or_default().into(),
                instructions: task["request"].as_str().unwrap_or_default().into(),
                completion_criteria: serde_json::from_value(task["criteria"].clone())
                    .map_err(encoding)?,
                enabled: true,
                max_nodes: 32,
                mode: Some(WorkflowMode::Adaptive),
                graph: None,
                validator: graph.validator.clone(),
                review_state: "task_local".into(),
                created_at: chrono::Utc::now().to_rfc3339(),
                updated_at: chrono::Utc::now().to_rfc3339(),
            }
        };
        let graph = if selected.mode == Some(WorkflowMode::Fixed) {
            selected
                .graph
                .clone()
                .ok_or_else(|| AppError::Validation("Fixed Workflow graph is missing.".into()))?
        } else {
            graph
        };
        Ok((selected, graph))
    }
}
/// The PM's decision, with the Task's criteria filled in where the PM left
/// out the graph's or its final validator's; the server sets both from the
/// Task and its Workflow after decoding.
fn decision(response: &str, criteria: &Value) -> serde_json::Result<Value> {
    let mut decision: Value = serde_json::from_str(response)?;
    let Some(fields) = decision.as_object_mut() else {
        return Err(serde::de::Error::custom(
            "the reply must be one JSON object",
        ));
    };
    if let Some(graph) = fields.get_mut("graph").and_then(Value::as_object_mut) {
        graph.entry("criteria").or_insert_with(|| criteria.clone());
        if let Some(validator) = graph.get_mut("validator").and_then(Value::as_object_mut) {
            validator
                .entry("criteria")
                .or_insert_with(|| criteria.clone());
        }
    }
    Ok(decision)
}

/// Why a PM reply cannot be decoded into a decision and graph, or why the
/// scripts of a graph it wrote would fail when run, if either holds.
fn plan_error(
    response: &str,
    criteria: &Value,
    policy: Option<&ProcessDefinition>,
    catalog: &[ProcessDefinition],
) -> Option<String> {
    let decision = match decision(response, criteria) {
        Ok(decision) => decision,
        Err(error) => return Some(error.to_string()),
    };
    let graph = match serde_json::from_value::<WorkflowGraph>(decision["graph"].clone()) {
        Ok(graph) => graph,
        Err(error) => return Some(format!("graph: {error}")),
    };
    // A fixed Workflow runs its own reviewed graph instead of the reply's.
    let selected = policy.or_else(|| {
        let id = decision["processId"].as_str()?;
        catalog.iter().find(|p| p.id == id)
    });
    if selected.is_some_and(|p| p.mode == Some(WorkflowMode::Fixed)) {
        return None;
    }
    let problems = super::script_lint::graph_problems(&graph, Catalog::compiled());
    (!problems.is_empty()).then(|| format!("its scripts would fail: {}", problems.join("; ")))
}

/// Each failed node's latest error, bounded, for an attention reason.
fn node_errors(child: &Value) -> String {
    let mut errors: Vec<(String, String)> = Vec::new();
    for attempt in child["attempts"].as_array().into_iter().flatten() {
        let (Some(node), Some(error)) = (attempt["nodeId"].as_str(), attempt["error"].as_str())
        else {
            continue;
        };
        if attempt["status"] != "failed" {
            continue;
        }
        let error = match error.char_indices().nth(NODE_ERROR_CHARS) {
            Some((end, _)) => format!("{}…", &error[..end]),
            None => error.to_owned(),
        };
        match errors.iter_mut().find(|(id, _)| id == node) {
            Some(entry) => entry.1 = error,
            None => errors.push((node.to_owned(), error)),
        }
    }
    errors
        .iter()
        .map(|(node, error)| format!("{node}: {error}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// A running attempt older than its node's execute and validate timeouts plus slack;
/// nodes absent from the graph (`__verify`) use the server's 120-second verifier timeout.
fn overrun_attempt(child: &Value, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    child["attempts"]
        .as_array()?
        .iter()
        .filter(|a| a["status"] == "running")
        .find(|a| {
            let timeout = child["graph"]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|n| n["id"] == a["nodeId"])
                .and_then(|n| n["timeoutSeconds"].as_i64())
                .unwrap_or(120);
            a["startedAt"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|started| {
                    now - started.with_timezone(&chrono::Utc)
                        > chrono::Duration::seconds(2 * timeout + OVERRUN_SLACK_SECONDS)
                })
        })
        .map(|a| a["nodeId"].as_str().unwrap_or_default().to_owned())
}

fn encoding(error: serde_json::Error) -> AppError {
    tracing::warn!(%error, "invalid persisted script workflow or PM response");
    AppError::Validation("Invalid persisted script workflow or PM response.".into())
}

#[cfg(test)]
mod tests {
    use super::{decision, plan_error};
    use crate::orchestration::process::{ProcessDefinition, WorkflowMode};

    fn process(id: &str, mode: WorkflowMode) -> ProcessDefinition {
        serde_json::from_value(serde_json::json!({
            "id": id, "version": 1, "name": id, "purpose": "p", "instructions": "i",
            "completionCriteria": ["done"], "enabled": true, "maxNodes": 4,
            "mode": mode, "createdAt": "t", "updatedAt": "t"
        }))
        .unwrap()
    }

    #[test]
    fn only_a_fixed_workflow_skips_the_script_check() {
        let criteria = serde_json::json!(["done"]);
        let reply = |process_id: Option<&str>| {
            serde_json::json!({"processId": process_id, "reason": "r", "graph": {
                "schemaVersion": 4, "objective": "x", "maxConcurrency": 1, "edges": [],
                "nodes": [{"id": "a", "capability": "script", "instructions": "i",
                    "dependsOn": [], "inputs": [], "outputs": [], "timeoutSeconds": 60,
                    "maxAttempts": 1, "script": {"source": "return inputs;"},
                    "inputSchema": {"type": "object"}, "outputSchema": {"type": "object"}}],
                "validator": {"source": "return input;"}
            }})
            .to_string()
        };
        let fixed = process("fixed", WorkflowMode::Fixed);
        let adaptive = process("adaptive", WorkflowMode::Adaptive);
        let catalog = [fixed.clone(), adaptive.clone()];
        assert_eq!(plan_error(&reply(None), &criteria, Some(&fixed), &[]), None);
        assert_eq!(
            plan_error(&reply(Some("fixed")), &criteria, None, &catalog),
            None
        );
        for (process_id, policy) in [
            (Some("fixed"), Some(&adaptive)),
            (Some("adaptive"), None),
            (None, None),
        ] {
            let refused = plan_error(&reply(process_id), &criteria, policy, &catalog).unwrap();
            assert!(
                refused.contains("node a script: line 1: `inputs` is not defined"),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_broken_plan_names_what_to_repair() {
        let criteria = serde_json::json!(["done"]);
        for reply in ["[]", "\"error\"", "1"] {
            let refused = plan_error(reply, &criteria, None, &[]).unwrap();
            assert!(refused.contains("one JSON object"), "{refused}");
        }
        let cut = plan_error(
            r#"{"processId":null,"graph":{"objective":"x""#,
            &criteria,
            None,
            &[],
        )
        .unwrap();
        assert!(cut.contains("EOF"), "{cut}");
        let incomplete = plan_error(
            r#"{"processId":null,"graph":{"schemaVersion":4,"objective":"x"},"reason":"r"}"#,
            &criteria,
            None,
            &[],
        )
        .unwrap();
        assert!(
            incomplete.starts_with("graph: missing field"),
            "{incomplete}"
        );
    }

    #[test]
    fn criteria_the_server_sets_may_be_left_out() {
        let criteria = serde_json::json!(["done"]);
        let filled = decision(r#"{"graph":{"validator":{"source":"s"}}}"#, &criteria).unwrap();
        assert_eq!(filled["graph"]["criteria"], criteria);
        assert_eq!(filled["graph"]["validator"]["criteria"], criteria);
        let kept = decision(r#"{"graph":{"criteria":["own"]}}"#, &criteria).unwrap();
        assert_eq!(kept["graph"]["criteria"], serde_json::json!(["own"]));
    }
}
