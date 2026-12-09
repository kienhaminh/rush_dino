//! Validates Telegram attachment sources and reads authorized local files.
use std::{
    io::Read,
    net::IpAddr,
    path::{Path, PathBuf},
};

use crate::telegram::{TelegramMedia, TelegramMediaKind, TelegramMediaSource};
use rushdino_agent::{
    channel_turn::{channel_of_context, channel_tools, ChannelTools},
    ToolContext,
};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use sqlx::SqlitePool;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AttachmentArgs {
    /// Telegram media type.
    pub kind: TelegramMediaKind,
    /// Local file in the active workspace or generated documents.
    pub path: Option<String>,
    /// Public HTTP(S) URL that Telegram can fetch.
    pub url: Option<String>,
    /// Existing Telegram file ID.
    pub file_id: Option<String>,
}

fn invalid(message: &str) -> AppError {
    AppError::Validation(message.to_owned())
}

impl AttachmentArgs {
    pub(super) async fn prepare(
        &self,
        home: &Path,
        pool: &SqlitePool,
        ctx: &ToolContext,
        caption: &str,
    ) -> Result<TelegramMedia> {
        let count = [self.path.as_ref(), self.url.as_ref(), self.file_id.as_ref()]
            .iter()
            .filter(|v| v.is_some())
            .count();
        if count != 1 {
            return Err(invalid(
                "provide exactly one attachment source: path, url, or file_id",
            ));
        }
        if !self.kind.supports_caption() && !caption.is_empty() {
            return Err(invalid("stickers and video notes cannot have captions"));
        }
        if caption.chars().count() > 1024 {
            return Err(invalid(
                "Telegram captions may contain at most 1024 characters",
            ));
        }
        let source = if let Some(path) = &self.path {
            if let Some(channel) = channel_of_context(ctx) {
                if channel_tools(Some(pool), &channel).await == ChannelTools::Restricted {
                    return Err(invalid(
                        "local attachments are unavailable in restricted channels",
                    ));
                }
            }
            let home = home.to_path_buf();
            let workspace = ctx.workspace_override.clone();
            let fenced = ctx.workspace_fenced;
            let path = path.to_owned();
            let limit = size_limit(self.kind);
            tokio::task::spawn_blocking(move || {
                read_upload(&home, workspace.as_deref(), fenced, &path, limit)
            })
            .await
            .map_err(|err| AppError::Agent(err.to_string()))??
        } else if let Some(url) = &self.url {
            if self.kind == TelegramMediaKind::VideoNote {
                return Err(invalid("Telegram video notes do not support URL sources"));
            }
            validate_url(url)?;
            TelegramMediaSource::Url(url.to_owned())
        } else {
            let id = self.file_id.as_deref().unwrap_or_default();
            if id.is_empty() || id.contains("://") || id.chars().any(char::is_whitespace) {
                return Err(invalid("invalid Telegram file ID"));
            }
            TelegramMediaSource::FileId(id.to_owned())
        };
        Ok(TelegramMedia {
            kind: self.kind,
            source,
        })
    }
}

fn size_limit(kind: TelegramMediaKind) -> u64 {
    match kind {
        TelegramMediaKind::Photo => 10 * 1024 * 1024,
        TelegramMediaKind::Sticker => 512 * 1024,
        _ => 50 * 1024 * 1024,
    }
}

fn validate_url(raw: &str) -> Result<()> {
    let url =
        url::Url::parse(raw).map_err(|_| invalid("attachment URL must be a public HTTP(S) URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid(
            "attachment URL must be a public HTTP(S) URL without credentials",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| invalid("attachment URL requires a public host"))?;
    let name = host.trim_matches(['[', ']']).trim_end_matches('.');
    if name.eq_ignore_ascii_case("localhost")
        || name.to_ascii_lowercase().ends_with(".localhost")
        || !name.contains('.') && name.parse::<IpAddr>().is_err()
    {
        return Err(invalid("attachment URL requires a public host"));
    }
    if let Ok(ip) = name.parse::<IpAddr>() {
        let public = match ip {
            IpAddr::V4(v) => {
                !(v.is_private()
                    || v.is_loopback()
                    || v.is_link_local()
                    || v.is_unspecified()
                    || v.is_multicast()
                    || v.is_broadcast()
                    || v.octets()[0] == 0)
            }
            IpAddr::V6(v) => {
                !(v.is_loopback()
                    || v.is_unspecified()
                    || v.is_multicast()
                    || (v.segments()[0] & 0xfe00) == 0xfc00
                    || (v.segments()[0] & 0xffc0) == 0xfe80
                    || v.to_ipv4_mapped().is_some())
            }
        };
        if !public {
            return Err(invalid("attachment URL requires a public host"));
        }
    }
    Ok(())
}

/// Accept runtime roots only at their original locations: a symlinked work or documents
/// directory must never turn private runtime state into an attachment root.
fn unchanged_root(path: &Path) -> Option<PathBuf> {
    path.canonicalize()
        .ok()
        .filter(|canonical| canonical == path)
}

fn workspace_root(home: &Path, runtime: &Path, workspace: &Path, fenced: bool) -> Option<PathBuf> {
    let expected = workspace
        .strip_prefix(home)
        .ok()
        .map(|relative| runtime.join(relative))
        .unwrap_or_else(|| workspace.to_path_buf());
    let canonical = expected.canonicalize().ok()?;
    if canonical.starts_with(runtime) || expected.starts_with(runtime) {
        if canonical != expected {
            return None;
        }
        let parts: Vec<_> = expected.strip_prefix(runtime).ok()?.components().collect();
        let names: Vec<_> = parts.iter().map(|part| part.as_os_str().to_str()).collect();
        let permitted = match names.as_slice() {
            [Some("work"), ..] => true,
            [Some("agents"), Some(_), Some("workspace")] => !fenced,
            [Some("space-files"), Some(id)] => fenced && uuid::Uuid::parse_str(id).is_ok(),
            _ => false,
        };
        permitted.then_some(canonical)
    } else if !runtime.starts_with(&canonical) {
        Some(canonical)
    } else {
        None
    }
}

fn read_upload(
    home: &Path,
    workspace: Option<&Path>,
    fenced: bool,
    raw: &str,
    limit: u64,
) -> Result<TelegramMediaSource> {
    if raw.trim().is_empty() {
        return Err(invalid("attachment path is required"));
    }
    let runtime = home.canonicalize()?;
    let default_work = runtime.join(rushdino_common::init::WORK_DIR);
    let workspace = workspace
        .map(|path| {
            workspace_root(home, &runtime, path, fenced)
                .ok_or_else(|| invalid("attachment workspace is unavailable"))
        })
        .transpose()?;
    if fenced && workspace.is_none() {
        return Err(invalid("attachment workspace is unavailable"));
    }
    let base = workspace.as_deref().unwrap_or(&default_work);
    let input = Path::new(raw);
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        let in_workspace = base.join(input);
        if in_workspace.exists() || fenced {
            in_workspace
        } else {
            runtime.join(input)
        }
    };
    let resolved = candidate
        .canonicalize()
        .map_err(|_| invalid("attachment file does not exist"))?;
    let mut roots = Vec::new();
    if let Some(workspace) = workspace {
        roots.push(workspace);
    } else if !fenced {
        roots.extend(unchanged_root(&default_work));
    }
    if !fenced {
        roots.extend(unchanged_root(&runtime.join("documents")));
    }
    let root = roots
        .iter()
        .find(|root| resolved.starts_with(root))
        .ok_or_else(|| {
            invalid("attachment must be in the active workspace or generated documents")
        })?;
    let filename = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("invalid attachment filename"))?;
    if filename == "credentials.toml" || filename == ".env" || filename.starts_with(".env.") {
        return Err(invalid("attachment is a protected file"));
    }
    let (file, size) =
        crate::spaces::safe_fs::open_verified_file_inside(root, &resolved, filename, true)?;
    if size > limit {
        return Err(invalid("attachment exceeds Telegram's size limit"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("attachment exceeds Telegram's size limit"));
    }
    Ok(TelegramMediaSource::Upload {
        filename: filename.to_owned(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn args(path: &str) -> AttachmentArgs {
        AttachmentArgs {
            kind: TelegramMediaKind::Photo,
            path: Some(path.into()),
            url: None,
            file_id: None,
        }
    }

    #[tokio::test]
    async fn reads_generated_image_and_workspace_but_rejects_outside_and_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("runtime");
        let work = home.join("work");
        let images = home.join("documents/images");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&images).unwrap();
        fs::write(images.join("generated.png"), b"png").unwrap();
        fs::write(work.join("local.png"), b"work").unwrap();
        fs::write(work.join(".env"), b"secret").unwrap();
        fs::write(temp.path().join("outside.png"), b"outside").unwrap();
        let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let ctx = ToolContext::default();
        let media = args("documents/images/generated.png")
            .prepare(&home, &pool, &ctx, "")
            .await
            .unwrap();
        assert!(
            matches!(media.source, TelegramMediaSource::Upload { bytes, .. } if bytes == b"png")
        );
        assert!(args("local.png")
            .prepare(&home, &pool, &ctx, "")
            .await
            .is_ok());
        assert!(args(temp.path().join("outside.png").to_str().unwrap())
            .prepare(&home, &pool, &ctx, "")
            .await
            .is_err());
        assert!(args(".env").prepare(&home, &pool, &ctx, "").await.is_err());
        let space = temp.path().join("space");
        fs::create_dir(&space).unwrap();
        fs::write(space.join("local.png"), b"space").unwrap();
        let fenced = ToolContext {
            workspace_override: Some(space),
            workspace_fenced: true,
            ..ctx
        };
        assert!(args("documents/images/generated.png")
            .prepare(&home, &pool, &fenced, "")
            .await
            .is_err());
        assert!(args("local.png")
            .prepare(&home, &pool, &fenced, "")
            .await
            .is_ok());
        let restricted = ToolContext {
            conversation_id: Some("channel-untrusted".into()),
            ..ToolContext::default()
        };
        assert!(args("local.png")
            .prepare(&home, &pool, &restricted, "")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn supports_runtime_workspaces_and_managed_spaces_without_following_root_redirects() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("runtime");
        let teammate = home.join("agents/alice/workspace");
        let actor_work = home.join("work/alice");
        let managed = home.join("space-files/07d5af55-030b-489b-a312-3cc19044bcf3");
        for root in [&teammate, &actor_work, &managed] {
            fs::create_dir_all(root).unwrap();
            fs::write(root.join("output.png"), b"image").unwrap();
        }
        let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        for (root, fenced) in [(&teammate, false), (&actor_work, false), (&managed, true)] {
            let ctx = ToolContext {
                workspace_override: Some(root.to_path_buf()),
                workspace_fenced: fenced,
                ..ToolContext::default()
            };
            assert!(args("output.png")
                .prepare(&home, &pool, &ctx, "")
                .await
                .is_ok());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let private = home.join("updates");
            fs::create_dir_all(&private).unwrap();
            fs::write(private.join("private.png"), b"private").unwrap();
            symlink(&private, home.join("documents")).unwrap();
            let ctx = ToolContext::default();
            assert!(args("documents/private.png")
                .prepare(&home, &pool, &ctx, "")
                .await
                .is_err());
            let redirected = home.join("agents/bob/workspace");
            fs::create_dir_all(redirected.parent().unwrap()).unwrap();
            symlink(&private, &redirected).unwrap();
            let ctx = ToolContext {
                workspace_override: Some(redirected),
                ..ToolContext::default()
            };
            assert!(args("private.png")
                .prepare(&home, &pool, &ctx, "")
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn validates_sources_and_media_limits() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let work = home.join("work");
        fs::create_dir(&work).unwrap();
        let oversized = fs::File::create(work.join("large.png")).unwrap();
        oversized.set_len(10 * 1024 * 1024 + 1).unwrap();
        let pool = SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let ctx = ToolContext::default();
        assert!(args("large.png")
            .prepare(home, &pool, &ctx, "")
            .await
            .is_err());
        for url in [
            "http://127.0.0.1/a",
            "http://localhost/a",
            "file:///etc/passwd",
            "https://user:pass@example.com/a",
        ] {
            let a = AttachmentArgs {
                kind: TelegramMediaKind::Photo,
                path: None,
                url: Some(url.into()),
                file_id: None,
            };
            assert!(a.prepare(home, &pool, &ctx, "").await.is_err(), "{url}");
        }
        let a = AttachmentArgs {
            kind: TelegramMediaKind::VideoNote,
            path: None,
            url: Some("https://example.com/a".into()),
            file_id: None,
        };
        assert!(a.prepare(home, &pool, &ctx, "").await.is_err());
        let a = AttachmentArgs {
            kind: TelegramMediaKind::Photo,
            path: None,
            url: Some("https://example.com/a".into()),
            file_id: None,
        };
        assert!(a.prepare(home, &pool, &ctx, "").await.is_ok());
        assert!(a
            .prepare(home, &pool, &ctx, &"x".repeat(1025))
            .await
            .is_err());
    }
}
