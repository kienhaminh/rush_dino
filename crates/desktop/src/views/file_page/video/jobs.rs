//! Resolve media directly in the local Space for preview and export.
use std::{
    collections::HashMap,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Context, PathPromptOptions};
use rushdino_video::{Aspect, Edit, Project};

use super::{FilePage, Job, spawn_api};
use crate::{
    client::ApiClient,
    models::{spaces::parent_path, video_media},
};

pub(super) enum Output {
    Movie,
    Subtitles,
    Draft,
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(super) fn footage(path: &str) -> bool {
    matches!(extension(path).as_str(), "mov" | "mp4" | "m4v" | "webm")
}

pub(super) fn subtitle(path: &str) -> bool {
    matches!(extension(path).as_str(), "srt" | "vtt")
}

fn supported(path: &str) -> bool {
    footage(path)
        || subtitle(path)
        || matches!(extension(path).as_str(), "jpg" | "jpeg" | "png" | "webp")
}

#[derive(Clone, Default)]
pub(super) struct MediaCache(HashMap<String, Source>);

#[derive(Clone)]
struct Source {
    strip: Arc<OnceLock<Option<video_media::strip::Strip>>>,
    file: PathBuf,
    revision: (u64, std::time::SystemTime),
}

impl MediaCache {
    pub(super) fn strip(&self, path: &str) -> Option<&video_media::strip::Strip> {
        self.0.get(path)?.strip.get()?.as_ref()
    }

    pub(super) fn file(&self, path: &str) -> Option<PathBuf> {
        Some(self.0.get(path)?.file.clone())
    }

    /// A source already on this computer, looked at right away.
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn insert_fixture(&mut self, path: &str, file: PathBuf, duration_us: u64) {
        let strip = video_media::strip::analyze(&file, duration_us).ok();
        self.0.insert(
            path.to_owned(),
            Source {
                strip: Arc::new(OnceLock::from(strip)),
                file,
                revision: (0, std::time::SystemTime::UNIX_EPOCH),
            },
        );
    }

    fn resolve(
        &mut self,
        api: &ApiClient,
        id: &str,
        paths: &[String],
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                return Err("Render cancelled".into());
            }
            if !supported(path) || subtitle(path) {
                return Err(format!("Unsupported media file {path}"));
            }
            let file = api.local_space_path(id, path).map_err(|e| e.message)?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err(format!("Local media is unavailable: {path}"));
            }
            let revision = (meta.len(), meta.modified().map_err(|e| e.to_string())?);
            if self
                .0
                .get(path)
                .is_some_and(|src| src.file == file && src.revision == revision)
            {
                continue;
            }
            self.0.insert(
                path.clone(),
                Source {
                    file,
                    revision,
                    strip: Default::default(),
                },
            );
        }
        Ok(())
    }

    pub(super) fn retain_project(&mut self, project: &Project) {
        self.0.retain(|path, _| {
            project.clips.iter().any(|clip| clip.path == *path)
                || project.overlays.iter().any(|layer| layer.path == *path)
        });
    }
}

async fn append_edits(
    api: &ApiClient,
    id: &str,
    paths: Vec<String>,
    mut media: MediaCache,
) -> Result<(Vec<Edit>, MediaCache), String> {
    let mut edits = Vec::new();
    let movies: Vec<_> = paths.iter().filter(|s| footage(s)).cloned().collect();
    media.resolve(api, id, &movies, &AtomicBool::new(false))?;
    for path in movies {
        let local = media.0[&path].file.clone();
        let duration_us = tokio::task::spawn_blocking(move || video_media::probe(&local))
            .await
            .map_err(|e| e.to_string())??;
        edits.push(Edit::Append { path, duration_us });
    }
    if let Some(path) = paths.iter().find(|p| subtitle(p)) {
        let file = api
            .space_read_file(id, path)
            .await
            .map_err(|e| e.message)?
            .file;
        if file.binary || file.truncated {
            return Err("Choose a UTF-8 subtitle file under 1 MiB.".into());
        }
        edits.push(Edit::ImportCaptions {
            content: file.content.ok_or("Could not read subtitles")?,
        });
    }
    Ok((edits, media))
}

async fn compose(
    api: Arc<ApiClient>,
    id: String,
    project: Project,
    path: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
    mut media: MediaCache,
) -> Result<(tempfile::TempDir, PathBuf, MediaCache, Vec<String>), String> {
    let preview = path.is_none();
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let output = path.unwrap_or_else(|| dir.path().join("preview.mp4"));
    if output.exists() {
        return Err("Choose a new export name. That file already exists.".into());
    }
    media.retain_project(&project);
    let mut required: Vec<_> = project
        .clips
        .iter()
        .map(|c| c.path.clone())
        .chain(project.overlays.iter().map(|o| o.path.clone()))
        .collect();
    required.sort();
    required.dedup();
    media.resolve(&api, &id, &required, &cancel)?;
    let sources = media
        .0
        .iter()
        .map(|(path, item)| (path.clone(), item.file.clone()))
        .collect();
    tokio::task::spawn_blocking(move || {
        let faceless = video_media::render(&project, &sources, &output, preview, &cancel)?;
        Ok((dir, output, media, faceless))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or("Choose an output folder")?)
        .map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist_noclobber(path)
        .map_err(|e| format!("Choose a new file name. {e}"))?;
    Ok(())
}

impl FilePage {
    // Derive picture and sound summaries off the UI thread. Failure leaves
    // the editable clip and the export path available.
    fn request_video_strips(&self, cx: &mut Context<Self>) {
        let Some(project) = &self.video.project else {
            return;
        };
        let pending: HashMap<_, _> = project
            .clips
            .iter()
            .filter_map(|clip| {
                let src = self.video.media.0.get(&clip.path)?;
                src.strip
                    .get()
                    .is_none()
                    .then(|| (clip.path.clone(), (src.clone(), clip.source_duration_us)))
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        spawn_api(
            &self.app_state,
            cx,
            async move {
                let _ = tokio::task::spawn_blocking(move || {
                    for (source, duration) in pending.into_values() {
                        source.strip.get_or_init(|| {
                            video_media::strip::analyze(&source.file, duration).ok()
                        });
                    }
                })
                .await;
            },
            |_, _, _| {},
        );
    }

    pub(super) fn refresh_video_library(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        if self.video.refreshing {
            return;
        }
        self.video.refreshing = true;
        let id = self.space_id.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_tree(&id).await },
            move |this, result, _| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.video.refreshing = false;
                match result {
                    Ok(tree) => {
                        let mut items: Vec<_> = tree
                            .entries
                            .into_iter()
                            .filter(|e| !e.is_folder() && supported(&e.path))
                            .collect();
                        items.sort_by_key(|e| !footage(&e.path));
                        this.video.library = Some(items);
                        if tree.truncated {
                            this.video.error = Some(
                                "Space list truncated. Use Import for missing sources.".into(),
                            );
                        }
                    }
                    Err(e) => this.video.error = Some(e.message),
                }
            },
        );
    }

    pub(super) fn import_video(&mut self, cx: &mut Context<Self>) {
        if self.video.importing {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import media".into()),
        });
        let path_epoch = self.path_epoch;
        cx.spawn(async move |this, cx| {
            let result = prompt.await;
            let _ = this.update(cx, |this, cx| {
                if this.path_epoch != path_epoch || this.detached_reason.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let paths: Vec<_> = paths
                            .into_iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect();
                        if paths.iter().any(|p| !supported(p)) {
                            this.video.error = Some(
                                "Choose MP4, MOV, M4V, WebM, JPG, PNG, WebP, SRT or VTT files."
                                    .into(),
                            );
                            cx.notify();
                            return;
                        }
                        this.add_video_sources(paths, true, cx);
                    }
                    Ok(Err(e)) => {
                        this.video.error = Some(e.to_string());
                        cx.notify();
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub(super) fn add_video_sources(
        &mut self,
        paths: Vec<String>,
        import: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api(cx) else { return };
        if self.video.importing {
            return;
        }
        let id = self.space_id.clone();
        let parent = parent_path(&self.path).to_owned();
        let revision = self.video.buffer.generation;
        let media = self.video.media.clone();
        let path_epoch = self.path_epoch;
        self.video.importing = true;
        self.video.error = None;
        cx.notify();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                let paths = if import {
                    let sources: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
                    api.import_local_space(&id, &parent, &sources)
                        .await
                        .map_err(|e| e.message)?
                } else {
                    paths
                };
                append_edits(&api, &id, paths, media).await
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.video.importing = false;
                if this.detached_reason.is_some() {
                    return;
                }
                if import {
                    this.refresh_video_library(cx);
                    this.app_state
                        .update(cx, |app, cx| app.load_space_tree(&this.space_id, cx));
                }
                let (edits, media) = match result {
                    Ok(edits) => edits,
                    Err(e) => {
                        this.video.error = Some(e);
                        return;
                    }
                };
                if edits.is_empty() {
                    return;
                }
                if this.video.buffer.generation != revision {
                    this.video.error =
                        Some("The project changed during import. Select the source again.".into());
                    return;
                }
                let Some(mut next) = this.video.project.clone() else {
                    return;
                };
                let at = next.frames();
                let appended = edits.iter().any(|op| matches!(op, Edit::Append { .. }));
                for op in edits {
                    if let Err(e) = next.apply(op) {
                        this.video.error = Some(e);
                        return;
                    }
                }
                if appended {
                    this.video.position = at;
                }
                this.video.media = media;
                this.replace_video(next, cx);
                this.request_video_strips(cx);
                if !this.video.exporting()
                    && this
                        .video
                        .project
                        .as_ref()
                        .is_some_and(|p| p.frames() <= 1800)
                {
                    this.render_movie(None, false, cx);
                }
            },
        );
    }

    pub(super) fn render_movie(
        &mut self,
        path: Option<PathBuf>,
        autoplay: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(api), Some(project)) = (self.api(cx), self.video.project.clone()) else {
            return;
        };
        if self.video.exporting() || project.clips.is_empty() {
            return;
        }
        let preview = path.is_none();
        let id = self.space_id.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let frames = project.frames();
        let aspect = project.aspect.clone();
        let revision = self.video.buffer.generation;
        let path_epoch = self.path_epoch;
        self.video.player.pause();
        self.video.preview_requested |= preview;
        self.video.job = Some(Job { cancel, preview });
        self.video.error = None;
        self.video.exported = None;
        cx.notify();
        spawn_api(
            &self.app_state,
            cx,
            compose(
                api,
                id,
                project,
                path,
                token.clone(),
                self.video.media.clone(),
            ),
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                let v = &mut this.video;
                if !v
                    .job
                    .as_ref()
                    .is_some_and(|j| Arc::ptr_eq(&j.cancel, &token))
                {
                    return;
                }
                v.job = None;
                match result {
                    Err(e) => v.error = Some(e),
                    Ok((dir, path, media, faceless))
                        if preview && v.buffer.generation == revision =>
                    {
                        v.media = media;
                        v.proxy = Some(dir);
                        v.retouch.faceless = faceless;
                        v.retouch.settle();
                        v.player.load(path, frames, &aspect);
                        if v.position > 0 {
                            v.player.seek(v.position);
                        }
                        if autoplay {
                            v.player.toggle();
                        }
                        this.tick_video(cx);
                    }
                    Ok((_, path, media, _)) if !preview => {
                        if v.buffer.generation == revision {
                            v.media = media;
                        }
                        v.exported = Some(path);
                    }
                    _ => {}
                }
                this.request_video_strips(cx);
            },
        );
    }

    pub(super) fn export_video(&mut self, output: Output, cx: &mut Context<Self>) {
        let Some(project) = self.video.project.as_ref() else {
            return;
        };
        let stem = Path::new(&self.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Video");
        let mode = match project.aspect {
            Aspect::Portrait => "TikTok-Reels",
            Aspect::Landscape => "YouTube",
            Aspect::Square => "Square",
        };
        let name = match output {
            Output::Movie => format!("{stem} - {mode}.mp4"),
            Output::Subtitles => format!("{stem}.srt"),
            Output::Draft => format!("{stem} (draft).rdvideo"),
        };
        #[cfg(feature = "visual-snapshot")]
        if matches!(output, Output::Movie)
            && let Some(path) = super::super::snapshot::take_video_export()
        {
            self.render_movie(Some(path), false, cx);
            return;
        }
        let dir = dirs::video_dir()
            .or_else(dirs::document_dir)
            .unwrap_or_else(std::env::temp_dir);
        let prompt = cx.prompt_for_new_path(&dir, Some(&name));
        let path_epoch = self.path_epoch;
        let revision = self.video.buffer.generation;
        cx.spawn(async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update(cx, |this, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                cx.notify();
                let mut path = match answer {
                    Ok(Ok(Some(path))) => path,
                    Ok(Err(e)) => {
                        this.video.error = Some(e.to_string());
                        return;
                    }
                    _ => return,
                };
                if revision != this.video.buffer.generation {
                    this.video.error = Some("The project changed. Choose Export again.".into());
                    return;
                }
                let Some(project) = this.video.project.as_ref() else {
                    return;
                };
                let ext = match output {
                    Output::Movie => "mp4",
                    Output::Subtitles => "srt",
                    Output::Draft => "rdvideo",
                };
                if !path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case(ext))
                {
                    path.as_mut_os_string().push(format!(".{ext}"));
                }
                let bytes = match output {
                    Output::Movie => {
                        this.render_movie(Some(path), false, cx);
                        return;
                    }
                    Output::Subtitles => project.srt().into_bytes(),
                    Output::Draft => match serde_json::to_vec_pretty(project) {
                        Ok(bytes) => bytes,
                        Err(e) => {
                            this.video.error = Some(e.to_string());
                            return;
                        }
                    },
                };
                spawn_api(
                    &this.app_state,
                    cx,
                    async move {
                        tokio::task::spawn_blocking(move || write_new(&path, &bytes).map(|()| path))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    move |this, result, _| {
                        if this.path_epoch != path_epoch {
                            return;
                        }
                        match result {
                            Ok(path) => {
                                this.video.error = None;
                                this.video.exported = Some(path);
                            }
                            Err(e) => this.video.error = Some(e),
                        }
                    },
                );
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod hybrid_tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use serde_json::json;

    #[tokio::test]
    async fn linked_movie_previews_and_exports_with_server_stopped() {
        if ["ffmpeg", "ffprobe"].iter().any(|name| {
            std::process::Command::new(name)
                .arg("-version")
                .output()
                .is_err()
        }) {
            return;
        }
        let dir = tempfile::Builder::new()
            .prefix("video-space")
            .tempdir()
            .unwrap();
        let source = dir.path().join("Clip.mp4");
        assert!(
            video_media::tool("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=160x90:r=30:d=1",
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv420p"
                ])
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = Arc::new(
            ApiClient::new(
                format!("http://{}", listener.local_addr().unwrap()),
                &"17".repeat(32),
            )
            .unwrap(),
        );
        let app = Router::new().route(
            "/api/spaces/s/local",
            post(|| async { Json(json!({"ok":true})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        api.link_local_space("s", dir.path()).await.unwrap();
        server.abort();
        let _ = server.await;
        let (edits, media) =
            append_edits(&api, "s", vec!["Clip.mp4".into()], MediaCache::default())
                .await
                .unwrap();
        let mut project = Project::new("Offline");
        for edit in edits {
            project.apply(edit).unwrap();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (_preview_dir, preview, media, _) = compose(
            api.clone(),
            "s".into(),
            project.clone(),
            None,
            cancel.clone(),
            media,
        )
        .await
        .unwrap();
        assert!(video_media::probe(&preview).unwrap() > 0);
        let (_out_dir, output, _, _) = compose(
            api.clone(),
            "s".into(),
            project,
            Some(dir.path().join("Export.mp4")),
            cancel,
            media,
        )
        .await
        .unwrap();
        assert!(video_media::probe(&output).unwrap() > 0);
    }
}
