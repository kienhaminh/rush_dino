use async_trait::async_trait;
use rushdino_client_rpc::RemoteToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    registry::{LocalTool, LocalToolContext},
    tools::{save_checked, snapshot_file, STALE_REVISION_MSG},
};

/// One passage to replace, found by its exact text.
#[derive(Debug, Clone, Deserialize)]
pub struct EditSpec {
    #[serde(alias = "oldText")]
    pub old_text: String,
    #[serde(alias = "newText")]
    pub new_text: String,
    #[serde(default, alias = "replaceAll")]
    pub replace_all: bool,
}

/// How many places an ambiguous passage names before it stops listing them.
const MAX_PLACES: usize = 10;

/// `text` after every edit in order, all or none, and how many places changed. An error names the
/// edit that failed and never repeats the file's text.
pub fn apply_edits(
    text: &str,
    edits: &[EditSpec],
    max_bytes: usize,
) -> Result<(String, usize), String> {
    let mut text = text.to_owned();
    let mut replacements = 0usize;
    for (index, edit) in edits.iter().enumerate() {
        let number = index + 1;
        if edit.old_text.is_empty() {
            return Err(format!("Edit #{number}: old_text must not be empty"));
        }
        let matches = text.matches(&edit.old_text).count();
        if matches == 0 {
            return Err(format!("Edit #{number}: old_text not found"));
        }
        if !edit.replace_all && matches > 1 {
            let lines: Vec<String> = text
                .match_indices(&edit.old_text)
                .take(MAX_PLACES)
                .map(|(start, _)| (text[..start].matches('\n').count() + 1).to_string())
                .collect();
            let more = if matches > MAX_PLACES { ", ..." } else { "" };
            return Err(format!(
                "Edit #{number}: old_text matched {matches} times (at lines {}{more}); add surrounding context or set replace_all",
                lines.join(", ")
            ));
        }
        let growth = edit.new_text.len().saturating_sub(edit.old_text.len());
        if growth.saturating_mul(matches) > max_bytes.saturating_sub(text.len()) {
            return Err("Content exceeds write limit".to_owned());
        }
        text = text.replace(&edit.old_text, &edit.new_text);
        replacements += matches;
    }
    Ok((text, replacements))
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
            let (text, revision) = snapshot_file(&path, policy.max_read_bytes)?;
            if revision != expected_revision {
                return Err(STALE_REVISION_MSG.to_owned());
            }

            let (text, total_replacements) =
                apply_edits(&text, &parsed.edits, policy.max_write_bytes)
                    .map_err(|e| format!("{}: {e}", path.display()))?;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(old: &str, new: &str, replace_all: bool) -> EditSpec {
        EditSpec {
            old_text: old.into(),
            new_text: new.into(),
            replace_all,
        }
    }

    #[test]
    fn edits_build_on_each_other_and_a_miss_changes_nothing() {
        let text = "<h1>Plan</h1>\n<p>a</p>\n<p>a</p>\n";
        let (after, count) = apply_edits(
            text,
            &[
                edit("Plan", "Roadmap", false),
                edit("<p>a</p>", "<p>b</p>", true),
            ],
            1024,
        )
        .unwrap();
        assert_eq!(after, "<h1>Roadmap</h1>\n<p>b</p>\n<p>b</p>\n");
        assert_eq!(count, 3);
        let twice = apply_edits(text, &[edit("<p>a</p>", "x", false)], 1024).unwrap_err();
        assert!(twice.contains("matched 2 times (at lines 2, 3)"), "{twice}");
        let missing = apply_edits(
            text,
            &[edit("Plan", "Roadmap", false), edit("Plan", "x", false)],
            1024,
        )
        .unwrap_err();
        assert_eq!(missing, "Edit #2: old_text not found");
        assert!(apply_edits(text, &[edit("Plan", &"x".repeat(1024), false)], 1024).is_err());
    }
}
