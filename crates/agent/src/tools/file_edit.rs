use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops::{self, Edit},
    file_state::{session_key, FileStateStore},
    tool_registry::Tool,
    runtime_context::current_tool_execution_context,
};

pub struct FileEditTool {
    /// The workspace root. All edits are restricted to this directory.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    guard: Option<Arc<crate::danger::Guard>>,
}

impl FileEditTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            guard: None,
        }
    }

    pub fn with_guard(mut self, guard: Arc<crate::danger::Guard>) -> Self {
        self.guard = Some(guard);
        self
    }
}

fn text_arg<'a>(value: &'a Value, key: &str, edit: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::Validation(format!("{edit}{key} is required (a string)")))
}

/// The `edits` list, or the single top-level `oldText`/`newText` shape.
fn parse_edits(args: &Value) -> Result<Vec<Edit>> {
    let one = |value: &Value, label: &str| -> Result<Edit> {
        Ok(Edit {
            old_text: text_arg(value, "oldText", label)?.to_owned(),
            new_text: text_arg(value, "newText", label)?.to_owned(),
            replace_all: value
                .get("replaceAll")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    };
    match args.get("edits") {
        Some(Value::Array(list)) => {
            if args.get("oldText").is_some() || args.get("newText").is_some() {
                return Err(AppError::Validation(
                    "pass either edits or oldText/newText, not both".to_owned(),
                ));
            }
            list.iter()
                .enumerate()
                .map(|(index, value)| one(value, &format!("edits[{index}].")))
                .collect()
        }
        Some(_) => Err(AppError::Validation(
            "edits must be an array of {oldText, newText, replaceAll?}".to_owned(),
        )),
        None => Ok(vec![one(args, "")?]),
    }
}

#[async_trait]
impl Tool for FileEditTool {
    fn name(&self) -> &str {
        "edit"
    }

    fn description(&self) -> &str {
        "Replace exact text in a text file you have read. `edits` apply in order, all or \
         nothing; each oldText must match the file exactly once (add surrounding lines to make \
         it unique) unless replaceAll. Line endings are kept. Returns a unified diff. If the \
         file changed since your last read, read it again. Paths are relative to the workspace \
         or absolute under it. Example: {\"path\": \"src/lib.rs\", \"edits\": [{\"oldText\": \
         \"let retries = 3;\", \"newText\": \"let retries = 5;\"}]}"
    }

    fn parameters(&self) -> Value {
        let replacement = json!({
            "type": "object",
            "properties": {
                "oldText": {"type": "string", "description": "Exact text to replace, including whitespace"},
                "newText": {"type": "string", "description": "Replacement text"},
                "replaceAll": {"type": "boolean", "description": "Replace every match instead of requiring exactly one (default false)"}
            },
            "required": ["oldText", "newText"]
        });
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "File to edit, relative to the workspace or absolute under it"
                },
                "edits": {
                    "type": "array",
                    "description": "Replacements applied in order; if one fails none is written",
                    "items": replacement,
                    "minItems": 1
                },
                "oldText": {"type": "string", "description": "Single-edit form: exact text to replace (use edits for several)"},
                "newText": {"type": "string", "description": "Single-edit form: replacement text"},
                "replaceAll": {"type": "boolean", "description": "Single-edit form: replace every match"}
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("path is required".to_owned()))?;
        let edits = parse_edits(&args)?;

        let context = current_tool_execution_context();
        let effective_workspace = context
            .as_ref()
            .and_then(|ctx| ctx.workspace_override.clone())
            .unwrap_or_else(|| self.workspace.clone());

        let raw = if std::path::Path::new(path_str).is_absolute() {
            PathBuf::from(path_str)
        } else {
            effective_workspace.join(path_str)
        };

        let target = validate_path(&raw, std::slice::from_ref(&effective_workspace))
            .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
        file_edit_ops::protect_runtime_config(&target, &self.workspace)?;
        if let Some(guard) = &self.guard {
            let chat = context.as_ref().and_then(crate::danger::Chat::of);
            let agent = context.as_ref().map_or("main", |ctx| ctx.actor_id.as_str());
            let oversight = context.as_ref().and_then(|ctx| ctx.oversight);
            guard
                .authorize_tool_action(
                    chat.as_ref(),
                    agent,
                    oversight,
                    &format!("edit {}", target.display()),
                    "edits a file while this bot has approve oversight",
                )
                .await?;
        }

        // Checked last, after any approval wait, so the target is judged as it is when written.
        if context.as_ref().is_some_and(|ctx| ctx.workspace_fenced) {
            crate::mission_folders::ensure_live(
                context.as_ref().and_then(|ctx| ctx.mission_id.as_deref()),
            )?;
            crate::mission_folders::check_write(&effective_workspace, &target)?;
        }
        let changed = file_edit_ops::edit_file_in_home(
            &self.states,
            &session_key(context.as_ref()),
            &target,
            path_str,
            &edits,
            Some(&self.workspace),
        )
        .await?;
        let count = edits.len();
        Ok(format!(
            "Edited {} ({count} edit{}, {} replacement{}).\n{}",
            changed.path.display(),
            if count == 1 { "" } else { "s" },
            changed.replacements,
            if changed.replacements == 1 { "" } else { "s" },
            changed.diff
        ))
    }
}

#[cfg(test)]
#[path = "file_edit_tests.rs"]
mod tests;
