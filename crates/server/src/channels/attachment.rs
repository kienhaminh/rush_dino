//! Validates Telegram attachment sources and reads authorized local files for `channel_send`.
use std::{
    io::{Cursor, Read},
    net::IpAddr,
    path::{Path, PathBuf},
};

use crate::telegram::{TelegramMedia, TelegramMediaKind, TelegramMediaSource};
use rushdino_agent::{
    channel_turn::{channel_of_context, channel_workspace},
    ToolContext,
};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AttachmentArgs {
    /// Telegram media type. Photos are PNG or JPEG, videos MP4.
    pub kind: TelegramMediaKind,
    /// Local file. From an outside channel, an image generated in this turn or a workspace file
    /// the paired operator asked for.
    pub path: Option<String>,
    /// Public HTTP(S) URL of the media file itself; if a link opens a web page, find the media
    /// source first.
    pub url: Option<String>,
    /// Existing Telegram file ID; reusing one from an outside channel requires the paired operator.
    pub file_id: Option<String>,
}

fn invalid(message: &str) -> AppError {
    AppError::Validation(message.to_owned())
}

impl AttachmentArgs {
    pub(crate) async fn prepare(
        &self,
        home: &Path,
        ctx: &ToolContext,
        caption: &str,
    ) -> Result<TelegramMedia> {
        self.prepare_inner(home, ctx, caption, false).await
    }

    pub(crate) async fn prepare_for_channel(
        &self,
        home: &Path,
        ctx: &ToolContext,
        caption: &str,
    ) -> Result<TelegramMedia> {
        self.prepare_inner(home, ctx, caption, true).await
    }

    async fn prepare_inner(
        &self,
        home: &Path,
        ctx: &ToolContext,
        caption: &str,
        restrict_channel: bool,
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
        let mut expected_digest = None;
        if restrict_channel && (self.path.is_some() || self.file_id.is_some()) {
            if let Some(channel) = channel_of_context(ctx) {
                let owner =
                    rushdino_agent::action_origin::channel_request_is_from_operator(ctx, &channel)
                        .await;
                if !owner {
                    if let Some(raw) = &self.path {
                        if ctx.delegation_depth == 0 && ctx.channel_receipt_id.is_some() {
                            let root = channel_workspace(
                                home,
                                &ctx.actor_id,
                                ctx.workspace_override.as_deref(),
                                ctx.is_main(),
                            )?;
                            let path = Path::new(raw);
                            let candidate = if path.is_absolute() {
                                path.to_path_buf()
                            } else {
                                root.join(path)
                            };
                            expected_digest = ctx
                                .generated_channel_images
                                .as_ref()
                                .and_then(|images| images.digest(&candidate));
                        }
                    }
                    if expected_digest.is_none() {
                        return Err(invalid(
                            "only the paired operator can send private attachments",
                        ));
                    }
                }
            }
        }
        let source = if let Some(path) = &self.path {
            let channel_turn = channel_of_context(ctx).is_some();
            let home = home.to_path_buf();
            let workspace = ctx.workspace_override.clone();
            let fenced = ctx.is_workspace_fenced();
            let actor = ctx.actor_id.clone();
            let is_main = ctx.is_main();
            let path = path.to_owned();
            let kind = self.kind;
            let limit = size_limit(kind);
            tokio::task::spawn_blocking(move || {
                if channel_turn {
                    read_channel_upload(
                        &home,
                        ChannelUploadContext {
                            workspace: workspace.as_deref(),
                            fenced,
                            actor: &actor,
                            is_main,
                        },
                        &path,
                        kind,
                        limit,
                    )
                } else {
                    read_upload(&home, workspace.as_deref(), fenced, &path, limit)
                }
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
        if let Some(expected) = expected_digest {
            let TelegramMediaSource::Upload { bytes, .. } = &source else {
                return Err(invalid("generated attachment is unavailable"));
            };
            let actual: [u8; 32] = Sha256::digest(bytes).into();
            if actual != expected {
                return Err(invalid("generated attachment has changed"));
            }
        }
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
    let (filename, bytes) = read_verified_file(root, &resolved, limit, None)?;
    Ok(TelegramMediaSource::Upload { filename, bytes })
}

struct ChannelUploadContext<'a> {
    workspace: Option<&'a Path>,
    fenced: bool,
    actor: &'a str,
    is_main: bool,
}

/// Channel turns may publish only a bot's own workspace outputs.
fn read_channel_upload(
    home: &Path,
    context: ChannelUploadContext<'_>,
    raw: &str,
    kind: TelegramMediaKind,
    limit: u64,
) -> Result<TelegramMediaSource> {
    if context.fenced {
        return Err(invalid("channel attachment workspace is unavailable"));
    }
    let root = channel_workspace(home, context.actor, context.workspace, context.is_main)?;
    let runtime = home.canonicalize()?;
    let path = Path::new(raw);
    let path = if path.is_absolute() {
        path.strip_prefix(home)
            .map(|p| runtime.join(p))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        root.join(path)
    };
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| invalid("attachment is outside the bot workspace"))?;
    if root == runtime.join(rushdino_common::init::WORK_DIR)
        && relative.starts_with(crate::uploads::CHAT_UPLOADS_DIR)
    {
        return Err(invalid(
            "operator chat uploads cannot be sent from channel turns",
        ));
    }
    let mut check = root.clone();
    for component in relative.components() {
        let std::path::Component::Normal(part) = component else {
            return Err(invalid("invalid attachment path"));
        };
        check.push(part);
        if std::fs::symlink_metadata(&check)?.file_type().is_symlink() {
            return Err(invalid("attachment path cannot contain symlinks"));
        }
    }
    let reserved = (root == runtime.join(rushdino_common::init::WORK_DIR))
        .then(|| root.join(crate::uploads::CHAT_UPLOADS_DIR));
    let (filename, bytes) = read_verified_file(&root, &path, limit, reserved.as_deref())?;
    match kind {
        TelegramMediaKind::Photo => validate_photo(&bytes)?,
        TelegramMediaKind::Video => validate_video(&bytes)?,
        _ => {}
    }
    Ok(TelegramMediaSource::Upload { filename, bytes })
}

/// Read only the verified opened file, enforcing the optional reserved subtree against the fd.
fn read_verified_file(
    root: &Path,
    path: &Path,
    limit: u64,
    reserved: Option<&Path>,
) -> Result<(String, Vec<u8>)> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid("invalid attachment filename"))?;
    if name == "credentials.toml" || name == ".env" || name.starts_with(".env.") {
        return Err(invalid("attachment is a protected file"));
    }
    let (file, size) = crate::spaces::safe_fs::open_verified_file_inside(root, path, name, true)?;
    if reserved
        .is_some_and(|reserved| crate::spaces::safe_fs::opened_inside(&file, reserved, false))
    {
        return Err(invalid(
            "operator chat uploads cannot be sent from channel turns",
        ));
    }
    if size > limit {
        return Err(invalid("attachment exceeds Telegram's size limit"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("attachment exceeds Telegram's size limit"));
    }
    Ok((name.to_owned(), bytes))
}

fn validate_photo(bytes: &[u8]) -> Result<()> {
    let format = image::guess_format(bytes).map_err(|_| invalid("invalid photo"))?;
    match format {
        image::ImageFormat::Png => {
            crate::image_artifacts::validate_png(bytes).map_err(|_| invalid("invalid photo"))?
        }
        image::ImageFormat::Jpeg if bytes.ends_with(&[0xff, 0xd9]) => {}
        _ => return Err(invalid("photo must be a valid PNG or JPEG")),
    }
    // Read only the headers and dimensions; Telegram verifies compressed image data.
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| invalid("invalid photo"))?;
    let (short, long) = (u64::from(width.min(height)), u64::from(width.max(height)));
    if short == 0 || short + long > 10_000 || long > short * 20 {
        return Err(invalid(
            "photo dimensions exceed Telegram's sendPhoto limits",
        ));
    }
    Ok(())
}

/// Check the ISO BMFF container and a video track without invoking an external program.
/// Telegram still validates the codec and the contents of the media samples.
fn validate_video(bytes: &[u8]) -> Result<()> {
    type Mp4Box<'a> = (&'a [u8], &'a [u8]);

    fn boxes(mut bytes: &[u8]) -> Option<Vec<Mp4Box<'_>>> {
        let mut result = Vec::new();
        while !bytes.is_empty() {
            if bytes.len() < 8 {
                return None;
            }
            let size = u32::from_be_bytes(bytes[..4].try_into().ok()?) as usize;
            let (size, header) = match size {
                0 => (bytes.len(), 8),
                1 if bytes.len() >= 16 => (
                    usize::try_from(u64::from_be_bytes(bytes[8..16].try_into().ok()?)).ok()?,
                    16,
                ),
                1 => return None,
                n => (n, 8),
            };
            if size < header || size > bytes.len() {
                return None;
            }
            if result.len() >= 10_000 {
                return None;
            }
            result.push((&bytes[4..8], &bytes[header..size]));
            bytes = &bytes[size..];
        }
        Some(result)
    }
    fn video_track(moov: &[u8]) -> bool {
        let Some(tracks) = boxes(moov) else {
            return false;
        };
        tracks
            .iter()
            .filter(|(kind, _)| *kind == b"trak")
            .any(|(_, track)| {
                boxes(track).is_some_and(|children| {
                    children
                        .iter()
                        .filter(|(kind, _)| *kind == b"mdia")
                        .any(|(_, mdia)| {
                            boxes(mdia).is_some_and(|children| {
                                children.iter().any(|(kind, data)| {
                                    *kind == b"hdlr" && data.len() >= 12 && &data[8..12] == b"vide"
                                })
                            })
                        })
                })
            })
    }
    let top = boxes(bytes).ok_or_else(|| invalid("invalid MP4 video"))?;
    let ftyp = top
        .iter()
        .any(|(kind, data)| *kind == b"ftyp" && data.len() >= 8);
    let media = top
        .iter()
        .any(|(kind, data)| *kind == b"mdat" && !data.is_empty());
    let video = top
        .iter()
        .any(|(kind, data)| *kind == b"moov" && video_track(data));
    if !ftyp || !media || !video {
        return Err(invalid("invalid MP4 video"));
    }
    Ok(())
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
        let ctx = ToolContext::default();
        let media = args("documents/images/generated.png")
            .prepare(&home, &ctx, "")
            .await
            .unwrap();
        assert!(
            matches!(media.source, TelegramMediaSource::Upload { bytes, .. } if bytes == b"png")
        );
        assert!(args("local.png").prepare(&home, &ctx, "").await.is_ok());
        assert!(args(temp.path().join("outside.png").to_str().unwrap())
            .prepare(&home, &ctx, "")
            .await
            .is_err());
        assert!(args(".env").prepare(&home, &ctx, "").await.is_err());
        let space = temp.path().join("space");
        fs::create_dir(&space).unwrap();
        fs::write(space.join("local.png"), b"space").unwrap();
        let fenced = ToolContext {
            workspace_override: Some(space.clone()),
            space_binding: rushdino_agent::SpaceBinding::legacy_pinned("m-attach", space),
            ..ctx
        };
        assert!(args("documents/images/generated.png")
            .prepare(&home, &fenced, "")
            .await
            .is_err());
        assert!(args("local.png").prepare(&home, &fenced, "").await.is_ok());
        let channel = ToolContext {
            conversation_id: Some("channel-untrusted".into()),
            ..ToolContext::default()
        };
        assert!(args("local.png")
            .prepare(&home, &channel, "")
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
        for (root, fenced) in [(&teammate, false), (&actor_work, false), (&managed, true)] {
            let ctx = ToolContext {
                workspace_override: Some(root.to_path_buf()),
                space_binding: if fenced {
                    rushdino_agent::SpaceBinding::legacy_pinned("m-attach", root)
                } else {
                    rushdino_agent::SpaceBinding::None
                },
                ..ToolContext::default()
            };
            assert!(args("output.png").prepare(&home, &ctx, "").await.is_ok());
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
                .prepare(&home, &ctx, "")
                .await
                .is_err());
            let redirected = home.join("agents/bob/workspace");
            fs::create_dir_all(redirected.parent().unwrap()).unwrap();
            symlink(&private, &redirected).unwrap();
            let ctx = ToolContext {
                workspace_override: Some(redirected),
                ..ToolContext::default()
            };
            assert!(args("private.png").prepare(&home, &ctx, "").await.is_err());
        }
    }

    #[tokio::test]
    async fn channel_uploads_require_caller_owned_workspace_and_matching_media() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("runtime");
        let main = home.join("work");
        let main_inbox = home.join("agents/main/workspace");
        let alice = home.join("agents/alice/workspace");
        let bob = home.join("agents/bob/workspace");
        let documents = home.join("documents/images");
        for root in [&main, &main_inbox, &alice, &bob, &documents] {
            fs::create_dir_all(root).unwrap();
            image::RgbImage::new(2, 2)
                .save(root.join("output.png"))
                .unwrap();
        }
        fs::create_dir(main.join("uploads")).unwrap();
        fs::copy(main.join("output.png"), main.join("uploads/private.png")).unwrap();
        fs::create_dir(alice.join("uploads")).unwrap();
        fs::copy(alice.join("output.png"), alice.join("uploads/output.png")).unwrap();
        fs::write(alice.join("fake.png"), b"not an image").unwrap();
        image::RgbImage::new(2, 2)
            .save(alice.join("photo.jpg"))
            .unwrap();
        let mut audio_only = include_bytes!("../../tests/fixtures/telegram-video.mp4").to_vec();
        let handler = audio_only
            .windows(4)
            .position(|part| part == b"hdlr")
            .unwrap();
        assert_eq!(&audio_only[handler + 12..handler + 16], b"vide");
        audio_only[handler + 12..handler + 16].copy_from_slice(b"soun");
        fs::write(alice.join("audio.mp4"), audio_only).unwrap();
        fs::write(alice.join("broken.mp4"), b"\x00\x00\x00\x18ftypmp42").unwrap();
        fs::write(
            alice.join("video.mp4"),
            include_bytes!("../../tests/fixtures/telegram-video.mp4"),
        )
        .unwrap();
        let context = |actor: &str, workspace: Option<PathBuf>| ToolContext {
            actor_id: actor.into(),
            actor_is_main: actor == "main",
            conversation_id: Some("channel-c".into()),
            workspace_override: workspace,
            ..ToolContext::default()
        };
        for (actor, workspace) in [
            ("main", None),
            ("main", Some(main_inbox.clone())),
            ("alice", Some(alice.clone())),
        ] {
            assert!(args("output.png")
                .prepare(&home, &context(actor, workspace), "")
                .await
                .is_ok());
        }
        let alice_ctx = context("alice", Some(alice.clone()));
        let delegate = ToolContext {
            conversation_id: Some("inbox-alice@desktop".into()),
            root_chat: Some(rushdino_agent::RootChat {
                session_id: None,
                conversation_id: "channel-c".into(),
            }),
            ..alice_ctx.clone()
        };
        assert!(args("output.png")
            .prepare(&home, &delegate, "")
            .await
            .is_ok());
        assert!(args(documents.join("output.png").to_str().unwrap())
            .prepare(&home, &delegate, "")
            .await
            .is_err());
        assert!(args("uploads/private.png")
            .prepare(&home, &context("main", None), "")
            .await
            .is_err());
        assert!(args("uploads/output.png")
            .prepare(&home, &alice_ctx, "")
            .await
            .is_ok());
        for path in [
            bob.join("output.png"),
            documents.join("output.png"),
            main.join("output.png"),
        ] {
            assert!(args(path.to_str().unwrap())
                .prepare(&home, &alice_ctx, "")
                .await
                .is_err());
        }
        assert!(args("fake.png")
            .prepare(&home, &alice_ctx, "")
            .await
            .is_err());
        assert!(args("output.png")
            .prepare(&home, &context("alice", Some(bob)), "")
            .await
            .is_err());
        let document = AttachmentArgs {
            kind: TelegramMediaKind::Document,
            ..args("output.png")
        };
        assert!(document.prepare(&home, &alice_ctx, "").await.is_ok());
        for kind in [
            TelegramMediaKind::Animation,
            TelegramMediaKind::Audio,
            TelegramMediaKind::Voice,
            TelegramMediaKind::Sticker,
            TelegramMediaKind::VideoNote,
        ] {
            let media = AttachmentArgs {
                kind,
                ..args("output.png")
            };
            assert!(media.prepare(&home, &alice_ctx, "").await.is_ok());
        }
        assert!(args("photo.jpg")
            .prepare(&home, &alice_ctx, "")
            .await
            .is_ok());
        for name in ["audio.mp4", "broken.mp4"] {
            let attachment = AttachmentArgs {
                kind: TelegramMediaKind::Video,
                ..args(name)
            };
            assert!(attachment.prepare(&home, &alice_ctx, "").await.is_err());
        }
        let video = AttachmentArgs {
            kind: TelegramMediaKind::Video,
            ..args("video.mp4")
        };
        assert!(video.prepare(&home, &alice_ctx, "").await.is_ok());
        assert!(args("video.mp4")
            .prepare(&home, &alice_ctx, "")
            .await
            .is_err());
        let wrong_kind = AttachmentArgs {
            kind: TelegramMediaKind::Video,
            ..args("output.png")
        };
        assert!(wrong_kind.prepare(&home, &alice_ctx, "").await.is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(main.join("uploads"), main.join("alias")).unwrap();
            assert!(args("alias/private.png")
                .prepare(&home, &context("main", None), "")
                .await
                .is_err());
            std::os::unix::fs::symlink(documents.join("output.png"), alice.join("link.png"))
                .unwrap();
            fs::hard_link(documents.join("output.png"), alice.join("hard.png")).unwrap();
            for path in ["link.png", "hard.png"] {
                assert!(args(path).prepare(&home, &alice_ctx, "").await.is_err());
            }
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
        let ctx = ToolContext::default();
        assert!(args("large.png").prepare(home, &ctx, "").await.is_err());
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
            assert!(a.prepare(home, &ctx, "").await.is_err(), "{url}");
        }
        let a = AttachmentArgs {
            kind: TelegramMediaKind::VideoNote,
            path: None,
            url: Some("https://example.com/a".into()),
            file_id: None,
        };
        assert!(a.prepare(home, &ctx, "").await.is_err());
        let a = AttachmentArgs {
            kind: TelegramMediaKind::Photo,
            path: None,
            url: Some("https://example.com/a".into()),
            file_id: None,
        };
        assert!(a.prepare(home, &ctx, "").await.is_ok());
        assert!(a.prepare(home, &ctx, &"x".repeat(1025)).await.is_err());
    }
}
