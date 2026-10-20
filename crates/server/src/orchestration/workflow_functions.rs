//! Built-in Workflow functions. `json.identity` and the `library.*` functions are repeatable and
//! never launch a process or write documents; the `environment.*` functions in
//! `workflow_environment_functions` create, probe and release runnable environments.
use std::path::{Component, Path};

use rushdino_common::{
    orchestration::{WorkflowGraph, WorkflowGraphCapability},
    AppError, Result,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tokio::io::AsyncReadExt;

const MAX_DOCUMENT_BYTES: u64 = 32_768;

pub(super) fn validate(graph: &WorkflowGraph) -> Result<()> {
    for node in &graph.nodes {
        if node.capability == WorkflowGraphCapability::Function
            && !node.function.as_deref().is_some_and(|function| {
                matches!(
                    function,
                    "json.identity" | "library.read" | "library.search"
                ) || super::workflow_environment_functions::is_environment_function(function)
            })
        {
            return Err(AppError::Validation("function_unknown".into()));
        }
    }
    Ok(())
}

pub(super) async fn execute(
    pool: &SqlitePool,
    home: &Path,
    project: Option<&str>,
    function: &str,
    input: &Value,
) -> Result<Value> {
    if function == "json.identity" {
        return Ok(input.clone());
    }
    if !matches!(function, "library.read" | "library.search") {
        return Err(AppError::Validation("function_unknown".into()));
    }
    let project =
        project.ok_or_else(|| AppError::Validation("function_requires_project".into()))?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
        .bind(project)
        .fetch_one(pool)
        .await?;
    if !exists {
        return Err(AppError::NotFound("Project not found".into()));
    }
    let library = rushdino_agent::library::Library::new(pool.clone(), home.to_owned(), None);
    match function {
        "library.search" => {
            let query = input["query"]
                .as_str()
                .filter(|q| !q.trim().is_empty())
                .ok_or_else(|| AppError::Validation("library.search requires query".into()))?;
            let limit = input
                .get("limit")
                .map(|v| {
                    v.as_u64().filter(|n| (1..=20).contains(n)).ok_or_else(|| {
                        AppError::Validation("limit must be between 1 and 20".into())
                    })
                })
                .transpose()?
                .unwrap_or(10) as usize;
            let hits = library
                .search(
                    &rushdino_agent::project_scope::ProjectScope::Project(project.into()),
                    query,
                    limit,
                )
                .await?;
            Ok(json!({"hits": hits}))
        }
        "library.read" => {
            let raw = input["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::Validation("library.read requires a relative path".into())
                })?;
            let path = Path::new(raw);
            if path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(AppError::Validation("library_path_outside_project".into()));
            }
            let root_name = input
                .get("root")
                .and_then(Value::as_str)
                .unwrap_or("managed");
            let root = library
                .roots(project)
                .await?
                .into_iter()
                .find(|r| r.name == root_name)
                .ok_or_else(|| AppError::Validation("unknown_library_root".into()))?;
            let root = tokio::fs::canonicalize(root.path).await?;
            let resolved = tokio::fs::canonicalize(root.join(path)).await?;
            if !resolved.starts_with(&root) {
                return Err(AppError::Validation("library_path_outside_project".into()));
            }
            let file = tokio::fs::File::open(&resolved).await?;
            if !file.metadata().await?.is_file() {
                return Err(AppError::Validation("library_document_required".into()));
            }
            let mut bytes = Vec::new();
            file.take(MAX_DOCUMENT_BYTES + 1)
                .read_to_end(&mut bytes)
                .await?;
            if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
                return Err(AppError::Validation("library_document_too_large".into()));
            }
            let content = String::from_utf8(bytes)
                .map_err(|_| AppError::Validation("library_document_requires_utf8".into()))?;
            Ok(json!({"path":raw,"root":root_name,"content":content}))
        }
        _ => unreachable!("function validated above"),
    }
}

#[cfg(test)]
#[path = "workflow_functions_tests.rs"]
mod tests;
