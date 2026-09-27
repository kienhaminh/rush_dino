use async_trait::async_trait;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    artifact_store::{reference, ArtifactStore, Encoding, NewArtifact, Stored},
    parse_arguments, CommandHandler, Invocation, TaskBinding,
};

const MAX_PAGE: usize = 100;
const DEFAULT_PAGE: usize = 50;

pub(super) struct Put;
pub(super) struct Get;
pub(super) struct List;

/// Artifacts always belong to a task; an unbound caller cannot own one.
fn owner<'a>(call: &'a Invocation<'_>) -> Result<&'a TaskBinding, CommandError> {
    call.task.ok_or_else(|| {
        CommandError::new(
            ErrorCode::TaskNotFound,
            "artifacts belong to a task; run under a task or name one with taskId",
        )
    })
}

fn valid_mime(mime: &str) -> bool {
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
            && !part.starts_with('.')
    };
    mime.len() <= 127
        && mime
            .split_once('/')
            .is_some_and(|(t, s)| token(t) && token(s))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PutArgs {
    content: String,
    encoding: Encoding,
    mime_type: String,
    display_name: Option<String>,
}

#[async_trait]
impl CommandHandler for Put {
    fn command_id(&self) -> &'static str {
        "artifact.put"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        vec![reference(data)]
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let task = owner(call)?;
        let args: PutArgs = parse_arguments(arguments)?;
        let (_, secret_mime) = call
            .artifacts
            .redactor()
            .redact_bytes(args.mime_type.as_bytes().to_vec());
        if secret_mime || !valid_mime(&args.mime_type) {
            return Err(CommandError::invalid("mimeType must be type/subtype"));
        }
        if args.display_name.as_deref().is_some_and(|name| {
            name.is_empty() || name.len() > 128 || name.chars().any(char::is_control)
        }) {
            return Err(CommandError::invalid(
                "displayName must be 1-128 printable characters",
            ));
        }
        let bytes = match args.encoding {
            Encoding::Utf8 => args.content.into_bytes(),
            Encoding::Base64 => STANDARD
                .decode(args.content.as_bytes())
                .map_err(|_| CommandError::invalid("content is not valid base64"))?,
        };
        let stored = call
            .artifacts
            .put(NewArtifact {
                task,
                invocation_id: call.invocation_id.unwrap_or_default(),
                producer: "artifact.put",
                bytes,
                mime_type: &args.mime_type,
                encoding: args.encoding,
                display_name: args.display_name.as_deref(),
            })
            .await?;
        Ok(stored.row)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetArgs {
    artifact_id: String,
    offset_bytes: Option<u64>,
    max_bytes: Option<u64>,
}

#[async_trait]
impl CommandHandler for Get {
    fn command_id(&self) -> &'static str {
        "artifact.get"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let task = owner(call)?;
        let args: GetArgs = parse_arguments(arguments)?;
        if args.max_bytes == Some(0) {
            return Err(CommandError::invalid("maxBytes must be at least 1"));
        }
        let artifact = call
            .artifacts
            .owned(&task.task_id, &args.artifact_id)
            .await?;
        content_page(call.artifacts, artifact, args.offset_bytes, args.max_bytes).await
    }
}

/// One bounded range of an artifact's bytes with its metadata.
pub(crate) async fn content_page(
    artifacts: &ArtifactStore,
    artifact: Stored,
    offset: Option<u64>,
    max_bytes: Option<u64>,
) -> Result<Value, CommandError> {
    let offset = offset.unwrap_or(0);
    if offset > artifact.size {
        return Err(
            CommandError::invalid("offsetBytes is beyond the artifact size")
                .with_details(json!({"sizeBytes": artifact.size})),
        );
    }
    let remaining = artifact.size - offset;
    let requested = max_bytes.unwrap_or(remaining).min(remaining);
    let len = requested.min(artifacts.range_max() as u64);
    let bytes = artifacts
        .read_range(&artifact, offset, len as usize)
        .await?;
    let (content, encoding) = match std::str::from_utf8(&bytes) {
        Ok(text)
            if artifact.encoding == "utf8"
                && serde_json::to_string(text).map_or(0, |s| s.len()) <= artifacts.inline_max() =>
        {
            (text.to_owned(), "utf8")
        }
        _ => (STANDARD.encode(&bytes), "base64"),
    };
    let end = offset + len;
    Ok(json!({
        "artifact": artifact.row,
        "range": {"offsetBytes": offset, "lengthBytes": len, "sizeBytes": artifact.size},
        "content": content,
        "contentEncoding": encoding,
        "truncated": len < requested,
        "nextOffsetBytes": (end < artifact.size).then_some(end),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListArgs {
    invocation_id: Option<String>,
    cursor: Option<String>,
    limit: Option<usize>,
}

#[derive(serde::Serialize, Deserialize)]
struct Cursor {
    task: String,
    invocation: Option<String>,
    after: i64,
}

fn foreign_cursor() -> CommandError {
    CommandError::invalid("cursor is malformed or belongs to another listing")
}

#[async_trait]
impl CommandHandler for List {
    fn command_id(&self) -> &'static str {
        "artifact.list"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let task = owner(call)?;
        let args: ListArgs = parse_arguments(arguments)?;
        let limit = args.limit.unwrap_or(DEFAULT_PAGE);
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(CommandError::invalid("limit must be 1-100"));
        }
        let after = match &args.cursor {
            None => 0,
            Some(raw) => {
                let cursor: Cursor = URL_SAFE_NO_PAD
                    .decode(raw)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or_else(foreign_cursor)?;
                if cursor.task != task.task_id || cursor.invocation != args.invocation_id {
                    return Err(foreign_cursor());
                }
                cursor.after
            }
        };
        let page = call
            .artifacts
            .page(&task.task_id, args.invocation_id.as_deref(), after, limit)
            .await?;
        let next = match (page.more, page.last_rowid) {
            (true, Some(after)) => Some(
                URL_SAFE_NO_PAD.encode(
                    serde_json::to_vec(&Cursor {
                        task: task.task_id.clone(),
                        invocation: args.invocation_id.clone(),
                        after,
                    })
                    .unwrap_or_default(),
                ),
            ),
            _ => None,
        };
        Ok(json!({
            "items": page.items,
            "nextCursor": next,
            "usage": call.artifacts.usage(&task.task_id).await?,
        }))
    }
}
