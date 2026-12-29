//! Keep binaries out of model transcripts. Server files use the same immutable, chat-scoped
//! snapshots as Desktop uploads. My Space references stay on the operator's device.
use std::path::Path;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;
use rushdino_widgets::links::{space_file, space_file_link};
use schemars::JsonSchema;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::{
    context_sources as sources, file_edit_ops, safety::link_check, tool_contract::ToolContext,
};

const SOURCE: &str = "rushdino://source/";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Attachment {
    path: String,
    #[serde(default)]
    name: Option<String>,
}

enum Target {
    Link(String),
    File(tokio::fs::File, u64),
}

struct Prepared {
    name: String,
    label: String,
    target: Target,
}

fn invalid(why: &str) -> AppError {
    AppError::Validation(format!("Invalid attachment: {why}"))
}

async fn prepare(
    pool: &SqlitePool,
    ctx: &ToolContext,
    chat: &str,
    home: Option<&Path>,
    item: &Attachment,
) -> Result<Prepared> {
    let raw = item.path.trim();
    let (name, target) = if let Some(id) = raw.strip_prefix(SOURCE) {
        let source = sources::metadata(pool, id).await?;
        if !source.ready || source.conversation_id != chat {
            return Err(invalid(
                "expected a completed upload from this conversation",
            ));
        }
        (source.name, Target::Link(raw.to_owned()))
    } else if let Some(file) = space_file(raw) {
        if ctx.is_workspace_fenced()
            || !file
                .space_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(invalid("invalid Space for this turn"));
        }
        let url = space_file_link(&file.space_id, &file.path);
        let issues =
            link_check::check_links(&format!("[file]({url})"), Some(pool), home, false).await;
        if let Some(issue) = issues.first() {
            return Err(invalid(&issue.reason));
        }
        (file.name().to_owned(), Target::Link(url))
    } else {
        if ctx.space_binding.is_desktop_space() || raw.contains("://") {
            return Err(invalid("use a ready source or My Space file link"));
        }
        let home = home.ok_or_else(|| invalid("server workspace unavailable"))?;
        let workspace = if ctx.is_workspace_fenced() {
            ctx.pinned_folder()
                .ok_or_else(|| invalid("missing pinned workspace"))?
                .to_owned()
        } else {
            ctx.workspace_override
                .clone()
                .unwrap_or_else(|| home.join(rushdino_common::init::WORK_DIR))
        };
        let mut roots = vec![workspace.clone()];
        if !ctx.is_workspace_fenced() {
            roots.push(home.join("documents"));
        }
        let path = workspace.join(raw);
        let resolved = validate_path(&path, &roots)
            .map_err(|_| invalid("expected an existing file in this workspace or documents"))?;
        if file_edit_ops::is_read_denied(&path, home)
            || file_edit_ops::is_read_denied(&resolved, home)
        {
            return Err(invalid("protected file"));
        }
        let meta = tokio::fs::metadata(&resolved).await?;
        if !meta.is_file() || meta.len() > sources::SOURCE_MAX {
            return Err(invalid("expected a regular file up to 4 GiB"));
        }
        let name = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| invalid("missing filename"))?
            .to_owned();
        (
            name,
            Target::File(tokio::fs::File::open(resolved).await?, meta.len()),
        )
    };
    let label = item.name.as_deref().unwrap_or(&name).trim();
    if label.is_empty() || label.len() > 255 || label.chars().any(char::is_control) {
        return Err(invalid("expected a short, single-line filename"));
    }
    let label = label.to_owned();
    Ok(Prepared {
        name,
        label,
        target,
    })
}

async fn snapshot(
    pool: &SqlitePool,
    chat: &str,
    name: &str,
    mut file: tokio::fs::File,
    size: u64,
) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; sources::PIECE_MAX];
    let mut left = size;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).await?;
        hash.update(&buf[..n]);
        left -= n as u64;
    }
    let mut source = sources::start(
        pool,
        sources::StartRequest {
            conversation_id: chat.to_owned(),
            name: name.to_owned(),
            size,
            sha256: format!("{:x}", hash.finalize()),
        },
    )
    .await?;
    if !source.ready {
        file.seek(std::io::SeekFrom::Start(source.written)).await?;
        while source.written < size {
            let n = (size - source.written).min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).await?;
            source = sources::write_piece(pool, &source.id, source.written, &buf[..n]).await?;
        }
        source = sources::finish(pool, &source.id).await?;
    }
    Ok(format!("{SOURCE}{}", source.id))
}

pub(crate) async fn append(
    pool: &SqlitePool,
    ctx: &ToolContext,
    home: Option<&Path>,
    items: &[Attachment],
    text: &mut String,
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    // A dangling Markdown fence would turn the attachment links into code.
    let mut fences = rushdino_widgets::markdown::FenceTracker::default();
    for line in text.lines() {
        fences.is_fenced(line);
    }
    if fences.is_fenced("") {
        return Err(invalid("close the Markdown fence before attaching files"));
    }
    let owner = crate::conversation::source_access::trusted_chat(pool, ctx)
        .await?
        .ok_or_else(|| invalid("attachments require a direct chat"))?;
    let chat = owner.as_str();
    let mut files = Vec::new();
    for item in items {
        files.push(prepare(pool, ctx, chat, home, item).await?);
    }
    for Prepared {
        name,
        label,
        target,
    } in files
    {
        let url = match target {
            Target::Link(link) => link,
            Target::File(file, size) => snapshot(pool, chat, &name, file, size).await?,
        };
        let ext = name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        let image = url.starts_with(SOURCE)
            && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif");
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        if image {
            text.push('!');
        }
        text.push_str(&rushdino_common::rich_content::source_link(&label, &url));
    }
    Ok(())
}
