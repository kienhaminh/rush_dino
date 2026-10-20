use std::collections::BTreeMap;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    studios::{RevisionView, StudioStore},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// Builds and changes Studios (ADR 0035). Approving permissions and deleting a
/// Studio stay with the operator.
pub struct StudioTool {
    studios: StudioStore,
}

impl StudioTool {
    pub fn new(studios: StudioStore) -> Self {
        Self { studios }
    }
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

fn revision_arg(args: &Value) -> Result<Option<i64>> {
    match args.get("revision") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| AppError::Validation("revision must be a number".into())),
    }
}

fn files_arg(args: &Value) -> Result<BTreeMap<String, String>> {
    let Some(files) = args.get("files") else {
        return Ok(BTreeMap::new());
    };
    let files = files
        .as_object()
        .ok_or_else(|| AppError::Validation("files must map paths to text".into()))?;
    files
        .iter()
        .map(|(path, content)| {
            content
                .as_str()
                .map(|content| (path.clone(), content.to_owned()))
                .ok_or_else(|| AppError::Validation(format!("{path} must be text")))
        })
        .collect()
}

fn delete_arg(args: &Value) -> Result<Vec<String>> {
    let Some(delete) = args.get("delete") else {
        return Ok(Vec::new());
    };
    delete
        .as_array()
        .ok_or_else(|| AppError::Validation("delete must list paths".into()))?
        .iter()
        .map(|path| {
            path.as_str()
                .map(str::to_owned)
                .ok_or_else(|| AppError::Validation("delete must list paths".into()))
        })
        .collect()
}

fn publish_note(revision: &RevisionView) -> String {
    match revision.status.as_str() {
        "awaiting_approval" => format!(
            "Revision {} asks for {}. It is not live yet: ask the operator to approve it on \
             the Studios page. The Studio keeps running its active revision until then.",
            revision.revision,
            asked_permissions(&revision.permissions)
        ),
        _ => format!(
            "Revision {} is live; an open Studio reloads with it.",
            revision.revision
        ),
    }
}

fn asked_permissions(permissions: &crate::studios::manifest::Permissions) -> String {
    use crate::studios::manifest::ProjectFiles;
    let mut asked = Vec::new();
    if !permissions.network.is_empty() {
        asked.push(format!(
            "network access to {}",
            permissions.network.join(", ")
        ));
    }
    if permissions.storage {
        asked.push("its own storage".to_owned());
    }
    if permissions.agent {
        asked.push("sending messages to its session's agents".to_owned());
    }
    match permissions.project_files {
        Some(ProjectFiles::Read) => asked.push("reading Project files".to_owned()),
        Some(ProjectFiles::ReadWrite) => asked.push("reading and writing Project files".to_owned()),
        None => {}
    }
    asked.join(", ")
}

#[async_trait]
impl Tool for StudioTool {
    fn name(&self) -> &str {
        "studio"
    }

    fn description(&self) -> &str {
        "Build and change Studios: small web apps (HTML, JS, CSS) that run sandboxed inside \
         RushDino for the operator to work in. A bundle needs `studio.json` \
         {\"schema\": 1, \"name\", \"description\"?, \"entry\": \"index.html\", \"permissions\": \
         {\"network\": [\"cdn.example.com\"], \"storage\": bool, \"agent\": bool, \
         \"projectFiles\"?: \"read\" | \"readwrite\"}, \"actions\"?: \
         [{\"name\", \"description\"?, \"input\"?: object JSON Schema}]} and the entry file. Apps \
         cannot call RushDino or any host outside `permissions.network`; load libraries from an \
         allowed host or inline them. The app reaches RushDino only through the bridge: add \
         <script src=\"rushdino-bridge.js\"></script> (served for you) and use \
         `rushdino.studio`: `ready()`; `storage.get(key)`, `storage.set(key, value)` (null \
         removes), `storage.list()` with `storage: true` (keys are letters, digits, '.', '_', \
         '-'; 512 KiB per value, 8 MiB in all); `state.publish(summary)` (JSON up to 16 KiB that \
         agents read with `studio_action`); `agent.send(text)` and `agent.onMessage(fn)` with \
         `agent: true`; `files.list()`, `files.read(path)` and, with \"readwrite\", \
         `files.write(path, text, {baseDigest})` on UTF-8 text up to 1 MiB in the managed Library \
         folder of the Project the session is bound to (refused in a session with no Project; \
         approved Specs and uploads are read-only; pass the digest `read` returned as \
         `baseDigest` to refuse overwriting a change made since); \
         `actions.handle(name, async input => result)` for each declared action (results up to \
         64 KiB), which agents call with `studio_action`; register handlers on load. Keep app state in storage: the app reloads on \
         every new revision. Actions: `list`; `get` {studio} returns the Studio, its revisions \
         and the latest file paths; `read` {studio, path, revision?} returns one file; `publish` \
         {studio, files?: {path: text}, delete?: [path]} creates the next revision from the \
         latest one plus your changes (a new id creates the Studio); `rollback` {studio, \
         revision} makes an earlier ready revision live. Code changes go live at once; a \
         revision that adds network hosts, storage, agent or Project files \
         access waits for the operator's approval. \
         Ids use lowercase letters, digits and dashes; paths are relative, without hidden \
         segments."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "get", "read", "publish", "rollback"]},
                "studio": {"type": "string", "description": "Studio id, e.g. `music`."},
                "path": {"type": "string"},
                "revision": {"type": "integer"},
                "files": {
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": "Full text of each file to add or replace."
                },
                "delete": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let result = match text(&args, "action")? {
            "list" => json!({"studios": self.studios.list().await?}),
            "get" => {
                let id = text(&args, "studio")?;
                let studio = self.studios.detail(id).await?;
                let bundle = self.studios.bundle(id, None).await?;
                json!({
                    "studio": studio,
                    "files": {
                        "revision": bundle.revision,
                        "paths": bundle.files.keys().collect::<Vec<_>>(),
                    },
                })
            }
            "read" => {
                let id = text(&args, "studio")?;
                let path = text(&args, "path")?;
                let bundle = self.studios.bundle(id, revision_arg(&args)?).await?;
                let bytes = bundle.files.get(path).ok_or_else(|| {
                    AppError::NotFound(format!(
                        "studio {id} revision {} file {path}",
                        bundle.revision
                    ))
                })?;
                let content = String::from_utf8(bytes.clone())
                    .map_err(|_| AppError::Validation(format!("{path} is not text")))?;
                json!({"revision": bundle.revision, "path": path, "content": content})
            }
            "publish" => {
                let files = files_arg(&args)?;
                let delete = delete_arg(&args)?;
                if files.is_empty() && delete.is_empty() {
                    return Err(AppError::Validation("publish needs files or delete".into()));
                }
                let author = current_tool_execution_context().map_or_else(
                    || "agent".to_owned(),
                    |ctx| format!("agent:{}", ctx.actor_id),
                );
                let revision = self
                    .studios
                    .publish(crate::studios::Publish {
                        studio: text(&args, "studio")?,
                        files,
                        delete,
                        author: &author,
                    })
                    .await?;
                json!({"note": publish_note(&revision), "revision": revision})
            }
            "rollback" => {
                let revision = revision_arg(&args)?
                    .ok_or_else(|| AppError::Validation("revision is required".into()))?;
                json!({"revision": self.studios.activate(text(&args, "studio")?, revision).await?})
            }
            other => return Err(AppError::Validation(format!("unknown action {other}"))),
        };
        Ok(result.to_string())
    }
}

#[cfg(test)]
#[path = "studio_tests.rs"]
mod tests;
