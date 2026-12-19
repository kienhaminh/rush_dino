use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::{save_checked, snapshot_file, STALE_REVISION_MSG},
};

#[derive(Deserialize)]
struct EditSpec {
    #[serde(alias = "oldText")]
    old_text: String,
    #[serde(alias = "newText")]
    new_text: String,
    #[serde(default, alias = "replaceAll")]
    replace_all: bool,
}

#[derive(Deserialize)]
struct Args {
    path: String,
    #[serde(default, alias = "expectedRevision")]
    expected_revision: Option<String>,
    #[serde(default)]
    edits: Vec<EditSpec>,
    #[serde(alias = "oldText")]
    old_text: Option<String>,
    #[serde(alias = "newText")]
    new_text: Option<String>,
    #[serde(default, alias = "replaceAll")]
    replace_all: bool,
}

pub struct EditTool;

#[async_trait]
impl LocalTool for EditTool {
    fn spec(&self) -> RemoteToolSpec {
        RemoteToolSpec {
            name: "edit".into(),
            description: "Edit a text file on the operator's local computer using exact string replacement. Requires expected_revision from read.".into(),
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["path", "expected_revision"],
                "properties": {
                    "path": { "type": "string", "description": "Absolute or ~/ path on the local computer." },
                    "expected_revision": { "type": "string", "description": "Revision token returned by read." },
                    "old_text": { "type": "string", "description": "Exact text to replace (for single edit)." },
                    "new_text": { "type": "string", "description": "Replacement text (for single edit)." },
                    "replace_all": { "type": "boolean", "description": "Replace all occurrences when using old_text/new_text." },
                    "edits": {
                        "type": "array",
                        "description": "Batch of edits to apply atomically.",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["old_text", "new_text"],
                            "properties": {
                                "old_text": { "type": "string" },
                                "new_text": { "type": "string" },
                                "replace_all": { "type": "boolean" }
                            }
                        }
                    }
                }
            }),
            category: Some("files".into()),
            concurrency_safe: false,
            timeout_secs: Some(30),
        }
    }

    async fn execute(&self, ctx: &LocalToolContext, args: Value) -> Result<Value, String> {
        let mut parsed: Args =
            serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))?;
        if parsed.edits.is_empty() {
            if let (Some(old_text), Some(new_text)) =
                (parsed.old_text.take(), parsed.new_text.take())
            {
                parsed.edits.push(EditSpec {
                    old_text,
                    new_text,
                    replace_all: parsed.replace_all,
                });
            }
        }
        if parsed.edits.is_empty() {
            return Err("Provide either edits or old_text/new_text".to_owned());
        }
        let expected_revision = parsed
            .expected_revision
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "Missing expected_revision. Read the file first with read and supply the [revision: ...] token."
                    .to_owned()
            })?;
        let policy = ctx.policy.clone();
        tokio::task::spawn_blocking(move || {
            let path = policy.expand_path(&parsed.path)?;
            policy.check_path_allowed(&path)?;
            let (mut text, revision) = snapshot_file(&path, policy.max_read_bytes)?;
            if revision != expected_revision {
                return Err(STALE_REVISION_MSG.to_owned());
            }

            let mut total_replacements = 0usize;
            for (idx, edit) in parsed.edits.iter().enumerate() {
                if edit.old_text.is_empty() {
                    return Err(format!("Edit #{}: old_text must not be empty", idx + 1));
                }
                let matches = text.matches(&edit.old_text).count();
                if matches == 0 {
                    return Err(format!(
                        "Edit #{}: old_text not found in {}",
                        idx + 1,
                        path.display()
                    ));
                }
                if !edit.replace_all && matches > 1 {
                    return Err(format!(
                        "Edit #{}: old_text matched {matches} times in {}; add surrounding context or set replace_all",
                        idx + 1,
                        path.display()
                    ));
                }
                let growth = edit.new_text.len().saturating_sub(edit.old_text.len());
                if growth.saturating_mul(matches) > policy.max_write_bytes.saturating_sub(text.len()) {
                    return Err("Content exceeds write limit".to_owned());
                }
                if edit.replace_all {
                    text = text.replace(&edit.old_text, &edit.new_text);
                    total_replacements += matches;
                } else {
                    text = text.replacen(&edit.old_text, &edit.new_text, 1);
                    total_replacements += 1;
                }
            }

            save_checked(
                &path,
                &text,
                Some(&expected_revision),
                policy.max_read_bytes,
            )?;
            Ok(Value::String(format!(
                "Edited {} ({} edit{}, {} replacement{}).",
                path.display(),
                parsed.edits.len(),
                if parsed.edits.len() == 1 { "" } else { "s" },
                total_replacements,
                if total_replacements == 1 { "" } else { "s" }
            )))
        })
        .await
        .map_err(|e| format!("Worker failed: {e}"))?
    }
}
