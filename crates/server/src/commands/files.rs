//! `files.*`: project file commands confined to the task's project folders.
use std::path::PathBuf;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::{
    glob::glob_matches,
    workspace_fs::{Condition, Entry, EntryKind, FsError, Replaced, WorkspaceRoot, MAX_FILE_BYTES},
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    artifact_store::{reference, Encoding, NewArtifact},
    parse_arguments,
    tasks::{self, TaskBinding},
    CommandHandler, Invocation,
};

const DEFAULT_PAGE: usize = 50;
const MAX_PAGE: usize = 100;
const MAX_WALK: usize = 20_000;
const MAX_SEARCH_FILE: u64 = 1024 * 1024;
const MAX_MATCHES: usize = 10_000;
const EXCERPT_CHARS: usize = 200;

pub(super) struct Find;
pub(super) struct Search;
pub(super) struct Read;
pub(super) struct Write;
pub(super) struct Patch;

fn fs_error(error: FsError) -> CommandError {
    match error {
        FsError::Denied(message) => CommandError::new(ErrorCode::PathDenied, message),
        FsError::NotFound(message) => CommandError::new(ErrorCode::NotFound, message),
        FsError::Conflict { message, current } => {
            CommandError::new(ErrorCode::ContentConflict, message)
                .with_details(json!({"currentDigest": current}))
        }
        FsError::Invalid(message) => CommandError::invalid(message),
        FsError::TooLarge { size, limit } => CommandError::new(
            ErrorCode::OutputLimit,
            format!("the file has {size} bytes; files over {limit} bytes are not handled"),
        )
        .with_details(json!({"size": size, "limit": limit})),
        FsError::Io(error) => {
            tracing::error!(%error, "file command failed");
            CommandError::new(ErrorCode::ExecutionFailed, "the file operation failed")
        }
    }
}

fn workspace_not_found(id: &str) -> CommandError {
    CommandError::new(
        ErrorCode::NotFound,
        "no workspace with this id belongs to the task's project",
    )
    .with_details(json!({"workspaceId": id}))
}

fn task_of<'a>(call: &Invocation<'a>) -> Result<&'a TaskBinding, CommandError> {
    call.task.ok_or_else(|| {
        CommandError::new(
            ErrorCode::TaskNotFound,
            "file commands run inside a task; pass --task-id or use a task credential",
        )
    })
}

/// The task and root a file command acts in; the folder is looked up on
/// every call so removing it from the project ends access.
async fn workspace(
    call: &Invocation<'_>,
    workspace_id: &str,
) -> Result<(TaskBinding, PathBuf), CommandError> {
    let task = task_of(call)?.clone();
    let path: Option<String> =
        sqlx::query_scalar("SELECT path FROM project_folders WHERE id = ? AND project_id = ?")
            .bind(workspace_id)
            .bind(&task.project_id)
            .fetch_optional(call.tasks.pool())
            .await
            .map_err(|error| {
                tracing::error!(%error, "workspace lookup failed");
                CommandError::new(ErrorCode::ExecutionFailed, "workspace lookup failed")
            })?;
    let path = path.ok_or_else(|| workspace_not_found(workspace_id))?;
    Ok((task, PathBuf::from(path)))
}

/// Runs a filesystem operation off the async runtime.
async fn blocking<T: Send + 'static>(
    root: PathBuf,
    protected: Vec<PathBuf>,
    operation: impl FnOnce(&WorkspaceRoot) -> Result<T, FsError> + Send + 'static,
) -> Result<T, CommandError> {
    tokio::task::spawn_blocking(move || {
        let root = WorkspaceRoot::open(&root, &protected)?;
        operation(&root)
    })
    .await
    .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the file operation stopped"))?
    .map_err(fs_error)
}

fn page_limit(limit: Option<i64>) -> Result<usize, CommandError> {
    match limit {
        None => Ok(DEFAULT_PAGE),
        Some(n) if (1..=MAX_PAGE as i64).contains(&n) => Ok(n as usize),
        Some(_) => Err(CommandError::invalid(format!("limit must be 1-{MAX_PAGE}"))),
    }
}

fn snapshot(lines: impl Iterator<Item = String>) -> String {
    let mut hasher = Sha256::new();
    for line in lines {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(&hasher.finalize()[..8])
}

/// A page of `items` after `cursor`, which must name the same snapshot.
fn paginate<T: Clone>(
    items: &[T],
    snapshot: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<T>, Option<String>), CommandError> {
    let offset = match cursor {
        None => 0,
        Some(cursor) => {
            let (offset, at) = cursor
                .strip_prefix('c')
                .and_then(|rest| rest.split_once('.'))
                .and_then(|(offset, at)| Some((offset.parse::<usize>().ok()?, at)))
                .ok_or_else(|| CommandError::invalid("cursor is malformed"))?;
            if at != snapshot || offset > items.len() {
                return Err(CommandError::new(
                    ErrorCode::CursorExpired,
                    "the files changed since this cursor was issued; start again without it",
                ));
            }
            offset
        }
    };
    let end = (offset + limit).min(items.len());
    let next = (end < items.len()).then(|| format!("c{end}.{snapshot}"));
    Ok((items[offset..end].to_vec(), next))
}

fn check_digest(value: Option<&str>) -> Result<(), CommandError> {
    match value {
        Some(digest)
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
        {
            Err(CommandError::invalid(
                "expectedDigest must be 64 lowercase hex characters",
            ))
        }
        _ => Ok(()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FindArguments {
    workspace_id: String,
    pattern: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

#[async_trait]
impl CommandHandler for Find {
    fn command_id(&self) -> &'static str {
        "files.find"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: FindArguments = parse_arguments(arguments)?;
        let limit = page_limit(arguments.limit)?;
        let (_, root) = workspace(call, &arguments.workspace_id).await?;
        let pattern = arguments.pattern.unwrap_or_else(|| "**".to_owned());
        let (entries, truncated) = blocking(root, call.runtime.protected_dirs.clone(), |root| {
            root.walk(MAX_WALK)
        })
        .await?;
        let entries: Vec<Entry> = entries
            .into_iter()
            .filter(|entry| glob_matches(&pattern, &entry.path))
            .collect();
        let at = snapshot(
            entries
                .iter()
                .map(|e| format!("{}\t{}\t{}", e.path, e.kind.label(), e.size)),
        );
        let (page, next) = paginate(&entries, &at, arguments.cursor.as_deref(), limit)?;
        Ok(json!({
            "workspaceId": arguments.workspace_id,
            "entries": page
                .iter()
                .map(|e| json!({"path": e.path, "type": e.kind.label(), "size": e.size}))
                .collect::<Vec<_>>(),
            "nextCursor": next,
            "truncated": truncated,
        }))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchArguments {
    workspace_id: String,
    query: String,
    glob: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

struct Scan {
    matches: Vec<Value>,
    scanned: Vec<String>,
    skipped: usize,
    truncated: bool,
}

fn scan(root: &WorkspaceRoot, query: &str, glob: Option<&str>) -> Result<Scan, FsError> {
    let (entries, mut truncated) = root.walk(MAX_WALK)?;
    let mut out = Scan {
        matches: Vec::new(),
        scanned: Vec::new(),
        skipped: 0,
        truncated: false,
    };
    for entry in entries {
        if entry.kind != EntryKind::File || glob.is_some_and(|g| !glob_matches(g, &entry.path)) {
            continue;
        }
        if entry.size > MAX_SEARCH_FILE {
            out.skipped += 1;
            continue;
        }
        let read = match root.relative(&entry.path).and_then(|path| root.read(&path)) {
            Ok(read) => read,
            Err(FsError::Io(error)) => return Err(FsError::Io(error)),
            Err(_) => {
                out.skipped += 1;
                continue;
            }
        };
        let text = match std::str::from_utf8(&read.bytes) {
            Ok(text) if !text.contains('\0') => text,
            _ => {
                out.skipped += 1;
                continue;
            }
        };
        out.scanned.push(format!("{}\t{}", entry.path, read.digest));
        for (index, line) in text.split('\n').enumerate() {
            for (column, _) in line.match_indices(query) {
                if out.matches.len() == MAX_MATCHES {
                    truncated = true;
                    break;
                }
                let excerpt: String = line
                    .trim_end_matches('\r')
                    .chars()
                    .take(EXCERPT_CHARS)
                    .collect();
                out.matches.push(json!({
                    "path": entry.path,
                    "line": index + 1,
                    "column": column + 1,
                    "excerpt": excerpt,
                    "digest": read.digest,
                }));
            }
        }
    }
    out.truncated = truncated;
    Ok(out)
}

#[async_trait]
impl CommandHandler for Search {
    fn command_id(&self) -> &'static str {
        "files.search"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: SearchArguments = parse_arguments(arguments)?;
        let limit = page_limit(arguments.limit)?;
        if arguments.query.is_empty() || arguments.query.contains('\n') {
            return Err(CommandError::invalid(
                "query must be non-empty text within one line",
            ));
        }
        let (_, root) = workspace(call, &arguments.workspace_id).await?;
        let (query, glob) = (arguments.query.clone(), arguments.glob.clone());
        let found = blocking(root, call.runtime.protected_dirs.clone(), move |root| {
            scan(root, &query, glob.as_deref())
        })
        .await?;
        let at = snapshot(found.scanned.iter().cloned());
        let (page, next) = paginate(&found.matches, &at, arguments.cursor.as_deref(), limit)?;
        Ok(json!({
            "workspaceId": arguments.workspace_id,
            "matches": page,
            "filesScanned": found.scanned.len(),
            "filesSkipped": found.skipped,
            "nextCursor": next,
            "truncated": found.truncated,
        }))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadArguments {
    workspace_id: String,
    path: String,
    offset_bytes: Option<u64>,
    max_bytes: Option<u64>,
    expected_digest: Option<String>,
    as_artifact: Option<bool>,
}

#[async_trait]
impl CommandHandler for Read {
    fn command_id(&self) -> &'static str {
        "files.read"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        data["artifact"]
            .is_object()
            .then(|| data["artifact"].clone())
            .into_iter()
            .collect()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: ReadArguments = parse_arguments(arguments)?;
        check_digest(arguments.expected_digest.as_deref())?;
        let as_artifact = arguments.as_artifact.unwrap_or(false);
        if as_artifact && (arguments.offset_bytes.is_some() || arguments.max_bytes.is_some()) {
            return Err(CommandError::invalid(
                "asArtifact stores the whole file; offsetBytes and maxBytes do not apply",
            ));
        }
        let page = call.artifacts.range_max() as u64;
        let max = arguments.max_bytes.unwrap_or(page);
        if !(1..=page).contains(&max) {
            return Err(CommandError::invalid(format!("maxBytes must be 1-{page}")));
        }
        let offset = arguments.offset_bytes.unwrap_or(0);
        let (_, root) = workspace(call, &arguments.workspace_id).await?;
        let path = arguments.path.clone();
        let (path, read) = blocking(root, call.runtime.protected_dirs.clone(), move |root| {
            let path = root.relative(&path)?;
            let read = root.read(&path)?;
            Ok((path.display(), read))
        })
        .await?;
        if let Some(expected) = &arguments.expected_digest {
            if *expected != read.digest {
                return Err(CommandError::new(
                    ErrorCode::ContentConflict,
                    "the file no longer has the expected digest",
                )
                .with_details(json!({"currentDigest": read.digest})));
            }
        }
        let size = read.bytes.len() as u64;
        if as_artifact {
            let task = task_of(call)?;
            let invocation = call.invocation_id.ok_or_else(|| {
                CommandError::new(ErrorCode::ExecutionFailed, "the read was not recorded")
            })?;
            let encoding = match std::str::from_utf8(&read.bytes) {
                Ok(_) => Encoding::Utf8,
                Err(_) => Encoding::Base64,
            };
            let stored = call
                .artifacts
                .put(NewArtifact {
                    task,
                    invocation_id: invocation,
                    producer: "files.read",
                    bytes: read.bytes,
                    mime_type: match encoding {
                        Encoding::Utf8 => "text/plain",
                        Encoding::Base64 => "application/octet-stream",
                    },
                    encoding,
                    display_name: Some(&path),
                })
                .await?;
            return Ok(json!({
                "workspaceId": arguments.workspace_id,
                "path": path,
                "digest": read.digest,
                "size": size,
                "offsetBytes": 0,
                "length": size,
                "encoding": null,
                "content": null,
                "truncated": false,
                "nextOffsetBytes": null,
                "artifact": reference(&stored.row),
                "redacted": stored.row["redacted"],
            }));
        }
        if offset > size {
            return Err(CommandError::invalid(format!(
                "offsetBytes is past the end of the {size}-byte file"
            )));
        }
        let end = (offset + max).min(size);
        let slice = &read.bytes[offset as usize..end as usize];
        let (encoding, content) = match std::str::from_utf8(slice) {
            Ok(text) => ("utf8", text.to_owned()),
            Err(_) => ("base64", STANDARD.encode(slice)),
        };
        Ok(json!({
            "workspaceId": arguments.workspace_id,
            "path": path,
            "digest": read.digest,
            "size": size,
            "offsetBytes": offset,
            "length": end - offset,
            "encoding": encoding,
            "content": content,
            "truncated": end < size,
            "nextOffsetBytes": (end < size).then_some(end),
            "artifact": null,
            "redacted": false,
        }))
    }
}

enum WriteCondition {
    CreateOnly,
    Digest(String),
}

struct Applied {
    path: String,
    replaced: Replaced,
    bytes: usize,
    extra: Value,
}

type Build = Box<dyn FnOnce(Option<&[u8]>) -> Result<(Vec<u8>, Value), CommandError> + Send>;

/// Applies one file replacement. `build` turns the verified current bytes
/// into the new content; the intended effect is recorded on the invocation
/// before it is applied, so an interrupted write stays identifiable.
async fn apply(
    call: &Invocation<'_>,
    workspace_id: &str,
    path: String,
    condition: WriteCondition,
    build: Build,
) -> Result<Applied, CommandError> {
    let (task, root) = workspace(call, workspace_id).await?;
    let pool = call.tasks.shared_pool();
    let protected = call.runtime.protected_dirs.clone();
    let request_id = call.request_id.to_owned();
    let workspace_id = workspace_id.to_owned();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let root = WorkspaceRoot::open(&root, &protected).map_err(fs_error)?;
        let rel = root.relative(&path).map_err(fs_error)?;
        let (bytes, extra) = match &condition {
            WriteCondition::Digest(expected) => {
                let current = root.read(&rel).map_err(fs_error)?;
                if current.digest != *expected {
                    return Err(fs_error(FsError::Conflict {
                        message: "the file no longer has the expected digest".into(),
                        current: Some(current.digest),
                    }));
                }
                build(Some(&current.bytes))?
            }
            WriteCondition::CreateOnly => build(None)?,
        };
        let condition = match &condition {
            WriteCondition::Digest(expected) => Condition::Digest(expected),
            WriteCondition::CreateOnly => Condition::CreateOnly,
        };
        let display = rel.display();
        let replaced = root
            .replace(&rel, condition, &bytes, |planned| {
                let effect = json!({
                    "kind": "file_write",
                    "workspaceId": workspace_id,
                    "path": display,
                    "oldDigest": planned.old_digest,
                    "newDigest": planned.new_digest,
                });
                runtime
                    .block_on(tasks::record_effect(
                        &pool,
                        &task.task_id,
                        &request_id,
                        &effect,
                    ))
                    .map_err(|error| {
                        tracing::error!(%error, "file effect intent was not recorded");
                        FsError::Io(std::io::Error::other("intent not recorded"))
                    })
            })
            .map_err(fs_error)?;
        Ok(Applied {
            path: display,
            replaced,
            bytes: bytes.len(),
            extra,
        })
    })
    .await
    .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the file operation stopped"))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteArguments {
    workspace_id: String,
    path: String,
    content: Option<String>,
    encoding: Option<String>,
    content_artifact_id: Option<String>,
    expected_digest: Option<String>,
    create_only: Option<bool>,
}

#[async_trait]
impl CommandHandler for Write {
    fn command_id(&self) -> &'static str {
        "files.write"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: WriteArguments = parse_arguments(arguments)?;
        check_digest(arguments.expected_digest.as_deref())?;
        let condition = match (arguments.expected_digest, arguments.create_only) {
            (Some(digest), None | Some(false)) => WriteCondition::Digest(digest),
            (None, Some(true)) => WriteCondition::CreateOnly,
            _ => {
                return Err(CommandError::invalid(
                    "give exactly one of expectedDigest or createOnly: true",
                ))
            }
        };
        let (bytes, source) = match (arguments.content, arguments.content_artifact_id) {
            (Some(content), None) => (decode(content, arguments.encoding.as_deref())?, None),
            (None, Some(id)) if arguments.encoding.is_none() => {
                let task = task_of(call)?;
                let stored = call.artifacts.owned(&task.task_id, &id).await?;
                if stored.size > MAX_FILE_BYTES {
                    return Err(CommandError::new(
                        ErrorCode::PayloadTooLarge,
                        format!("the artifact exceeds the {MAX_FILE_BYTES}-byte file limit"),
                    ));
                }
                let bytes = call
                    .artifacts
                    .read_range(&stored, 0, stored.size as usize)
                    .await?;
                let source = json!({
                    "artifactId": id,
                    "sha256": stored.sha256,
                    "redacted": stored.row["redacted"],
                });
                (bytes, Some(source))
            }
            _ => {
                return Err(CommandError::invalid(
                    "give exactly one of content or contentArtifactId; encoding applies to content only",
                ))
            }
        };
        let applied = apply(
            call,
            &arguments.workspace_id,
            arguments.path,
            condition,
            Box::new(move |_| Ok((bytes, Value::Null))),
        )
        .await?;
        Ok(json!({
            "workspaceId": arguments.workspace_id,
            "path": applied.path,
            "created": applied.replaced.created,
            "oldDigest": applied.replaced.old_digest,
            "newDigest": applied.replaced.new_digest,
            "bytesWritten": applied.bytes,
            "sourceArtifact": source,
        }))
    }
}

fn decode(content: String, encoding: Option<&str>) -> Result<Vec<u8>, CommandError> {
    match encoding {
        None | Some("utf8") => Ok(content.into_bytes()),
        Some("base64") => STANDARD.decode(content.as_bytes()).map_err(|_| {
            CommandError::new(ErrorCode::InvalidEncoding, "content is not valid base64")
        }),
        Some(other) => Err(CommandError::invalid(format!(
            "encoding {other} is not utf8 or base64"
        ))),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Replacement {
    old_text: String,
    new_text: String,
    replace_all: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PatchArguments {
    workspace_id: String,
    path: String,
    expected_digest: String,
    replacements: Vec<Replacement>,
}

/// All replacements in order against the buffered file; any failure leaves
/// the file untouched.
fn patched(current: &[u8], replacements: &[Replacement]) -> Result<(Vec<u8>, Value), CommandError> {
    let mut text = std::str::from_utf8(current)
        .map_err(|_| CommandError::new(ErrorCode::InvalidEncoding, "the file is not UTF-8 text"))?
        .to_owned();
    let mut applied = Vec::new();
    for (index, replacement) in replacements.iter().enumerate() {
        let count = text.matches(replacement.old_text.as_str()).count();
        if count == 0 {
            return Err(CommandError::new(
                ErrorCode::ContentConflict,
                format!("replacement {index}: oldText does not occur in the file"),
            )
            .with_details(json!({"index": index, "matches": 0})));
        }
        if count > 1 && !replacement.replace_all {
            return Err(CommandError::new(
                ErrorCode::AmbiguousMatch,
                format!("replacement {index}: oldText occurs {count} times; make it unique or set replaceAll"),
            )
            .with_details(json!({"index": index, "matches": count})));
        }
        text = text.replace(replacement.old_text.as_str(), &replacement.new_text);
        applied.push(json!({"index": index, "count": count}));
    }
    Ok((text.into_bytes(), Value::Array(applied)))
}

#[async_trait]
impl CommandHandler for Patch {
    fn command_id(&self) -> &'static str {
        "files.patch"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: PatchArguments = parse_arguments(arguments)?;
        check_digest(Some(&arguments.expected_digest))?;
        if arguments.replacements.is_empty() || arguments.replacements.len() > 64 {
            return Err(CommandError::invalid("give 1-64 replacements"));
        }
        if arguments.replacements.iter().any(|r| r.old_text.is_empty()) {
            return Err(CommandError::invalid("oldText must not be empty"));
        }
        let replacements = arguments.replacements;
        let applied = apply(
            call,
            &arguments.workspace_id,
            arguments.path,
            WriteCondition::Digest(arguments.expected_digest),
            Box::new(move |current| patched(current.unwrap_or_default(), &replacements)),
        )
        .await?;
        Ok(json!({
            "workspaceId": arguments.workspace_id,
            "path": applied.path,
            "oldDigest": applied.replaced.old_digest,
            "newDigest": applied.replaced.new_digest,
            "applied": applied.extra,
            "bytesWritten": applied.bytes,
        }))
    }
}
