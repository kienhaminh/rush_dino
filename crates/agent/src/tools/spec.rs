use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    project_scope::{self, ProjectScope},
    specs::SpecStore,
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

pub struct SpecTool {
    specs: Arc<SpecStore>,
}

impl SpecTool {
    pub fn new(specs: Arc<SpecStore>) -> Self {
        Self { specs }
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

#[async_trait]
impl Tool for SpecTool {
    fn name(&self) -> &str {
        "spec"
    }

    fn description(&self) -> &str {
        "Read and change the current Project's Specs. A Spec states the goal, scope and \
         acceptance criteria of one feature or area; only its approved revision binds work. \
         Actions: `list`; `get` {slug} returns every revision, newest first; `draft` {slug, \
         title (new Specs), content} opens or replaces the one open draft, which you may also \
         edit at its `.draft.md` path; `submit` {slug} sends the draft for the operator's \
         approval. A Spec needs `## Goal`, `## Scope`, `## Acceptance criteria` with items \
         `AC-1`, `AC-2`, ... and every `## Open questions` item checked `[x]` before it can \
         be submitted. Approved Spec files cannot be written."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "get", "draft", "submit"]},
                "slug": {"type": "string", "description": "Lowercase letters, digits and dashes, e.g. `login`."},
                "title": {"type": "string"},
                "content": {"type": "string", "description": "The full Markdown of the draft."}
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let Some(ProjectScope::Project(project)) = project_scope::current() else {
            // Main cannot fix this by changing arguments; it has to dispatch.
            return Err(AppError::Refused {
                kind: rushdino_common::RefusalKind::Invalid,
                code: "project_run_only",
                message: "spec requires a scoped Project run; from Main, use project action \
                          dispatch with the Project's id"
                    .into(),
            });
        };
        let result = match text(&args, "action")? {
            "list" => json!({"specs": self.specs.list(&project).await?}),
            "get" => json!(self.specs.detail(&project, text(&args, "slug")?).await?),
            "draft" => {
                let author = current_tool_execution_context().map_or_else(
                    || "agent".to_owned(),
                    |ctx| format!("agent:{}", ctx.actor_id),
                );
                let revision = self
                    .specs
                    .draft(
                        &project,
                        text(&args, "slug")?,
                        args.get("title").and_then(Value::as_str),
                        text(&args, "content")?,
                        &author,
                    )
                    .await?;
                json!({"revision": revision})
            }
            "submit" => {
                json!({"revision": self.specs.submit(&project, text(&args, "slug")?).await?})
            }
            other => return Err(AppError::Validation(format!("unknown action {other}"))),
        };
        Ok(result.to_string())
    }
}
