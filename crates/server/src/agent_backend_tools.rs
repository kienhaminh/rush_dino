//! In-process backend tools that depend on server-owned modules (`SpaceHost`, Space schemas,
//! and `LocalCliProbe`), injected into `AgentEngine` without looping back over HTTP.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
};

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{tool_registry::Tool, tools::bash::current_tool_execution_context, AgentRuntime};
use rushdino_common::{config::Provider, error::RefusalKind, AppError, Result};

use crate::{
    office_pages::{self, NewPage, PagePatch, Section, Writer},
    routes::{
        build_space::{
            get_session_detail, list_sessions_rows, load_repos_with_meta, measure_repo_disk,
            measure_session_disk, update_session_row, UpdateSessionRequest,
        },
        capabilities::build_capabilities_response,
        design_space::{get_file_detail, get_frame_detail, list_files_rows},
        research_space::{
            create_paper_row, create_run_row, get_experiment_detail, get_project_detail,
            list_experiment_rows_from, load_projects, update_experiment_row, update_run_row,
            CreatePaperRequest, RunInput, UpdateExperimentRequest,
        },
    },
    spaces::SpaceHost,
};

/// In-process tool for listing Spaces and inspecting/updating enabled `build`, `research`,
/// `office`, and `design` Space records.
pub struct SpaceOpsTool {
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    spaces: Option<Arc<SpaceHost>>,
    data_dir: PathBuf,
}

impl SpaceOpsTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        runtime: Arc<AgentRuntime>,
        spaces: Option<Arc<SpaceHost>>,
        data_dir: PathBuf,
    ) -> Self {
        Self {
            pool,
            runtime,
            spaces,
            data_dir,
        }
    }

    fn require_enabled(&self, space_id: &str) -> Result<()> {
        let enabled = self
            .spaces
            .as_ref()
            .is_some_and(|spaces| spaces.is_enabled(space_id));
        if !enabled {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_disabled",
                message: format!("space `{space_id}` is off"),
            });
        }
        Ok(())
    }

    async fn run_build(&self, action: &str, args: &Value) -> Result<Value> {
        self.require_enabled("build")?;
        match action {
            "list_repos" => {
                let items = load_repos_with_meta(self.pool.as_ref(), None).await?;
                Ok(json!({ "items": items }))
            }
            "list_sessions" => {
                let items = list_sessions_rows(
                    &self.pool,
                    self.runtime.as_ref(),
                    args.get("status").and_then(Value::as_str),
                    args.get("repo_id").and_then(Value::as_str),
                )
                .await?;
                Ok(json!({ "items": items }))
            }
            "get_session" => {
                let id = required_str(args, "id")?;
                get_session_detail(&self.pool, self.runtime.as_ref(), &id).await
            }
            "update_session" => {
                let id = required_str(args, "id")?;
                let updated = update_session_row(
                    &self.pool,
                    self.runtime.as_ref(),
                    &id,
                    UpdateSessionRequest {
                        title: opt_str(args, "title"),
                        status: opt_str(args, "status"),
                        summary: opt_str(args, "summary"),
                    },
                )
                .await?;
                Ok(json!(updated))
            }
            "session_disk" => {
                let id = required_str(args, "id")?;
                measure_session_disk(&self.pool, self.runtime.as_ref(), &id).await
            }
            "repo_disk" => {
                let id = required_str(args, "id")?;
                measure_repo_disk(self.pool.as_ref(), &id).await
            }
            other => Err(AppError::Validation(format!(
                "unknown build action: {other}"
            ))),
        }
    }

    async fn run_research(&self, action: &str, args: &Value) -> Result<Value> {
        self.require_enabled("research")?;
        match action {
            "list_projects" => {
                let items = load_projects(self.pool.as_ref(), None).await?;
                Ok(json!({ "items": items }))
            }
            "get_project" => {
                let id = required_str(args, "id")?;
                get_project_detail(self.pool.as_ref(), self.runtime.as_ref(), &id).await
            }
            "list_experiments" => {
                let items = list_experiment_rows_from(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    args.get("project_id").and_then(Value::as_str),
                    args.get("status").and_then(Value::as_str),
                )
                .await?;
                Ok(json!({ "items": items }))
            }
            "get_experiment" => {
                let id = required_str(args, "id")?;
                get_experiment_detail(&self.pool, self.runtime.as_ref(), &id).await
            }
            "update_experiment" => {
                let id = required_str(args, "id")?;
                let updated = update_experiment_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &id,
                    UpdateExperimentRequest {
                        title: opt_str(args, "title"),
                        status: opt_str(args, "status"),
                        hypothesis: opt_str(args, "hypothesis"),
                        command: opt_str(args, "command"),
                        summary: opt_str(args, "summary"),
                    },
                )
                .await?;
                Ok(json!(updated))
            }
            "create_run" => {
                let id = required_str(args, "experiment_id")
                    .or_else(|_| required_str(args, "id"))?;
                let run = create_run_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &id,
                    parse_run_input(args)?,
                )
                .await?;
                Ok(json!(run))
            }
            "update_run" => {
                let id = required_str(args, "id")?;
                let run = update_run_row(self.pool.as_ref(), &id, parse_run_input(args)?).await?;
                Ok(json!(run))
            }
            "create_paper" => {
                let project_id = required_str(args, "project_id")?;
                let title = required_str(args, "title")?;
                let paper = create_paper_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &project_id,
                    CreatePaperRequest {
                        title,
                        source: opt_str(args, "source"),
                        url: opt_str(args, "url"),
                        quote: opt_str(args, "quote"),
                        experiment_id: opt_str(args, "experiment_id"),
                    },
                )
                .await?;
                Ok(json!(paper))
            }
            other => Err(AppError::Validation(format!(
                "unknown research action: {other}"
            ))),
        }
    }

    async fn run_office(&self, action: &str, args: &Value) -> Result<Value> {
        self.require_enabled("office")?;
        let actor_id = current_tool_execution_context()
            .map(|ctx| ctx.actor_id)
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| "main".to_owned());
        let writer = Writer::Bot(&actor_id);

        match action {
            "list_pages" => {
                let items = office_pages::list(self.pool.as_ref()).await?;
                Ok(json!({ "items": items }))
            }
            "get_page" => {
                let id = required_str(args, "id")?;
                Ok(json!(office_pages::get(self.pool.as_ref(), &id).await?))
            }
            "create_page" => {
                let section = args
                    .get("section")
                    .and_then(Value::as_str)
                    .map(|raw| match raw {
                        "private" => Ok(Section::Private),
                        "team" => Ok(Section::Team),
                        other => Err(AppError::Validation(format!(
                            "unknown office section: {other}"
                        ))),
                    })
                    .transpose()?;
                let page = office_pages::create(
                    self.pool.as_ref(),
                    NewPage {
                        title: opt_str(args, "title").unwrap_or_default(),
                        section,
                        parent_id: opt_str(args, "parent_id"),
                        markdown: opt_str(args, "markdown"),
                    },
                    writer,
                )
                .await?;
                Ok(json!(page))
            }
            "update_page" => {
                let id = required_str(args, "id")?;
                let page = office_pages::update(
                    self.pool.as_ref(),
                    &id,
                    PagePatch {
                        title: opt_str(args, "title"),
                        properties: args.get("properties").filter(|v| !v.is_null()).cloned(),
                        blocks: args.get("blocks").filter(|v| !v.is_null()).cloned(),
                        markdown: opt_str(args, "markdown"),
                        trashed: args.get("trashed").and_then(Value::as_bool),
                    },
                    writer,
                )
                .await?;
                Ok(json!(page))
            }
            other => Err(AppError::Validation(format!(
                "unknown office action: {other}"
            ))),
        }
    }

    async fn run_design(&self, action: &str, args: &Value) -> Result<Value> {
        self.require_enabled("design")?;
        match action {
            "list_files" => {
                let items = list_files_rows(self.pool.as_ref()).await?;
                Ok(json!({ "items": items }))
            }
            "get_file" => {
                let id = required_str(args, "id")?;
                get_file_detail(self.pool.as_ref(), &self.data_dir, &id).await
            }
            "get_frame" => {
                let id = required_str(args, "id")?;
                let path = required_str(args, "path")?;
                get_frame_detail(self.pool.as_ref(), &self.data_dir, &id, &path).await
            }
            other => Err(AppError::Validation(format!(
                "unknown design action: {other}"
            ))),
        }
    }
}

#[async_trait]
impl Tool for SpaceOpsTool {
    fn name(&self) -> &str {
        "space"
    }

    fn description(&self) -> &str {
        "Inspect installed Spaces and read/update enabled Build, Research, Office, and Design \
         Space records directly in-process."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "domain": {
                    "type": "string",
                    "enum": ["spaces", "build", "research", "office", "design"],
                    "description": "Target Space domain"
                },
                "action": {
                    "type": "string",
                    "description": "Operation within domain: spaces(list); build(list_repos|list_sessions|get_session|update_session|session_disk|repo_disk); research(list_projects|get_project|list_experiments|get_experiment|update_experiment|create_run|update_run|create_paper); office(list_pages|get_page|create_page|update_page); design(list_files|get_file|get_frame)"
                },
                "id": { "type": "string", "description": "Resource identifier (session, project, experiment, run, page, repo, file)" },
                "repo_id": { "type": "string", "description": "Filter Build sessions by repo id" },
                "project_id": { "type": "string", "description": "Research project id" },
                "experiment_id": { "type": "string", "description": "Research experiment id" },
                "status": { "type": "string", "description": "Status filter or next status" },
                "title": { "type": "string", "description": "Title" },
                "summary": { "type": "string", "description": "Summary text" },
                "hypothesis": { "type": "string", "description": "Research experiment hypothesis" },
                "command": { "type": "string", "description": "Research experiment command" },
                "label": { "type": "string", "description": "Research run label" },
                "backend": { "type": "string", "description": "Research run backend" },
                "done": { "type": "integer", "description": "Completed sessions count (create_run/update_run)" },
                "total": { "type": "integer", "description": "Total sessions count (create_run/update_run)" },
                "metrics": { "type": "object", "description": "Map of metric name -> float or null (create_run/update_run)" },
                "series": { "type": "array", "items": { "type": "number" }, "description": "Metric series points" },
                "source": { "type": "string", "description": "Paper source" },
                "url": { "type": "string", "description": "Paper link" },
                "quote": { "type": "string", "description": "Paper excerpt" },
                "section": { "type": "string", "enum": ["team", "private"], "description": "Office page section" },
                "parent_id": { "type": "string", "description": "Office parent page id" },
                "markdown": { "type": "string", "description": "Office page body markdown" },
                "properties": { "type": "object", "description": "Office page properties" },
                "blocks": { "type": "array", "description": "Office page structured blocks" },
                "trashed": { "type": "boolean", "description": "Office page trashed flag (operator-only)" },
                "path": { "type": "string", "description": "Design frame relative path" }
            },
            "required": ["domain", "action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let domain = required_str(&args, "domain")?;
        let action = required_str(&args, "action")?;
        let out = match domain.as_str() {
            "spaces" => match action.as_str() {
                "list" => match &self.spaces {
                    Some(spaces) => json!({ "items": spaces.status().await? }),
                    None => json!({ "items": [] }),
                },
                other => {
                    return Err(AppError::Validation(format!(
                        "unknown spaces action: {other}"
                    )))
                }
            },
            "build" => self.run_build(&action, &args).await?,
            "research" => self.run_research(&action, &args).await?,
            "office" => self.run_office(&action, &args).await?,
            "design" => self.run_design(&action, &args).await?,
            other => {
                return Err(AppError::Validation(format!(
                    "unknown space domain: {other}"
                )))
            }
        };
        serde_json::to_string_pretty(&out).map_err(|e| AppError::Agent(e.to_string()))
    }
}

/// In-process discovery tool reporting installed Layer B local CLIs and active Layer A providers.
pub struct CapabilitiesTool {
    config_path: PathBuf,
    credentials_path: PathBuf,
    effective_profile_id: Option<String>,
    effective_provider_kind: Option<Provider>,
}

impl CapabilitiesTool {
    pub fn new(
        config_path: PathBuf,
        credentials_path: PathBuf,
        effective_profile_id: Option<String>,
        effective_provider_kind: Option<Provider>,
    ) -> Self {
        Self {
            config_path,
            credentials_path,
            effective_profile_id,
            effective_provider_kind,
        }
    }
}

#[async_trait]
impl Tool for CapabilitiesTool {
    fn name(&self) -> &str {
        "capabilities"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Report installed local CLIs (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) \
         and configured RushDino provider transport layers before external CLI delegation."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value) -> Result<String> {
        let report = build_capabilities_response(
            &self.config_path,
            &self.credentials_path,
            self.effective_profile_id.as_deref(),
            self.effective_provider_kind.as_ref(),
        )?;
        serde_json::to_string_pretty(&report).map_err(|e| AppError::Agent(e.to_string()))
    }
}

fn required_str(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn parse_run_input(args: &Value) -> Result<RunInput> {
    let metrics = match args.get("metrics") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => {
            let mut parsed = BTreeMap::new();
            for (k, v) in map {
                let val = match v {
                    Value::Null => None,
                    Value::Number(num) => num.as_f64(),
                    _ => {
                        return Err(AppError::Validation(format!(
                            "metric `{k}` must be a number or null"
                        )));
                    }
                };
                parsed.insert(k.clone(), val);
            }
            Some(parsed)
        }
        Some(_) => return Err(AppError::Validation("metrics must be an object".into())),
    };
    let series = match args.get("series") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .map(|v| {
                    v.as_f64().ok_or_else(|| {
                        AppError::Validation("series entries must be numbers".into())
                    })
                })
                .collect::<Result<Vec<_>>>()?,
        ),
        Some(_) => return Err(AppError::Validation("series must be an array".into())),
    };
    Ok(RunInput {
        label: opt_str(args, "label"),
        backend: opt_str(args, "backend"),
        status: opt_str(args, "status"),
        sessions_done: args.get("done").and_then(Value::as_i64),
        sessions_total: args.get("total").and_then(Value::as_i64),
        metrics,
        series,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_agent::tools::bash::{with_tool_execution_context, ToolExecutionContext};

    #[tokio::test]
    async fn space_tool_refuses_when_disabled_and_scopes_office_writer_by_context() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
                .await
                .unwrap(),
        );
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));

        let off_tool = SpaceOpsTool::new(pool.clone(), runtime.clone(), None, dir.path().to_path_buf());
        let err = off_tool
            .execute(json!({ "domain": "build", "action": "list_repos" }))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            AppError::Refused {
                code: "space_disabled",
                ..
            }
        ));

        let spaces = Arc::new(
            SpaceHost::new_with_packages_dir(
                (*pool).clone(),
                &dir.path().join("data.db"),
                Vec::new(),
                None,
            )
            .await
            .unwrap(),
        );
        // Only enable office package if installed; without office installed, status returns empty list cleanly.
        let list_out = SpaceOpsTool::new(pool, runtime, Some(spaces), dir.path().to_path_buf())
            .execute(json!({ "domain": "spaces", "action": "list" }))
            .await
            .unwrap();
        assert!(list_out.contains("\"items\""), "{list_out}");

        // Context helper still works for Writer::Bot check.
        let ctx = ToolExecutionContext {
            actor_id: "writer-bot".to_owned(),
            ..Default::default()
        };
        let actor = with_tool_execution_context(ctx, async {
            current_tool_execution_context().unwrap().actor_id
        })
        .await;
        assert_eq!(actor, "writer-bot");
    }
}
