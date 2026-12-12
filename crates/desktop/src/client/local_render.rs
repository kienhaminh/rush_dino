//! Render a linked Space project from private snapshots of local files.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::local_disk;
use crate::models::video_media;
use rushdino_video::Project;

pub(super) fn render(
    root: &Path,
    path: &str,
    job_id: &str,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let job = uuid::Uuid::parse_str(job_id).map_err(|_| "Invalid render job ID")?;
    if !path.to_ascii_lowercase().ends_with(".rdvideo") {
        return Err("Expected a .rdvideo project".into());
    }
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let project_file = staging.path().join("project.rdvideo");
    let mut snapshots = vec![local_disk::stage_render_source(
        root,
        path,
        &project_file,
        Some(1024 * 1024),
        cancel,
    )?];
    let content = std::fs::read_to_string(project_file).map_err(|e| e.to_string())?;
    let project = Project::parse(&content)?;
    let mut paths: Vec<_> = project
        .clips
        .iter()
        .map(|c| c.path.clone())
        .chain(project.overlays.iter().map(|o| o.path.clone()))
        .collect();
    paths.sort();
    paths.dedup();
    let mut inputs: HashMap<String, PathBuf> = HashMap::new();
    for (index, source) in paths.into_iter().enumerate() {
        // Preserve the extension for media tools while never using the original path as a filesystem path.
        let extension = Path::new(&source)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !matches!(
            extension.to_ascii_lowercase().as_str(),
            "mov" | "mp4" | "m4v" | "webm" | "jpg" | "jpeg" | "png" | "webp"
        ) {
            return Err(format!("Unsupported media file {source}"));
        }
        let staged = staging.path().join(format!("source-{index}.{extension}"));
        snapshots.push(local_disk::stage_render_source(
            root, &source, &staged, None, cancel,
        )?);
        inputs.insert(source, staged);
    }
    let output = staging.path().join("render.mp4");
    video_media::render(&project, &inputs, &output, false, cancel)?;
    let path = format!("@local/Render-{job}.mp4");
    local_disk::publish_render(root, &path, &output, &snapshots, cancel)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_video::Edit;
    use std::process::Command;

    #[test]
    fn renders_local_video() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x64:r=30:d=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(root.path().join("clip.mp4"))
            .status()
            .unwrap();
        assert!(status.success());
        let mut project = Project::new("test");
        project
            .apply(Edit::Append {
                path: "@local/clip.mp4".into(),
                duration_us: 1_000_000,
            })
            .unwrap();
        std::fs::write(
            root.path().join("project.rdvideo"),
            serde_json::to_vec(&project).unwrap(),
        )
        .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = AtomicBool::new(false);
        let result = render(root.path(), "@local/project.rdvideo", &id, &cancel).unwrap();
        assert_eq!(result, format!("@local/Render-{id}.mp4"));
        assert!(
            root.path()
                .join(format!("Render-{id}.mp4"))
                .metadata()
                .unwrap()
                .len()
                > 0
        );
    }
}
