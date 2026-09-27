//! Completion checks pinned at task admission: closed definitions, the
//! digest of every file a check pins, one command digest per check and one
//! digest over the whole set.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, is_protected_name, WorkspaceRoot};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::{files::fs_error, parse_arguments, process_commands};

const MAX_CHECKS: usize = 16;
const MAX_CRITERION: usize = 500;
const MAX_PATHS: usize = 16;

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Evaluator {
    Deterministic,
    Semantic,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckArgs {
    id: String,
    criterion: String,
    evaluator: Evaluator,
    workspace_id: Option<String>,
    argv: Option<Vec<String>>,
    cwd: Option<String>,
    env: Option<BTreeMap<String, String>>,
    timeout_ms: Option<u64>,
    outputs: Option<Vec<String>>,
    pinned_paths: Option<Vec<String>>,
    expect: Option<Expect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expect {
    exit_code: i32,
}

/// The pinned set: definitions as stored and their digest.
pub(crate) struct Pinned {
    pub text: String,
    pub sha256: String,
    pub ids: Vec<String>,
}

/// A normalized relative path: no empty, `.`, `..` or protected components.
pub(crate) fn relative(field: &str, path: &str) -> Result<String, CommandError> {
    let parts: Vec<&str> = path.split('/').collect();
    if path.is_empty()
        || path.starts_with('/')
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == ".." || is_protected_name(p))
    {
        return Err(CommandError::invalid(format!(
            "{field} {path:?} must be a relative path inside the workspace"
        )));
    }
    Ok(parts.join("/"))
}

fn under(path: &str, dir: &str) -> bool {
    path == dir || path.starts_with(&format!("{dir}/"))
}

async fn folder(
    pool: &SqlitePool,
    project_id: &str,
    workspace_id: &str,
) -> Result<PathBuf, CommandError> {
    let path: Option<String> =
        sqlx::query_scalar("SELECT path FROM project_folders WHERE id = ? AND project_id = ?")
            .bind(workspace_id)
            .bind(project_id)
            .fetch_optional(pool)
            .await
            .map_err(super::workspaces::lookup_failed)?;
    path.map(PathBuf::from)
        .ok_or_else(|| super::workspaces::not_found(workspace_id))
}

/// Validates `raw` against the task's project and pins it.
pub(crate) async fn pin(
    pool: &SqlitePool,
    project_id: &str,
    protected: &[PathBuf],
    raw: Vec<Value>,
) -> Result<Pinned, CommandError> {
    if raw.len() > MAX_CHECKS {
        return Err(CommandError::invalid(format!(
            "at most {MAX_CHECKS} checks"
        )));
    }
    let mut ids = BTreeSet::new();
    let mut pinned = Vec::new();
    for value in raw {
        let check: CheckArgs = parse_arguments(value)
            .map_err(|e| CommandError::invalid(format!("checks: {}", e.message)))?;
        let id_ok = (1..=64).contains(&check.id.len())
            && check
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if !id_ok {
            return Err(CommandError::invalid(
                "check id must be 1-64 letters, digits, '.', '_' or '-'",
            ));
        }
        if !ids.insert(check.id.clone()) {
            return Err(CommandError::invalid(format!(
                "check id {} is not unique",
                check.id
            )));
        }
        let criterion = check.criterion.trim();
        if criterion.is_empty() || criterion.chars().count() > MAX_CRITERION {
            return Err(CommandError::invalid(format!(
                "check {} criterion must be 1-{MAX_CRITERION} characters",
                check.id
            )));
        }
        pinned.push(match check.evaluator {
            Evaluator::Semantic => semantic(&check)?,
            Evaluator::Deterministic => deterministic(pool, project_id, protected, check).await?,
        });
    }
    let text = Value::Array(pinned).to_string();
    Ok(Pinned {
        sha256: digest(text.as_bytes()),
        text,
        ids: ids.into_iter().collect(),
    })
}

fn semantic(check: &CheckArgs) -> Result<Value, CommandError> {
    let command_fields = check.workspace_id.is_some()
        || check.argv.is_some()
        || check.cwd.is_some()
        || check.env.is_some()
        || check.timeout_ms.is_some()
        || check.outputs.is_some()
        || check.pinned_paths.is_some()
        || check.expect.is_some();
    if command_fields {
        return Err(CommandError::invalid(format!(
            "check {} is a natural-language criterion; it names no command",
            check.id
        )));
    }
    Ok(json!({
        "id": check.id,
        "criterion": check.criterion.trim(),
        "evaluator": "semantic",
    }))
}

async fn deterministic(
    pool: &SqlitePool,
    project_id: &str,
    protected: &[PathBuf],
    check: CheckArgs,
) -> Result<Value, CommandError> {
    let (Some(workspace_id), Some(argv)) = (&check.workspace_id, &check.argv) else {
        return Err(CommandError::invalid(format!(
            "deterministic check {} needs workspaceId and argv",
            check.id
        )));
    };
    let env = check.env.clone().unwrap_or_default();
    let timeout_ms = process_commands::validate(argv, &env, check.timeout_ms)?;
    let cwd = check
        .cwd
        .as_deref()
        .map(|cwd| relative("cwd", cwd))
        .transpose()?
        .unwrap_or_default();
    let outputs = check
        .outputs
        .unwrap_or_default()
        .iter()
        .map(|o| relative("outputs", o))
        .collect::<Result<Vec<_>, _>>()?;
    let paths = check
        .pinned_paths
        .unwrap_or_default()
        .iter()
        .map(|p| relative("pinnedPaths", p))
        .collect::<Result<Vec<_>, _>>()?;
    if outputs.len() > MAX_PATHS || paths.len() > MAX_PATHS {
        return Err(CommandError::invalid(format!(
            "at most {MAX_PATHS} outputs and {MAX_PATHS} pinnedPaths per check"
        )));
    }
    if let Some(path) = paths.iter().find(|p| outputs.iter().any(|o| under(p, o))) {
        return Err(CommandError::invalid(format!(
            "pinned path {path} lies in an output the check writes"
        )));
    }
    let root_path = folder(pool, project_id, workspace_id).await?;
    let protected = protected.to_vec();
    let to_read = paths.clone();
    let digests = tokio::task::spawn_blocking(move || {
        let root = WorkspaceRoot::open(&root_path, &protected).map_err(fs_error)?;
        to_read
            .iter()
            .map(|path| {
                let rel = root.relative(path).map_err(fs_error)?;
                Ok(json!({"path": path, "sha256": root.read(&rel).map_err(fs_error)?.digest}))
            })
            .collect::<Result<Vec<Value>, CommandError>>()
    })
    .await
    .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "pinning checks stopped"))??;
    let command = json!({
        "workspaceId": workspace_id,
        "argv": argv,
        "cwd": cwd,
        "env": env,
        "timeoutMs": timeout_ms,
        "outputs": outputs,
        "pinned": digests,
        "expect": {"exitCode": check.expect.map_or(0, |e| e.exit_code)},
    });
    let mut pinned = json!({
        "id": check.id,
        "criterion": check.criterion.trim(),
        "evaluator": "deterministic",
        "commandSha256": digest(command.to_string().as_bytes()),
    });
    for (key, value) in command.as_object().expect("command object") {
        pinned[key] = value.clone();
    }
    Ok(pinned)
}
