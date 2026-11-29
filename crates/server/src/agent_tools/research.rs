//! Operational tool for the Research Space (`builtin:research`).

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{tool_registry::Tool, AgentRuntime};
use rushdino_common::{AppError, Result};

use super::{opt_str, required_str, to_pretty_json};
use crate::spaces::research::{
    create_paper_row, create_run_row, delete_experiment_row, delete_paper_row,
    get_experiment_detail, get_project_detail, list_experiment_rows_from, load_projects,
    update_experiment_row, update_run_row, CreatePaperRequest, RunInput, UpdateExperimentRequest,
};

pub struct ResearchSpaceTool {
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
}

impl ResearchSpaceTool {
    pub fn new(pool: Arc<SqlitePool>, runtime: Arc<AgentRuntime>) -> Self {
        Self { pool, runtime }
    }
}

#[async_trait]
impl Tool for ResearchSpaceTool {
    fn name(&self) -> &str {
        "research_space"
    }

    fn description(&self) -> &str {
        "Inspect, update, and clean up Research Space projects, experiments, runs, and papers."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "list_projects",
                        "get_project",
                        "list_experiments",
                        "get_experiment",
                        "update_experiment",
                        "delete_experiment",
                        "create_run",
                        "update_run",
                        "create_paper",
                        "delete_paper"
                    ],
                    "description": "Research Space operation to run"
                },
                "id": { "type": "string", "description": "Project, experiment, or run identifier" },
                "project_id": { "type": "string", "description": "Research project id" },
                "experiment_id": { "type": "string", "description": "Research experiment id" },
                "status": { "type": "string", "description": "Filter or next status" },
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
                "quote": { "type": "string", "description": "Paper excerpt" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = required_str(&args, "action")?;
        let out = match action.as_str() {
            "list_projects" => {
                let items = load_projects(self.pool.as_ref(), None).await?;
                json!({ "items": items })
            }
            "get_project" => {
                let id = required_str(&args, "id")?;
                get_project_detail(self.pool.as_ref(), self.runtime.as_ref(), &id).await?
            }
            "list_experiments" => {
                let items = list_experiment_rows_from(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    args.get("project_id").and_then(Value::as_str),
                    args.get("status").and_then(Value::as_str),
                )
                .await?;
                json!({ "items": items })
            }
            "get_experiment" => {
                let id = required_str(&args, "id")?;
                get_experiment_detail(&self.pool, self.runtime.as_ref(), &id).await?
            }
            "update_experiment" => {
                let id = required_str(&args, "id")?;
                let updated = update_experiment_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &id,
                    UpdateExperimentRequest {
                        title: opt_str(&args, "title"),
                        status: opt_str(&args, "status"),
                        hypothesis: opt_str(&args, "hypothesis"),
                        command: opt_str(&args, "command"),
                        summary: opt_str(&args, "summary"),
                    },
                )
                .await?;
                json!(updated)
            }
            "create_run" => {
                let id = required_str(&args, "experiment_id")
                    .or_else(|_| required_str(&args, "id"))?;
                let run = create_run_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &id,
                    parse_run_input(&args)?,
                )
                .await?;
                json!(run)
            }
            "update_run" => {
                let id = required_str(&args, "id")?;
                let run =
                    update_run_row(self.pool.as_ref(), &id, parse_run_input(&args)?).await?;
                json!(run)
            }
            "create_paper" => {
                let project_id = required_str(&args, "project_id")?;
                let title = required_str(&args, "title")?;
                let paper = create_paper_row(
                    self.pool.as_ref(),
                    self.runtime.as_ref(),
                    &project_id,
                    CreatePaperRequest {
                        title,
                        source: opt_str(&args, "source"),
                        url: opt_str(&args, "url"),
                        quote: opt_str(&args, "quote"),
                        experiment_id: opt_str(&args, "experiment_id"),
                    },
                )
                .await?;
                json!(paper)
            }
            "delete_experiment" => {
                let id = required_str(&args, "id")?;
                delete_experiment_row(self.pool.as_ref(), &id).await?;
                json!({ "deleted": true, "id": id })
            }
            "delete_paper" => {
                let id = required_str(&args, "id")?;
                delete_paper_row(self.pool.as_ref(), &id).await?;
                json!({ "deleted": true, "id": id })
            }
            other => {
                return Err(AppError::Validation(format!(
                    "unknown research action: {other}"
                )));
            }
        };
        to_pretty_json(&out)
    }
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
#[path = "research_tests.rs"]
mod tests;
